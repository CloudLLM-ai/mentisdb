//! Chain routes of the dashboard: listing, bootstrap, delete, merge, branch,
//! copy, import/export and vector sidecars.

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

use axum::http::StatusCode;
use dashboard_cov_common::{open_with, reopen, seed_chain, Fixture};
use serde_json::{json, Value};

fn two_agent_chains() -> Fixture {
    open_with(|dir| {
        seed_chain(
            dir,
            "source",
            &[
                ("astro", ThoughtType::Decision, "choose the binary adapter"),
                ("astro", ThoughtType::Summary, "checkpoint the work"),
                ("nova", ThoughtType::Insight, "latency is dominated by disk"),
            ],
        );
        seed_chain(
            dir,
            "target",
            &[("astra", ThoughtType::Summary, "target seed")],
        );
    })
}

fn chain_keys(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|c| c["chain_key"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn chain_list_and_detail_report_counts_and_404_for_unknown() {
    let fx = two_agent_chains();
    let (status, list) = fx.get("/dashboard/api/chains").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(chain_keys(&list), ["source", "target"]);
    assert_eq!(list[0]["thought_count"], 3);
    assert_eq!(list[0]["agent_count"], 2);
    assert!(list[0]["storage_size"].as_u64().unwrap() > 0);

    let (status, detail) = fx.get("/dashboard/api/chains/source").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["thought_count"], 3);
    assert_eq!(detail["access_policy"]["mode"], "open");
    // Once cached, the listing uses live data.
    let (_, list) = fx.get("/dashboard/api/chains").await;
    assert_eq!(list[0]["thought_count"], 3);
    assert!(list[0]["lexical_size_formatted"].is_string());

    let (status, body) = fx.get("/dashboard/api/chains/ghost").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body["error"].as_str().unwrap().contains("ghost"));
    let (_, list) = fx.get("/dashboard/api/chains").await;
    assert_eq!(chain_keys(&list), ["source", "target"]);
}

#[tokio::test]
async fn bootstrap_creates_once_and_never_appends_to_a_filled_chain() {
    let fx = open_with(|_| {});
    let body = json!({
        "chain_key": "  fresh ",
        "content": "first memory",
        "agent_id": "astro",
        "tags": ["boot"],
        "concepts": ["start"],
        "importance": 0.25,
    });
    let (status, out) = fx.post("/dashboard/api/chains", body.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out, json!({"bootstrapped": true, "chain_key": "fresh"}));
    let (status, out) = fx.post("/dashboard/api/chains", body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out["bootstrapped"], false);

    let chain = reopen(fx.path(), "fresh");
    assert_eq!(chain.thoughts().len(), 1);
    let thought = &chain.thoughts()[0];
    assert_eq!(thought.agent_id, "astro");
    assert_eq!(thought.content, "first memory");
    assert_eq!(thought.tags, ["boot"]);
    assert_eq!(thought.concepts, ["start"]);
    assert_eq!(thought.importance, 0.25);
    assert_eq!(thought.role, ThoughtRole::Checkpoint);
}

#[tokio::test]
async fn delete_removes_the_chain_from_disk_and_registry() {
    let fx = two_agent_chains();
    let (status, out) = fx
        .call_as("DELETE", "/dashboard/api/chains/source", None, None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out["deleted"], true);
    let (status, _) = fx.get("/dashboard/api/chains/source").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, list) = fx.get("/dashboard/api/chains").await;
    assert_eq!(chain_keys(&list), ["target"]);
    assert!(!load_registered_chains(fx.path())
        .unwrap()
        .chains
        .contains_key("source"));
}

