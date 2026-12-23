//! The dashboard's 3D memory view: the graph endpoint (shape, windows, link
//! targets, visibility) over the real router.

#![cfg(feature = "server")]

pub use mentisdb::access;
pub use mentisdb::audience;
pub use mentisdb::auth;
pub use mentisdb::operator;
pub use mentisdb::search;
pub use mentisdb::{
    chain_storage_filename, deregister_chain, load_registered_chains, AgentStatus,
    BinaryStorageAdapter, ManagedVectorProviderKind, MentisDb, PublicKeyAlgorithm,
    RankedSearchGraph, RankedSearchHit, RankedSearchQuery, SkillFormat, SkillRegistry, SkillUpload,
    StorageAdapterKind, Thought, ThoughtInput, ThoughtQuery, ThoughtRelation, ThoughtRelationKind,
    ThoughtRole, ThoughtType,
};

#[path = "../src/dashboard.rs"]
mod dashboard_impl;

mod dashboard_cov_common;

use std::path::Path;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dashboard_cov_common::{open_with, protected_with, seed_chain, Fixture, PIN};
use dashboard_impl::graph::{
    continues_chain, short_label, FLAG_BROKEN_LINK, FLAG_INVALIDATED, MAX_GRAPH_THOUGHTS,
    MAX_LABEL_CHARS,
};
use serde_json::{json, Value};
use tower::util::ServiceExt;
use uuid::Uuid;

const GRAPH: &str = "/dashboard/api/chains/source/graph";

fn relation(kind: ThoughtRelationKind, target_id: Uuid, chain: Option<&str>) -> ThoughtRelation {
    ThoughtRelation {
        kind,
        target_id,
        chain_key: chain.map(str::to_string),
        valid_at: None,
        invalid_at: None,
    }
}

fn open(dir: &Path, key: &str) -> MentisDb {
    MentisDb::open_with_key_and_storage_kind(dir, key, StorageAdapterKind::Binary).unwrap()
}

/// `count` plain thoughts by two agents in the chain `source`.
fn numbered(count: usize) -> Fixture {
    open_with(|dir| {
        let contents: Vec<String> = (0..count).map(|n| format!("thought {n}")).collect();
        let rows: Vec<_> = contents
            .iter()
            .enumerate()
            .map(|(n, text)| {
                let agent = if n % 2 == 0 { "astro" } else { "nova" };
                (agent, ThoughtType::Finding, text.as_str())
            })
            .collect();
        seed_chain(dir, "source", &rows);
    })
}

fn labels(page: &Value) -> Vec<&str> {
    page["thoughts"]["label"]
        .as_array()
        .unwrap()
        .iter()
        .map(|label| label.as_str().unwrap())
        .collect()
}

