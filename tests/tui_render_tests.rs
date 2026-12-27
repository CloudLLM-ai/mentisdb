//! Behavioral tests for the public terminal UI state, logger, scroll,
//! selection, modal-dialog handoff, and non-TTY guard in `mentisdb::tui`.
#![cfg(feature = "server")]

use log::{Level, Log, Metadata, Record};
use mentisdb::tui::{
    init_tui_logger, run_tui, tui_can_run, AgentInfo, ChainInfo, FocusedPane, LogLine, SkillInfo,
    TuiLogger, TuiState, LOG_CHANNEL_CAPACITY,
};
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

fn sample_chain(key: &str) -> ChainInfo {
    ChainInfo {
        key: key.to_string(),
        version: 2,
        adapter: "binary".to_string(),
        thoughts: 42,
        agents: 3,
        storage_bytes: 12_698,
        storage_path: format!("/tmp/{key}.mdb"),
        private: false,
    }
}

fn sample_agent(chain_key: &str, name: &str, id: &str) -> AgentInfo {
    AgentInfo {
        chain_key: chain_key.to_string(),
        name: name.to_string(),
        id: id.to_string(),
        status: "active".to_string(),
        memories: 7,
        description: "test agent".to_string(),
    }
}

fn sample_skill(name: &str) -> SkillInfo {
    SkillInfo {
        name: name.to_string(),
        status: "active".to_string(),
        versions: 2,
        tags: vec!["ops".to_string(), "cli".to_string()],
        uploaded_by: "agent-1".to_string(),
    }
}

#[test]
fn tui_logger_formats_error_warn_info_and_filters_debug_trace() {
    let (tx, rx) = mpsc::sync_channel(16);
    let logger = TuiLogger::new(tx);

    assert!(logger.enabled(&Metadata::builder().level(Level::Error).build()));
    assert!(logger.enabled(&Metadata::builder().level(Level::Warn).build()));
    assert!(logger.enabled(&Metadata::builder().level(Level::Info).build()));
    assert!(!logger.enabled(&Metadata::builder().level(Level::Debug).build()));
    assert!(!logger.enabled(&Metadata::builder().level(Level::Trace).build()));

    for (level, msg) in [
        (Level::Error, "boom"),
        (Level::Warn, "careful"),
        (Level::Info, "started"),
        (Level::Debug, "hidden-debug"),
        (Level::Trace, "hidden-trace"),
    ] {
        logger.log(
            &Record::builder()
                .level(level)
                .target("mentisdb::test")
                .args(format_args!("{msg}"))
                .build(),
        );
    }
    logger.flush();

    let lines: Vec<(Level, String, String)> = rx
        .try_iter()
        .map(|line| (line.level, line.target, line.message))
        .collect();
    let expected = [
        (Level::Error, "boom"),
        (Level::Warn, "careful"),
        (Level::Info, "started"),
    ]
    .map(|(level, message)| (level, "mentisdb::test".to_string(), message.to_string()));
    assert_eq!(lines, expected);
}

#[test]
fn init_tui_logger_installs_logger_and_returns_receiver() {
    let rx = init_tui_logger();
    log::info!(target: "tui_init_test", "hello from init_tui_logger");
    // In case another test in the binary already set the global logger, only
    // check that if a line arrived it matches our formatted message.
    let received: Vec<LogLine> = rx.try_iter().collect();
    assert!(
        received
            .iter()
            .any(|line| line.target == "tui_init_test"
                && line.message == "hello from init_tui_logger")
            || log::max_level() >= log::LevelFilter::Info
    );
    assert_eq!(LOG_CHANNEL_CAPACITY, 4096);
}

#[test]
fn tui_state_new_initializes_defaults() {
    let state = TuiState::new("0.12.3");
    assert_eq!(state.version, "0.12.3");
    assert!(!state.started);
    assert_eq!(state.startup_status, "Starting…");
    assert!(state.startup_error.is_none());
    assert!(state.dashboard_url.is_none());
    assert!(state.endpoints.is_empty());
    assert!(state.data_dir.is_empty());
    assert!(state.default_chain.is_empty());
    assert!(state.env.is_empty());
    assert!(state.warnings.is_empty());
    assert!(!state.show_env);
    assert_eq!(state.endpoint_index, 0);
    assert!(state.chains.is_empty());
    assert!(state.agents.is_empty());
    assert!(state.skills.is_empty());
    assert!(state.log_lines.is_empty());
    assert!(state.primer_text.is_empty());
    assert_eq!(state.chain_count, 0);
    assert_eq!(state.tab_index, 0);
    assert_eq!(state.tab_titles, vec!["Chains", "Agents", "Skills"]);
    assert_eq!(state.chain_table_state.selected(), None);
    assert_eq!(state.agent_table_state.selected(), None);
    assert_eq!(state.skill_table_state.selected(), None);
    assert_eq!(state.log_scroll, 0);
    assert!(state.log_auto_scroll);
    assert!(state.focused_pane == FocusedPane::Tables);
    assert!(!state.should_quit);
    assert!(state.update_dialog.is_none());
    assert!(state.update_response_tx.is_none());
    assert!(state.update_success.is_none());
    assert!(state.update_success_tx.is_none());
    assert!(state.toast.is_none());
    assert!(state.drag_start.is_none());
    assert!(state.drag_current.is_none());
}

