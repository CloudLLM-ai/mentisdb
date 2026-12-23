//! Explorer search, graph context, private-chain masking and the login form.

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

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use dashboard_cov_common::{open_with, protected_with, seed_chain, state, Fixture, PIN};
use serde_json::{json, Value};
use tower::util::ServiceExt;

const KINDS: [(ThoughtRelationKind, &str); 8] = [
    (ThoughtRelationKind::References, "references"),
    (ThoughtRelationKind::Summarizes, "summarizes"),
    (ThoughtRelationKind::CausedBy, "caused_by"),
    (ThoughtRelationKind::Supports, "supports"),
    (ThoughtRelationKind::Contradicts, "contradicts"),
    (ThoughtRelationKind::DerivedFrom, "derived_from"),
    (ThoughtRelationKind::ContinuesFrom, "continues_from"),
    (ThoughtRelationKind::RelatedTo, "related_to"),
];

/// A seed about "zeppelin" with one unrelated-text follower per relation kind,
/// and a second agent's thought carrying an entity type.
fn seed_graph(dir: &std::path::Path) {
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    let seed_id = chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Decision, "zeppelin mooring decision"),
        )
        .unwrap()
        .id;
    for (kind, label) in KINDS {
        let input = ThoughtInput::new(ThoughtType::Insight, format!("follower {label}"))
            .with_relations(vec![ThoughtRelation::new(kind, seed_id)]);
        chain.append_thought("astro", input).unwrap();
    }
    let input =
        ThoughtInput::new(ThoughtType::Summary, "hangar inspection").with_entity_type("incident");
    chain.append_thought("nova", input).unwrap();
}

