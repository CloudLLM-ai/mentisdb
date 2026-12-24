//! The dashboard's 3D memory view: its data endpoint and its embedded files.
//!
//! Mounted from `dashboard.rs`, so both sit behind the same PIN, Host and
//! security-header middleware as the rest of the dashboard.
//!
//! - `GET /dashboard/api/chains/{chain_key}/graph` lists a window of a chain as
//!   compact columns plus link rows ([`GraphPage`]).
//! - `GET /dashboard/assets/graph3d/{*path}` serves the scripts, the style
//!   sheet and the vendored three.js build ([`GRAPH_ASSETS`]).

use super::{get_or_open_chain, relation_kind_label, DashboardState};
use crate::{MentisDb, Thought, ThoughtRelationKind, ThoughtType};

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Most thoughts one graph request returns; also the default window.
pub(crate) const MAX_GRAPH_THOUGHTS: usize = 10_000;

/// Longest label, in characters, before it is cut with an ellipsis.
pub(crate) const MAX_LABEL_CHARS: usize = 96;

/// Set in [`ThoughtColumns::flags`] when a later thought superseded, corrected
/// or invalidated this one.
pub(crate) const FLAG_INVALIDATED: u8 = 1;

/// Set in [`ThoughtColumns::flags`] when `prev_hash` (or the index) does not
/// continue the previous thought.
pub(crate) const FLAG_BROKEN_LINK: u8 = 2;

/// Relation kinds in the order [`GraphLink`] numbers them. The number after the
/// last one is a plain `refs` entry, named `ref`.
const RELATION_KINDS: [ThoughtRelationKind; 12] = [
    ThoughtRelationKind::References,
    ThoughtRelationKind::Summarizes,
    ThoughtRelationKind::Corrects,
    ThoughtRelationKind::Invalidates,
    ThoughtRelationKind::CausedBy,
    ThoughtRelationKind::Supports,
    ThoughtRelationKind::Contradicts,
    ThoughtRelationKind::DerivedFrom,
    ThoughtRelationKind::ContinuesFrom,
    ThoughtRelationKind::BranchesFrom,
    ThoughtRelationKind::RelatedTo,
    ThoughtRelationKind::Supersedes,
];

/// Query of the graph endpoint.
#[derive(Debug, Deserialize)]
pub(crate) struct GraphQuery {
    /// Index of the first thought. Without it the window ends at the head.
    from: Option<u64>,
    /// Thoughts wanted, `1..=MAX_GRAPH_THOUGHTS` (values outside are clamped).
    limit: Option<usize>,
}

/// One window of a chain. Thoughts are parallel columns and types, agents and
/// relation kinds are numbered, which keeps a 10,000-thought page small.
#[derive(Debug, Serialize)]
pub(crate) struct GraphPage {
    /// Chain the window belongs to.
    chain_key: String,
    /// Thoughts in the whole chain.
    total: usize,
    /// Index of the first thought in the window.
    from: usize,
    /// Thoughts in the window.
    count: usize,
    /// Largest accepted `limit`.
    max_limit: usize,
    /// Names for [`ThoughtColumns::kind`].
    types: Vec<&'static str>,
    /// Names for [`ThoughtColumns::agent`].
    agents: Vec<String>,
    /// Names for the kind number in [`GraphLink`].
    relation_kinds: Vec<&'static str>,
    /// The thoughts, in chain order.
    thoughts: ThoughtColumns,
    /// Refs and relations of the thoughts in the window.
    links: Vec<GraphLink>,
    /// Link targets that are not a thought of this chain.
    externals: Vec<ExternalTarget>,
}

/// Parallel columns, one entry per thought.
#[derive(Debug, Default, Serialize)]
pub(crate) struct ThoughtColumns {
    id: Vec<Uuid>,
    #[serde(rename = "type")]
    kind: Vec<usize>,
    agent: Vec<usize>,
    importance: Vec<f32>,
    /// Milliseconds since the Unix epoch.
    timestamp: Vec<i64>,
    /// Bits: [`FLAG_INVALIDATED`], [`FLAG_BROKEN_LINK`].
    flags: Vec<u8>,
    /// Start of the content on one line, at most [`MAX_LABEL_CHARS`].
    label: Vec<String>,
}

/// `(source index, kind number, target, in force)`. A target of zero or more is
/// an index in this chain (inside the window or not); a negative one, `-1 - n`,
/// is entry `n` of [`GraphPage::externals`].
#[derive(Debug, Serialize)]
pub(crate) struct GraphLink(usize, usize, i64, bool);

/// A target the chain does not hold: a thought of another chain (`chain_key`
/// set) or one that is missing here. It repeats what the relation stores, as
/// `GET /dashboard/api/thoughts/...` does, and never says whether the other
/// chain or thought exists or may be viewed.
#[derive(Debug, Serialize)]
pub(crate) struct ExternalTarget {
    chain_key: Option<String>,
    thought_id: Option<Uuid>,
    index: Option<u64>,
}

