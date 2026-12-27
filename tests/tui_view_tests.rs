//! What the terminal view draws and how it answers keys, rendered into a
//! `TestBackend`.
#![cfg(feature = "server")]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use log::{Level, Log, Record};
use mentisdb::tui::{draw, AgentInfo, ChainInfo, FocusedPane, LogLine, TuiLogger, TuiState};
use ratatui::{
    backend::TestBackend,
    buffer::Buffer,
    style::{Color, Modifier},
    Terminal,
};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// The view drawn at `width` by `height`.
fn render(state: &mut TuiState, width: u16, height: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| draw(frame, state)).unwrap();
    terminal.backend().buffer().clone()
}

/// The cells of row `y`, one string per column.
fn cells(buffer: &Buffer, y: u16) -> Vec<String> {
    (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol().to_string())
        .collect()
}

fn started() -> TuiState {
    let mut state = TuiState::new("1.0.0");
    state.started = true;
    state
}

/// The first line of the logo keeps its leading space, so the letters of "DB"
/// line up.
#[test]
fn the_db_logo_keeps_its_first_column() {
    let buffer = render(&mut started(), 200, 60);
    // Column of the first block of the "D" on each of the first two logo rows.
    let db_column = |y: u16| {
        let row = cells(&buffer, y);
        // The "MENTIS" letters are 49 columns wide, after a 1-column border.
        (50..row.len()).find(|&x| row[x] == "█").unwrap()
    };
    assert_eq!(db_column(1), db_column(2));
}

fn agent(chain_key: &str, id: &str) -> AgentInfo {
    AgentInfo {
        chain_key: chain_key.to_string(),
        name: format!("name-{id}"),
        id: id.to_string(),
        status: "active".to_string(),
        memories: 1,
        description: String::new(),
    }
}

/// The text of each row that is drawn highlighted.
fn highlighted_rows(buffer: &Buffer) -> Vec<String> {
    (0..buffer.area.height)
        .filter_map(|y| {
            let text: String = (0..buffer.area.width)
                .map(|x| &buffer[(x, y)])
                .filter(|cell| cell.modifier.contains(Modifier::REVERSED))
                .map(|cell| cell.symbol())
                .collect();
            (!text.trim().is_empty()).then_some(text)
        })
        .collect()
}

/// The highlighted agent row is the one `c` copies, with the chain headings
/// between the rows never selectable.
#[test]
fn the_highlighted_agent_is_the_one_copied() {
    let mut state = started();
    state.tab_index = 1;
    state.agents = vec![
        agent("alpha", "ash"),
        agent("alpha", "birch"),
        agent("beta", "cedar"),
        agent("gamma", "dogwood"),
    ];
    for expected in ["ash", "birch", "cedar", "dogwood", "ash"] {
        state.select_agent_next();
        let buffer = render(&mut state, 160, 70);
        let rows = highlighted_rows(&buffer);
        let row = rows
            .iter()
            .find(|row| row.contains("name-"))
            .unwrap_or_else(|| panic!("no agent row is highlighted: {rows:?}"));
        assert!(
            row.contains(expected),
            "highlighted {row:?}, not {expected}"
        );
        assert_eq!(state.selected_item_text().as_deref(), Some(expected));
    }
}

/// A selection past the visible rows scrolls into view.
#[test]
fn a_selected_agent_stays_in_view() {
    let mut state = started();
    state.tab_index = 1;
    state.agents = (0..40)
        .map(|i| agent(&format!("chain{}", i / 4), &format!("agent{i:02}")))
        .collect();
    state.agent_table_state.select(Some(39));
    let buffer = render(&mut state, 160, 70);
    assert!(highlighted_rows(&buffer)
        .iter()
        .any(|row| row.contains("agent39")));
    state.agent_table_state.select(Some(0));
    let buffer = render(&mut state, 160, 70);
    let all: String = (0..70).flat_map(|y| cells(&buffer, y)).collect();
    assert!(
        all.contains("agent00") && all.contains(" chain0"),
        "heading stays with its first row"
    );
}

fn press(state: &mut TuiState, code: KeyCode) {
    state.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn screen(state: &mut TuiState) -> String {
    let buffer = render(state, 160, 60);
    (0..60).flat_map(|y| cells(&buffer, y)).collect()
}

/// `q` asks before it stops the daemon; `n`, Enter and Esc keep it running.
#[test]
fn q_asks_before_stopping_the_daemon() {
    for keep in [KeyCode::Char('n'), KeyCode::Enter, KeyCode::Esc] {
        let mut state = started();
        press(&mut state, KeyCode::Char('q'));
        assert!(!state.should_quit);
        assert!(screen(&mut state).contains("Stop mentisdb?"));
        press(&mut state, keep);
        assert!(!state.should_quit);
        assert!(!screen(&mut state).contains("Stop mentisdb?"));
    }
    let mut state = started();
    press(&mut state, KeyCode::Char('q'));
    press(&mut state, KeyCode::Char('y'));
    assert!(state.should_quit);
}

/// Esc only closes things: it never stops the daemon.
#[test]
fn esc_does_not_stop_the_daemon() {
    let mut state = started();
    state.toast = Some(("copied".to_string(), std::time::Instant::now()));
    press(&mut state, KeyCode::Esc);
    assert!(!state.should_quit);
    assert!(state.toast.is_none());
    assert!(!screen(&mut state).contains("Stop mentisdb?"));
}

/// After a failed startup nothing is running, so `q` quits at once.
#[test]
fn q_quits_at_once_after_a_failed_startup() {
    let mut state = TuiState::new("1.0.0");
    state.startup_error = Some("port in use".to_string());
    press(&mut state, KeyCode::Char('q'));
    assert!(state.should_quit);
}

fn ctrl_c(state: &mut TuiState) -> Option<String> {
    state.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL))
}

