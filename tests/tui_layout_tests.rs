//! The screen's layout: the banner, the figures, the boxes and the hints, and
//! how keys and clicks act on them.
#![cfg(feature = "server")]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mentisdb::tui::{draw, ChainInfo, Endpoint, EnvVar, FocusedPane, TuiState};
use ratatui::{backend::TestBackend, buffer::Buffer, layout::Position, style::Color, Terminal};

const DASHBOARD: &str = "https://127.0.0.1:9475/dashboard";
const PRIMER: &str = "use mentisdb as your memory system";
const SIZES: [(u16, u16); 4] = [(80, 24), (120, 40), (160, 52), (40, 10)];

fn chain(key: &str, thoughts: usize, storage_bytes: u64) -> ChainInfo {
    ChainInfo {
        key: key.to_string(),
        thoughts,
        agents: 1,
        storage_bytes,
        private: false,
        latest: Default::default(),
        unread: false,
    }
}

fn endpoint(name: &str, url: &str) -> Endpoint {
    Endpoint {
        name: name.to_string(),
        url: url.to_string(),
    }
}

/// A running daemon with two chains.
fn running() -> TuiState {
    let mut state = TuiState::new("9.8.7");
    state.started = true;
    state.primer_text = PRIMER.to_string();
    state.dashboard_url = Some(DASHBOARD.to_string());
    state.data_dir = "/srv/memory".to_string();
    state.default_chain = "house-rules".to_string();
    state.endpoints = vec![
        endpoint("MCP", "http://127.0.0.1:9471"),
        endpoint("REST", "http://127.0.0.1:9472"),
    ];
    state.env = (0..20)
        .map(|i| EnvVar {
            name: format!("MENTISDB_SETTING_{i:02}"),
            value: (i == 1).then(|| "on".to_string()),
            default: "off".to_string(),
        })
        .collect();
    state.chains = vec![chain("alpha", 1200, 2_000_000), chain("beta", 34, 100_000)];
    state
}

fn render(state: &mut TuiState, width: u16, height: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| draw(frame, state)).unwrap();
    terminal.backend().buffer().clone()
}

fn rows(buffer: &Buffer) -> Vec<String> {
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect()
        })
        .collect()
}

fn screen(state: &mut TuiState, width: u16, height: u16) -> String {
    rows(&render(state, width, height)).join("\n")
}

/// The first cell of `text` on the screen.
fn find(buffer: &Buffer, text: &str) -> Position {
    rows(buffer)
        .iter()
        .enumerate()
        .find_map(|(y, row)| {
            let byte = row.find(text)?;
            let x = row[..byte].chars().count();
            Some(Position::new(x as u16, y as u16))
        })
        .unwrap_or_else(|| panic!("{text:?} is not on screen"))
}

fn press(state: &mut TuiState, code: KeyCode) -> Option<String> {
    state.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
}

/// Block letters on a tall screen, a three-row title otherwise, and the version
/// at the top right of both.
#[test]
fn the_banner_fits_the_screen() {
    let mut state = running();
    let small = rows(&render(&mut state, 80, 24));
    assert!(small[1].contains("M E N T I S   D B"), "{}", small[1]);
    assert!(small[2].starts_with('╰'));
    assert!(small[0].ends_with(" v9.8.7 ╮"), "{}", small[0]);

    let tall = rows(&render(&mut state, 120, 40));
    assert!(tall[1].contains("███╗   ███╗"), "{}", tall[1]);
    assert!(tall[7].starts_with('╰'));
    assert!(tall[0].ends_with(" v9.8.7 ╮"), "{}", tall[0]);
}

/// Every size draws, however small, with and without the environment table,
/// warnings and dialogs.
#[test]
fn every_size_draws() {
    for (width, height) in SIZES.into_iter().chain([(1, 1), (20, 5), (300, 20)]) {
        let mut state = running();
        screen(&mut state, width, height);
        state.warn("w".repeat(400));
        press(&mut state, KeyCode::Char('e'));
        screen(&mut state, width, height);
        press(&mut state, KeyCode::Char('q'));
        screen(&mut state, width, height);
    }
}

/// The tiles total the thoughts and storage of the chains, and say when the
/// dashboard is off.
#[test]
fn the_tiles_show_the_totals() {
    let mut state = running();
    let shown = screen(&mut state, 80, 24);
    for text in ["DASHBOARD", DASHBOARD, "1,234", "2.0 MB", "00:00:0"] {
        assert!(shown.contains(text), "{text}: {shown}");
    }
    state.dashboard_url = None;
    let shown = screen(&mut state, 80, 24);
    assert!(shown.contains("○ off"), "{shown}");
}