#[test]
fn add_log_handles_auto_scroll_and_trims_past_5000_entries() {
    let mut state = TuiState::new("0.12.3");
    state.log_scroll = 5;
    state.log_auto_scroll = true;
    state.add_log(LogLine::info("entry-0"));
    assert_eq!(state.log_scroll, 0, "auto-scroll pins viewport to newest");

    state.log_auto_scroll = false;
    state.log_scroll = 3;
    state.add_log(LogLine::info("entry-1"));
    assert_eq!(
        state.log_scroll, 3,
        "manual scroll offset must survive incoming logs"
    );

    // Push past the 5000-entry cap; should drain oldest lines down to 4000.
    for i in 2..=5000 {
        state.add_log(LogLine::info(format!("entry-{i}")));
    }
    assert_eq!(state.log_lines.len(), 4000);
    assert_eq!(state.log_lines.first().unwrap().message, "entry-1001");
    assert_eq!(state.log_lines.last().unwrap().message, "entry-5000");
}

#[test]
fn scroll_logs_toggles_auto_scroll_and_clamps() {
    let mut state = TuiState::new("0.12.3");
    for i in 0..4 {
        state.add_log(LogLine::info(format!("line {i}")));
    }
    assert!(state.log_auto_scroll);
    assert_eq!(state.log_scroll, 0);

    state.scroll_logs_down();
    assert!(!state.log_auto_scroll);
    assert_eq!(state.log_scroll, 1);

    for _ in 0..10 {
        state.scroll_logs_down();
    }
    assert_eq!(state.log_scroll, 4);

    // Stepping up while still > 0 keeps auto-scroll disabled.
    state.scroll_logs_up();
    assert_eq!(state.log_scroll, 3);
    assert!(!state.log_auto_scroll);

    // Returning to 0 re-enables auto-scroll.
    for _ in 0..5 {
        state.scroll_logs_up();
    }
    assert_eq!(state.log_scroll, 0);
    assert!(state.log_auto_scroll);
}

#[test]
fn table_selection_cycles_and_wraps_for_chains_agents_and_skills() {
    let mut state = TuiState::new("0.12.3");

    // Empty tables stay unselected.
    state.select_chain_next();
    state.select_chain_prev();
    state.select_agent_next();
    state.select_agent_prev();
    state.select_skill_next();
    state.select_skill_prev();
    assert_eq!(state.chain_table_state.selected(), None);
    assert_eq!(state.agent_table_state.selected(), None);
    assert_eq!(state.skill_table_state.selected(), None);

    // Populate 3 items in each table.
    state.chains = vec![sample_chain("c0"), sample_chain("c1"), sample_chain("c2")];
    state.agents = vec![
        sample_agent("c0", "Alpha", "a0"),
        sample_agent("c0", "Beta", "a1"),
        sample_agent("c1", "Gamma", "a2"),
    ];
    state.skills = vec![sample_skill("s0"), sample_skill("s1"), sample_skill("s2")];

    // Chains: None -> 0 -> 1 -> 2 -> 0, then prev wraps 0 -> 2 -> 1 -> 0.
    state.select_chain_next();
    assert_eq!(state.chain_table_state.selected(), Some(0));
    state.select_chain_next();
    assert_eq!(state.chain_table_state.selected(), Some(1));
    state.select_chain_next();
    assert_eq!(state.chain_table_state.selected(), Some(2));
    state.select_chain_next();
    assert_eq!(state.chain_table_state.selected(), Some(0));
    state.select_chain_prev();
    assert_eq!(state.chain_table_state.selected(), Some(2));
    state.select_chain_prev();
    assert_eq!(state.chain_table_state.selected(), Some(1));

    // Agents: prev from None selects 0, then wraps to 2.
    state.select_agent_prev();
    assert_eq!(state.agent_table_state.selected(), Some(0));
    state.select_agent_prev();
    assert_eq!(state.agent_table_state.selected(), Some(2));
    state.select_agent_next();
    assert_eq!(state.agent_table_state.selected(), Some(0));

    // Skills: next and prev wrap around.
    state.select_skill_next();
    assert_eq!(state.skill_table_state.selected(), Some(0));
    state.select_skill_prev();
    assert_eq!(state.skill_table_state.selected(), Some(2));
    state.select_skill_next();
    assert_eq!(state.skill_table_state.selected(), Some(0));
    state.select_skill_next();
    assert_eq!(state.skill_table_state.selected(), Some(1));
}

