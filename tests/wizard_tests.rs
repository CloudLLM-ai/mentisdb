use mentisdb::cli::{parse_node_major, run_with_io};
use std::io::Cursor;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Mutex, OnceLock};
use tempfile::tempdir;

fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

#[test]
fn wizard_can_apply_default_detected_codex_setup_in_temp_home() {
    let _guard = env_lock();
    let temp = tempdir().unwrap();
    let home = temp.path().join("home");
    std::fs::create_dir_all(home.join(".codex")).unwrap();

    let previous_home = std::env::var("HOME").ok();
    std::env::set_var("HOME", &home);

    let mut input = Cursor::new("\n\nY\n");
    let mut output = Vec::new();
    let mut errors = Vec::new();

    let code = run_with_io(["mentisdb", "wizard"], &mut input, &mut output, &mut errors);

    match previous_home {
        Some(value) => std::env::set_var("HOME", value),
        None => std::env::remove_var("HOME"),
    }

    assert_eq!(code, ExitCode::SUCCESS);
    assert!(errors.is_empty());

    let stdout = String::from_utf8(output).unwrap();
    assert!(stdout.contains("MentisDB setup wizard"));
    assert!(stdout.contains("Codex"));
    assert!(stdout.contains("Codex ->"));

    let config = std::fs::read_to_string(home.join(".codex").join("config.toml")).unwrap();
    assert!(config.contains("[mcp_servers.mentisdb]"));
    assert!(config.contains("http://127.0.0.1:9471"));
}

#[test]
fn wizard_can_skip_existing_configured_entry() {
    let _guard = env_lock();
    let temp = tempdir().unwrap();
    let home = temp.path().join("home");
    let codex_dir = home.join(".codex");
    std::fs::create_dir_all(&codex_dir).unwrap();
    let config_path = codex_dir.join("config.toml");
    std::fs::write(
        &config_path,
        "[mcp_servers.mentisdb]\nurl = \"http://127.0.0.1:9471\"\n",
    )
    .unwrap();

    let previous_home = std::env::var("HOME").ok();
    std::env::set_var("HOME", &home);

    let mut input = Cursor::new("codex\n\ns\n");
    let mut output = Vec::new();
    let mut errors = Vec::new();

    let code = run_with_io(["mentisdb", "wizard"], &mut input, &mut output, &mut errors);

    match previous_home {
        Some(value) => std::env::set_var("HOME", value),
        None => std::env::remove_var("HOME"),
    }

    assert_eq!(code, ExitCode::SUCCESS);
    assert!(errors.is_empty());
    assert_eq!(
        std::fs::read_to_string(config_path).unwrap(),
        "[mcp_servers.mentisdb]\nurl = \"http://127.0.0.1:9471\"\n"
    );
}

#[test]
fn wizard_can_configure_claude_code_from_existing_settings_fixture() {
    let _guard = env_lock();
    let temp = tempdir().unwrap();
    let home = temp.path().join("home");
    // ~/.claude directory is the detection probe; ~/.claude.json is the config target
    let claude_dir = home.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    let claude_json_path = home.join(".claude.json");
    let settings_before = r#"{
  "theme": "dark",
  "projects": {
    "/Users/tester/workspace/mentisdb": {
      "trust": "trusted"
    }
  }
}"#;
    std::fs::write(&claude_json_path, settings_before).unwrap();

    let previous_home = std::env::var("HOME").ok();
    std::env::set_var("HOME", &home);

    let mut input = Cursor::new("\n\nY\n");
    let mut output = Vec::new();
    let mut errors = Vec::new();

    let code = run_with_io(["mentisdb", "wizard"], &mut input, &mut output, &mut errors);

    match previous_home {
        Some(value) => std::env::set_var("HOME", value),
        None => std::env::remove_var("HOME"),
    }

    assert_eq!(code, ExitCode::SUCCESS);
    assert!(errors.is_empty());
    let stdout = String::from_utf8(output).unwrap();
    assert!(stdout.contains("MentisDB setup wizard"));
    assert!(stdout.contains("Claude Code"));
    let parsed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&claude_json_path).unwrap()).unwrap();
    assert_eq!(parsed["theme"], "dark");
    assert_eq!(
        parsed["projects"]["/Users/tester/workspace/mentisdb"]["trust"],
        "trusted"
    );
    assert_eq!(parsed["mcpServers"]["mentisdb"]["type"], "http");
    assert_eq!(
        parsed["mcpServers"]["mentisdb"]["url"],
        "http://127.0.0.1:9471"
    );
    assert!(!claude_dir.join("mcp").join("mentisdb.json").exists());
}