#[tokio::test]
async fn thought_routes_filter_by_type_order_and_id() {
    let fx = two_agent_chains();
    let (status, page) = fx
        .get("/dashboard/api/chains/source/thoughts?types=Decision,Insight,Bogus&order=asc")
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["total"], 2);
    assert_eq!(page["thoughts"][0]["content"], "choose the binary adapter");

    let (_, mine) = fx
        .get("/dashboard/api/chains/source/agents/astro/thoughts?types=Summary")
        .await;
    assert_eq!(mine["total"], 1);
    assert_eq!(mine["thoughts"][0]["content"], "checkpoint the work");

    let id = page["thoughts"][0]["id"].as_str().unwrap();
    let (status, thought) = fx
        .get(&format!("/dashboard/api/thoughts/source/{id}"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(thought["content"], "choose the binary adapter");

    let zero = "00000000-0000-0000-0000-000000000000";
    for (uri, expected) in [
        (
            "/dashboard/api/thoughts/source/not-a-uuid".to_string(),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("/dashboard/api/thoughts/source/{zero}"),
            StatusCode::NOT_FOUND,
        ),
        (
            format!("/dashboard/api/thoughts/ghost/{id}"),
            StatusCode::NOT_FOUND,
        ),
        (
            "/dashboard/api/chains/source/search/bundles".to_string(),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        assert_eq!(fx.get(&uri).await.0, expected, "{uri}");
    }

    let (status, authors) = fx.get("/dashboard/api/chains/source/search/agents").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(authors[0]["agent_id"], "astro");
    assert_eq!(authors[0]["thought_count"], 2);
    assert_eq!(authors[1]["agent_id"], "nova");
}

#[tokio::test]
async fn memory_markdown_export_and_import_round_trip() {
    let fx = two_agent_chains();
    let (status, out) = fx
        .get("/dashboard/api/agents/source/astro/memory-markdown")
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out["filename"], "astro_source_AGENT.md");
    let markdown = out["markdown"].as_str().unwrap().to_string();
    assert!(markdown.contains("choose the binary adapter"));
    assert!(!markdown.contains("latency is dominated"));

    let (status, imported) = fx
        .post(
            "/dashboard/api/chains/target/import-markdown",
            json!({"markdown": markdown, "default_agent_id": "astro"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(imported["count"], 2);
    let chain = reopen(fx.path(), "target");
    assert_eq!(chain.thoughts().len(), 3);
    assert!(chain
        .thoughts()
        .iter()
        .any(|t| t.content.contains("choose the binary adapter")));

    let (status, _) = fx
        .post(
            "/dashboard/api/chains/ghost/import-markdown",
            json!({"markdown": "x"}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = fx
        .get("/dashboard/api/agents/ghost/astro/memory-markdown")
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn copy_to_chain_copies_once_and_refuses_bad_requests() {
    let fx = two_agent_chains();
    let copy = |src: &str, agent: &str, dst: &str| {
        format!("/dashboard/api/agents/{src}/{agent}/copy-to/{dst}")
    };
    let post = |uri: String| {
        let fx = &fx;
        async move { fx.call_as("POST", &uri, None, None).await }
    };
    let (status, out) = post(copy("source", "astro", "copied")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out["copied"], 2);
    let chain = reopen(fx.path(), "copied");
    assert_eq!(chain.thoughts().len(), 2);
    assert!(chain.thoughts().iter().all(|t| t.agent_id == "astro"));
    drop(chain);

    let (status, body) = post(copy("source", "astro", "copied")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().contains("diverged"));
    assert_eq!(reopen(fx.path(), "copied").thoughts().len(), 2);

    let (status, out) = post(copy("source", "ghost", "other")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out["copied"], 0);
    let (status, _) = fx.get("/dashboard/api/chains/other").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    for (uri, expected) in [
        (copy("source", "astro", "source"), StatusCode::BAD_REQUEST),
        (copy("ghost", "astro", "x"), StatusCode::NOT_FOUND),
    ] {
        assert_eq!(post(uri.clone()).await.0, expected, "{uri}");
    }
}

#[tokio::test]
async fn a_copy_of_an_agent_keeps_what_its_thoughts_say_about_each_other() {
    let fx = two_agent_chains();
    let old = {
        let mut chain = reopen(fx.path(), "source");
        let old = chain
            .append("scribe", ThoughtType::Insight, "old")
            .unwrap()
            .id;
        let mut newer = ThoughtInput::new(ThoughtType::Correction, "newer");
        newer.relations = vec![ThoughtRelation::new(ThoughtRelationKind::Supersedes, old)];
        newer.source_episode = Some("episode-1".into());
        chain.append_thought("scribe", newer).unwrap();
        old
    };

    let (status, out) = fx
        .call_as(
            "POST",
            "/dashboard/api/agents/source/scribe/copy-to/copied",
            None,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{out}");

    let chain = reopen(fx.path(), "copied");
    let [first, second] = chain.thoughts() else {
        panic!("two thoughts, not {}", chain.thoughts().len());
    };
    // The source stays, so a copy is a thought of its own.
    assert_ne!(first.id, old);
    assert_eq!(second.relations.len(), 1);
    assert_eq!(second.relations[0].target_id, first.id);
    assert_eq!(second.source_episode.as_deref(), Some("episode-1"));
}

#[tokio::test]
async fn merge_moves_thoughts_and_deletes_only_on_success() {
    let fx = two_agent_chains();
    let merge = |src: &str, dst: &str| json!({"source_chain_key": src, "target_chain_key": dst});
    for (body, expected) in [
        (merge("source", "source"), StatusCode::BAD_REQUEST),
        (merge("source", "ghost"), StatusCode::BAD_REQUEST),
        (merge("ghost", "target"), StatusCode::NOT_FOUND),
    ] {
        let (status, _) = fx.post("/dashboard/api/chains/merge", body.clone()).await;
        assert_eq!(status, expected, "{body}");
    }
    assert_eq!(reopen(fx.path(), "target").thoughts().len(), 1);

    let (status, out) = fx
        .post("/dashboard/api/chains/merge", merge("source", "target"))
        .await;
    assert_eq!(status, StatusCode::OK, "{out}");
    assert_eq!(out["thoughts_copied"], 3);
    assert_eq!(out["agents_remapped"], 2);
    assert_eq!(out["source_deleted"], true);
    let (status, _) = fx.get("/dashboard/api/chains/source").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let target = reopen(fx.path(), "target");
    assert_eq!(target.thoughts().len(), 4);
    assert!(target.thoughts().iter().all(|t| t.agent_id == "astra"));
}

#[tokio::test]
async fn branch_creates_a_new_chain_or_explains_why_not() {
    let fx = two_agent_chains();
    let id = reopen(fx.path(), "source").thoughts()[0].id.to_string();
    let zero = "00000000-0000-0000-0000-000000000000";
    let branch = |src: &str, thought: &str, dst: &str| json!({"source_chain_key": src, "branch_thought_id": thought, "branch_chain_key": dst});
    let url = "/dashboard/api/chains/branch";
    for (body, expected) in [
        (branch("source", "nope", "b1"), StatusCode::BAD_REQUEST),
        (branch("ghost", &id, "b1"), StatusCode::BAD_REQUEST),
        (branch("source", zero, "b1"), StatusCode::NOT_FOUND),
    ] {
        assert_eq!(fx.post(url, body.clone()).await.0, expected, "{body}");
    }
    let (status, _) = fx.get("/dashboard/api/chains/b1").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, out) = fx.post(url, branch("source", &id, "b1")).await;
    assert_eq!(status, StatusCode::OK, "{out}");
    assert_eq!(out["branch_chain_key"], "b1");
    let genesis_id = out["genesis_thought_id"].as_str().unwrap();
    let (_, genesis) = fx
        .get(&format!("/dashboard/api/thoughts/b1/{genesis_id}"))
        .await;
    assert_eq!(genesis["thought_type"], "StateSnapshot");

    let (status, _) = fx.post(url, branch("source", &id, "b1")).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn vector_sidecar_routes_change_state_and_validate_input() {
    let fx = two_agent_chains();
    let call = |provider: &'static str, op: &'static str, body: Value| {
        let fx = &fx;
        async move {
            let uri = format!("/dashboard/api/chains/source/vectors/{provider}/{op}");
            fx.post(&uri, body).await
        }
    };
    let (status, out) = call("local-text-v1", "disable", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out["status"]["enabled"], false);
    let (status, out) = call("local-text-v1", "enable", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out["status"]["enabled"], true);
    let (status, _) = call("local-text-v1", "sync", json!({})).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call("local-text-v1", "rebuild", json!({"confirm_delete": false})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("confirm_delete"));
    let (status, out) = call("local-text-v1", "rebuild", json!({"confirm_delete": true})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out["status"]["enabled"], true);

    for op in ["enable", "disable", "sync"] {
        let (status, _) = call("nope", op, json!({})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{op}");
    }
    let (status, _) = call("nope", "rebuild", json!({"confirm_delete": true})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// The bootstrap form refuses a thought without content. An empty thought that
/// is already stored is carried by a copy and by a merge.
#[tokio::test]
async fn an_empty_thought_is_refused_when_new_and_carried_when_stored() {
    let fx = open_with(|dir| {
        seed_chain(dir, "source", &[("astro", ThoughtType::Insight, "first")]);
        reopen(dir, "source")
            .append_copied_thought("astro", ThoughtInput::new(ThoughtType::Insight, ""))
            .unwrap();
        seed_chain(dir, "target", &[("nova", ThoughtType::Summary, "seed")]);
    });
    let (status, out) = fx
        .post(
            "/dashboard/api/chains",
            json!({"chain_key": "blank", "content": " \n"}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{out}");
    let (_, list) = fx.get("/dashboard/api/chains").await;
    assert_eq!(chain_keys(&list), ["source", "target"]);

    let (status, out) = fx
        .post(
            "/dashboard/api/agents/source/astro/copy-to/copied",
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{out}");
    assert_eq!(out["copied"], 2);
    let (status, out) = fx
        .post(
            "/dashboard/api/chains/merge",
            json!({"source_chain_key": "source", "target_chain_key": "target"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{out}");
    assert_eq!(out["thoughts_copied"], 2);
}

/// Earlier versions listed `team notes` and `team_notes` under one entry, which
/// named the file of the one written last.
#[tokio::test]
async fn a_chain_is_read_from_its_own_file_when_its_entry_names_another() {
    let fx = open_with(|dir| {
        seed_chain(
            dir,
            "team_notes",
            &[("astro", ThoughtType::Insight, "mine")],
        );
        seed_chain(
            dir,
            "team notes",
            &[("astro", ThoughtType::Insight, "theirs")],
        );
        let path = dir.join("mentisdb-registry.json");
        let mut registry: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut entry = registry["chains"]
            .as_object_mut()
            .unwrap()
            .remove("team notes")
            .unwrap();
        entry["chain_key"] = "team_notes".into();
        registry["chains"]["team_notes"] = entry;
        std::fs::write(path, registry.to_string()).unwrap();
    });

    let (status, page) = fx.get("/dashboard/api/chains/team_notes/thoughts").await;

    assert_eq!(status, StatusCode::OK);
    let text = page.to_string();
    assert!(text.contains("mine") && !text.contains("theirs"), "{text}");
}