/// The data folder has a box of its own from 110 columns.
#[test]
fn the_data_box_needs_a_wide_screen() {
    let mut state = running();
    assert!(!screen(&mut state, 109, 40).contains(" DATA "));
    let wide = screen(&mut state, 110, 40);
    for text in [" DATA ", "/srv/memory", "house-rules"] {
        assert!(wide.contains(text), "{text}: {wide}");
    }
    state.data_dir = format!("/srv/{}", "long/".repeat(30));
    assert!(screen(&mut state, 110, 40).contains("long/l…"));
}

/// With TLS listeners the boxes grow to show all of them.
#[test]
fn every_listener_is_shown() {
    let mut state = running();
    state.endpoints.extend([
        endpoint("MCP", "https://127.0.0.1:9473"),
        endpoint("REST", "https://127.0.0.1:9474"),
    ]);
    let shown = screen(&mut state, 80, 24);
    for port in ["9471", "9472", "9473", "9474"] {
        assert!(shown.contains(port), "{port}: {shown}");
    }
}

/// `e` puts the environment table where the boxes were, and Esc brings them
/// back. The table scrolls and nothing in it can be changed.
#[test]
fn the_environment_table_takes_the_place_of_the_boxes() {
    let mut state = running();
    press(&mut state, KeyCode::Char('e'));
    let shown = screen(&mut state, 120, 40);
    assert!(!shown.contains("AGENT PROMPT"), "{shown}");
    for text in ["VARIABLE", "MENTISDB_SETTING_00", "(default)", "hide env"] {
        assert!(shown.contains(text), "{text}: {shown}");
    }
    assert!(shown.contains("│ VARIABLE"), "indented: {shown}");

    press(&mut state, KeyCode::Tab);
    assert_eq!(state.focused_pane, FocusedPane::Env);
    for _ in 0..30 {
        press(&mut state, KeyCode::Down);
    }
    assert!(screen(&mut state, 120, 40).contains("MENTISDB_SETTING_19"));
    assert_eq!(
        press(&mut state, KeyCode::Char('c')).as_deref(),
        Some("MENTISDB_SETTING_19=off")
    );

    press(&mut state, KeyCode::Esc);
    assert!(screen(&mut state, 120, 40).contains("AGENT PROMPT"));
    assert_eq!(state.focused_pane, FocusedPane::Main);
}

/// A value or default too long for its column ends in a mark.
#[test]
fn long_settings_are_marked_as_cut() {
    let mut state = running();
    state.env[0].value = Some(format!("/srv/{}", "v".repeat(200)));
    state.env[0].default = format!("/srv/{}", "d".repeat(200));
    press(&mut state, KeyCode::Char('e'));
    let shown = screen(&mut state, 120, 40);
    let row = shown
        .lines()
        .find(|row| row.contains("MENTISDB_SETTING_00"))
        .unwrap();
    assert!(row.contains("vv…") && row.contains("dd…"), "{row}");
}

/// A saved setting changes its row and keeps its default.
#[test]
fn a_saved_setting_updates_its_row() {
    let mut state = running();
    state.set_env("MENTISDB_SETTING_01", None);
    state.set_env("MENTISDB_NEW", Some("x".to_string()));
    assert_eq!(state.env[1].value, None);
    assert_eq!(state.env[1].default, "off");
    assert_eq!(state.env.len(), 21);
}

/// A warning stays at the top of the main panel until Esc, and stays in the log.
#[test]
fn warnings_show_until_hidden() {
    let mut state = running();
    state.warn("the door is open to everyone on the network");
    let buffer = render(&mut state, 80, 24);
    let at = find(&buffer, "! the door is open");
    assert_eq!(at.y, 7, "first in the main panel");
    assert_eq!(buffer[at].fg, Color::Yellow);
    assert!(rows(&buffer)[23].starts_with("Esc hide warnings"));

    assert_eq!(press(&mut state, KeyCode::Esc), None);
    assert!(state.warnings.is_empty() && !state.should_quit);
    assert!(!screen(&mut state, 80, 24).contains("! the door"));
    assert!(state
        .log_lines
        .iter()
        .any(|line| line.message.contains("the door is open")));
}