fn contents(page: &Value) -> Vec<&str> {
    page["thoughts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["content"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn ranked_search_labels_every_relation_of_the_supporting_context() {
    let fx = open_with(seed_graph);
    let (status, page) = fx
        .get("/dashboard/api/chains/source/search/bundles?text=zeppelin&per_page=50")
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let bundle = page["bundles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["seed"]["thought"]["content"] == "zeppelin mooring decision")
        .unwrap_or_else(|| panic!("no bundle for the seed: {page}"));
    let support = bundle["support"].as_array().unwrap();
    for hit in support {
        let content = hit["thought"]["content"].as_str().unwrap();
        let label = content.strip_prefix("follower ").unwrap();
        assert_eq!(hit["relation_kinds"], json!([label]), "{content}");
        assert_eq!(hit["depth"], 1);
        assert_eq!(hit["path"]["hops"].as_array().unwrap().len(), 1);
    }
    assert_eq!(support.len(), KINDS.len(), "{page}");
}

#[tokio::test]
async fn search_filters_combine_agent_type_and_entity_type() {
    let fx = open_with(seed_graph);
    let base = "/dashboard/api/chains/source/search";
    let get = |query: &'static str| {
        let fx = &fx;
        async move {
            let (status, page) = fx.get(&format!("{base}?{query}")).await;
            assert_eq!(status, StatusCode::OK, "{query}: {page}");
            page
        }
    };
    assert_eq!(contents(&get("agent_id=nova").await), ["hangar inspection"]);
    assert_eq!(
        contents(&get("entity_type=incident").await),
        ["hangar inspection"]
    );
    assert_eq!(
        contents(&get("types=Decision").await),
        ["zeppelin mooring decision"]
    );
    assert_eq!(get("agent_id=nova&types=Decision").await["total"], 0);
    // Blank values are ignored rather than matching nothing.
    assert_eq!(get("agent_id=%20&entity_type=&text=%20").await["total"], 10);
    let ascending = get("order=asc&per_page=1&page=2").await;
    assert_eq!(contents(&ascending), ["follower references"]);
    assert_eq!(ascending["pages"], 10);

    let ranked = get("text=zeppelin&types=Decision").await;
    assert_eq!(ranked["mode"], "ranked");
    assert_eq!(
        ranked["results"][0]["thought"]["content"],
        "zeppelin mooring decision"
    );
}

/// Make the chain `vault` private through the PIN dashboard, then look at the
/// same directory through a dashboard that has no PIN.
async fn private_vault() -> (Fixture, axum::Router) {
    let mut pinned = protected_with(|dir| {
        seed_chain(
            dir,
            "vault",
            &[("astro", ThoughtType::Summary, "public line")],
        );
        seed_chain(dir, "open", &[("astro", ThoughtType::Summary, "open line")]);
    });
    let (status, out) = pinned
        .call_as(
            "POST",
            "/dashboard/api/chains/vault/access",
            Some(json!({"op": "set_mode", "mode": "allowlist"})),
            Some(PIN),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{out}");
    // Drop the writer so the registry holds what a restarted daemon would read.
    pinned.app = axum::Router::new();
    let visitor = dashboard_impl::dashboard_router(state(pinned.path(), None));
    (pinned, visitor)
}

#[tokio::test]
async fn a_private_chain_is_masked_without_a_pin_and_full_with_it() {
    let (pinned, visitor) = private_vault().await;
    let get = |uri: &str| Request::builder().uri(uri).body(Body::empty()).unwrap();

    let (status, list) = dashboard_cov_common::send(&visitor, get("/dashboard/api/chains")).await;
    assert_eq!(status, StatusCode::OK);
    let vault = &list.as_array().unwrap()[1];
    assert_eq!(vault["chain_key"], "vault");
    assert_eq!(vault["private"], true);
    assert_eq!(vault["agent_count"], 0);
    assert!(vault.get("storage_size").is_none());

    for uri in [
        "/dashboard/api/chains/vault",
        "/dashboard/api/chains/vault/thoughts",
        "/dashboard/api/chains/vault/search?text=line",
        "/dashboard/api/chains/vault/search/bundles?text=line",
        "/dashboard/api/chains/vault/search/agents",
        "/dashboard/api/chains/vault/agents/astro/thoughts",
        "/dashboard/api/agents/vault",
        "/dashboard/api/agents/vault/astro",
        "/dashboard/api/agents/vault/astro/memory-markdown",
        "/dashboard/api/thoughts/vault/00000000-0000-0000-0000-000000000000",
    ] {
        let (status, body) = dashboard_cov_common::send(&visitor, get(uri)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        assert!(!body.to_string().contains("public line"), "{uri}");
    }
    let (_, agents) = dashboard_cov_common::send(&visitor, get("/dashboard/api/agents")).await;
    assert_eq!(agents["vault"]["agents"], json!([]));
    assert_eq!(agents["open"]["total_thoughts"], 1);

    // The same listing, once the visitor has opened chains into the cache.
    let (_, list) = dashboard_cov_common::send(&visitor, get("/dashboard/api/chains")).await;
    assert_eq!(list[1]["private"], true);

    let owner = dashboard_impl::dashboard_router(state(pinned.path(), Some(PIN)));
    let detail = Request::builder()
        .uri("/dashboard/api/chains/vault")
        .header("authorization", format!("Bearer {PIN}"))
        .body(Body::empty())
        .unwrap();
    let (status, detail) = dashboard_cov_common::send(&owner, detail).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["access_policy"]["mode"], "allowlist");
}

fn login(form: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/dashboard/login")
        .header("content-type", "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(form.to_string()))
        .unwrap()
}

#[tokio::test]
async fn the_login_form_issues_a_session_only_for_the_right_pin() {
    let fx = protected_with(|_| {});
    let wrong = fx.app.clone().oneshot(login("pin=nope")).await.unwrap();
    assert_eq!(wrong.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        wrong.headers()[header::LOCATION],
        "/dashboard/login?error=1"
    );
    assert!(!wrong.headers().contains_key(header::SET_COOKIE));

    let right = fx
        .app
        .clone()
        .oneshot(login(&format!("pin={PIN}")))
        .await
        .unwrap();
    assert_eq!(right.headers()[header::LOCATION], "/dashboard");
    let cookie = right.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    assert!(!cookie.contains(PIN));
    let session = cookie.split(';').next().unwrap();
    let page = Request::builder()
        .uri("/dashboard/")
        .header("cookie", format!("other=1; {session}"))
        .body(Body::empty())
        .unwrap();
    let page = fx.app.clone().oneshot(page).await.unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    assert!(page.headers().contains_key("content-security-policy"));
}