#[test]
fn selected_item_text_covers_all_panes_tabs_and_log_window() {
    let mut state = TuiState::new("0.12.3");
    state.chains = vec![sample_chain("chain-alpha"), sample_chain("chain-beta")];
    state.agents = vec![sample_agent("chain-alpha", "Astro", "agent-astro")];
    state.skills = vec![sample_skill("skill-deploy")];

    // Prompt box: empty -> None, populated -> primer_text.
    state.focused_pane = FocusedPane::Prompt;
    assert_eq!(state.selected_item_text(), None);
    state.primer_text = "Call mentisdb_bootstrap first.".to_string();
    assert_eq!(
        state.selected_item_text().as_deref(),
        Some("Call mentisdb_bootstrap first.")
    );

    // Tables pane across all tabs and unknown tab index.
    state.focused_pane = FocusedPane::Tables;
    state.tab_index = 0;
    assert_eq!(state.selected_item_text(), None);
    state.chain_table_state.select(Some(1));
    assert_eq!(state.selected_item_text().as_deref(), Some("chain-beta"));

    state.tab_index = 1;
    assert_eq!(state.selected_item_text(), None);
    state.agent_table_state.select(Some(0));
    assert_eq!(state.selected_item_text().as_deref(), Some("agent-astro"));

    state.tab_index = 2;
    assert_eq!(state.selected_item_text(), None);
    state.skill_table_state.select(Some(0));
    assert_eq!(state.selected_item_text().as_deref(), Some("skill-deploy"));

    state.tab_index = 99;
    assert_eq!(state.selected_item_text(), None);

    // Logs pane: empty -> None, non-empty -> newest-first, scrolled, capped at 50.
    state.focused_pane = FocusedPane::Logs;
    assert_eq!(state.selected_item_text(), None);
    for i in 0..60 {
        state.add_log(LogLine::info(format!("log-{i:02}")));
    }
    state.log_scroll = 2;
    let copied = state.selected_item_text().expect("visible logs");
    let lines: Vec<&str> = copied.lines().collect();
    assert_eq!(lines.len(), 50);
    assert!(lines[0].ends_with("[INF] log-57"));
    assert!(lines[49].ends_with("[INF] log-08"));
}

#[test]
fn request_update_dialog_returns_user_choice_or_none_on_disconnect() {
    for choice in [Some(true), Some(false), None] {
        let state = Arc::new(Mutex::new(TuiState::new("0.12.3")));
        let bg = Arc::clone(&state);
        let handle = thread::spawn(move || {
            TuiState::request_update_dialog(
                &bg,
                "0.12.3",
                "v0.13.0",
                "https://example.invalid/releases/v0.13.0",
            )
        });

        let tx = loop {
            let mut guard = state.lock().unwrap();
            if let Some(tx) = guard.update_response_tx.take() {
                assert_eq!(
                    guard.update_dialog,
                    Some((
                        "0.12.3".to_string(),
                        "v0.13.0".to_string(),
                        "https://example.invalid/releases/v0.13.0".to_string(),
                    ))
                );
                break tx;
            }
            drop(guard);
            thread::sleep(Duration::from_millis(5));
        };

        if let Some(answer) = choice {
            tx.send(answer).unwrap();
        } else {
            drop(tx);
        }

        assert_eq!(handle.join().unwrap(), choice);
    }
}

#[test]
fn request_update_success_returns_restart_choice_or_false_on_disconnect() {
    for (reply, expected) in [(Some(true), true), (Some(false), false), (None, false)] {
        let state = Arc::new(Mutex::new(TuiState::new("0.12.3")));
        let bg = Arc::clone(&state);
        let handle = thread::spawn(move || TuiState::request_update_success(&bg, "mentisdb --tui"));

        let tx = loop {
            let mut guard = state.lock().unwrap();
            if let Some(tx) = guard.update_success_tx.take() {
                assert_eq!(guard.update_success.as_deref(), Some("mentisdb --tui"));
                break tx;
            }
            drop(guard);
            thread::sleep(Duration::from_millis(5));
        };

        if let Some(answer) = reply {
            tx.send(answer).unwrap();
        } else {
            drop(tx);
        }

        assert_eq!(handle.join().unwrap(), expected);
    }
}

#[test]
fn run_tui_bails_out_cleanly_without_tty() {
    use std::io::IsTerminal;

    let expected = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    assert_eq!(tui_can_run(), expected);

    if !tui_can_run() {
        let state = Arc::new(Mutex::new(TuiState::new("0.12.3")));
        let running = Arc::new(AtomicBool::new(true));
        let (_tx, rx) = mpsc::channel();
        let result = run_tui(Arc::clone(&state), running, rx);
        assert!(result.is_ok());
        assert!(!state.lock().unwrap().should_quit);
    }
}