#[test]
fn wizard_does_not_write_unused_state_file() {
    let _guard = env_lock();
    let temp = tempdir().unwrap();
    let home = temp.path().join("home");
    std::fs::create_dir_all(home.join(".codex")).unwrap();

    let previous_home = std::env::var("HOME").ok();
    std::env::set_var("HOME", &home);

    let mut input = Cursor::new("\n\nY\n");
    let mut output = Vec::new();
    let mut errors = Vec::new();

    let code = run_with_io(["mentisdb", "wizard"], &mut input, &mut output, &mut errors);

    match previous_home {
        Some(value) => std::env::set_var("HOME", value),
        None => std::env::remove_var("HOME"),
    }

    assert_eq!(code, ExitCode::SUCCESS);
    assert!(errors.is_empty());
    assert!(!PathBuf::from(&home)
        .join(".cloudllm")
        .join("mentisdb")
        .join("cli-wizard-state.json")
        .exists());
}

#[test]
fn wizard_yes_does_not_overwrite_existing_configured_entry() {
    let _guard = env_lock();
    let temp = tempdir().unwrap();
    let home = temp.path().join("home");
    let codex_dir = home.join(".codex");
    std::fs::create_dir_all(&codex_dir).unwrap();
    let config_path = codex_dir.join("config.toml");
    std::fs::write(
        &config_path,
        "[mcp_servers.mentisdb]\nurl = \"http://127.0.0.1:9471\"\n",
    )
    .unwrap();

    let previous_home = std::env::var("HOME").ok();
    std::env::set_var("HOME", &home);

    let mut input = Cursor::new(Vec::<u8>::new());
    let mut output = Vec::new();
    let mut errors = Vec::new();

    let code = run_with_io(
        ["mentisdb", "wizard", "--yes"],
        &mut input,
        &mut output,
        &mut errors,
    );

    match previous_home {
        Some(value) => std::env::set_var("HOME", value),
        None => std::env::remove_var("HOME"),
    }

    assert_eq!(code, ExitCode::SUCCESS);
    assert!(errors.is_empty());
    assert!(String::from_utf8(output)
        .unwrap()
        .contains("Nothing selected."));
    assert_eq!(
        std::fs::read_to_string(config_path).unwrap(),
        "[mcp_servers.mentisdb]\nurl = \"http://127.0.0.1:9471\"\n"
    );
}

#[test]
fn parse_node_major_extracts_major_from_version_string() {
    assert_eq!(parse_node_major("v22.18.0").unwrap(), 22);
    assert_eq!(parse_node_major("v20.0.0").unwrap(), 20);
    assert_eq!(parse_node_major("v18.17.1").unwrap(), 18);
    assert_eq!(parse_node_major("22.18.0").unwrap(), 22);
}

#[test]
fn wizard_continues_when_claude_desktop_node_check_warns() {
    let _guard = env_lock();
    let temp = tempdir().unwrap();
    let home = temp.path().join("home");
    std::fs::create_dir_all(home.join(".codex")).unwrap();

    let previous_home = std::env::var("HOME").ok();
    std::env::set_var("HOME", &home);

    let mut input = Cursor::new("\n\nY\n");
    let mut output = Vec::new();
    let mut errors = Vec::new();

    let code = run_with_io(
        ["mentisdb", "setup", "codex"],
        &mut input,
        &mut output,
        &mut errors,
    );

    match previous_home {
        Some(value) => std::env::set_var("HOME", value),
        None => std::env::remove_var("HOME"),
    }

    assert_eq!(code, ExitCode::SUCCESS);
    assert!(errors.is_empty());
    let stdout = String::from_utf8(output).unwrap();
    assert!(stdout.contains("Codex ->"));
}

fn with_temp_home<F>(
    setup: F,
    args: &[&str],
    stdin: &str,
) -> (ExitCode, String, String, tempfile::TempDir, PathBuf)
where
    F: FnOnce(&std::path::Path),
{
    let _guard = env_lock();
    let temp = tempdir().unwrap();
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    setup(&home);

    let previous_home = std::env::var("HOME").ok();
    std::env::set_var("HOME", &home);

    let mut input = Cursor::new(stdin.as_bytes());
    let mut output = Vec::new();
    let mut errors = Vec::new();

    let code = run_with_io(args.iter().copied(), &mut input, &mut output, &mut errors);

    match previous_home {
        Some(value) => std::env::set_var("HOME", value),
        None => std::env::remove_var("HOME"),
    }

    (
        code,
        String::from_utf8(output).unwrap(),
        String::from_utf8(errors).unwrap(),
        temp,
        home,
    )
}