/// Ctrl+C stops at once from the view and from the quit question, and copies
/// nothing.
#[test]
fn ctrl_c_stops_at_once() {
    let mut state = started();
    state.primer_text = "primer".to_string();
    state.focused_pane = FocusedPane::Prime;
    assert_eq!(ctrl_c(&mut state), None);
    assert!(state.should_quit);

    let mut state = started();
    press(&mut state, KeyCode::Char('q'));
    ctrl_c(&mut state);
    assert!(state.should_quit);
}

/// Ctrl+C on an update dialog stops the view and releases the startup thread
/// that is waiting for the answer.
#[test]
fn ctrl_c_releases_a_waiting_dialog() {
    let state = Arc::new(Mutex::new(TuiState::new("1.0.0")));
    let waiting = {
        let state = Arc::clone(&state);
        std::thread::spawn(move || {
            TuiState::request_update_dialog(&state, "1.0.0", "v2", "https://example.invalid")
        })
    };
    while state.lock().unwrap().update_dialog.is_none() {
        std::thread::yield_now();
    }
    let (done, finished) = mpsc::channel();
    ctrl_c(&mut state.lock().unwrap());
    std::thread::spawn(move || done.send(waiting.join().unwrap()));
    assert_eq!(finished.recv_timeout(Duration::from_secs(10)), Ok(None));
    assert!(state.lock().unwrap().should_quit);
}

fn chain(key: &str) -> ChainInfo {
    ChainInfo {
        key: key.to_string(),
        version: 3,
        adapter: "binary".to_string(),
        thoughts: 1,
        agents: 1,
        total_storage: "1 KB".to_string(),
        storage_path: format!("/data/{key}.tcbin"),
        private: false,
    }
}

/// PageUp and PageDown move the focused pane by a page and leave the others.
#[test]
fn paging_acts_on_the_focused_pane() {
    let mut state = started();
    state.config_lines = (0..60).map(|i| format!("  K{i}=v")).collect();
    state.endpoint_lines = (0..60).map(|i| format!("  endpoint {i}")).collect();
    state.log_lines = (0..200)
        .map(|i| LogLine::info(format!("line {i}")))
        .collect();
    state.chains = (0..40).map(|i| chain(&format!("chain{i:02}"))).collect();
    render(&mut state, 160, 70);

    state.focused_pane = FocusedPane::TopLeft;
    press(&mut state, KeyCode::PageDown);
    assert!(state.left_scroll > 1);
    assert_eq!((state.right_scroll, state.log_scroll), (0, 0));
    press(&mut state, KeyCode::PageUp);
    assert_eq!(state.left_scroll, 0);

    state.focused_pane = FocusedPane::Logs;
    press(&mut state, KeyCode::PageDown);
    assert!(state.log_scroll > 1);
    assert_eq!((state.left_scroll, state.right_scroll), (0, 0));
    press(&mut state, KeyCode::PageUp);
    assert_eq!(state.log_scroll, 0);

    state.focused_pane = FocusedPane::Tables;
    state.chain_table_state.select(Some(0));
    press(&mut state, KeyCode::PageDown);
    let page = state.chain_table_state.selected().unwrap();
    assert!(page > 1, "moved {page} rows");
    assert_eq!((state.left_scroll, state.right_scroll), (0, 0));
    // Paging stops at the ends instead of wrapping.
    for _ in 0..40 {
        press(&mut state, KeyCode::PageDown);
    }
    assert_eq!(state.chain_table_state.selected(), Some(39));
    for _ in 0..40 {
        press(&mut state, KeyCode::PageUp);
    }
    assert_eq!(state.chain_table_state.selected(), Some(0));
}

/// The foreground colour of the row that holds `text`.
fn row_colour(buffer: &Buffer, text: &str) -> Color {
    (0..buffer.area.height)
        .find_map(|y| {
            let row = cells(buffer, y).concat();
            let byte = row.find(text)?;
            let x = row[..byte].chars().count() as u16;
            Some(buffer[(x, y)].fg)
        })
        .unwrap_or_else(|| panic!("{text:?} is not on screen"))
}

/// A log line is coloured by the level of its record, not by the words in it,
/// and shows the time it was logged.
#[test]
fn log_colour_follows_the_record_level() {
    let (tx, rx) = mpsc::sync_channel(8);
    let logger = TuiLogger::new(tx);
    for (level, message) in [
        (Level::Error, "disk is full"),
        (Level::Warn, "certificate expires soon"),
        (Level::Info, "recovered from an error"),
    ] {
        logger.log(
            &Record::builder()
                .level(level)
                .target("mentisdb::server")
                .args(format_args!("{message}"))
                .build(),
        );
    }
    let mut state = started();
    for line in rx.try_iter() {
        state.add_log(line);
    }
    let buffer = render(&mut state, 160, 70);
    assert_eq!(row_colour(&buffer, "disk is full"), Color::Red);
    assert_eq!(row_colour(&buffer, "certificate expires"), Color::Yellow);
    assert_eq!(row_colour(&buffer, "recovered from"), Color::DarkGray);
    let time = state.log_lines[0].at.format("%H:%M:%S").to_string();
    assert_eq!(
        state.log_lines[0].to_string(),
        format!("{time} [ERR] mentisdb::server: disk is full")
    );
}
