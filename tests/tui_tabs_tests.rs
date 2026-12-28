//! The main panel: its tabs, the agent and skill tables, the log, and the
//! search, sort and level filter that act on them.
#![cfg(feature = "server")]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use log::Level;
use mentisdb::tui::{draw, AgentInfo, ChainInfo, LogLine, SkillInfo, TuiState};
use ratatui::{backend::TestBackend, layout::Position, Terminal};

fn agent(name: &str, chain: &str, status: &str, memories: usize) -> AgentInfo {
    AgentInfo {
        chain_key: chain.to_string(),
        name: name.to_string(),
        id: format!("id-of-{name}"),
        status: status.to_string(),
        memories,
        description: format!("{name} does things"),
    }
}

fn skill(name: &str, versions: usize) -> SkillInfo {
    SkillInfo {
        name: name.to_string(),
        status: "active".to_string(),
        versions,
        tags: vec!["ops".to_string()],
        uploaded_by: "juniper".to_string(),
    }
}

fn started() -> TuiState {
    let mut state = TuiState::new("1.0.0");
    state.started = true;
    state.chains = vec![ChainInfo {
        key: "atlas".to_string(),
        thoughts: 7,
        agents: 3,
        storage_bytes: 2048,
        private: false,
        latest: Default::default(),
        unread: false,
    }];
    state.agents = vec![
        agent("Briar", "atlas", "active", 5),
        agent("Ash", "atlas", "revoked", 9),
        agent("Cedar", "billing", "active", 2),
    ];
    state.skills = vec![skill("review", 1), skill("deploy", 4)];
    state
}

fn rows(state: &mut TuiState, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| draw(frame, state)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
        .collect()
}

fn screen(state: &mut TuiState) -> String {
    rows(state, 120, 40).join("\n")
}

/// Where `text` starts on the screen.
fn find(state: &mut TuiState, text: &str) -> Position {
    rows(state, 120, 40)
        .iter()
        .enumerate()
        .find_map(|(y, row)| {
            let byte = row.find(text)?;
            Some(Position::new(row[..byte].chars().count() as u16, y as u16))
        })
        .unwrap_or_else(|| panic!("{text:?} is not on screen"))
}

/// The order in which `names` appear down the screen.
fn order<'a>(state: &mut TuiState, names: &[&'a str]) -> Vec<&'a str> {
    let mut found: Vec<(u16, &str)> = names.iter().map(|n| (find(state, n).y, *n)).collect();
    found.sort_unstable();
    found.into_iter().map(|(_, name)| name).collect()
}