/// Text from outside cannot send control or reordering characters to the screen.
#[test]
fn outside_text_is_shown_plain() {
    let mut state = running();
    state.warn("bad \u{1b}[31m red \u{202e} reversed");
    state.default_chain = "a\u{202e}b".to_string();
    state.data_dir = "c\u{1b}d".to_string();
    let shown = screen(&mut state, 120, 40);
    let warning = shown.lines().find(|row| row.contains("! bad")).unwrap();
    assert!(warning.contains("?[31m red ? reversed"), "{warning}");
    assert!(shown.contains("a?b") && shown.contains("c?d"), "{shown}");
}

/// A hint that does not fit is left out whole.
#[test]
fn hints_are_never_cut() {
    let full = "↑↓ chain  ·  ←→ tab  ·  / search  ·  c copy  ·  Tab next pane  ·  e env  ·  q quit  ·  a agent prompt";
    let parts: Vec<&str> = full.split("  ·  ").collect();
    let whole: Vec<String> = (0..=parts.len())
        .map(|n| parts[..n].join("  ·  "))
        .collect();
    let mut state = running();
    for width in 10..=120 {
        let shown = rows(&render(&mut state, width, 24));
        let hints = shown[23].trim_end();
        assert!(whole.iter().any(|w| w == hints), "{width}: {hints:?}");
    }
}

/// `a` copies the agent prompt from anywhere, and `c` what the focused box
/// holds.
#[test]
fn keys_copy_from_the_boxes() {
    let mut state = running();
    assert_eq!(
        press(&mut state, KeyCode::Char('a')).as_deref(),
        Some(PRIMER)
    );
    render(&mut state, 120, 40);
    let mut copied = Vec::new();
    for _ in 0..3 {
        press(&mut state, KeyCode::Tab);
        copied.push(press(&mut state, KeyCode::Char('c')).unwrap());
    }
    assert_eq!(copied, [PRIMER, "http://127.0.0.1:9471", "/srv/memory"]);
    press(&mut state, KeyCode::BackTab);
    press(&mut state, KeyCode::Down);
    assert_eq!(
        press(&mut state, KeyCode::Char('c')).as_deref(),
        Some("http://127.0.0.1:9472")
    );
}

/// Tab visits the data box only where it is drawn.
#[test]
fn tab_skips_a_box_that_is_not_shown() {
    let mut state = running();
    render(&mut state, 80, 24);
    let mut visited = Vec::new();
    for _ in 0..3 {
        press(&mut state, KeyCode::Tab);
        visited.push(state.focused_pane);
    }
    use FocusedPane::{Data, Endpoints, Main, Prompt};
    assert_eq!(visited, [Prompt, Endpoints, Main]);

    render(&mut state, 120, 40);
    state.focused_pane = Data;
    render(&mut state, 80, 24);
    assert_eq!(state.focused_pane, Main);
}

/// A click copies what it lands on, and nothing while a dialog is open.
#[test]
fn clicks_copy_and_act() {
    let mut state = running();
    let buffer = render(&mut state, 120, 40);
    for (on, copied) in [
        (DASHBOARD, DASHBOARD),
        ("paste it into", PRIMER),
        ("REST http", "http://127.0.0.1:9472"),
        ("Folder", "/srv/memory"),
        ("a agent prompt", PRIMER),
    ] {
        let at = find(&buffer, on);
        assert_eq!(state.click(at).as_deref(), Some(copied), "{on}");
    }

    let quit = find(&buffer, "q quit");
    assert_eq!(state.click(quit), None);
    assert!(screen(&mut state, 120, 40).contains("Stop mentisdb?"));
    assert_eq!(state.click(find(&buffer, DASHBOARD)), None);
}

/// Only the terminal's own palette is used, so the colours suit its theme.
#[test]
fn only_palette_colours_are_used() {
    let mut state = running();
    state.warn("warning");
    // With the highlight of a copy showing.
    press(&mut state, KeyCode::Char('a'));
    let mut buffers = vec![render(&mut state, 120, 40)];
    // And with the notice of a copy that is not confirmed.
    state.copy_unconfirmed();
    buffers.push(render(&mut state, 120, 40));
    press(&mut state, KeyCode::Char('e'));
    press(&mut state, KeyCode::Char('q'));
    buffers.push(render(&mut state, 120, 40));
    for cell in buffers.iter().flat_map(|buffer| &buffer.content) {
        for colour in [cell.fg, cell.bg] {
            assert!(
                !matches!(colour, Color::Rgb(..) | Color::Indexed(_)),
                "{colour:?}"
            );
        }
    }
}