/// Whether `thought` continues the hash chain after `previous` (`None` for the
/// genesis, whose `prev_hash` is empty) at `position`.
pub(crate) fn continues_chain(
    previous: Option<&Thought>,
    thought: &Thought,
    position: u64,
) -> bool {
    thought.index == position && thought.prev_hash == previous.map_or("", |p| p.hash.as_str())
}

/// The start of `content` on one line: whitespace runs become one space, other
/// control characters are dropped, and the cut is marked with an ellipsis.
pub(crate) fn short_label(content: &str) -> String {
    let mut label = String::new();
    let mut length = 0;
    for word in content.split_whitespace() {
        let separator = (length > 0).then_some(' ');
        for character in separator
            .into_iter()
            .chain(word.chars().filter(|c| !c.is_control()))
        {
            if length == MAX_LABEL_CHARS {
                label.pop();
                label.push('…');
                return label;
            }
            label.push(character);
            length += 1;
        }
    }
    label
}

/// `GET /dashboard/api/chains/{chain_key}/graph?from=0&limit=10000`
///
/// The visibility rule is the one of every chain route ([`get_or_open_chain`]).
/// The chain lock is released before the page is serialized.
pub(crate) async fn api_chain_graph(
    State(state): State<DashboardState>,
    Path(chain_key): Path<String>,
    Query(query): Query<GraphQuery>,
) -> Result<Json<GraphPage>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let page = {
        let chain = arc.read().await;
        graph_page(&chain, chain_key, &query, Utc::now())
    };
    Ok(Json(page))
}

fn graph_page(
    chain: &MentisDb,
    chain_key: String,
    query: &GraphQuery,
    now: DateTime<Utc>,
) -> GraphPage {
    let thoughts = chain.thoughts();
    let total = thoughts.len();
    let limit = query
        .limit
        .unwrap_or(MAX_GRAPH_THOUGHTS)
        .clamp(1, MAX_GRAPH_THOUGHTS);
    let from = match query.from {
        Some(from) => usize::try_from(from).unwrap_or(usize::MAX).min(total),
        None => total.saturating_sub(limit),
    };
    let window = &thoughts[from..total.min(from.saturating_add(limit))];

    let mut columns = ThoughtColumns::default();
    let mut agents: Vec<String> = Vec::new();
    let mut agent_numbers: HashMap<&str, usize> = HashMap::new();
    let mut links = Vec::new();
    let mut externals = Vec::new();

    for (offset, thought) in window.iter().enumerate() {
        let position = from + offset;
        let previous = position.checked_sub(1).map(|p| &thoughts[p]);
        let agent = *agent_numbers.entry(&thought.agent_id).or_insert_with(|| {
            agents.push(thought.agent_id.clone());
            agents.len() - 1
        });
        let mut flags = 0;
        if chain.is_invalidated(thought.id) {
            flags |= FLAG_INVALIDATED;
        }
        if !continues_chain(previous, thought, position as u64) {
            flags |= FLAG_BROKEN_LINK;
        }
        columns.id.push(thought.id);
        columns.kind.push(type_number(thought.thought_type));
        columns.agent.push(agent);
        columns.importance.push(thought.importance);
        columns.timestamp.push(thought.timestamp.timestamp_millis());
        columns.flags.push(flags);
        columns.label.push(short_label(&thought.content));
        push_links(
            chain,
            &chain_key,
            thought,
            position,
            now,
            &mut links,
            &mut externals,
        );
    }

    GraphPage {
        total,
        from,
        count: window.len(),
        max_limit: MAX_GRAPH_THOUGHTS,
        types: ThoughtType::ALL.iter().map(ThoughtType::as_str).collect(),
        agents,
        relation_kinds: RELATION_KINDS
            .into_iter()
            .map(relation_kind_label)
            .chain(["ref"])
            .collect(),
        thoughts: columns,
        links,
        externals,
        chain_key,
    }
}

fn type_number(kind: ThoughtType) -> usize {
    ThoughtType::ALL
        .iter()
        .position(|candidate| *candidate == kind)
        .unwrap_or(ThoughtType::ALL.len())
}