#[test]
fn wizard_selection_none_exits_without_writing_config() {
    let (code, stdout, stderr, _tmp, home) = with_temp_home(
        |home| {
            std::fs::create_dir_all(home.join(".codex")).unwrap();
        },
        &["mentisdb", "wizard"],
        "none\n",
    );

    assert_eq!(code, ExitCode::SUCCESS);
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.contains("Nothing selected."), "{stdout}");
    assert!(!home.join(".codex").join("config.toml").exists());
}

#[test]
fn wizard_selection_rejects_invalid_name_zero_and_out_of_range_index() {
    for bad in ["bogus-client\n", "0\n", "999\n"] {
        let (code, _stdout, stderr, _tmp, _home) = with_temp_home(
            |home| {
                std::fs::create_dir_all(home.join(".codex")).unwrap();
            },
            &["mentisdb", "wizard"],
            bad,
        );
        assert_ne!(code, ExitCode::SUCCESS, "input {bad:?} should fail");
        assert!(
            stderr.contains("wizard failed: invalid selection"),
            "input {bad:?}: {stderr}"
        );
    }
}

#[test]
fn wizard_selection_supports_numeric_indices_deduplication_and_overrides() {
    // Index 1 is Codex, index 2 is Claude Code (IntegrationKind::ALL order).
    let (code, stdout, stderr, _tmp, home) = with_temp_home(
        |home| {
            std::fs::create_dir_all(home.join(".codex")).unwrap();
            std::fs::create_dir_all(home.join(".claude")).unwrap();
        },
        &["mentisdb", "wizard"],
        "1, 2, 1\nhttp://127.0.0.1:19471\nmy-secret-token\nY\n",
    );

    assert_eq!(code, ExitCode::SUCCESS, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.contains("Codex ->"), "{stdout}");
    assert!(stdout.contains("Claude Code ->"), "{stdout}");
    // Deduplication ensures Codex is applied only once.
    assert_eq!(stdout.matches("Codex ->").count(), 1, "{stdout}");

    let codex_cfg = std::fs::read_to_string(home.join(".codex").join("config.toml")).unwrap();
    assert!(codex_cfg.contains("http://127.0.0.1:19471"), "{codex_cfg}");

    let claude_cfg = std::fs::read_to_string(home.join(".claude.json")).unwrap();
    assert!(
        claude_cfg.contains("http://127.0.0.1:19471"),
        "{claude_cfg}"
    );
    assert!(claude_cfg.contains("my-secret-token"), "{claude_cfg}");
}

#[test]
fn wizard_selection_all_renders_every_plan_and_cancel_writes_nothing() {
    let (code, stdout, stderr, _tmp, home) = with_temp_home(
        |home| {
            std::fs::create_dir_all(home.join(".codex")).unwrap();
        },
        &["mentisdb", "wizard"],
        "all\n\n\nn\n",
    );

    assert_eq!(code, ExitCode::SUCCESS, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.contains("Agent: Codex"), "{stdout}");
    assert!(stdout.contains("Agent: Claude Code"), "{stdout}");
    assert!(stdout.contains("Agent: Grok CLI"), "{stdout}");
    assert!(stdout.contains("Cancelled."), "{stdout}");
    assert!(!home.join(".codex").join("config.toml").exists());
}

#[test]
fn wizard_url_and_bearer_flags_skip_prompts_with_yes() {
    let (code, stdout, stderr, _tmp, home) = with_temp_home(
        |home| {
            std::fs::create_dir_all(home.join(".claude")).unwrap();
        },
        &[
            "mentisdb",
            "wizard",
            "--url",
            "https://remote.example:9473",
            "--bearer",
            "flag-token-123",
            "--yes",
        ],
        "",
    );

    assert_eq!(code, ExitCode::SUCCESS, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.contains("Claude Code ->"), "{stdout}");

    let claude_cfg = std::fs::read_to_string(home.join(".claude.json")).unwrap();
    assert!(
        claude_cfg.contains("https://remote.example:9473"),
        "{claude_cfg}"
    );
    assert!(claude_cfg.contains("flag-token-123"), "{claude_cfg}");
}

