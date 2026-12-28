//! The Chains tab: the list, the agents on the selected chain and its latest
//! thoughts, as drawn from what the view holds.
#![cfg(feature = "server")]

use chrono::{FixedOffset, TimeZone, Utc};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use log::Level;
use mentisdb::tui::{draw, AgentInfo, ChainInfo, FocusedPane, LogLine, ThoughtInfo, TuiState};
use ratatui::{backend::TestBackend, layout::Position, style::Color, Terminal};

fn thought(agent: &str, kind: &str, text: &str) -> ThoughtInfo {
    ThoughtInfo {
        at: Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap(),
        agent: agent.to_string(),
        kind: kind.to_string(),
        text: text.to_string(),
    }
}

fn chain(key: &str, latest: Vec<ThoughtInfo>) -> ChainInfo {
    ChainInfo {
        key: key.to_string(),
        thoughts: latest.len(),
        agents: 2,
        storage_bytes: 2048,
        private: false,
        latest: latest.into(),
        unread: false,
    }
}

fn agent(name: &str, chain: &str, status: &str, memories: usize) -> AgentInfo {
    AgentInfo {
        chain_key: chain.to_string(),
        name: name.to_string(),
        id: name.to_lowercase(),
        status: status.to_string(),
        memories,
        description: String::new(),
    }
}

fn state_with(chains: Vec<ChainInfo>) -> TuiState {
    let mut state = TuiState::new("1.0.0");
    state.started = true;
    state.set_utc_offset(FixedOffset::east_opt(0).unwrap());
    state.chains = chains;
    state.chain_table_state.select(Some(0));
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
    rows(state, 160, 52).join("\n")
}

