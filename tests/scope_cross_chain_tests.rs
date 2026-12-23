//! A memory scope also holds for a replacement found on another chain: a
//! `scope=user` search must not return the session note that superseded a hit.
#![cfg(feature = "server")]

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use mentisdb::server::{rest_router, MentisDbServiceConfig};
use mentisdb::{
    MentisDb, StorageAdapterKind, ThoughtInput, ThoughtRelation, ThoughtRelationKind, ThoughtType,
};
use serde_json::{json, Value};
use tower::util::ServiceExt;

const OLD: &str = "Release policy: deploy to production on Fridays.";
const NEW: &str = "Release policy: deploy to production on Mondays.";

async fn contents(app: &axum::Router, uri: &str, body: Value) -> Vec<String> {
    let mut request = Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let peer = std::net::SocketAddr::from(([127, 0, 0, 1], 49103));
    request.extensions_mut().insert(ConnectInfo(peer));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, StatusCode::OK, "{uri}: {value}");
    value["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["thought"]["content"].as_str().unwrap().to_string())
        .filter(|text| text.starts_with("Release policy"))
        .collect()
}

#[tokio::test]
async fn a_replacement_on_another_chain_has_to_be_in_the_asked_scope() {
    std::env::set_var("MENTISDB_EMBEDDINGS", "off");
    let dir = tempfile::tempdir().unwrap();
    let old = {
        let mut parent = MentisDb::open_with_key(dir.path(), "parent").unwrap();
        let input = ThoughtInput::new(ThoughtType::Decision, OLD).with_tags(["scope:user"]);
        parent.append_thought("a", input).unwrap().id
    };
    {
        let mut branch = MentisDb::branch_from(dir.path(), "parent", old, "branch").unwrap();
        let input = ThoughtInput::new(ThoughtType::Decision, NEW)
            .with_tags(["scope:session"])
            .with_relations(vec![ThoughtRelation {
                kind: ThoughtRelationKind::Supersedes,
                target_id: old,
                chain_key: Some("parent".into()),
                valid_at: None,
                invalid_at: None,
            }]);
        branch.append_thought("a", input).unwrap();
    }
    let config =
        MentisDbServiceConfig::new(dir.path().into(), "parent", StorageAdapterKind::Binary);
    let app = rest_router(config);
    let text = "release policy deploy production";
    for (uri, query) in [
        (
            "/v1/ranked-search",
            json!({"chain_key": "branch", "text": text}),
        ),
        (
            "/v1/federated-search",
            json!({"chain_keys": ["parent", "branch"], "text": text}),
        ),
    ] {
        let unscoped = contents(&app, uri, query.clone()).await;
        assert_eq!(unscoped, [NEW], "{uri}: the replacement takes over");
        let mut scoped = query;
        scoped["scope"] = json!("user");
        assert_eq!(contents(&app, uri, scoped).await, [OLD], "{uri}");
    }
}