fn press(state: &mut TuiState, code: KeyCode) -> Option<String> {
    state.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn type_in(state: &mut TuiState, text: &str) {
    for c in text.chars() {
        press(state, KeyCode::Char(c));
    }
}

fn copied(state: &mut TuiState) -> Option<String> {
    press(state, KeyCode::Char('c'))
}

/// The tabs carry their counts, the arrows move between them and a click
/// opens one.
#[test]
fn tabs_are_opened_by_arrows_and_clicks() {
    let mut state = started();
    let shown = screen(&mut state);
    for title in ["Chains (1)", "Agents (3)", "Skills (2)", "Logs"] {
        assert!(shown.contains(title), "{title}: {shown}");
    }
    assert_eq!(copied(&mut state).as_deref(), Some("atlas"));
    press(&mut state, KeyCode::Right);
    assert_eq!(state.tab_index, 1);
    press(&mut state, KeyCode::Left);
    press(&mut state, KeyCode::Left);
    assert_eq!(state.tab_index, 3);

    let skills = find(&mut state, "Skills (2)");
    state.click(skills);
    assert_eq!(state.tab_index, 2);
}

/// Agents start with the most memories first and skills by name; `s` sorts by
/// the next column, `S` turns the order round and a heading does both.
#[test]
fn tables_sort_by_any_column() {
    const AGENTS: [&str; 3] = ["Ash", "Briar", "Cedar"];
    let mut state = started();
    state.tab_index = 1;
    assert_eq!(order(&mut state, &AGENTS), ["Ash", "Briar", "Cedar"]);
    assert!(screen(&mut state).contains("MEMORIES ▼"));

    press(&mut state, KeyCode::Char('S'));
    assert_eq!(order(&mut state, &AGENTS), ["Cedar", "Briar", "Ash"]);
    assert!(screen(&mut state).contains("MEMORIES ▲"));

    // The column after MEMORIES, then round to the first.
    press(&mut state, KeyCode::Char('s'));
    assert!(screen(&mut state).contains("DESCRIPTION ▲"));
    press(&mut state, KeyCode::Char('s'));
    assert!(screen(&mut state).contains("AGENT ▲"));
    assert_eq!(order(&mut state, &AGENTS), ["Ash", "Briar", "Cedar"]);

    let heading = find(&mut state, "MEMORIES");
    state.click(heading);
    assert_eq!(order(&mut state, &AGENTS), ["Ash", "Briar", "Cedar"]);
    state.click(heading);
    assert_eq!(order(&mut state, &AGENTS), ["Cedar", "Briar", "Ash"]);

    state.tab_index = 2;
    assert_eq!(
        order(&mut state, &["review", "deploy"]),
        ["deploy", "review"]
    );
}

/// The selection stays on its item when the order changes and when the tables
/// are refilled.
#[test]
fn the_selection_follows_its_item() {
    let mut state = started();
    state.tab_index = 1;
    screen(&mut state);
    press(&mut state, KeyCode::Down);
    assert_eq!(copied(&mut state).as_deref(), Some("id-of-Briar"));
    press(&mut state, KeyCode::Char('S'));
    assert_eq!(copied(&mut state).as_deref(), Some("id-of-Briar"));
    press(&mut state, KeyCode::Char('s'));
    assert_eq!(copied(&mut state).as_deref(), Some("id-of-Briar"));
}

/// `/` searches the tab on screen as it is typed. Enter keeps the search, Esc
/// clears it, and the letters typed are not commands.
#[test]
fn search_narrows_the_tab() {
    let mut state = started();
    state.tab_index = 1;
    press(&mut state, KeyCode::Char('/'));
    type_in(&mut state, "qced");
    assert!(!state.should_quit);
    let shown = screen(&mut state);
    assert!(shown.contains("Nothing matches \"qced\""), "{shown}");
    assert!(shown.contains("Enter keep  ·  Esc clear"), "{shown}");

    for _ in 0..4 {
        press(&mut state, KeyCode::Backspace);
    }
    type_in(&mut state, "CED");
    press(&mut state, KeyCode::Enter);
    let shown = screen(&mut state);
    assert!(
        shown.contains("Cedar") && !shown.contains("Briar"),
        "{shown}"
    );
    assert!(shown.contains(" / CED "), "{shown}");
    assert_eq!(copied(&mut state).as_deref(), Some("id-of-Cedar"));

    press(&mut state, KeyCode::Esc);
    assert!(screen(&mut state).contains("Briar"));
}

/// What is typed into the search stays in sight at any width: a long search
/// shows its end, over the tabs when there is no room beside them.
#[test]
fn the_end_of_a_long_search_is_shown() {
    for width in [30, 50, 80, 200] {
        let mut state = started();
        press(&mut state, KeyCode::Char('/'));
        type_in(&mut state, &"long ".repeat(12));
        type_in(&mut state, "end");
        let shown = rows(&mut state, width, 30).join("\n");
        assert!(shown.contains("end▏"), "{width}: {shown}");
    }
}

/// The log is newest first, follows new lines until it is moved, and then
/// stays on its line.
#[test]
fn the_log_follows_until_moved() {
    let mut state = started();
    state.tab_index = 3;
    for i in 0..5 {
        state.add_log(LogLine::info(format!("line {i}")));
    }
    assert_eq!(
        order(&mut state, &["line 4", "line 0"]),
        ["line 4", "line 0"]
    );
    state.add_log(LogLine::info("line 5"));
    screen(&mut state);
    assert!(copied(&mut state).unwrap().ends_with("line 5"));

    press(&mut state, KeyCode::Down);
    assert!(copied(&mut state).unwrap().ends_with("line 4"));
    state.add_log(LogLine::info("line 6"));
    assert!(copied(&mut state).unwrap().ends_with("line 4"));

    press(&mut state, KeyCode::Home);
    state.add_log(LogLine::info("line 7"));
    screen(&mut state);
    assert!(copied(&mut state).unwrap().ends_with("line 7"));
}

/// `l` shows warnings and errors, then errors, then everything.
#[test]
fn the_log_filters_by_level() {
    let mut state = started();
    state.tab_index = 3;
    for (level, message) in [
        (Level::Info, "quiet-note"),
        (Level::Warn, "loud-note"),
        (Level::Error, "broken-note"),
    ] {
        state.add_log(LogLine::new(level, "other::crate", message));
    }
    let shown = screen(&mut state);
    assert!(shown.contains("other::crate: quiet-note"), "{shown}");

    for (title, quiet, loud) in [
        (" Logs WARN+ ", false, true),
        (" Logs ERROR ", false, false),
    ] {
        press(&mut state, KeyCode::Char('l'));
        let shown = screen(&mut state);
        assert!(shown.contains(title), "{title}: {shown}");
        assert_eq!(shown.contains("quiet-note"), quiet);
        assert_eq!(shown.contains("loud-note"), loud);
        assert!(shown.contains("broken-note"));
    }
    press(&mut state, KeyCode::Char('l'));
    assert!(screen(&mut state).contains("quiet-note"));
}

/// The log tab shows the warnings; leaving it marks them as read, and they stay
/// in the log.
#[test]
fn opening_the_log_reads_the_warnings() {
    let mut state = started();
    state.warn("look at this");
    assert!(screen(&mut state).contains("! look at this"));
    press(&mut state, KeyCode::Left);
    let shown = screen(&mut state);
    assert!(shown.contains("! look at this"), "{shown}");
    assert!(shown.contains("WARN   look at this"), "{shown}");
    press(&mut state, KeyCode::Right);
    assert!(state.warnings.is_empty());
    assert!(!screen(&mut state).contains("! look at this"));
}

/// A long warning is one line, cut at its first clause, on every tab but the
/// log, which shows all of it.
#[test]
fn a_long_warning_is_short_until_the_log_is_open() {
    let mut state = started();
    state.warn(
        "the certificate expires soon. Run `mentisdb cert --force` before then and \
         trust the new certificate",
    );
    let shown = screen(&mut state);
    assert!(
        shown.contains("! the certificate expires soon · details in Logs"),
        "{shown}"
    );
    assert!(!shown.contains("cert --force"), "{shown}");
    press(&mut state, KeyCode::Left);
    assert!(screen(&mut state).contains("cert --force"));
}

/// After a failed startup the log is shown under the message.
#[test]
fn a_failed_startup_shows_the_log() {
    let mut state = TuiState::new("1.0.0");
    state.startup_error = Some("port in use".to_string());
    for i in 0..20 {
        state.add_log(LogLine::info(format!("step {i}")));
    }
    let shown = rows(&mut state, 80, 24).join("\n");
    assert!(shown.contains("port in use") && shown.contains("Logs tab"));
    assert!(shown.contains("step 19"), "{shown}");
}

/// Stored text cannot send control or reordering characters to the screen or
/// the clipboard.
#[test]
fn stored_text_is_shown_and_copied_plain() {
    let hostile = "a\u{1b}[2J\u{202e}\u{061c}b";
    let mut state = started();
    state.agents = vec![agent(hostile, hostile, hostile, 1)];
    state.skills = vec![skill(hostile, 1)];
    state.add_log(LogLine::info(hostile));
    state.chains[0].key = hostile.to_string();
    for tab in 0..4 {
        state.tab_index = tab;
        let shown = screen(&mut state);
        assert!(shown.contains("a?[2J??b"), "tab {tab}: {shown}");
        let text = copied(&mut state).unwrap();
        assert!(
            !text.contains(['\u{1b}', '\u{202e}', '\u{061c}']),
            "{text:?}"
        );
    }
}

/// Wide text is cut at its column, so the next one is left whole.
#[test]
fn wide_text_stays_in_its_column() {
    let mut state = started();
    state.tab_index = 1;
    state.agents = vec![agent(&"記憶装置".repeat(10), "atlas", "active", 1)];
    let shown = screen(&mut state);
    let row = shown.lines().find(|row| row.starts_with("│› ")).unwrap();
    // A wide character takes two cells, the second of them blank.
    let text = row.replace(' ', "");
    assert!(text.contains("記憶装…atlasactive"), "{row}");
}

/// The column of the screen where `text` starts in `row`.
fn column_of(row: &str, text: &str) -> usize {
    row[..row.find(text).unwrap()].chars().count()
}

/// A number column is aligned as the others are: heading and values start in
/// the same column, at any width and however it is sorted.
#[test]
fn a_number_starts_under_its_heading() {
    for (width, height) in [(80, 24), (120, 40), (200, 50)] {
        for (tab, heading, value) in [(1, "MEMORIES", "9"), (2, "VERSIONS", "7")] {
            let mut state = started();
            state.tab_index = tab;
            state.agents = vec![agent("Ash", "atlas", "active", 9)];
            state.skills = vec![skill("probe", 7)];
            // As first sorted, and after sorting by this column, which adds the mark.
            for sorted in [false, true] {
                // `s` moves the sort on by a column until the mark is on this one.
                while sorted && !screen(&mut state).contains(&format!("{heading} ▼")) {
                    press(&mut state, KeyCode::Char('s'));
                }
                let shown = rows(&mut state, width, height);
                let titles = shown
                    .iter()
                    .find(|row| row.contains("STATUS") && row.contains(heading))
                    .unwrap();
                let row = shown.iter().find(|row| row.starts_with("│› ")).unwrap();
                assert_eq!(
                    column_of(titles, heading),
                    column_of(row, value),
                    "{width} columns: {shown:#?}"
                );
            }
        }
    }
}

/// A log line shows the time it was logged, once.
#[test]
fn a_log_line_drops_its_own_date() {
    let mut state = started();
    state.tab_index = 3;
    for message in [
        "[2026-01-02 03:04:05] access=write op=append",
        "[not a date] stays",
    ] {
        state.add_log(LogLine::new(Level::Info, "mentisdb", message));
    }
    let shown = rows(&mut state, 120, 40).join("\n");
    assert!(shown.contains("INFO   access=write op=append"), "{shown}");
    assert!(shown.contains("[not a date] stays"), "{shown}");
    assert!(!shown.contains("2026-01-02"), "{shown}");
}

/// `?` lists the keys, and the next key or click closes the list and does
/// nothing else.
#[test]
fn the_list_of_keys_closes_on_any_key_or_click() {
    let mut state = started();
    let press = |state: &mut TuiState, code| {
        state.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    };
    let shown = |state: &mut TuiState| rows(state, 80, 24).join("\n");
    assert!(shown(&mut state).contains("? help"));

    press(&mut state, KeyCode::Char('?'));
    let open = shown(&mut state);
    for text in ["Keys", "switch tab", "stop the server, asks first"] {
        assert!(open.contains(text), "{text} in\n{open}");
    }
    press(&mut state, KeyCode::Char('q'));
    assert!(!shown(&mut state).contains("Stop mentisdb?"));
    assert!(!state.should_quit);
    assert!(!shown(&mut state).contains("asks first"));

    press(&mut state, KeyCode::Char('?'));
    shown(&mut state);
    assert_eq!(state.click(Position::new(2, 12)), None);
    assert!(!shown(&mut state).contains("asks first"));
    assert_eq!(state.tab_index, 0);

    press(&mut state, KeyCode::Char('/'));
    press(&mut state, KeyCode::Char('?'));
    let searching = shown(&mut state);
    assert!(searching.contains("/ ?") && !searching.contains("asks first"));
}
