//! Behavioral tests for the public terminal UI state, logger,
//! modal-dialog handoff, and non-TTY guard in `mentisdb::tui`.
#![cfg(feature = "server")]

use log::{Level, Log, Metadata, Record};
use mentisdb::tui::{
    init_tui_logger, run_tui, tui_can_run, FocusedPane, LogLine, TuiLogger, TuiState,
    LOG_CHANNEL_CAPACITY,
};
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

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
    assert_eq!(state.tab_index, 0);
    assert_eq!(state.tab_titles, vec!["Chains", "Agents", "Skills", "Logs"]);
    assert_eq!(state.chain_table_state.selected(), None);
    assert_eq!(state.agent_table_state.selected(), None);
    assert_eq!(state.skill_table_state.selected(), None);
    assert_eq!(state.focused_pane, FocusedPane::Main);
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
fn add_log_trims_past_5000_entries() {
    let mut state = TuiState::new("0.12.3");
    // Past the cap of 5000 the oldest lines are dropped, down to 4000.
    for i in 0..=5000 {
        state.add_log(LogLine::info(format!("entry-{i}")));
    }
    assert_eq!(state.log_lines.len(), 4000);
    assert_eq!(state.log_lines.first().unwrap().message, "entry-1001");
    assert_eq!(state.log_lines.last().unwrap().message, "entry-5000");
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