/// The links as `(source, kind name, target, in force)`.
fn links(page: &Value) -> Vec<(u64, String, i64, bool)> {
    page["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|link| {
            let kind = link[1].as_u64().unwrap() as usize;
            (
                link[0].as_u64().unwrap(),
                page["relation_kinds"][kind].as_str().unwrap().to_string(),
                link[2].as_i64().unwrap(),
                link[3].as_bool().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn graph_lists_thoughts_as_columns_without_full_content() {
    let long = format!("first line\n\tsecond {}", "x".repeat(400));
    let fx = open_with(|dir| {
        let mut chain = open(dir, "source");
        chain
            .append_thought("astro", ThoughtInput::new(ThoughtType::Decision, "pick it"))
            .unwrap();
        chain
            .append_thought(
                "nova",
                ThoughtInput::new(ThoughtType::Reframe, &long)
                    .with_importance(0.25)
                    .with_tags(["secret-tag"]),
            )
            .unwrap();
    });
    let (status, page) = fx.get(GRAPH).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["chain_key"], "source");
    assert_eq!(page["total"], 2);
    assert_eq!(page["from"], 0);
    assert_eq!(page["count"], 2);
    assert_eq!(page["max_limit"], MAX_GRAPH_THOUGHTS);
    assert_eq!(page["agents"], json!(["astro", "nova"]));
    assert_eq!(
        page["types"].as_array().unwrap().len(),
        ThoughtType::ALL.len()
    );

    let columns = &page["thoughts"];
    for name in [
        "id",
        "type",
        "agent",
        "importance",
        "timestamp",
        "flags",
        "label",
    ] {
        assert_eq!(columns[name].as_array().unwrap().len(), 2, "column {name}");
    }
    let kind = columns["type"][1].as_u64().unwrap() as usize;
    assert_eq!(page["types"][kind], "Reframe");
    assert_eq!(columns["agent"], json!([0, 1]));
    assert_eq!(columns["importance"][1], 0.25);
    assert!(columns["timestamp"][0].as_i64().unwrap() > 1_600_000_000_000);
    assert_eq!(columns["flags"], json!([0, 0]));

    let label = labels(&page)[1];
    assert!(label.starts_with("first line second xxx"), "{label}");
    assert_eq!(label.chars().count(), MAX_LABEL_CHARS);
    assert!(label.ends_with('…'));
    assert!(!page.to_string().contains("secret-tag"));

    // The ids are the ones the thought route takes.
    let id = columns["id"][1].as_str().unwrap();
    let (status, thought) = fx
        .get(&format!("/dashboard/api/thoughts/source/{id}"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(thought["content"], long);
}

#[tokio::test]
async fn graph_window_defaults_to_the_head_and_is_clamped() {
    let fx = numbered(12);
    let (_, page) = fx.get(&format!("{GRAPH}?limit=5")).await;
    assert_eq!((&page["from"], &page["count"]), (&json!(7), &json!(5)));
    assert_eq!(labels(&page)[4], "thought 11");

    let (_, page) = fx.get(&format!("{GRAPH}?from=3&limit=2")).await;
    assert_eq!(labels(&page), ["thought 3", "thought 4"]);
    assert_eq!(page["total"], 12);
    // The first thought of a window is checked against the one before it.
    assert_eq!(page["thoughts"]["flags"], json!([0, 0]));

    let (_, page) = fx.get(&format!("{GRAPH}?from=10&limit=50")).await;
    assert_eq!(page["count"], 2);

    let (status, page) = fx.get(&format!("{GRAPH}?from=99")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((&page["from"], &page["count"]), (&json!(12), &json!(0)));
    let (status, page) = fx.get(&format!("{GRAPH}?from={}", u64::MAX)).await;
    assert_eq!((status, &page["count"]), (StatusCode::OK, &json!(0)));

    let (_, page) = fx.get(&format!("{GRAPH}?from=0&limit=0")).await;
    assert_eq!(page["count"], 1);
    let (status, _) = fx.get(&format!("{GRAPH}?from=-1")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn graph_never_returns_more_than_the_cap() {
    let fx = open_with(|dir| {
        let mut chain = open(dir, "source");
        chain.set_auto_flush(false).unwrap();
        for n in 0..MAX_GRAPH_THOUGHTS + 3 {
            chain
                .append_thought(
                    "a",
                    ThoughtInput::new(ThoughtType::Finding, format!("t{n}")),
                )
                .unwrap();
        }
    });
    let (_, page) = fx.get(&format!("{GRAPH}?limit=999999999")).await;
    assert_eq!(page["count"], MAX_GRAPH_THOUGHTS);
    assert_eq!(page["from"], 3);
    assert_eq!(page["total"], MAX_GRAPH_THOUGHTS + 3);
}

#[tokio::test]
async fn graph_links_report_kind_target_and_invalidation() {
    let fx = open_with(|dir| {
        let mut chain = open(dir, "source");
        let old = chain.append("a", ThoughtType::Decision, "old").unwrap().id;
        chain.append("a", ThoughtType::Finding, "fact").unwrap();
        chain
            .append_thought(
                "a",
                ThoughtInput::new(ThoughtType::Correction, "new")
                    .with_refs(vec![1])
                    .with_relations(vec![relation(ThoughtRelationKind::Supersedes, old, None)]),
            )
            .unwrap();
        let mut expired = relation(ThoughtRelationKind::Supports, old, None);
        expired.invalid_at = Some(chrono::Utc::now() - chrono::Duration::days(1));
        chain
            .append_thought(
                "a",
                ThoughtInput::new(ThoughtType::Finding, "later").with_relations(vec![expired]),
            )
            .unwrap();
    });
    let (_, page) = fx.get(GRAPH).await;
    assert_eq!(
        links(&page),
        [
            (2, "supersedes".to_string(), 0, true),
            // The ref and the References relation it creates are one link.
            (2, "references".to_string(), 1, true),
            (3, "supports".to_string(), 0, false),
        ]
    );
    assert_eq!(page["externals"], json!([]));
    assert_eq!(
        page["thoughts"]["flags"],
        json!([FLAG_INVALIDATED, 0, 0, 0])
    );

    // A target before the window keeps its index.
    let (_, page) = fx.get(&format!("{GRAPH}?from=2&limit=1")).await;
    assert_eq!(links(&page)[0].2, 0);
}

/// Relations to another chain or to a missing thought are listed as external
/// targets that repeat what the thought route shows, and look the same whether
/// the other chain is absent, open or private.
#[tokio::test]
async fn graph_marks_foreign_and_missing_targets_without_resolving_them() {
    let missing = Uuid::from_u128(7);
    let mut hidden = Uuid::nil();
    let fx = open_with(|dir| {
        seed_private_chain(dir, "vault");
        hidden = open(dir, "vault").thoughts()[0].id;
        let mut chain = open(dir, "source");
        chain
            .append_thought(
                "a",
                ThoughtInput::new(ThoughtType::Finding, "links out").with_relations(vec![
                    relation(ThoughtRelationKind::DerivedFrom, hidden, Some("vault")),
                    relation(ThoughtRelationKind::DerivedFrom, missing, Some("nowhere")),
                    relation(ThoughtRelationKind::RelatedTo, missing, None),
                ]),
            )
            .unwrap();
    });
    let (_, page) = fx.get(GRAPH).await;
    assert_eq!(
        page["externals"],
        json!([
            {"chain_key": "vault", "thought_id": hidden, "index": null},
            {"chain_key": "nowhere", "thought_id": missing, "index": null},
            {"chain_key": null, "thought_id": missing, "index": null},
        ])
    );
    let targets: Vec<i64> = links(&page).iter().map(|link| link.2).collect();
    assert_eq!(targets, [-1, -2, -3]);
    assert!(!page.to_string().contains("private words"));
}

fn seed_private_chain(dir: &Path, key: &str) {
    seed_chain(dir, key, &[("a", ThoughtType::Finding, "private words")]);
    let identity = operator::OperatorIdentity::load_or_create(dir).unwrap();
    let private = operator::OperatorOp::SetMode {
        mode: access::AccessMode::Allowlist,
        keys: vec![],
    };
    operator::apply(&mut open(dir, key), &identity, &private).unwrap();
}

#[tokio::test]
async fn private_chain_needs_a_pin_like_every_chain_route() {
    let seed = |dir: &Path| seed_private_chain(dir, "source");
    let fx = open_with(seed);
    let graph = fx.get(GRAPH).await;
    let thoughts = fx.get("/dashboard/api/chains/source/thoughts").await;
    assert_eq!(graph.0, StatusCode::FORBIDDEN);
    assert_eq!(graph, thoughts);

    let fx = protected_with(seed);
    let (status, page) = fx.call_as("GET", GRAPH, None, Some(PIN)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(labels(&page)[0], "private words");

    let (status, _) = fx.get("/dashboard/api/chains/ghost/graph").await;
    assert_eq!(status, StatusCode::SEE_OTHER, "no PIN: to the login page");
    let (status, _) = fx
        .call_as("GET", "/dashboard/api/chains/ghost/graph", None, Some(PIN))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn graph_refuses_a_foreign_host() {
    let fx = numbered(1);
    let request = Request::get(GRAPH)
        .header("host", "evil.example")
        .body(Body::empty())
        .unwrap();
    let response = fx.app.clone().oneshot(request).await.unwrap();
    assert!(response.status().is_client_error(), "{}", response.status());
}

#[test]
fn a_changed_thought_breaks_the_link_after_it() {
    let dir = tempfile::tempdir().unwrap();
    seed_chain(
        dir.path(),
        "source",
        &[
            ("a", ThoughtType::Finding, "one"),
            ("a", ThoughtType::Finding, "two"),
        ],
    );
    let chain = open(dir.path(), "source");
    let [first, second] = chain.thoughts() else {
        panic!("two thoughts");
    };
    assert!(continues_chain(None, first, 0));
    assert!(continues_chain(Some(first), second, 1));
    assert!(!continues_chain(Some(first), second, 2), "wrong position");
    assert!(!continues_chain(None, second, 1), "not a genesis");
    let mut altered = first.clone();
    altered.hash = "00".repeat(32);
    assert!(!continues_chain(Some(&altered), second, 1));
    assert_ne!(FLAG_BROKEN_LINK, FLAG_INVALIDATED);
}

#[test]
fn labels_are_one_clean_line() {
    assert_eq!(short_label("  a\n\n b\t c "), "a b c");
    assert_eq!(short_label("bell\u{7}\u{1b}[31m"), "bell[31m");
    assert_eq!(short_label(""), "");
    let exact = "é".repeat(MAX_LABEL_CHARS);
    assert_eq!(short_label(&exact), exact);
    let over = short_label(&format!("{exact}é"));
    assert_eq!(over.chars().count(), MAX_LABEL_CHARS);
    assert!(over.ends_with('…'));
}