fn press(state: &mut TuiState, code: KeyCode) {
    state.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn two_chains() -> TuiState {
    let mut state = state_with(vec![
        chain(
            "atlas",
            vec![
                thought("Juniper", "LessonLearned", "the newest thought"),
                thought("Marlow", "Constraint", "an older thought"),
            ],
        ),
        chain("billing", vec![thought("Tern", "Insight", "billing note")]),
    ]);
    state.agents = vec![
        agent("Marlow", "atlas", "active", 1),
        agent("Juniper", "atlas", "active", 8),
        agent("Sable", "atlas", "revoked", 3),
        agent("Tern", "billing", "active", 1),
    ];
    state
}

/// The selected chain's agents, most memories first, and its thoughts, newest
/// first, follow the selection.
#[test]
fn the_panes_follow_the_selected_chain() {
    let mut state = two_chains();
    let shown = screen(&mut state);
    for text in [
        "atlas (2)",
        "billing (1)",
        "Agents on it (2)",
        "2 thoughts · 2 KB · last write",
        "Jan 02 Juniper  LessonLearned",
        "Jan 02 Marlow  Constraint",
        "the newest thought",
    ] {
        assert!(shown.contains(text), "{text} in\n{shown}");
    }
    let at = |text: &str| shown.find(text).unwrap();
    assert!(at("the newest thought") < at("an older thought"));
    let lines = rows(&mut state, 160, 52);
    let line_of = |text: &str| lines.iter().position(|line| line.contains(text)).unwrap();
    assert!(line_of("│  Juniper") < line_of("│  Sable"));
    assert!(lines[line_of("│  Sable")].contains("revoked"));
    assert!(!shown.contains("billing note"));

    press(&mut state, KeyCode::Down);
    let shown = screen(&mut state);
    assert!(shown.contains("billing note") && shown.contains("1 thought · "));
    assert!(!shown.contains("the newest thought") && !shown.contains("Juniper"));
}

/// Thoughts wrap inside their pane, and a wide one does not spill over the
/// border.
#[test]
fn long_and_wide_thoughts_stay_in_their_pane() {
    let long = "alpha bravo charlie delta ".repeat(8);
    let wide = "記憶装置".repeat(25);
    let mut state = state_with(vec![chain(
        "atlas",
        vec![
            thought("Juniper", "Insight", &long),
            thought("Marlow", "Insight", &wide),
        ],
    )]);
    let lines = rows(&mut state, 80, 40);
    let text: Vec<&String> = lines.iter().filter(|line| line.contains("alpha")).collect();
    assert!(text.len() > 3, "{lines:#?}");
    let wide: Vec<&String> = lines.iter().filter(|line| line.contains('記')).collect();
    assert!(wide.len() > 3, "{lines:#?}");
    assert!(text.iter().chain(&wide).all(|line| line.ends_with('│')));
}

/// Stored text reaches the screen without control or bidirectional characters.
#[test]
fn thought_text_is_shown_plain() {
    let hostile = "\u{1b}[31mred\u{1b}[0m \u{7}bell \u{202e}turned \u{61c}mark";
    let mut state = state_with(vec![chain(
        "at\u{1b}las",
        vec![thought("Jun\u{202e}iper", "Ins\u{1b}ight", hostile)],
    )]);
    state.chains[0].agents = 1;
    state.agents = vec![agent("Mar\u{1b}low", "at\u{1b}las", "active", 1)];
    let shown = screen(&mut state);
    assert!(shown.contains("bell"));
    assert!(!shown
        .chars()
        .any(|c| (c.is_control() && c != '\n') || matches!(c, '\u{202e}' | '\u{61c}')));
}

/// A private chain shows no thought and no agent, whatever the view holds.
#[test]
fn a_private_chain_has_no_panes_to_read() {
    let mut state = two_chains();
    state.chains[0].private = true;
    let shown = screen(&mut state);
    assert!(shown.contains("Private chain."), "{shown}");
    assert!(shown.contains("2 public thoughts · private"), "{shown}");
    for text in ["the newest thought", "Juniper", "Enter reads"] {
        assert!(!shown.contains(text), "{text} in\n{shown}");
    }
}

/// A chain that was not read asks for nothing until Enter or a click on the
/// offer.
#[test]
fn an_unread_chain_is_read_only_when_asked() {
    let mut unread = chain("atlas", Vec::new());
    unread.unread = true;
    let mut state = state_with(vec![chain("billing", Vec::new()), unread]);
    screen(&mut state);
    press(&mut state, KeyCode::Enter);
    assert_eq!(state.requested_chain(), None, "a chain that was read");

    press(&mut state, KeyCode::Down);
    let lines = rows(&mut state, 160, 52);
    let y = lines
        .iter()
        .position(|line| line.contains("Enter reads its thoughts."))
        .unwrap();
    assert!(lines.iter().any(|line| line.contains("Enter read")));
    assert_eq!(state.requested_chain(), None, "selecting asks for nothing");

    let x = lines[y]
        .chars()
        .collect::<Vec<_>>()
        .windows(5)
        .position(|word| word == ['E', 'n', 't', 'e', 'r'])
        .unwrap();
    state.click(Position::new(x as u16, y as u16));
    assert_eq!(state.requested_chain(), Some("atlas"));
    assert!(screen(&mut state).contains("Reading…"));

    let mut state = state_with(vec![{
        let mut unread = chain("atlas", Vec::new());
        unread.unread = true;
        unread
    }]);
    press(&mut state, KeyCode::Enter);
    assert_eq!(state.requested_chain(), Some("atlas"));
}

/// The smallest design size lists at least five chains, and smaller screens
/// draw.
#[test]
fn small_screens_list_chains_and_never_panic() {
    let chains = (0..8)
        .map(|i| {
            chain(
                &format!("chain-{i}"),
                vec![thought("Juniper", "Insight", "a note that is rather long")],
            )
        })
        .collect();
    let mut state = state_with(chains);
    let shown = rows(&mut state, 80, 24).join("\n");
    let listed = (0..8)
        .filter(|i| shown.contains(&format!("chain-{i} (")))
        .count();
    assert!(listed >= 5, "{shown}");
    for width in 10..=90 {
        for height in [1, 10, 14, 18, 24] {
            rows(&mut state, width, height);
        }
    }
}

/// Thoughts and log lines are shown, and a log line copied, on the view's
/// clock, the date included.
#[test]
fn times_are_shown_on_the_views_clock() {
    let mut state = two_chains();
    state.set_utc_offset(FixedOffset::west_opt(7 * 3600).unwrap());
    let shown = screen(&mut state);
    assert!(shown.contains("Jan 01 Juniper"), "{shown}");

    let mut today = thought("Juniper", "Insight", "just written");
    today.at = Utc::now();
    let clock = (today.at - chrono::Duration::hours(7)).format("%H:%M");
    state.chains = vec![chain("atlas", vec![today])];
    let shown = screen(&mut state);
    assert!(shown.contains(&format!("{clock}  Juniper")), "{shown}");

    let mut line = LogLine::new(Level::Info, "", "started");
    line.at = Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
    state.add_log(line);
    state.tab_index = 3;
    assert!(screen(&mut state).contains("20:04:05"));
    let copied = state.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
    assert_eq!(copied.as_deref(), Some("20:04:05 [INF] started"));
}

/// The log is searched as it is shown: by the view's clock, and not by a date
/// a message carries.
#[test]
fn the_log_is_searched_on_the_views_clock() {
    let mut state = state_with(Vec::new());
    state.set_utc_offset(FixedOffset::west_opt(7 * 3600).unwrap());
    let mut line = LogLine::new(Level::Info, "", "[2026-01-02 03:04:05] access=write");
    line.at = Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
    state.add_log(line);
    state.tab_index = 3;
    screen(&mut state);
    let press =
        |state: &mut TuiState, code| state.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    let search = |state: &mut TuiState, query: &str| {
        press(state, KeyCode::Esc);
        press(state, KeyCode::Char('/'));
        for letter in query.chars() {
            press(state, KeyCode::Char(letter));
        }
        press(state, KeyCode::Enter);
        screen(state).contains("access=write")
    };
    assert!(search(&mut state, "20:04"));
    assert!(!search(&mut state, "03:04"));
    assert!(!search(&mut state, "2026-01-02"));
    assert!(search(&mut state, "access"));
    let copied = press(&mut state, KeyCode::Char('c'));
    assert_eq!(copied.as_deref(), Some("20:04:05 [INF] access=write"));
}

/// Titles drawn over a dim border keep the normal text colour.
#[test]
fn titles_do_not_take_the_borders_colour() {
    let mut state = two_chains();
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| draw(frame, &mut state)).unwrap();
    let buffer = terminal.backend().buffer();
    let lines: Vec<String> = (0..40)
        .map(|y| (0..120).map(|x| buffer[(x, y)].symbol()).collect())
        .collect();
    for title in [
        "v1.0.0",
        "DASHBOARD",
        "THOUGHTS",
        "AGENT PROMPT",
        "ENDPOINTS",
        "DATA",
        "Agents on it",
    ] {
        let (y, line) = lines
            .iter()
            .enumerate()
            .find(|(_, line)| line.contains(title))
            .unwrap_or_else(|| panic!("{title}"));
        let x = line[..line.find(title).unwrap()].chars().count();
        assert_eq!(buffer[(x as u16, y as u16)].fg, Color::Reset, "{title}");
    }

    // The rule after a title keeps its own colour.
    let (y, line) = lines
        .iter()
        .enumerate()
        .find(|(_, line)| line.contains("Agents on it (2) "))
        .unwrap();
    let after = line[..line.find("(2) ").unwrap()].chars().count() + 4;
    let rule = &buffer[(after as u16, y as u16)];
    assert_eq!(rule.symbol(), "─");
    assert_eq!(rule.fg, Color::DarkGray);
}

