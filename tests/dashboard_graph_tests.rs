//! The dashboard's 3D memory view: the graph endpoint (shape, windows, link
//! targets, visibility) and the embedded files over the real router, and the
//! view's pure JavaScript (layout, ancestry, camera) run under `node`. Those
//! last tests skip, loudly, when `node` is missing. What WebGL draws needs a
//! browser and is checked by hand.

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
    continues_chain, short_label, FLAG_BROKEN_LINK, FLAG_INVALIDATED, GRAPH_ASSETS,
    MAX_GRAPH_THOUGHTS, MAX_LABEL_CHARS,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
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

// ── Embedded files ───────────────────────────────────────────────────────────

const ASSETS: &str = "/dashboard/assets/graph3d";
const VENDOR_README: &str = include_str!("../src/dashboard_static/graph3d/vendor/README.md");

fn asset_text(path: &str) -> &'static str {
    let asset = GRAPH_ASSETS.iter().find(|a| a.path == path).unwrap();
    std::str::from_utf8(asset.body).unwrap()
}

async fn asset(fx: &Fixture, path: &str, headers: &[(&str, &str)]) -> axum::response::Response {
    let mut request = Request::get(format!("{ASSETS}/{path}"));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = request.body(Body::empty()).unwrap();
    fx.app.clone().oneshot(request).await.unwrap()
}

fn header_of<'a>(response: &'a axum::response::Response, name: &str) -> &'a str {
    response
        .headers()
        .get(name)
        .map_or("", |value| value.to_str().unwrap())
}

#[tokio::test]
async fn assets_are_served_with_type_encoding_and_the_dashboard_csp() {
    let fx = open_with(|_| {});
    for embedded in &GRAPH_ASSETS {
        let response = asset(&fx, embedded.path, &[]).await;
        assert_eq!(response.status(), StatusCode::OK, "{}", embedded.path);
        let expected = match embedded.path.rsplit('.').next().unwrap() {
            "js" => "text/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            _ => "text/plain; charset=utf-8",
        };
        assert_eq!(header_of(&response, "content-type"), expected);
        let encoding = if embedded.gzip { "gzip" } else { "" };
        assert_eq!(header_of(&response, "content-encoding"), encoding);
        assert_eq!(header_of(&response, "x-content-type-options"), "nosniff");
        // The view must work within the policy the dashboard had before it.
        assert_eq!(
            header_of(&response, "content-security-policy"),
            "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' \
             'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; \
             base-uri 'none'; object-src 'none'; form-action 'self'"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body, embedded.body);
        assert_eq!(
            embedded.body.starts_with(&[0x1f, 0x8b]),
            embedded.gzip,
            "{}",
            embedded.path
        );
    }
}

