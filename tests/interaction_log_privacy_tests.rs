#![cfg(feature = "server")]
//! The interaction log on the console, which the terminal view shows without a
//! PIN, says of a private chain only that an operation ran. The log file keeps
//! the whole entry. One test in its own binary, because it installs a logger.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use mentisdb::access::AccessMode;
use mentisdb::auth::BearerTokenScope;
use mentisdb::operator::{apply, OperatorIdentity, OperatorOp};
use mentisdb::server::{rest_router, MentisDbServiceConfig};
use mentisdb::{
    MentisDb, SkillFormat, SkillRegistry, SkillUpload, StorageAdapterKind, ThoughtType,
};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Mutex;
use tower::util::ServiceExt;

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        if record.target() == "mentisdb::interaction" {
            LINES.lock().unwrap().push(record.args().to_string());
        }
    }
    fn flush(&self) {}
}

fn seed(dir: &Path, key: &str, agent: &str) -> MentisDb {
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(dir, key, StorageAdapterKind::Binary).unwrap();
    chain
        .append(agent, ThoughtType::Insight, "a lantern")
        .unwrap();
    chain
}

async fn post(app: &axum::Router, token: &str, uri: &str, body: Value) {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
}

#[tokio::test]
async fn the_console_says_nothing_of_what_is_in_a_private_chain() {
    log::set_logger(&Capture).unwrap();
    log::set_max_level(log::LevelFilter::Info);
    let dir = tempfile::tempdir().unwrap();
    drop(seed(dir.path(), "notes", "birch"));
    let mut vault = seed(dir.path(), "vault", "walker");
    let operator = OperatorIdentity::load_or_create(dir.path()).unwrap();
    let private = OperatorOp::SetMode {
        mode: AccessMode::Allowlist,
        keys: vec![],
    };
    apply(&mut vault, &operator, &private).unwrap();
    drop(vault);

    let markdown = "---\nschema_version: 1\nname: rules\ndescription: d\n---\n\n# Steps\n\nx\n";
    SkillRegistry::open(dir.path())
        .unwrap()
        .upload_skill(
            SkillUpload::new("walker", SkillFormat::Markdown, markdown).with_chain_scope("vault"),
        )
        .unwrap();

    let log_file = dir.path().join("interactions.log");
    let config = MentisDbServiceConfig::new(dir.path().into(), "notes", StorageAdapterKind::Binary)
        .with_verbose(true)
        .with_log_file(Some(log_file.clone()))
        .with_bearer_token_access(true);
    let token = config
        .bearer_token_store
        .create("operator", BearerTokenScope::Global)
        .unwrap()
        .token;
    let app = rest_router(config);
    for chain in ["notes", "vault"] {
        let search = json!({"chain_key": chain, "text": "lantern"});
        post(&app, &token, "/v1/search", search).await;
        let agent = json!({"chain_key": chain, "agent_id": if chain == "vault" { "walker" } else { "birch" }});
        post(&app, &token, "/v1/agent", agent).await;
    }
    // A private skill is its own chain's, whichever chain the request names.
    let skill = json!({"chain_key": " vault ", "skill_id": "vault/rules"});
    post(&app, &token, "/v1/skills/read", skill).await;
    let skill = json!({"skill_id": "vault/rules"});
    post(&app, &token, "/v1/skills/deprecate", skill).await;
    // This one is logged while the chain is locked for writing.
    let import = json!({"chain_key": "notes", "markdown": "- [Insight] a public line"});
    post(&app, &token, "/v1/import-markdown", import).await;

    // `team/a` is registered as `team_a`; an import is logged while it is locked.
    let mut team = seed(dir.path(), "team/a", "walker");
    apply(&mut team, &operator, &private).unwrap();
    drop(team);
    let import = json!({"chain_key": "team/a", "markdown": "- [Insight] a line", "default_agent_id": "walker"});
    post(&app, &token, "/v1/import-markdown", import).await;

    let lines = LINES.lock().unwrap().clone();
    let of = |chain: &str| -> Vec<&String> {
        let chain = format!("chain={chain} ");
        lines.iter().filter(|line| line.contains(&chain)).collect()
    };
    assert!(
        !lines.iter().any(|line| line.contains("rules")),
        "{lines:?}"
    );
    assert_eq!(of("vault").len(), 4, "{lines:?}");
    for line in of("vault") {
        assert!(!line.contains("walker"), "{line}");
        assert!(line.contains("result_count=- "), "{line}");
        assert!(line.ends_with("note=private"), "{line}");
    }
    assert_eq!(of("team/a").len(), 1, "{lines:?}");
    assert!(of("team/a")[0].ends_with("note=private"), "{lines:?}");
    assert_eq!(of("notes").len(), 3, "{lines:?}");
    assert!(of("notes")
        .iter()
        .all(|line| !line.contains("note=private")));
    assert!(of("notes")[0].contains("agent_ids=birch"), "{lines:?}");

    let file = std::fs::read_to_string(&log_file).unwrap();
    assert!(file.contains("agent_ids=walker"), "{file}");
}