/// Thirty thoughts, numbered newest first: more than any screen here fits.
fn many(from: usize, to: usize) -> Vec<ThoughtInfo> {
    (from..to)
        .rev()
        .map(|i| thought("Juniper", "Insight", &format!("note number {i:02}")))
        .collect()
}

/// `Enter` moves into thoughts that do not all fit; the arrows, the paging keys
/// and Home and End scroll them, and `Esc` returns to the chains.
#[test]
fn enter_scrolls_the_thoughts_and_esc_returns() {
    let mut state = state_with(vec![
        chain("atlas", many(0, 30)),
        chain("billing", many(0, 1)),
    ]);
    let shown = screen(&mut state);
    assert!(shown.contains("note number 29"), "{shown}");
    assert!(!shown.contains("note number 00"), "{shown}");
    assert!(shown.contains("Enter scroll thoughts"), "{shown}");

    press(&mut state, KeyCode::Enter);
    assert_eq!(state.focused_pane, FocusedPane::Thoughts);
    press(&mut state, KeyCode::End);
    let shown = screen(&mut state);
    assert!(shown.contains("note number 00"), "{shown}");
    assert!(!shown.contains("note number 29"), "{shown}");
    press(&mut state, KeyCode::Home);
    assert!(screen(&mut state).contains("note number 29"));
    press(&mut state, KeyCode::PageDown);
    assert!(!screen(&mut state).contains("note number 29"));
    press(&mut state, KeyCode::PageUp);
    assert!(screen(&mut state).contains("note number 29"));
    press(&mut state, KeyCode::Down);
    // The arrows move the thoughts, not the chain.
    assert_eq!(state.chain_table_state.selected(), Some(0));

    // Esc leaves the thoughts before it hides a warning.
    state.warn("look at this");
    screen(&mut state);
    press(&mut state, KeyCode::Esc);
    assert_eq!(state.focused_pane, FocusedPane::Main);
    assert_eq!(state.warnings.len(), 1);
    press(&mut state, KeyCode::Down);
    assert_eq!(state.chain_table_state.selected(), Some(1));
    // Another chain starts at its newest, and one thought leaves nothing to
    // scroll.
    let shown = screen(&mut state);
    assert!(shown.contains("note number 00"), "{shown}");
    press(&mut state, KeyCode::Enter);
    assert_eq!(state.focused_pane, FocusedPane::Main);
}

/// The wheel over the thoughts scrolls them without taking the focus, a click
/// takes it, and the line at the top stays there as thoughts arrive.
#[test]
fn the_wheel_scrolls_and_arrivals_keep_the_place() {
    let mut state = state_with(vec![chain("atlas", many(0, 30))]);
    let over = |lines: &[String]| {
        let y = lines
            .iter()
            .position(|line| line.contains("note number 29"))
            .unwrap();
        let x = lines[y][..lines[y].find("note number").unwrap()]
            .chars()
            .count();
        Position::new(x as u16, y as u16)
    };
    let at = over(&rows(&mut state, 160, 52));
    for _ in 0..6 {
        state.wheel(at, true);
    }
    assert_eq!(state.focused_pane, FocusedPane::Main);
    let before = screen(&mut state);
    assert!(!before.contains("note number 29"), "{before}");

    state.chains = vec![chain("atlas", many(0, 33))];
    let after = screen(&mut state);
    let body = |shown: &str| {
        shown
            .lines()
            .filter(|line| line.contains("note number"))
            .collect::<Vec<_>>()
            .join("\n")
            // The scrollbar's thumb moves as the thoughts above grow.
            .replace('█', " ")
    };
    assert_eq!(body(&before), body(&after));

    state.click(at);
    assert_eq!(state.focused_pane, FocusedPane::Thoughts);
}