/// Append the relations of `thought`, then the `refs` no relation repeats (an
/// append also records each ref as a `References` relation).
fn push_links(
    chain: &MentisDb,
    chain_key: &str,
    thought: &Thought,
    position: usize,
    now: DateTime<Utc>,
    links: &mut Vec<GraphLink>,
    externals: &mut Vec<ExternalTarget>,
) {
    let mut external = |target: ExternalTarget| {
        externals.push(target);
        -(externals.len() as i64)
    };
    let mut referenced = HashSet::new();
    for relation in &thought.relations {
        let other_chain = relation
            .chain_key
            .as_deref()
            .filter(|other| *other != chain_key);
        let local = match other_chain {
            Some(_) => None,
            None => chain.get_thought_by_id(relation.target_id),
        };
        let target = match local {
            Some(target) => {
                if relation.kind == ThoughtRelationKind::References {
                    referenced.insert(target.index);
                }
                target.index as i64
            }
            None => external(ExternalTarget {
                chain_key: other_chain.map(str::to_string),
                thought_id: Some(relation.target_id),
                index: None,
            }),
        };
        let kind = RELATION_KINDS
            .iter()
            .position(|kind| *kind == relation.kind)
            .unwrap_or(0);
        let in_force = relation.valid_at.is_none_or(|at| at <= now)
            && relation.invalid_at.is_none_or(|at| at > now);
        links.push(GraphLink(position, kind, target, in_force));
    }
    for &index in &thought.refs {
        if referenced.contains(&index) {
            continue;
        }
        let target = if chain.get_thought_by_index(index).is_some() {
            index as i64
        } else {
            external(ExternalTarget {
                chain_key: None,
                thought_id: None,
                index: Some(index),
            })
        };
        links.push(GraphLink(position, RELATION_KINDS.len(), target, true));
    }
}

/// One file of the dashboard compiled into the binary.
pub(crate) struct GraphAsset {
    /// Path below the route that serves it.
    pub(crate) path: &'static str,
    /// `Content-Type` of the uncompressed file.
    pub(crate) content_type: &'static str,
    /// Whether `body` is stored, and served, gzip-compressed.
    pub(crate) gzip: bool,
    /// The bytes sent.
    pub(crate) body: &'static [u8],
}

const JAVASCRIPT: &str = "text/javascript; charset=utf-8";

macro_rules! graph_asset {
    ($path:literal, $file:literal, $content_type:expr, $gzip:literal) => {
        GraphAsset {
            path: $path,
            content_type: $content_type,
            gzip: $gzip,
            body: include_bytes!(concat!("dashboard_static/graph3d/", $file)),
        }
    };
}

/// Every file of the 3D view, compiled into the binary: nothing is fetched from
/// the network or read from disk. three.js is the unmodified release build,
/// stored compressed (`src/dashboard_static/graph3d/vendor/README.md`).
#[rustfmt::skip]
pub(crate) const GRAPH_ASSETS: [GraphAsset; 9] = [
    graph_asset!("view.js", "view.js", JAVASCRIPT, false),
    graph_asset!("scene.js", "scene.js", JAVASCRIPT, false),
    graph_asset!("camera.js", "camera.js", JAVASCRIPT, false),
    graph_asset!("shaders.js", "shaders.js", JAVASCRIPT, false),
    graph_asset!("model.js", "model.js", JAVASCRIPT, false),
    graph_asset!("graph3d.css", "graph3d.css", "text/css; charset=utf-8", false),
    graph_asset!("vendor/three.module.min.js", "vendor/three.module.min.js.gz", JAVASCRIPT, true),
    graph_asset!("vendor/three.core.min.js", "vendor/three.core.min.js.gz", JAVASCRIPT, true),
    graph_asset!("vendor/LICENSE", "vendor/LICENSE", "text/plain; charset=utf-8", false),
];

/// `GET /dashboard/assets/graph3d/{*path}`
///
/// Browsers keep the files but ask again on each use (`no-cache` plus an
/// `ETag` of the bytes), so an upgraded daemon is never shown with old scripts.
pub(crate) async fn serve_graph_asset(Path(path): Path<String>, headers: HeaderMap) -> Response {
    serve_embedded(&GRAPH_ASSETS, &path, &headers)
}

/// Answer with the file `path` of `assets`, `304` when the browser already has
/// these bytes, or `404`.
pub(crate) fn serve_embedded(assets: &[GraphAsset], path: &str, headers: &HeaderMap) -> Response {
    let Some(asset) = assets.iter().find(|asset| asset.path == path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let digest = Sha256::digest(asset.body);
    let tag: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    let tag = format!("\"{tag}\"");
    let caching = [
        (header::CACHE_CONTROL, "private, no-cache".to_string()),
        (header::ETAG, tag.clone()),
    ];
    let unchanged = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|known| known.split(',').any(|known| known.trim() == tag));
    if unchanged {
        return (StatusCode::NOT_MODIFIED, caching).into_response();
    }
    let mut response = (
        caching,
        [(header::CONTENT_TYPE, asset.content_type)],
        asset.body,
    )
        .into_response();
    if asset.gzip {
        response.headers_mut().insert(
            header::CONTENT_ENCODING,
            header::HeaderValue::from_static("gzip"),
        );
    }
    response
}
