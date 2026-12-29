#![cfg(feature = "server")]
//! What an agent is called after a save that names it, and after one that does
//! not, over REST, MCP and the command line.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use mentisdb::server::{mcp_router, rest_router, MentisDbServiceConfig};
use mentisdb::StorageAdapterKind;
use serde_json::{json, Value};
use tower::util::ServiceExt;

const CHAIN: &str = "project";

/// The REST route and the MCP tool of one operation.
struct Operation {
    route: &'static str,
    tool: &'static str,
}

const APPEND: Operation = Operation {
    route: "/v1/thoughts",
    tool: "mentisdb_append",
};
const RETROSPECTIVE: Operation = Operation {
    route: "/v1/retrospectives",
    tool: "mentisdb_append_retrospective",
};
const BOOTSTRAP: Operation = Operation {
    route: "/v1/bootstrap",
    tool: "mentisdb_bootstrap",
};
const UPSERT: Operation = Operation {
    route: "/v1/agents/upsert",
    tool: "mentisdb_upsert_agent",
};
const GET_AGENT: Operation = Operation {
    route: "/v1/agent",
    tool: "mentisdb_get_agent",
};

#[derive(Clone, Copy, Debug)]
enum Surface {
    Rest,
    Mcp,
}

/// One service over its own data directory.
struct Service {
    surface: Surface,
    router: axum::Router,
    _dir: tempfile::TempDir,
}

impl Service {
    fn new(surface: Surface) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config = MentisDbServiceConfig::new(
            dir.path().to_path_buf(),
            "default",
            StorageAdapterKind::Binary,
        );
        let router = match surface {
            Surface::Rest => rest_router(config),
            Surface::Mcp => mcp_router(config),
        };
        Self {
            surface,
            router,
            _dir: dir,
        }
    }

    /// Runs `operation` on [`CHAIN`] with the other parameters in `fields`.
    async fn call(&self, operation: &Operation, mut fields: Value) -> Value {
        fields["chain_key"] = json!(CHAIN);
        let (uri, body) = match self.surface {
            Surface::Rest => (operation.route, fields),
            Surface::Mcp => (
                "/tools/execute",
                json!({"tool": operation.tool, "parameters": fields}),
            ),
        };
        let request = Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert_eq!(status, StatusCode::OK, "{:?} {uri}: {text}", self.surface);
        serde_json::from_slice(&bytes).unwrap()
    }

    /// Saves one thought. `who` holds the `agent_id` and `agent_name` sent.
    async fn save(&self, operation: &Operation, mut who: Value) {
        who["content"] = json!("a thought");
        if operation.route == APPEND.route {
            who["thought_type"] = json!("Insight");
        }
        self.call(operation, who).await;
    }

    /// The display name and the aliases of `agent_id`.
    async fn names(&self, agent_id: &str) -> (String, Vec<String>) {
        let reply = self.call(&GET_AGENT, json!({"agent_id": agent_id})).await;
        let agent = reply
            .pointer("/agent")
            .or_else(|| reply.pointer("/result/output/agent"))
            .or_else(|| reply.pointer("/result/agent"))
            .unwrap_or_else(|| panic!("no agent in {reply}"));
        (
            serde_json::from_value(agent["display_name"].clone()).unwrap(),
            serde_json::from_value(agent["aliases"].clone()).unwrap(),
        )
    }
}

fn named(name: &str) -> (String, Vec<String>) {
    (name.to_string(), Vec::new())
}

/// A save without `agent_name`, or with a blank one, leaves the agent's name alone.
#[tokio::test]
async fn a_save_without_a_name_keeps_the_agents_name() {
    for surface in [Surface::Rest, Surface::Mcp] {
        for operation in [&APPEND, &RETROSPECTIVE] {
            let service = Service::new(surface);
            service
                .save(&APPEND, json!({"agent_id": "red", "agent_name": "Red"}))
                .await;
            for who in [
                json!({"agent_id": "red"}),
                json!({"agent_id": "red", "agent_name": "  "}),
            ] {
                service.save(operation, who).await;
                assert_eq!(
                    service.names("red").await,
                    named("Red"),
                    "{surface:?} {}",
                    operation.tool
                );
            }
        }
    }
}

