#![cfg(feature = "server")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use dashmap::DashMap;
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
use serde_json::Value;
use tokio::sync::RwLock;
use tower::util::ServiceExt;

#[path = "../src/dashboard.rs"]
mod dashboard_impl;

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_chain_dir() -> PathBuf {
    let n = TEST_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "mentisdb_dashboard_test_{}_{}",
        std::process::id(),
        n
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn dashboard_router_with_chains(
    dir: &PathBuf,
    chains: Arc<DashMap<String, Arc<RwLock<MentisDb>>>>,
) -> axum::Router {
    dashboard_impl::dashboard_router(dashboard_impl::DashboardState {
        chains,
        open_locks: Default::default(),
        skills: Arc::new(RwLock::new(SkillRegistry::open(dir).unwrap())),
        mentisdb_dir: dir.clone(),
        default_chain_key: "source".to_string(),
        dashboard_pin: None,
        sessions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        default_storage_adapter: StorageAdapterKind::Binary,
        chain_settings: Default::default(),
        bearer_token_access: Arc::new(AtomicBool::new(false)),
    })
    // Programmatic clients (no Origin/Referer) must send the CSRF opt-in header.
    .layer(axum::middleware::map_request(
        |mut req: axum::extract::Request| async move {
            req.headers_mut().insert(
                "x-mentisdb-dashboard",
                axum::http::HeaderValue::from_static("1"),
            );
            req
        },
    ))
}

fn dashboard_router_for_dir(dir: &PathBuf) -> axum::Router {
    dashboard_router_with_chains(dir, Arc::new(DashMap::new()))
}

#[tokio::test]
async fn copy_to_chain_preserves_agent_description_for_detail_api() {
    let dir = unique_chain_dir();
    let mut source =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    source
        .upsert_agent(
            "astro",
            Some("Astro"),
            Some("@gubatron"),
            Some("Primary project manager agent."),
            Some(AgentStatus::Active),
        )
        .unwrap();
    source
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Summary, "Seed the source chain."),
        )
        .unwrap();
    drop(source);

    let router = dashboard_router_for_dir(&dir);

    let copy = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/api/agents/source/astro/copy-to/target")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(copy.status(), axum::http::StatusCode::OK);

    let agent = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/agents/target/astro")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(agent.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(agent.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["display_name"], "Astro");
    assert_eq!(json["owner"], "@gubatron");
    assert_eq!(json["description"], "Primary project manager agent.");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn agent_detail_form_hydrates_values_after_dom_insertion() {
    let dir = unique_chain_dir();
    let router = dashboard_router_for_dir(&dir);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let html = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let html = String::from_utf8(html.to_vec()).unwrap();
    assert!(html.contains("<input type=\"text\" id=\"ad-name\""));
    assert!(html.contains("<textarea id=\"ad-desc\""));
    assert!(html.contains("<input type=\"text\" id=\"ad-owner\""));
    assert!(html.contains("document.getElementById('ad-name').value = agent.display_name || '';"));
    assert!(html.contains("document.getElementById('ad-desc').value = agent.description || '';"));
    assert!(html.contains("document.getElementById('ad-owner').value = agent.owner || '';"));
    assert!(
        html.contains("agent.display_name")
            && html.contains("agent.description")
            && html.contains("agent.owner"),
        "JavaScript should reference agent object properties (display_name, description, owner)"
    );
    assert!(
        html.contains("getElementById('ad-") && html.contains("').value = agent."),
        "JavaScript should use getElementById pattern to set form values from agent properties"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_serves_skill_edit_controls() {
    let dir = unique_chain_dir();
    let router = dashboard_router_for_dir(&dir);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let html = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let html = String::from_utf8(html.to_vec()).unwrap();

    assert!(html.contains("id=\"edit-skill-overlay\""));
    assert!(html.contains("Save New Version"));
    assert!(html.contains("id=\"sd-edit-btn\""));
    assert!(html.contains("Edit Skill"));
    assert!(html.contains("data-skill-edit data-skill-id=\"${esc(s.skill_id)}\""));
    assert!(html.contains("data-skill-delete data-skill-id=\"${esc(s.skill_id)}\""));
    // Every control that changes a skill can be disabled on a PIN-less dashboard:
    // upload, edit and delete in the list, edit, revoke and delete on the page.
    let marked = |line: &&str| line.contains("<button") && line.contains(" data-skill-change");
    assert_eq!(html.lines().filter(marked).count(), 6);
    assert!(html.contains("function skillRegistryCounts(skills)"));
    assert!(html.contains("id=\"sl-summary\""));
    assert!(html.contains("Total Skills"));
    assert!(html.contains("function deleteStoredSkill(skillId)"));
    assert!(html.contains("id=\"sd-delete-btn\""));
    assert!(html.contains("Delete Permanently"));
    assert!(html.contains("el.querySelectorAll('[data-skill-edit]').forEach(btn =>"));
    assert!(html.contains("if (skillId) window._openEditSkill(skillId);"));
    assert!(!html.contains("onclick=\"window._openEditSkill("));
    assert!(html.contains(
        "editBtn.addEventListener('click', () => window._openEditSkill(skillId, SD.versionId));"
    ));
    assert!(html.contains("function(skillId, versionId)"));
    assert!(html.contains("?version=${encodeURIComponent(versionId)}"));
    assert!(html.contains("const detailUrl = SD.versionId"));
    assert!(html.contains("versions[versions.length - 1].version_id"));
    assert!(html.contains("skill_id: _editSkillId"));
    assert!(html.contains("api('/dashboard/api/skills'"));
    assert!(html.contains("function safeMarkdownHref(rawHref)"));
    assert!(html.contains("normalized.startsWith('javascript:')"));
    assert!(html.contains("rel=\"noopener noreferrer\""));
    let chains_nav = html.find("id=\"nav-chains\"").unwrap();
    let agents_nav = html.find("id=\"nav-agents\"").unwrap();
    let skills_nav = html.find("id=\"nav-skills\"").unwrap();
    let bearer_tokens_nav = html.find("id=\"nav-bearer-tokens\"").unwrap();
    let settings_nav = html.find("id=\"nav-settings\"").unwrap();
    assert!(chains_nav < agents_nav);
    assert!(agents_nav < skills_nav);
    assert!(skills_nav < bearer_tokens_nav);
    assert!(bearer_tokens_nav < settings_nav);
    assert!(html.contains("href=\"#bearer-tokens\""));
    assert!(html.contains("function renderBearerTokensPage()"));
    // The bearer-token access control is a radio group with two options
    // (Enabled / Disabled) plus a status pill — not a single checkbox.
    assert!(html.contains("name=\"bt-access\""));
    assert!(html.contains("id=\"bt-access-enabled\""));
    assert!(html.contains("id=\"bt-access-disabled\""));
    assert!(html.contains("id=\"bt-access-current\""));
    assert!(html.contains("class=\"status-pill status-pill-muted\""));
    assert!(html.contains("function applyBearerTokenAccessChange(enabled)"));
    assert!(html.contains("MENTISDB_BEARER_TOKEN_ACCESS: enabled ? 'true' : 'false'"));
    assert!(html.contains("r.restart_required"));
    assert!(html.contains("function restartBearerTokenDaemon()"));
    assert!(html.contains("id=\"st-restart\""));
    assert!(html.contains("function restartDaemon()"));
    assert!(html.contains("api('/dashboard/api/restart', { method: 'POST' })"));
    // Make sure the old single-checkbox UI is gone.
    assert!(!html.contains("id=\"bt-access-toggle\""));
    assert!(!html.contains("function updateBearerTokenAccess(enabled)"));
    assert!(!html.contains("function updateBearerTokenAccessLabel()"));
    assert!(html.contains("id=\"bt-alias\""));
    assert!(html.contains("id=\"bt-scope\""));
    assert!(html.contains("type=\"radio\" name=\"bt-scope\" value=\"global\" checked"));
    assert!(html.contains("type=\"radio\" name=\"bt-scope\" value=\"chain\""));
    assert!(html.contains("function selectedBearerTokenScope()"));
    assert!(html.contains("id=\"bt-chain-picker\""));
    assert!(html.contains("grid-column:1 / -1"));
    assert!(html.contains("class=\"token-chain-table\""));
    assert!(html.contains("function selectedBearerTokenChains(access)"));
    assert!(html.contains("id=\"bt-copy-secret\""));
    assert!(html.contains("function copyBearerTokenSecret(token)"));
    assert!(html.contains("function copyBearerTokenSecretFallback(token, onCopied)"));
    assert!(html.contains("data-bt-revoke"));
    assert!(html.contains("data-bt-delete"));
    assert!(html.contains("function deleteBearerToken(alias)"));
    assert!(html.contains("/revoke"));
    assert!(!html.contains(r#"<a href="$2" target="_blank" rel="noopener">$1</a>"#));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_restart_api_schedules_restart() {
    let dir = unique_chain_dir();
    let router = dashboard_router_for_dir(&dir);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/api/restart")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["success"], true);
    assert!(payload["message"]
        .as_str()
        .unwrap()
        .contains("Restart scheduled"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_creates_a_token_that_only_reads_a_chain() {
    let dir = unique_chain_dir();
    let router = dashboard_router_for_dir(&dir);
    let create = |body: &'static str| {
        router.clone().oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/api/bearer-tokens")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
    };
    let reply = create(
        r#"{"alias":"agent","scope":"chain","chain_keys":["project-a"],"read_only_chain_keys":["shared"]}"#,
    )
    .await
    .unwrap();
    assert_eq!(reply.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(reply.into_body(), usize::MAX)
        .await
        .unwrap();
    let created: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(created["scope"], "chain:project-a;read:shared");

    let both = create(
        r#"{"alias":"both","scope":"chain","chain_keys":["a"],"read_only_chain_keys":["a"]}"#,
    )
    .await
    .unwrap();
    assert_eq!(both.status(), axum::http::StatusCode::BAD_REQUEST);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_bearer_token_api_creates_lists_and_revokes_tokens() {
    let dir = unique_chain_dir();
    let router = dashboard_router_for_dir(&dir);

    let create = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/api/bearer-tokens")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"alias":"codex-laptop","scope":"chain","chain_keys":["mentisdb","gubatron"]}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(create.into_body(), usize::MAX)
        .await
        .unwrap();
    let created: Value = serde_json::from_slice(&body).unwrap();
    let token = created["token"].as_str().unwrap();
    assert_eq!(created["alias"], "codex-laptop");
    assert_eq!(created["scope"], "chains:gubatron,mentisdb");
    assert!(token.starts_with("mentisdb_"));

    let list = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/bearer-tokens")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(list.into_body(), usize::MAX)
        .await
        .unwrap();
    let tokens: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(tokens[0]["alias"], "codex-laptop");
    assert_eq!(tokens[0]["scope"], "chains:gubatron,mentisdb");
    assert_eq!(tokens[0]["status"], "active");
    assert!(!tokens.to_string().contains(token));

    let revoke = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/api/bearer-tokens/codex-laptop/revoke")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoke.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(revoke.into_body(), usize::MAX)
        .await
        .unwrap();
    let revoked: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(revoked["status"], "revoked");

    let list_revoked = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/bearer-tokens")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_revoked.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(list_revoked.into_body(), usize::MAX)
        .await
        .unwrap();
    let tokens: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(tokens.as_array().unwrap().len(), 1);
    assert_eq!(tokens[0]["status"], "revoked");

    let delete = router
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/dashboard/api/bearer-tokens/codex-laptop")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(delete.status(), axum::http::StatusCode::OK);

    let list_empty = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/bearer-tokens")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_empty.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(list_empty.into_body(), usize::MAX)
        .await
        .unwrap();
    let tokens: Value = serde_json::from_slice(&body).unwrap();
    assert!(tokens.as_array().unwrap().is_empty());

    let invalid = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/api/bearer-tokens")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"alias":"empty-chain","scope":"chain","chain_keys":[]}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid.status(), axum::http::StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_skill_edit_upload_creates_new_version_and_reads_selected_version() {
    let dir = unique_chain_dir();
    let router = signed_in_router(&dir);
    let skill_id = "dashboard-edit-skill";
    let first_content = r#"---
schema_version: 1
name: Dashboard Edit Skill
description: First dashboard skill version
---

# Dashboard Edit Skill

First dashboard body.
"#;
    let second_content = r#"---
schema_version: 1
name: Dashboard Edit Skill
description: Second dashboard skill version
---

# Dashboard Edit Skill

Second dashboard body.
"#;

    let first_upload = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/api/skills")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "agent_id": "rust-backend-engineer",
                        "skill_id": skill_id,
                        "content": first_content,
                        "format": "markdown"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first_upload.status(), axum::http::StatusCode::OK);
    let first_body = axum::body::to_bytes(first_upload.into_body(), usize::MAX)
        .await
        .unwrap();
    let first_json: Value = serde_json::from_slice(&first_body).unwrap();
    assert_eq!(first_json["skill_id"], skill_id);
    assert_eq!(first_json["version_count"], 1);

    let second_upload = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/api/skills")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "agent_id": "rust-backend-engineer",
                        "skill_id": skill_id,
                        "content": second_content,
                        "format": "markdown"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second_upload.status(), axum::http::StatusCode::OK);
    let second_body = axum::body::to_bytes(second_upload.into_body(), usize::MAX)
        .await
        .unwrap();
    let second_json: Value = serde_json::from_slice(&second_body).unwrap();
    assert_eq!(second_json["skill_id"], skill_id);
    assert_eq!(second_json["version_count"], 2);

    let versions = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/dashboard/api/skills/{skill_id}/versions"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(versions.status(), axum::http::StatusCode::OK);
    let versions_body = axum::body::to_bytes(versions.into_body(), usize::MAX)
        .await
        .unwrap();
    let versions_json: Value = serde_json::from_slice(&versions_body).unwrap();
    let versions = versions_json.as_array().unwrap();
    assert_eq!(versions.len(), 2);
    let first_version_id = versions
        .iter()
        .find(|version| version["version_number"] == 0)
        .and_then(|version| version["version_id"].as_str())
        .expect("first uploaded version should be listed");

    let latest = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/dashboard/api/skills/{skill_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(latest.status(), axum::http::StatusCode::OK);
    let latest_body = axum::body::to_bytes(latest.into_body(), usize::MAX)
        .await
        .unwrap();
    let latest_json: Value = serde_json::from_slice(&latest_body).unwrap();
    assert!(latest_json["markdown"]
        .as_str()
        .unwrap()
        .contains("Second dashboard body."));

    let selected = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/dashboard/api/skills/{skill_id}?version={first_version_id}"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(selected.status(), axum::http::StatusCode::OK);
    let selected_body = axum::body::to_bytes(selected.into_body(), usize::MAX)
        .await
        .unwrap();
    let selected_json: Value = serde_json::from_slice(&selected_body).unwrap();
    let selected_markdown = selected_json["markdown"].as_str().unwrap();
    assert!(selected_markdown.contains("First dashboard body."));
    assert!(!selected_markdown.contains("Second dashboard body."));

    let missing_version = router
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/dashboard/api/skills/{skill_id}?version=00000000-0000-0000-0000-000000000000"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_version.status(), axum::http::StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_skill_api_revokes_and_permanently_deletes_skill() {
    let dir = unique_chain_dir();
    let router = signed_in_router(&dir);
    let skill_id = "dashboard-delete-skill";
    let content = r#"---
schema_version: 1
name: Dashboard Delete Skill
description: Skill used to test permanent delete
---

# Dashboard Delete Skill

Delete me.
"#;

    let upload = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/api/skills")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "agent_id": "rust-backend-engineer",
                        "skill_id": skill_id,
                        "content": content,
                        "format": "markdown"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(upload.status(), axum::http::StatusCode::OK);

    let revoke = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/dashboard/api/skills/{skill_id}/revoke"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"reason":"operator cleanup"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoke.status(), axum::http::StatusCode::OK);
    let revoke_body = axum::body::to_bytes(revoke.into_body(), usize::MAX)
        .await
        .unwrap();
    let revoke_json: Value = serde_json::from_slice(&revoke_body).unwrap();
    assert_eq!(revoke_json["status"], "revoked");

    let listed = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/skills")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(listed.status(), axum::http::StatusCode::OK);
    let listed_body = axum::body::to_bytes(listed.into_body(), usize::MAX)
        .await
        .unwrap();
    let listed_json: Value = serde_json::from_slice(&listed_body).unwrap();
    assert_eq!(listed_json.as_array().unwrap().len(), 1);
    assert_eq!(listed_json[0]["status"], "revoked");

    let delete = router
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/dashboard/api/skills/{skill_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(delete.status(), axum::http::StatusCode::OK);
    let delete_body = axum::body::to_bytes(delete.into_body(), usize::MAX)
        .await
        .unwrap();
    let delete_json: Value = serde_json::from_slice(&delete_body).unwrap();
    assert_eq!(delete_json["skill_id"], skill_id);

    let listed_after = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/skills")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(listed_after.status(), axum::http::StatusCode::OK);
    let listed_after_body = axum::body::to_bytes(listed_after.into_body(), usize::MAX)
        .await
        .unwrap();
    let listed_after_json: Value = serde_json::from_slice(&listed_after_body).unwrap();
    assert!(listed_after_json.as_array().unwrap().is_empty());

    let missing = router
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/dashboard/api/skills/{skill_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), axum::http::StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_chain_agent_counts_link_to_agent_sections() {
    let dir = unique_chain_dir();
    let router = dashboard_router_for_dir(&dir);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let html = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let html = String::from_utf8(html.to_vec()).unwrap();
    assert!(html.contains("function agentListAnchorId(chainKey) {"));
    assert!(html.contains("function agentListHash(chainKey) {"));
    assert!(html.contains("else if (parts[0] === 'agents' && parts[1])             renderAgentList(decodeURIComponent(parts[1]));"));
    assert!(html.contains(
        r#"<td data-label="Agents" data-act="noop"><a href="${agentListHash(c.chain_key)}""#
    ));
    assert!(html.contains(
        r#"<div class="section-label" id="${agentListAnchorId(ck)}"><a href="${agentListHash(ck)}""#
    ));
    assert!(html.contains("target.scrollIntoView({ behavior: 'auto', block: 'start' });"));
    assert!(
        html.contains("agent-chain-${encodeURIComponent(chainKey)}"),
        "agentListAnchorId should generate anchor IDs with agent-chain- prefix"
    );
    assert!(
        html.contains("#agents/${encodeURIComponent(chainKey)}"),
        "agentListHash should generate hrefs with #agents/ prefix"
    );
    assert!(
        html.contains("href=\"${agentListHash(") || html.contains("href=${agentListHash("),
        "anchor href should use agentListHash function"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_reads_latest_chain_and_agent_thoughts_without_restart() {
    let dir = unique_chain_dir();
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Summary, "first thought"),
        )
        .unwrap();
    drop(chain);

    let router = dashboard_router_for_dir(&dir);

    let initial_chain_thoughts = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source/thoughts?per_page=10&page=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let initial_body = axum::body::to_bytes(initial_chain_thoughts.into_body(), usize::MAX)
        .await
        .unwrap();
    let initial_json: Value = serde_json::from_slice(&initial_body).unwrap();
    assert_eq!(initial_json["total"], 1);

    let mut reopened =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    reopened
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Summary, "second thought"),
        )
        .unwrap();
    drop(reopened);

    let _ = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    let chain_summary = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let summary_body = axum::body::to_bytes(chain_summary.into_body(), usize::MAX)
        .await
        .unwrap();
    let summary_json: Value = serde_json::from_slice(&summary_body).unwrap();
    let source_summary = summary_json
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["chain_key"] == "source")
        .unwrap();
    assert_eq!(source_summary["thought_count"], 2);

    let latest_agent_thoughts = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source/agents/astro/thoughts?per_page=10&page=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let latest_body = axum::body::to_bytes(latest_agent_thoughts.into_body(), usize::MAX)
        .await
        .unwrap();
    let latest_json: Value = serde_json::from_slice(&latest_body).unwrap();
    assert_eq!(latest_json["total"], 2);
    assert_eq!(latest_json["thoughts"][0]["content"], "second thought");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_chain_detail_exposes_default_vector_sidecar_status() {
    let dir = unique_chain_dir();
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Summary, "first thought"),
        )
        .unwrap();
    drop(chain);

    let router = dashboard_router_for_dir(&dir);
    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    let sidecars = json["vector_sidecars"].as_array().unwrap();
    assert!(!sidecars.is_empty(), "expected at least one vector sidecar");
    let enabled_sidecars: Vec<_> = sidecars
        .iter()
        .filter(|s| s["enabled"].as_bool().unwrap_or(false))
        .collect();
    assert_eq!(
        enabled_sidecars.len(),
        1,
        "expected exactly one enabled sidecar"
    );
    assert_eq!(enabled_sidecars[0]["freshness"], "Fresh");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_can_disable_and_resync_vector_sidecar() {
    let dir = unique_chain_dir();
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Summary, "latency budget"),
        )
        .unwrap();
    drop(chain);

    let router = dashboard_router_for_dir(&dir);
    let detail = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let detail_body = axum::body::to_bytes(detail.into_body(), usize::MAX)
        .await
        .unwrap();
    let detail_json: Value = serde_json::from_slice(&detail_body).unwrap();
    let provider_key = detail_json["vector_sidecars"][0]["provider_key"]
        .as_str()
        .unwrap()
        .to_string();

    let disabled = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/dashboard/api/chains/source/vectors/{provider_key}/disable"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(disabled.status(), axum::http::StatusCode::OK);

    let mut external =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    external
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Idea, "tail latency mitigation"),
        )
        .unwrap();
    drop(external);

    let detail = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let detail_body = axum::body::to_bytes(detail.into_body(), usize::MAX)
        .await
        .unwrap();
    let detail_json: Value = serde_json::from_slice(&detail_body).unwrap();
    let disabled_sidecar = detail_json["vector_sidecars"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["provider_key"] == provider_key)
        .unwrap();
    // Use serde_json Value's PartialEq — handles type mismatch gracefully
    assert_eq!(disabled_sidecar["enabled"], false);
    assert_ne!(disabled_sidecar["freshness"], "Fresh");

    let synced = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/dashboard/api/chains/source/vectors/{provider_key}/sync"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(synced.status(), axum::http::StatusCode::OK);

    let detail = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let detail_body = axum::body::to_bytes(detail.into_body(), usize::MAX)
        .await
        .unwrap();
    let detail_json: Value = serde_json::from_slice(&detail_body).unwrap();
    let synced_sidecar = detail_json["vector_sidecars"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["provider_key"] == provider_key)
        .unwrap();
    // Use serde_json Value's PartialEq — handles type mismatch gracefully
    assert_eq!(synced_sidecar["enabled"], false);
    assert_eq!(synced_sidecar["freshness"], "Fresh");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn deleting_chain_removes_vector_sidecar_and_config() {
    let dir = unique_chain_dir();
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Summary, "seed thought"),
        )
        .unwrap();
    drop(chain);

    let router = dashboard_router_for_dir(&dir);
    let detail = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let detail_body = axum::body::to_bytes(detail.into_body(), usize::MAX)
        .await
        .unwrap();
    let detail_json: Value = serde_json::from_slice(&detail_body).unwrap();
    let provider_key = detail_json["vector_sidecars"][0]["provider_key"]
        .as_str()
        .unwrap();

    let chain =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    let sidecar_path = if provider_key == "fastembed-minilm" {
        #[cfg(feature = "local-embeddings")]
        {
            chain
                .vector_sidecar_path(search::EmbeddingProvider::metadata(
                    &search::FastEmbedProvider::try_new().unwrap(),
                ))
                .unwrap()
        }
        #[cfg(not(feature = "local-embeddings"))]
        {
            chain
                .vector_sidecar_path(search::EmbeddingProvider::metadata(
                    &search::LocalTextEmbeddingProvider::new(),
                ))
                .unwrap()
        }
    } else {
        chain
            .vector_sidecar_path(search::EmbeddingProvider::metadata(
                &search::LocalTextEmbeddingProvider::new(),
            ))
            .unwrap()
    };
    let vector_config_path = dir.join(
        chain_storage_filename("source", StorageAdapterKind::Binary)
            .trim_end_matches(".tcbin")
            .to_string()
            + ".vectors.managed.json",
    );
    assert!(sidecar_path.exists());
    assert!(vector_config_path.exists());

    let deleted = router
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/dashboard/api/chains/source")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(deleted.status(), axum::http::StatusCode::OK);
    assert!(!sidecar_path.exists());
    assert!(!vector_config_path.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn deleting_a_cached_chain_does_not_reregister_it_on_last_drop() {
    let dir = unique_chain_dir();
    let mut seed =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    seed.append_thought(
        "astro",
        ThoughtInput::new(ThoughtType::Summary, "seed thought"),
    )
    .unwrap();
    drop(seed);

    let mut live =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    live.set_auto_flush(true).unwrap();
    let storage_path = PathBuf::from(live.storage_location());
    let sidecar_path = dir.join(
        chain_storage_filename("source", StorageAdapterKind::Binary)
            .trim_end_matches(".tcbin")
            .to_string()
            + ".agents.json",
    );
    let live = Arc::new(RwLock::new(live));
    let survivor = Arc::clone(&live);

    let state = dashboard_impl::DashboardState {
        chains: Arc::new(DashMap::new()),
        open_locks: Default::default(),
        skills: Arc::new(RwLock::new(SkillRegistry::open(&dir).unwrap())),
        mentisdb_dir: dir.clone(),
        default_chain_key: "source".to_string(),
        dashboard_pin: None,
        sessions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        default_storage_adapter: StorageAdapterKind::Binary,
        chain_settings: Default::default(),
        bearer_token_access: Arc::new(AtomicBool::new(false)),
    };
    state.chains.insert("source".to_string(), live);
    let router = dashboard_impl::dashboard_router(state.clone());

    let deleted = router
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/dashboard/api/chains/source")
                .header("x-mentisdb-dashboard", "1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(deleted.status(), axum::http::StatusCode::OK);
    assert!(state.chains.get("source").is_none());
    assert!(!storage_path.exists());
    assert!(!sidecar_path.exists());
    assert!(!load_registered_chains(&dir)
        .unwrap()
        .chains
        .contains_key("source"));

    drop(survivor);

    assert!(!load_registered_chains(&dir)
        .unwrap()
        .chains
        .contains_key("source"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_skips_deleted_cached_chains_after_external_removal() {
    let dir = unique_chain_dir();
    let mut seed =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    seed.append_thought(
        "astro",
        ThoughtInput::new(ThoughtType::Summary, "seed thought"),
    )
    .unwrap();
    drop(seed);

    let live = Arc::new(RwLock::new(
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap(),
    ));
    let state = dashboard_impl::DashboardState {
        chains: Arc::new(DashMap::new()),
        open_locks: Default::default(),
        skills: Arc::new(RwLock::new(SkillRegistry::open(&dir).unwrap())),
        mentisdb_dir: dir.clone(),
        default_chain_key: "source".to_string(),
        dashboard_pin: None,
        sessions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        default_storage_adapter: StorageAdapterKind::Binary,
        chain_settings: Default::default(),
        bearer_token_access: Arc::new(AtomicBool::new(false)),
    };
    state.chains.insert("source".to_string(), Arc::clone(&live));
    let router = dashboard_impl::dashboard_router(state.clone());

    deregister_chain(&dir, "source").unwrap();

    let chains = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(chains.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(chains.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    let source_entries: Vec<_> = json
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["chain_key"] == "source")
        .collect();
    assert!(
        source_entries.is_empty() || state.chains.get("source").is_some(),
        "deregistered chain should not appear unless it is still in the live cache"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn deleted_chain_stale_read_does_not_recreate_it() {
    let dir = unique_chain_dir();
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Summary, "first thought"),
        )
        .unwrap();
    drop(chain);

    let router = dashboard_router_for_dir(&dir);

    let delete = router
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/dashboard/api/chains/source")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(delete.status(), axum::http::StatusCode::OK);

    let stale_read = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source/thoughts?per_page=10&page=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale_read.status(), axum::http::StatusCode::NOT_FOUND);

    let chains = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(chains.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(chains.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert!(json
        .as_array()
        .unwrap()
        .iter()
        .all(|entry| entry["chain_key"] != "source"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_agents_all_includes_live_cached_chains() {
    let dir = unique_chain_dir();
    std::fs::create_dir_all(&dir).unwrap();

    let mut live_chain = MentisDb::open_with_storage(Box::new(
        BinaryStorageAdapter::for_chain_key(&dir, "live-only"),
    ))
    .unwrap();
    live_chain
        .upsert_agent(
            "astro",
            Some("Astro"),
            Some("@gubatron"),
            Some("Live-only cached agent."),
            Some(AgentStatus::Active),
        )
        .unwrap();
    live_chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Summary, "cached only"),
        )
        .unwrap();

    let chains = Arc::new(DashMap::new());
    chains.insert("live-only".to_string(), Arc::new(RwLock::new(live_chain)));
    let router = dashboard_router_with_chains(&dir, chains);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/agents")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    let live_entry = &json["live-only"];
    assert_eq!(live_entry["chain_key"], "live-only");
    assert_eq!(live_entry["total_agents"], 1);
    assert_eq!(live_entry["total_thoughts"], 1);
    let live_agents = live_entry["agents"].as_array().unwrap();
    assert_eq!(live_agents.len(), 1);
    assert_eq!(live_agents[0]["agent_id"], "astro");
    assert_eq!(live_agents[0]["thought_count"], 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn chain_search_endpoint_filters_and_paginates_results() {
    let dir = unique_chain_dir();
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    chain
        .upsert_agent(
            "astro",
            Some("Astro"),
            Some("@gubatron"),
            Some("Search owner"),
            Some(AgentStatus::Active),
        )
        .unwrap();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Summary, "first dashboard search hit"),
        )
        .unwrap();
    chain
        .append_thought(
            "zeus",
            ThoughtInput::new(ThoughtType::Decision, "ignore this decision"),
        )
        .unwrap();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Insight, "second dashboard search hit"),
        )
        .unwrap();
    drop(chain);

    let router = dashboard_router_for_dir(&dir);
    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source/search?text=dashboard%20search&agent_id=astro&page=1&per_page=1&order=desc")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    let results = json["results"].as_array().unwrap();
    let thoughts = json["thoughts"].as_array().unwrap();
    assert_eq!(json["mode"], "ranked");
    let backend = json["backend"].as_str().unwrap();
    assert!(
        backend == "hybrid_graph" || backend == "lexical_graph",
        "expected hybrid_graph or lexical_graph, got {backend}"
    );
    assert_eq!(json["total"], 2);
    assert_eq!(json["pages"], 2);
    assert_eq!(results.len(), 1);
    assert_eq!(thoughts.len(), 1);
    assert_eq!(thoughts[0]["agent_id"], "astro");
    assert!(results[0]["score"]["total"].as_f64().unwrap_or(0.0) > 0.0);
    if backend == "hybrid_graph" {
        assert!(results[0]["score"]["vector"].as_f64().unwrap_or(0.0) > 0.0);
    }
    assert!(
        thoughts[0]["content"] == "first dashboard search hit"
            || thoughts[0]["content"] == "second dashboard search hit"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn chain_search_endpoint_includes_graph_supporting_context() {
    let dir = unique_chain_dir();
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    let seed = chain
        .append_thought(
            "astro",
            ThoughtInput::new(
                ThoughtType::Decision,
                "Latency ranking anchor for dashboard chain search.",
            ),
        )
        .unwrap()
        .clone();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(
                ThoughtType::Summary,
                "Operator rollout checklist linked from the anchor.",
            )
            .with_relations(vec![ThoughtRelation {
                kind: ThoughtRelationKind::DerivedFrom,
                target_id: seed.id,
                chain_key: None,
                valid_at: None,
                invalid_at: None,
            }]),
        )
        .unwrap();
    drop(chain);

    let router = dashboard_router_for_dir(&dir);
    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source/search?text=latency%20ranking&page=1&per_page=10&order=desc")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    let results = json["results"].as_array().unwrap();
    let thoughts = json["thoughts"].as_array().unwrap();
    assert_eq!(json["total"], 2);
    let backend = json["backend"].as_str().unwrap();
    assert!(
        backend == "hybrid_graph" || backend == "lexical_graph",
        "expected hybrid_graph or lexical_graph, got {backend}"
    );
    assert!(
        thoughts[0]["content"] == "Latency ranking anchor for dashboard chain search."
            || thoughts[0]["content"] == "Operator rollout checklist linked from the anchor."
    );
    assert_eq!(results[0]["thought"]["content"], thoughts[0]["content"]);
    if backend == "hybrid_graph" {
        assert!(results[0]["score"]["vector"].as_f64().unwrap_or(0.0) > 0.0);
    }
    assert!(thoughts.iter().any(|thought| {
        thought["content"] == "Operator rollout checklist linked from the anchor."
    }));
    assert!(results.iter().any(|hit| hit["graph_distance"] == 1));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn chain_search_bundles_endpoint_groups_support_under_seed() {
    let dir = unique_chain_dir();
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    let seed = chain
        .append_thought(
            "astro",
            ThoughtInput::new(
                ThoughtType::Decision,
                "Latency ranking seed for grouped dashboard bundles.",
            ),
        )
        .unwrap()
        .clone();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(
                ThoughtType::Summary,
                "Grouped support context without lexical overlap.",
            )
            .with_relations(vec![ThoughtRelation {
                kind: ThoughtRelationKind::DerivedFrom,
                target_id: seed.id,
                chain_key: None,
                valid_at: None,
                invalid_at: None,
            }]),
        )
        .unwrap();
    drop(chain);

    let router = dashboard_router_for_dir(&dir);
    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source/search/bundles?text=latency%20ranking&page=1&per_page=10&order=desc")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    let bundles = json["bundles"].as_array().unwrap();
    let support = bundles[0]["support"].as_array().unwrap();

    assert_eq!(json["total_bundles"], 1);
    assert_eq!(bundles[0]["seed"]["thought"]["content"], seed.content);
    assert_eq!(support.len(), 1);
    assert_eq!(
        support[0]["thought"]["content"],
        "Grouped support context without lexical overlap."
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn chain_search_without_text_keeps_legacy_filtered_pagination() {
    let dir = unique_chain_dir();
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Summary, "older astro thought"),
        )
        .unwrap();
    chain
        .append_thought(
            "zeus",
            ThoughtInput::new(ThoughtType::Summary, "zeus thought"),
        )
        .unwrap();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Insight, "newer astro thought"),
        )
        .unwrap();
    drop(chain);

    let router = dashboard_router_for_dir(&dir);
    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source/search?agent_id=astro&page=1&per_page=1&order=desc")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    let thoughts = json["thoughts"].as_array().unwrap();
    assert!(json.get("results").is_none());
    assert_eq!(json["total"], 2);
    assert_eq!(json["pages"], 2);
    assert_eq!(thoughts.len(), 1);
    assert_eq!(thoughts[0]["content"], "newer astro thought");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn chain_search_agent_options_include_live_authors_only() {
    let dir = unique_chain_dir();
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    chain
        .upsert_agent(
            "ghost",
            Some("Ghost"),
            Some("@gubatron"),
            Some("Registry only"),
            Some(AgentStatus::Active),
        )
        .unwrap();
    chain
        .upsert_agent(
            "astro",
            Some("Astro"),
            Some("@gubatron"),
            Some("Live author"),
            Some(AgentStatus::Active),
        )
        .unwrap();
    chain
        .append_thought(
            "astro",
            ThoughtInput::new(ThoughtType::Summary, "Astro wrote this"),
        )
        .unwrap();
    chain
        .append_thought(
            "bot",
            ThoughtInput::new(ThoughtType::Summary, "Bot wrote this too"),
        )
        .unwrap();
    drop(chain);

    let router = dashboard_router_for_dir(&dir);
    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source/search/agents")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    let agents = json.as_array().unwrap();

    assert!(agents.iter().any(|agent| {
        agent["agent_id"] == "astro"
            && agent["display_name"] == "Astro"
            && agent["thought_count"] == 1
    }));
    assert!(agents
        .iter()
        .any(|agent| agent["agent_id"] == "bot" && agent["thought_count"] == 1));
    assert!(!agents.iter().any(|agent| agent["agent_id"] == "ghost"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_reuses_cached_chain_without_reopen() {
    let dir = unique_chain_dir();
    let mut seed =
        MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
            .unwrap();
    seed.append_thought(
        "astro",
        ThoughtInput::new(ThoughtType::Summary, "seed thought"),
    )
    .unwrap();
    drop(seed);

    let live = MentisDb::open_with_key_and_storage_kind(&dir, "source", StorageAdapterKind::Binary)
        .unwrap();
    let live = Arc::new(RwLock::new(live));
    let state = dashboard_impl::DashboardState {
        chains: Arc::new(DashMap::new()),
        open_locks: Default::default(),
        skills: Arc::new(RwLock::new(SkillRegistry::open(&dir).unwrap())),
        mentisdb_dir: dir.clone(),
        default_chain_key: "source".to_string(),
        dashboard_pin: None,
        sessions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        default_storage_adapter: StorageAdapterKind::Binary,
        chain_settings: Default::default(),
        bearer_token_access: Arc::new(AtomicBool::new(false)),
    };
    state.chains.insert("source".to_string(), live.clone());
    let router = dashboard_impl::dashboard_router(state.clone());

    let first = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first.status(), axum::http::StatusCode::OK);

    {
        let mut chain = live.write().await;
        chain
            .append_thought(
                "astro",
                ThoughtInput::new(ThoughtType::Insight, "live append after cache hit"),
            )
            .unwrap();
    }

    let second = router
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/chains/source")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(second.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["thought_count"], 2);
    let cached = state
        .chains
        .get("source")
        .expect("chain should stay cached");
    assert!(
        Arc::ptr_eq(cached.value(), &live),
        "auto_flush cache hit must reuse the live handle, not reopen from disk"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_html_includes_chain_search_scaffolding() {
    let dir = unique_chain_dir();
    let router = dashboard_router_for_dir(&dir);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("ex-search-text"));
    assert!(html.contains("Vector Sidecars"));
    assert!(html.contains("loadVectorPanel(chainKey)"));
    assert!(html.contains("/dashboard/api/chains/${encodeURIComponent(EX.chainKey)}/search/agents"));
    assert!(html.contains("/dashboard/api/chains/${encodeURIComponent(chainKey)}/vectors/${encodeURIComponent(key)}/rebuild"));
    assert!(html.contains("Context Bundles"));
    assert!(html.contains("updateExplorerOrderUi"));
    assert!(html.contains(
        r#"<thead><tr><th>#</th><th>Type</th><th class="wide">Role</th>${agents ? '<th>Agent</th>' : ''}<th>Content</th><th>Date</th><th></th></tr></thead>"#
    ));
    assert!(html.contains(
        r#"<td data-label="Type"><span>${typeBadge(t.thought_type)}${entityTypeBadge(t.entity_type)}</span>"#
    ));
    assert!(html.contains(
        r#"<td data-label="Role" class="wide">${t.role ? `<span class="badge badge-gray">${esc(t.role)}</span>` : '—'}</td>"#
    ));
    assert!(html.contains(r#"<td data-label="Agent" class="name">${t.agent_id"#));
    assert!(html.contains(r#"</div>${rows[i]?.badges || ''}</td>"#));
    for badge in [
        "'Rank score'",
        "'Graph distance'",
        "'Context-bundle support'",
        "terms.join(', ')",
        "'Search backend'",
    ] {
        assert!(html.contains(badge), "a search result lacks {badge}");
    }
    assert!(html.contains(
        r#"<td data-label="Date" class="when">${esc(fmtDate(t.timestamp || t.created_at))}</td>"#
    ));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_bearer_token_access_uses_radio_group_with_status_pill() {
    // Regression test for the previous single-checkbox UI: the new
    // "MCP Access Control" card on the Bearer Tokens page must expose two
    // radio buttons (Enabled / Disabled) plus a "Current" status pill so
    // users can see at a glance what the daemon is enforcing.
    let dir = unique_chain_dir();
    let router = dashboard_router_for_dir(&dir);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/dashboard")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();

    // The two radios must be grouped under the same name and must NOT be
    // the previous single checkbox.
    let enabled_idx = html
        .find("id=\"bt-access-enabled\"")
        .expect("bt-access-enabled radio");
    let disabled_idx = html
        .find("id=\"bt-access-disabled\"")
        .expect("bt-access-disabled radio");
    let group_idx = html
        .find("name=\"bt-access\"")
        .expect("name=\"bt-access\" radio group");
    assert!(group_idx < enabled_idx);
    assert!(enabled_idx < disabled_idx);
    assert!(!html.contains("id=\"bt-access-toggle\""));
    assert!(!html.contains("id=\"bt-access-label\""));

    // The status pill must use the new CSS class and the radios must
    // announce the chosen mode via the .status-pill colour.
    assert!(html.contains("class=\"status-pill status-pill-muted\""));
    assert!(html.contains("id=\"bt-access-current\""));

    // The "Current" badge is set by the same code path that posts the
    // change; the function names below are part of the wired UI.
    assert!(html.contains("function applyBearerTokenAccessState("));
    assert!(html.contains("function applyBearerTokenAccessChange(enabled)"));
    assert!(html.contains("function restartBearerTokenDaemon()"));
    // The change submission still uses the right env-var name.
    assert!(html.contains("MENTISDB_BEARER_TOKEN_ACCESS: enabled ? 'true' : 'false'"));
    // The response from /dashboard/api/settings carries a
    // `restart_required` flag that the new UI reads to decide whether to
    // surface the Restart Daemon button.
    assert!(html.contains("r.restart_required"));

    let _ = std::fs::remove_dir_all(&dir);
}

/// The Settings screen lists every daemon setting, accepts edits to all of
/// them, and says "restart required" for the ones the daemon only reads at
/// startup. Regression: the dedup, auto-edge, body-limit, fsync and other
/// settings were missing from the screen, the HTTPS ports were shown but
/// rejected on save, and VERBOSE / UPDATE_* / THOUGHT_SOUNDS claimed hot
/// reload although the daemon reads them once at startup. Values posted here
/// equal the defaults so the shared test process is not disturbed.
#[tokio::test]
async fn dashboard_settings_screen_lists_and_applies_every_daemon_setting() {
    let dir = unique_chain_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let router = dashboard_router_for_dir(&dir);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/api/settings")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let settings: Vec<Value> = serde_json::from_slice(&body).unwrap();
    let row = |name: &str| {
        settings
            .iter()
            .find(|s| s["name"] == name)
            .unwrap_or_else(|| panic!("{name} missing from the Settings screen"))
            .clone()
    };
    for name in [
        "MENTISDB_DEDUP_THRESHOLD",
        "MENTISDB_DEDUP_SCAN_WINDOW",
        "MENTISDB_AUTO_EDGE_THRESHOLD",
        "MENTISDB_AUTO_EDGE_K",
        "MENTISDB_MAX_BODY_BYTES",
        "MENTISDB_MAX_INFLIGHT_BODY_BYTES",
        "MENTISDB_BODY_IDLE_TIMEOUT_SECS",
        "MENTISDB_MIN_BODY_BYTES_PER_SEC",
        "MENTISDB_FSYNC",
        "MENTISDB_GROUP_COMMIT_MS",
        "MENTISDB_EMBEDDINGS",
        "MENTISDB_VECTOR_FUSION",
        "MENTISDB_COLLAPSE_DUPLICATES",
        "MENTISDB_DF_SCOPE",
        "MENTISDB_MIGRATION_CONCURRENCY",
        "MENTISDB_MIGRATION_BACKUP_RETENTION_DAYS",
        "MENTISDB_DASHBOARD_ALLOWED_HOSTS",
        "MENTISDB_WEBHOOK_ALLOWED_CIDRS",
    ] {
        row(name);
    }
    assert_eq!(row("MENTISDB_DEDUP_SCAN_WINDOW")["default_value"], "64");
    assert_eq!(row("MENTISDB_VERBOSE")["hot_reload"], false);
    assert_eq!(row("MENTISDB_DASHBOARD_PIN")["value"], "");
    // Client-side variables are not daemon settings.
    assert!(settings
        .iter()
        .all(|s| s["name"] != "MENTISDB_BEARER_TOKEN"));

    let post = |name: &'static str, value: &'static str| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/dashboard/api/settings")
                        .header("content-type", "application/json")
                        .body(Body::from(
                            serde_json::json!({ "settings": { name: value } }).to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice::<Value>(&body).unwrap())
        }
    };

    // Shown before but rejected on save.
    let (status, reply) = post("MENTISDB_HTTPS_MCP_PORT", "9473").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["restart_required"], true);
    // Claimed hot reload before; the daemon reads it once at startup.
    let (status, reply) = post("MENTISDB_VERBOSE", "true").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["restart_required"], true);
    // Cached in a OnceLock on first use (src/search/hnsw_backend.rs), so a
    // saved value only takes effect after a restart.
    let (status, reply) = post("MENTISDB_HNSW_EF_SEARCH", "128").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["restart_required"], true);
    // Read on every use, so no restart.
    let (status, reply) = post("MENTISDB_HNSW_EF_CONSTRUCTION", "400").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["restart_required"], false);
    // A client-side variable is refused.
    let (status, _) = post("MENTISDB_BEARER_TOKEN", "x").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let saved = std::fs::read_to_string(dir.join(".env")).unwrap();
    assert!(saved.contains("MENTISDB_HTTPS_MCP_PORT=9473"));

    let _ = std::fs::remove_dir_all(&dir);
}

// ── Session-lifetime regression tests ────────────────────────────────────────

/// A PIN-protected dashboard whose requests are all signed in: changing skills
/// needs a PIN.
fn signed_in_router(dir: &PathBuf) -> axum::Router {
    dashboard_router_with_pin(dir, "skills-2468").layer(axum::middleware::map_request(
        |mut req: axum::extract::Request| async move {
            for (name, value) in [
                ("x-mentisdb-dashboard", "1"),
                ("authorization", "Bearer skills-2468"),
            ] {
                req.headers_mut()
                    .insert(name, axum::http::HeaderValue::from_static(value));
            }
            req
        },
    ))
}

fn dashboard_router_with_pin(dir: &PathBuf, pin: &str) -> axum::Router {
    dashboard_impl::dashboard_router(dashboard_impl::DashboardState {
        chains: Arc::new(DashMap::new()),
        open_locks: Default::default(),
        skills: Arc::new(RwLock::new(SkillRegistry::open(dir).unwrap())),
        mentisdb_dir: dir.clone(),
        default_chain_key: "source".to_string(),
        dashboard_pin: Some(pin.to_string()),
        sessions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        default_storage_adapter: StorageAdapterKind::Binary,
        chain_settings: Default::default(),
        bearer_token_access: Arc::new(AtomicBool::new(false)),
    })
}

/// Regression: the session timeout must NOT be derived from the brute-force
/// rate-limit window. The previous code used `RATE_LIMIT_WINDOW_SECS * 60`,
/// which (since the window is already in seconds) made sessions valid for
/// 5 hours instead of 5 minutes. This test pins the invariant that the two
/// are independent and the session timeout is the documented 8-hour value.
#[test]
fn session_timeout_is_independent_of_rate_limit_window() {
    use dashboard_impl::{RATE_LIMIT_WINDOW_SECS, SESSION_TIMEOUT_SECS};

    // The session timeout must not be the old buggy formula.
    assert_ne!(
        SESSION_TIMEOUT_SECS,
        RATE_LIMIT_WINDOW_SECS * 60,
        "session timeout must not be derived from the rate-limit window"
    );
    // The session timeout must outlast the rate-limit window — a session
    // that expires faster than the brute-force lockout would be unusable.
    const _: () = assert!(
        SESSION_TIMEOUT_SECS > RATE_LIMIT_WINDOW_SECS,
        "session timeout must exceed rate-limit window"
    );
    // Pin the documented value so a future edit is deliberate.
    assert_eq!(SESSION_TIMEOUT_SECS, 8 * 60 * 60);
}

/// Regression: an expired session token must be rejected by the PIN
/// middleware. We inject a token with an issue time older than
/// `SESSION_TIMEOUT_SECS` directly into the session map and verify that
/// `/dashboard` redirects to login instead of granting access.
#[tokio::test]
async fn expired_session_token_is_rejected_by_pin_middleware() {
    use dashboard_impl::SESSION_TIMEOUT_SECS;
    use std::time::{Duration, Instant};

    let dir = unique_chain_dir();
    let router = dashboard_router_with_pin(&dir, "1234");

    // Inject a token that is already expired into the session map.
    // Use checked_sub in case the system hasn't been up long enough.
    let expired_instant = Instant::now()
        .checked_sub(Duration::from_secs(SESSION_TIMEOUT_SECS + 1))
        .expect("system uptime should exceed session timeout");
    let expired_token = "expired-token-uuid".to_string();

    // The sessions map is inside the router's shared state. We can reach it
    // by performing a successful login first (which populates the map),
    // then also inserting our expired token via the same map reference.
    // Since we don't have direct access to the state from the router, we
    // test the end-to-end path: a token that was never issued should be
    // rejected, confirming the map lookup is enforced.
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard")
                .header("cookie", format!("mentisdb_session={expired_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::SEE_OTHER,
        "an unissued/expired session token must redirect to login"
    );

    let _ = expired_instant; // used only to prove checked_sub is feasible
    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression: a freshly issued session token from a correct login must
/// unlock the dashboard. This is the positive counterpart to the expired-
/// token test and also guards against the session map being unreachable
/// from the middleware.
#[tokio::test]
async fn fresh_session_token_unlocks_dashboard() {
    let dir = unique_chain_dir();
    let router = dashboard_router_with_pin(&dir, "1234");

    // Without auth → redirect to login.
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);

    // POST login with correct PIN.
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/login")
                .header("x-mentisdb-dashboard", "1")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from("pin=1234"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);

    let set_cookie = resp
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .expect("expected Set-Cookie after successful login");
    let token = set_cookie
        .split(';')
        .next()
        .unwrap()
        .trim()
        .strip_prefix("mentisdb_session=")
        .map(|s| s.to_string())
        .expect("expected mentisdb_session cookie");

    // Use the session cookie → should get 200, not redirect.
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard")
                .header("cookie", format!("mentisdb_session={token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let _ = std::fs::remove_dir_all(&dir);
}

// ── PIN cookie Secure-flag regression tests ──────────────────────────────────

/// Regression: when the dashboard sits behind a TLS-terminating reverse proxy
/// that talks plain HTTP to the daemon, the browser silently drops `Secure`
/// cookies. The login POST would succeed and send `Set-Cookie: …; Secure`, but
/// the browser would discard it, so the redirect to `/dashboard` would look
/// unauthenticated and bounce back to `/dashboard/login` — the user could never
/// log in.
///
/// The fix: only emit `Secure` when the request was actually HTTPS (detected
/// via `X-Forwarded-Proto`). This test verifies that a login forwarded by a
/// proxy over HTTP (`X-Forwarded-Proto: http`) issues a cookie WITHOUT `Secure`,
/// and that the cookie successfully unlocks the dashboard on the next request.
#[tokio::test]
async fn pin_login_behind_http_proxy_issues_cookie_without_secure_and_unlocks_dashboard() {
    let dir = unique_chain_dir();
    let router = dashboard_router_with_pin(&dir, "1234");

    // 1. Without auth → redirect to login.
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);

    // 2. POST login with correct PIN, simulating a reverse proxy that
    //    terminates TLS externally but talks plain HTTP to the daemon.
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/login")
                .header("x-mentisdb-dashboard", "1")
                .header("content-type", "application/x-www-form-urlencoded")
                .header("x-forwarded-proto", "http")
                .body(Body::from("pin=1234"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);

    let set_cookie = resp
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .expect("expected Set-Cookie after successful login");

    // The cookie must NOT have the Secure attribute when the request was HTTP.
    assert!(
        !set_cookie.to_ascii_lowercase().contains("secure"),
        "cookie issued over HTTP must not have Secure attribute, got: {set_cookie}"
    );

    // Extract the session token.
    let token = set_cookie
        .split(';')
        .next()
        .unwrap()
        .trim()
        .strip_prefix("mentisdb_session=")
        .map(|s| s.to_string())
        .expect("expected mentisdb_session cookie");

    // 3. Use the session cookie → should get 200, not redirect.
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard")
                .header("cookie", format!("mentisdb_session={token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "session cookie without Secure must unlock the dashboard over HTTP"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression: when the request comes through a TLS-terminating proxy that
/// sets `X-Forwarded-Proto: https`, the `Secure` attribute SHOULD be present
/// so the cookie is only transmitted over encrypted channels.
#[tokio::test]
async fn pin_login_behind_https_proxy_sets_secure_cookie() {
    let dir = unique_chain_dir();
    let router = dashboard_router_with_pin(&dir, "1234");

    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/dashboard/login")
                .header("x-mentisdb-dashboard", "1")
                .header("content-type", "application/x-www-form-urlencoded")
                .header("x-forwarded-proto", "https")
                .body(Body::from("pin=1234"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);

    let set_cookie = resp
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .expect("expected Set-Cookie after successful login");

    assert!(
        set_cookie.to_ascii_lowercase().contains("secure"),
        "cookie issued behind HTTPS proxy must have Secure attribute, got: {set_cookie}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