#[tokio::test]
async fn assets_revalidate_and_unknown_paths_are_404() {
    let fx = open_with(|_| {});
    let first = asset(&fx, "view.js", &[]).await;
    let tag = header_of(&first, "etag").to_string();
    assert_eq!(header_of(&first, "cache-control"), "private, no-cache");
    let again = asset(&fx, "view.js", &[("if-none-match", &tag)]).await;
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    let stale = asset(&fx, "view.js", &[("if-none-match", "\"old\"")]).await;
    assert_eq!(stale.status(), StatusCode::OK);
    let other = asset(&fx, "scene.js", &[("if-none-match", &tag)]).await;
    assert_eq!(other.status(), StatusCode::OK);

    for path in [
        "nope.js",
        "../index.html",
        "%2e%2e/index.html",
        "vendor/README.md",
    ] {
        let status = asset(&fx, path, &[]).await.status();
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn assets_and_graph_need_the_pin() {
    let fx = protected_with(|dir| seed_chain(dir, "source", &[("a", ThoughtType::Finding, "x")]));
    for uri in [format!("{ASSETS}/view.js"), GRAPH.to_string()] {
        let request = Request::get(&uri).body(Body::empty()).unwrap();
        let response = fx.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{uri}");
        assert_eq!(header_of(&response, "location"), "/dashboard/login");
    }
    let bearer = format!("Bearer {PIN}");
    let response = asset(&fx, "view.js", &[("authorization", &bearer)]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = asset(&fx, "view.js", &[("host", "evil.example")]).await;
    assert!(response.status().is_client_error());
}

#[test]
fn vendored_three_js_matches_the_recorded_hashes() {
    let vendored: Vec<_> = GRAPH_ASSETS.iter().filter(|asset| asset.gzip).collect();
    assert_eq!(vendored.len(), 2);
    for asset in vendored {
        let hash: String = Sha256::digest(asset.body)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let name = asset.path.strip_prefix("vendor/").unwrap();
        let row = VENDOR_README
            .lines()
            .find(|line| line.starts_with(&format!("| `{name}`")))
            .unwrap();
        assert!(row.contains(&hash), "{name} is {hash}, README says {row}");
    }
    assert!(asset_text("vendor/LICENSE").contains("three.js authors"));
}

/// The view loads nothing but its own embedded files, asks the server only
/// through the page's `api()` helper, and never turns chain text into HTML.
#[test]
fn view_scripts_stay_local_and_never_build_html() {
    for asset in GRAPH_ASSETS.iter().filter(|asset| !asset.gzip) {
        if !asset.path.ends_with(".js") && !asset.path.ends_with(".css") {
            continue;
        }
        let text = asset_text(asset.path);
        for banned in [
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "document.write",
            "fetch(",
            "XMLHttpRequest",
            "eval(",
            "new Function",
            "http://",
            "https://",
            "@import",
        ] {
            assert!(!text.contains(banned), "{} has {banned}", asset.path);
        }
        for line in text.lines().filter(|line| line.contains(" from '")) {
            let target = line.split(" from '").nth(1).unwrap();
            let target = target.split('\'').next().unwrap();
            let path = target.strip_prefix("./").expect("a relative import");
            assert!(GRAPH_ASSETS.iter().any(|a| a.path == path), "{target}");
        }
    }
}

// ── Pure JavaScript ──────────────────────────────────────────────────────────

/// Run `script` under node with the modules `model` and `camera` in scope and
/// return what it prints as JSON; `None` when node is not installed.
fn run_js(script: &str) -> Option<Value> {
    let dir = tempfile::tempdir().unwrap();
    for name in ["model", "camera"] {
        let file = dir.path().join(format!("{name}.mjs"));
        std::fs::write(file, asset_text(&format!("{name}.js"))).unwrap();
    }
    let main = dir.path().join("main.mjs");
    let source = format!(
        "import * as model from './model.mjs';\nimport * as camera from './camera.mjs';\n\
         const out = (() => {{ {script} }})();\nconsole.log(JSON.stringify(out));\n"
    );
    std::fs::write(&main, source).unwrap();
    let output = match std::process::Command::new("node").arg(&main).output() {
        Ok(output) => output,
        Err(error) => {
            eprintln!("SKIPPED: node is needed for the 3D view's JavaScript tests: {error}");
            return None;
        }
    };
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    Some(serde_json::from_slice(&output.stdout).unwrap())
}

/// The families of the view name every thought type exactly once.
#[test]
fn every_thought_type_has_one_lane_family() {
    let Some(listed) = run_js("return model.FAMILIES.flatMap(f => f.types).sort();") else {
        return;
    };
    let mut types: Vec<&str> = ThoughtType::ALL.iter().map(ThoughtType::as_str).collect();
    types.sort_unstable();
    assert_eq!(listed, json!(types));
}

/// Two real pages of one chain join into one model: links resolve across the
/// page border, lanes exist only for types in use, and ancestry walks back.
#[tokio::test]
async fn pages_join_into_a_layout_and_ancestry() {
    let fx = open_with(|dir| {
        let mut chain = open(dir, "source");
        let mut ids = Vec::new();
        for (kind, refs) in [
            (ThoughtType::Finding, vec![]),
            (ThoughtType::Mistake, vec![]),
            (ThoughtType::Decision, vec![0]),
            (ThoughtType::Finding, vec![1, 2]),
            (ThoughtType::Summary, vec![3]),
        ] {
            let input = ThoughtInput::new(kind, "t")
                .with_refs(refs)
                .with_importance(1.0);
            ids.push(chain.append_thought("a", input).unwrap().id);
        }
        chain
            .append_thought(
                "b",
                ThoughtInput::new(ThoughtType::Correction, "fix").with_relations(vec![
                    relation(ThoughtRelationKind::Corrects, ids[1], None),
                    relation(ThoughtRelationKind::DerivedFrom, ids[1], Some("elsewhere")),
                    relation(ThoughtRelationKind::RelatedTo, Uuid::from_u128(9), None),
                ]),
            )
            .unwrap();
    });
    let (_, first) = fx.get(&format!("{GRAPH}?from=0&limit=3")).await;
    let (_, second) = fx.get(&format!("{GRAPH}?from=3&limit=3")).await;
    let Some(out) = run_js(&format!(
        "const m = model.buildModel([{first}, {second}]), l = model.layoutModel(m);
         const tail = model.buildModel([{second}]);
         const all = model.ancestry(m, 4), one = model.ancestry(m, 4, null, 1);
         const hidden = new Uint8Array(m.links.count).fill(1);
         m.links.source.forEach((s, i) => {{ if (s === 3 && m.links.target[i] === 2) hidden[i] = 0; }});
         return {{
           count: m.count, agents: m.agents, flags: [...m.flags], ends: [...m.links.end],
           targets: [...m.links.target], lanes: l.lanes.map(x => [x.type, x.count]),
           order: [...l.order], rising: l.y[0] > model.BASE_Y && l.y[5] < l.y[0],
           z: l.lanes.every((x, i) => i === 0 || x.z > l.lanes[i - 1].z),
           steps: all.steps, one: one.steps, filtered: model.ancestry(m, 4, hidden).steps,
           reached: [...all.depth], tailEnds: [...tail.links.end], tailFrom: tail.from,
           badJoin: (() => {{ try {{ model.buildModel([{second}, {first}]); return false; }} catch {{ return true; }} }})(),
         }};"
    )) else {
        return;
    };
    assert_eq!(out["count"], 6);
    assert_eq!(out["agents"], json!(["a", "b"]));
    assert_eq!(out["flags"], json!([0, 1, 0, 0, 0, 0]));
    assert_eq!(out["targets"], json!([0, 1, 2, 3, 1, -1, -1]));
    assert_eq!(out["ends"], json!([0, 0, 0, 0, 0, 2, 3]));
    assert_eq!(
        out["lanes"],
        json!([
            ["Finding", 2],
            ["Decision", 1],
            ["Summary", 1],
            ["Mistake", 1],
            ["Correction", 1]
        ])
    );
    assert_eq!(out["order"], json!([0, 2.5, 5, 7.5, 10, 12.5]));
    assert_eq!((&out["rising"], &out["z"]), (&json!(true), &json!(true)));
    assert_eq!(out["steps"], json!([[4], [3], [2, 1], [0]]));
    assert_eq!(out["reached"], json!([3, 2, 2, 1, 0, -1]));
    assert_eq!(out["one"], json!([[4], [3]]));
    assert_eq!(out["filtered"], json!([[4], [3], [1]]));
    // Alone, the second page still says where its links go.
    assert_eq!(out["tailFrom"], 3);
    assert_eq!(out["tailEnds"], json!([1, 1, 0, 1, 2, 3]));
    assert_eq!(out["badJoin"], true);
}

#[test]
fn window_plans_time_gaps_and_ticks() {
    let Some(out) = run_js(
        "const span = p => [p[0].from, p.at(-1).from + p.at(-1).limit, p.length];
         const bins = model.histogram(Float32Array.of(0, 1, 2, 10), Uint8Array.of(0, 1, 1, 0), 2, 2);
         return {
           small: model.planWindow(7, 50, 10),
           head: span(model.planWindow(56000, 50000, 10000)),
           genesis: span(model.planWindow(56000, 50000, 10000, 0)),
           middle: span(model.planWindow(200000, 50000, 10000, 100000)),
           gaps: [0, 60e3, -5].map(model.gapWidth), hour: model.gapWidth(36e5), year: model.gapWidth(3e10),
           ticks: [[10, 10], [95, 10], [420, 9], [50000, 9]].map(a => model.tickStep(...a)),
           index: [-1, 0, 2.4, 99].map(x => model.indexAtX(Float32Array.of(0, 2.5, 5), x)),
           bins: [...bins], unknown: model.kindInfo('constructor').label,
         };",
    ) else {
        return;
    };
    assert_eq!(out["small"], json!([{"from": 0, "limit": 7}]));
    assert_eq!(out["head"], json!([6000, 56000, 5]));
    assert_eq!(out["genesis"], json!([0, 50000, 5]));
    assert_eq!(out["middle"], json!([75000, 125000, 5]));
    assert_eq!(out["gaps"], json!([0, 0, 0]));
    let (hour, year) = (out["hour"].as_f64().unwrap(), out["year"].as_f64().unwrap());
    assert!(hour > 5.0 && hour < year && year <= 26.0, "{hour} {year}");
    assert_eq!(out["ticks"], json!([1, 10, 50, 10000]));
    assert_eq!(out["index"], json!([0, 0, 0, 2]));
    assert_eq!(out["bins"], json!([1, 2, 1, 0]));
    assert_eq!(out["unknown"], "constructor");
}

#[test]
fn camera_looks_from_above_until_it_is_turned() {
    let Some(out) = run_js(
        "const c = new camera.OrbitCamera(); c.inset = { top: 0.1, bottom: 0.2 }; c.setBounds(5000, 60);
         const tilted0 = c.reach;
         c.jump({ x: 1000, z: 10, zoom: 40, yaw: 2 * Math.PI + 0.4, pitch: 0.5 });
         c.flyTo(c.setAbove(true)); while (c.update(1 / 60));
         const down = { ...c.now }, high = 2 * Math.tan(camera.FOV * Math.PI / 360) * c.reach;
         const at = z => 0.5 + (z - down.z) / high, lanes = at(-30) > 0.1 && at(30) < 0.8 && at(30) - at(-30) > 0.6;
         c.flyTo({ x: 1200, pitch: 0.6, yaw: -0.3 }); while (c.update(1 / 60));
         const kept = c.now.pitch === down.pitch && c.now.yaw === 0;
         c.pan(-100, 0, 800); const right = c.goal.x > 1200 && Math.abs(c.goal.z - c.now.z) < 1e-9;
         c.jump({ x: 1200, z: 0 }); c.pan(0, -100, 800); const front = c.goal.z > 0 && Math.abs(c.goal.x - 1200) < 1e-9;
         c.jump({ x: 1200, z: 0, zoom: 100 }); c.zoomBy(0.5, 1210, 20); const zoomed = [c.goal.x, c.goal.z];
         c.flyTo(c.setAbove(false)); while (c.update(1 / 60)); const back = [c.now.yaw, c.now.pitch], restored = c.reach === tilted0;
         c.setAbove(true); c.orbit(0, -50);
         return { down, reach: c.lanesReach(), lanes, restored, kept, right, front, zoomed, back, above: c.above, tilted: c.goal.pitch < 1.5 };",
    ) else {
        return;
    };
    let down = &out["down"];
    let pitch = down["pitch"].as_f64().unwrap();
    assert!(
        (1.55..std::f64::consts::FRAC_PI_2).contains(&pitch),
        "{pitch}"
    );
    assert_eq!((&down["yaw"], &down["x"]), (&json!(0), &json!(1000)));
    assert_eq!(down["zoom"], out["reach"]);
    for key in ["lanes", "restored", "kept", "right", "front", "tilted"] {
        assert_eq!(out[key], true, "{key}: {out}");
    }
    assert_eq!(out["zoomed"], json!([1205, 10]), "both axes stay put");
    let back = |n: usize| out["back"][n].as_f64().unwrap();
    assert!((back(0) - 0.4).abs() < 1e-6 && (back(1) - 0.5).abs() < 1e-6);
    assert_eq!(out["above"], false, "orbiting leaves the view from above");
}

#[test]
fn camera_zooms_at_the_pointer_and_compresses_long_chains() {
    let Some(out) = run_js(
        "const c = new camera.OrbitCamera(); c.setBounds(125000, 80);
         const near = c.split(40), far = c.split(c.reach * 4);
         c.jump({ x: 1000, zoom: 100 }); c.zoomBy(0.5, 1100); const zoomed = c.goal.x;
         c.jump({ x: 0, zoom: 60 }); c.flyTo({ x: 90000, zoom: 60 });
         let top = 0, frames = 0; while (c.update(1 / 60) && frames < 1000) { frames++; top = Math.max(top, c.now.zoom); }
         const landed = [c.now.x, c.now.zoom];
         c.flyTo({ x: 0 }); c.update(0.2); c.orbit(5, 0); const free = c.flight === null;
         c.instant = true; c.flyTo({ x: 500 });
         c.jump({ zoom: 1e12, pitch: 9, x: -1e9 });
         return { near, far, reach: c.reach, zoomed, landed, frames, rose: top > 120, free, limits: [c.now.zoom <= c.bounds.maxZoom, c.now.pitch < 1.571, c.now.x] };",
    ) else {
        return;
    };
    assert_eq!(out["near"], json!({"distance": 40, "xScale": 1}));
    assert_eq!(out["far"]["distance"], out["reach"]);
    assert_eq!(out["far"]["xScale"], 0.25);
    assert_eq!(out["zoomed"], 1050.0, "the point under the pointer stays");
    assert_eq!(out["landed"], json!([90000, 60]));
    let frames = out["frames"].as_u64().unwrap();
    assert!((40..=130).contains(&frames), "{frames}");
    assert_eq!((&out["rose"], &out["free"]), (&json!(true), &json!(true)));
    assert_eq!(out["limits"], json!([true, true, -4]));
}