#[test]
fn wizard_grok_https_prints_tls_notice_while_http_does_not() {
    // Select Grok via its 1-based index (9) in IntegrationKind::ALL.
    let (code, stdout_https, stderr, _tmp1, _home1) = with_temp_home(
        |_| {},
        &["mentisdb", "wizard", "--url", "https://remote.example:9473"],
        "9\n\nn\n",
    );
    assert_eq!(code, ExitCode::SUCCESS, "{stderr}");
    assert!(stderr.is_empty());
    assert!(stdout_https.contains("Grok CLI notice:"), "{stdout_https}");
    assert!(
        stdout_https.contains("self-signed certificate"),
        "{stdout_https}"
    );
    assert!(stdout_https.contains("Cancelled."), "{stdout_https}");

    let (code, stdout_http, stderr, _tmp2, _home2) = with_temp_home(
        |_| {},
        &["mentisdb", "wizard", "--url", "http://127.0.0.1:9471"],
        "9\n\nn\n",
    );
    assert_eq!(code, ExitCode::SUCCESS, "{stderr}");
    assert!(stderr.is_empty());
    assert!(
        !stdout_http.contains("Grok CLI notice:"),
        "HTTP URL should not show Grok TLS notice:\n{stdout_http}"
    );
}

#[test]
fn wizard_overwrite_existing_entry_reports_unchanged_and_updated() {
    let existing = "[mcp_servers.mentisdb]\nurl = \"http://127.0.0.1:9471\"\n";

    // Overwriting with the same default URL reports (unchanged).
    let (code, stdout, stderr, _tmp1, home1) = with_temp_home(
        |home| {
            let codex_dir = home.join(".codex");
            std::fs::create_dir_all(&codex_dir).unwrap();
            std::fs::write(codex_dir.join("config.toml"), existing).unwrap();
        },
        &["mentisdb", "wizard"],
        "codex\n\n\ny\nY\n",
    );
    assert_eq!(code, ExitCode::SUCCESS, "{stderr}");
    assert!(stderr.is_empty());
    assert!(stdout.contains("Codex ->"), "{stdout}");
    assert!(stdout.contains("(unchanged)"), "{stdout}");
    assert!(home1.join(".codex").join("config.toml").exists());

    // Overwriting with a new URL reports (updated) and persists the new URL.
    let (code, stdout, stderr, _tmp2, home2) = with_temp_home(
        |home| {
            let codex_dir = home.join(".codex");
            std::fs::create_dir_all(&codex_dir).unwrap();
            std::fs::write(codex_dir.join("config.toml"), existing).unwrap();
        },
        &["mentisdb", "wizard"],
        "codex\nhttp://127.0.0.1:19471\n\nyes\nY\n",
    );
    assert_eq!(code, ExitCode::SUCCESS, "{stderr}");
    assert!(stderr.is_empty());
    assert!(stdout.contains("(updated)"), "{stdout}");
    let updated = std::fs::read_to_string(home2.join(".codex").join("config.toml")).unwrap();
    assert!(updated.contains("http://127.0.0.1:19471"), "{updated}");
}

#[test]
fn wizard_cancel_at_apply_summary_leaves_files_untouched() {
    let (code, stdout, stderr, _tmp, home) = with_temp_home(
        |home| {
            std::fs::create_dir_all(home.join(".codex")).unwrap();
        },
        &["mentisdb", "wizard"],
        "\n\n\nno\n",
    );

    assert_eq!(code, ExitCode::SUCCESS, "{stderr}");
    assert!(stderr.is_empty());
    assert!(stdout.contains("Cancelled."), "{stdout}");
    assert!(!home.join(".codex").join("config.toml").exists());
}

#[test]
fn wizard_reports_apply_failure_with_warning_summary() {
    // Placing a directory at the config file path forces apply_setup to fail.
    let (code, stdout, stderr, _tmp, _home) = with_temp_home(
        |home| {
            std::fs::create_dir_all(home.join(".codex").join("config.toml")).unwrap();
        },
        &["mentisdb", "wizard"],
        "codex\n\n\nY\n",
    );

    assert_eq!(code, ExitCode::SUCCESS, "{stderr}");
    assert!(stderr.is_empty());
    assert!(
        stdout.contains("Skipping Codex — apply failed:"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Some integrations could not be configured. See warnings above."),
        "{stdout}"
    );
}

#[test]
fn parse_node_major_rejects_invalid_version_strings() {
    for bad in ["", "not-a-version", "vabc.1.0", "v"] {
        assert!(
            parse_node_major(bad).is_err(),
            "expected parse_node_major({bad:?}) to fail"
        );
    }
}