/// An agent first seen without a name is called by its id, not by the chain.
#[tokio::test]
async fn a_new_agent_without_a_name_is_called_by_its_id() {
    for surface in [Surface::Rest, Surface::Mcp] {
        for operation in [&APPEND, &RETROSPECTIVE, &BOOTSTRAP] {
            let service = Service::new(surface);
            service.save(operation, json!({"agent_id": "red"})).await;
            assert_eq!(
                service.names("red").await,
                named("red"),
                "{surface:?} {}",
                operation.tool
            );
        }
    }
}

/// Bootstrapping an empty chain keeps the name of an agent registered before.
#[tokio::test]
async fn a_bootstrap_without_a_name_keeps_a_registered_agents_name() {
    for surface in [Surface::Rest, Surface::Mcp] {
        let service = Service::new(surface);
        service
            .call(&UPSERT, json!({"agent_id": "red", "display_name": "Red"}))
            .await;
        service.save(&BOOTSTRAP, json!({"agent_id": "red"})).await;
        assert_eq!(service.names("red").await, named("Red"), "{surface:?}");
    }
}

/// So does a bootstrap that names no agent at all, for the system agent.
#[tokio::test]
async fn a_bootstrap_without_an_agent_keeps_the_system_agents_name() {
    for surface in [Surface::Rest, Surface::Mcp] {
        let service = Service::new(surface);
        service
            .call(
                &UPSERT,
                json!({"agent_id": "system", "display_name": "Ops"}),
            )
            .await;
        service.save(&BOOTSTRAP, json!({})).await;
        assert_eq!(
            service.names("system").await,
            ("Ops".to_string(), vec!["system".to_string()]),
            "{surface:?}"
        );
    }
}

/// A name that is sent is used: for a new agent, and to rename a known one.
#[tokio::test]
async fn a_name_that_is_sent_is_used() {
    for surface in [Surface::Rest, Surface::Mcp] {
        for operation in [&APPEND, &RETROSPECTIVE] {
            let service = Service::new(surface);
            service
                .save(operation, json!({"agent_id": "red", "agent_name": "Red"}))
                .await;
            assert_eq!(service.names("red").await, named("Red"), "{surface:?}");
            service
                .save(operation, json!({"agent_id": "red", "agent_name": "Ruby"}))
                .await;
            assert_eq!(
                service.names("red").await,
                ("Ruby".to_string(), vec!["Red".to_string()]),
                "{surface:?}"
            );
        }
        let service = Service::new(surface);
        service
            .save(&BOOTSTRAP, json!({"agent_id": "red", "agent_name": "Red"}))
            .await;
        assert_eq!(service.names("red").await, named("Red"), "{surface:?}");
    }
}

/// A save that names no agent at all is filed under the chain, and a bootstrap
/// under the MentisDB system agent.
#[tokio::test]
async fn a_save_without_an_agent_uses_the_default_one() {
    for surface in [Surface::Rest, Surface::Mcp] {
        for operation in [&APPEND, &RETROSPECTIVE] {
            let service = Service::new(surface);
            service.save(operation, json!({})).await;
            assert_eq!(service.names(CHAIN).await, named(CHAIN), "{surface:?}");
        }
        let service = Service::new(surface);
        service.save(&BOOTSTRAP, json!({})).await;
        assert_eq!(
            service.names("system").await,
            named("MentisDB"),
            "{surface:?}"
        );
    }
}

/// `mentisdb thought append` and `thought retro` without `--agent-name` leave
/// the agent's name alone.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_line_without_a_name_keeps_the_agents_name() {
    let service = Service::new(Surface::Rest);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = service.router.clone();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    service
        .save(&APPEND, json!({"agent_id": "red", "agent_name": "Red"}))
        .await;

    for command in ["append", "retro"] {
        let argv = [
            "mentisdb",
            "thought",
            command,
            "a thought",
            "--chain",
            CHAIN,
            "--agent",
            "red",
            "--url",
            &url,
        ]
        .map(str::to_string);
        let (code, err) = tokio::task::spawn_blocking(move || {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = mentisdb::cli::run_with_io(argv, &mut std::io::empty(), &mut out, &mut err);
            (format!("{code:?}"), String::from_utf8(err).unwrap())
        })
        .await
        .unwrap();
        assert_eq!(
            code,
            format!("{:?}", std::process::ExitCode::SUCCESS),
            "{command}: {err}"
        );
        assert_eq!(service.names("red").await, named("Red"), "{command}");
    }
}
