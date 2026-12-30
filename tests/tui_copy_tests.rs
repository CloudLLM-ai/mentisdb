//! What the terminal view highlights after a copy, and for how long.
#![cfg(feature = "server")]

use chrono::{DateTime, Utc};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use log::Level;
use mentisdb::tui::{
    draw, AgentInfo, ChainInfo, Endpoint, EnvVar, FocusedPane, LogLine, SkillInfo, Tables, TuiState,
};
use ratatui::{
    backend::TestBackend,
    buffer::Buffer,
    layout::Position,
    style::{Color, Modifier},
    Terminal,
};
use std::time::{Duration, Instant};

const DASHBOARD: &str = "https://127.0.0.1:9475/dashboard";
const PRIMER: &str = "use mentisdb as your memory system";
const MCP: &str = "http://127.0.0.1:9471";
const REST: &str = "http://127.0.0.1:9472";
const UNCONFIRMED: &str = "Not confirmed: paste to check";
const WIDTH: u16 = 120;
const HEIGHT: u16 = 40;
/// The columns of a table row: the screen without the two borders and the
/// scrollbar.
const ROW: usize = WIDTH as usize - 3;

fn chain(key: &str) -> ChainInfo {
    ChainInfo {
        key: key.to_string(),
        thoughts: 12,
        agents: 1,
        storage_bytes: 2048,
        private: false,
        latest: Default::default(),
        unread: false,
    }
}

fn agent(name: &str, status: &str, memories: usize) -> AgentInfo {
    AgentInfo {
        chain_key: "alpha".to_string(),
        name: name.to_string(),
        id: format!("id-of-{name}"),
        status: status.to_string(),
        memories,
        description: format!("{name} does things"),
    }
}

fn skill(name: &str) -> SkillInfo {
    SkillInfo {
        name: name.to_string(),
        status: "active".to_string(),
        versions: 1,
        tags: vec!["ops".to_string()],
        uploaded_by: "juniper".to_string(),
    }
}

fn running() -> TuiState {
    let mut state = TuiState::new("1.0.0");
    state.started = true;
    state.primer_text = PRIMER.to_string();
    state.dashboard_url = Some(DASHBOARD.to_string());
    state.data_dir = "/srv/memory".to_string();
    state.default_chain = "house-rules".to_string();
    state.endpoints = [("MCP", MCP), ("REST", REST)]
        .map(|(name, url)| Endpoint {
            name: name.to_string(),
            url: url.to_string(),
        })
        .to_vec();
    state.env = vec![EnvVar {
        name: "MENTISDB_VERBOSE".to_string(),
        value: Some("true".to_string()),
        default: "false".to_string(),
    }];
    state.chains = vec![chain("alpha"), chain("beta")];
    state.agents = vec![agent("Briar", "active", 5), agent("Ash", "revoked", 9)];
    state.skills = vec![skill("review"), skill("deploy")];
    state
}

fn render(state: &mut TuiState, width: u16, height: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| draw(frame, state)).unwrap();
    terminal.backend().buffer().clone()
}

fn line(buffer: &Buffer, y: u16) -> String {
    (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol())
        .collect()
}

fn find(buffer: &Buffer, text: &str) -> Position {
    (0..buffer.area.height)
        .find_map(|y| {
            let row = line(buffer, y);
            let byte = row.find(text)?;
            Some(Position::new(row[..byte].chars().count() as u16, y))
        })
        .unwrap_or_else(|| panic!("{text:?} is not on screen"))
}

/// The cells drawn reversed, apart from either copy notice.
fn reversed(buffer: &Buffer) -> Vec<Position> {
    (0..buffer.area.height)
        .filter(|&y| {
            let row = line(buffer, y);
            !row.contains(" Copied: ") && !row.contains(UNCONFIRMED)
        })
        .flat_map(|y| (0..buffer.area.width).map(move |x| Position::new(x, y)))
        .filter(|&at| buffer[at].modifier.contains(Modifier::REVERSED))
        .collect()
}

/// Each run of highlighted cells: where it starts and what it says. Every cell
/// of a highlight has to reverse to the same colour.
fn runs(buffer: &Buffer) -> Vec<(Position, String)> {
    let mut runs: Vec<(Position, String)> = Vec::new();
    let mut next = None;
    for at in reversed(buffer) {
        let cell = &buffer[at];
        assert_eq!((cell.fg, cell.bg), (Color::Reset, Color::Reset), "{at}");
        assert!(!cell.modifier.contains(Modifier::DIM), "{at}");
        match runs.last_mut() {
            Some((_, text)) if next == Some(at) => text.push_str(cell.symbol()),
            _ => runs.push((at, cell.symbol().to_string())),
        }
        next = Some(Position::new(at.x + 1, at.y));
    }
    runs
}

fn highlights(state: &mut TuiState) -> Vec<String> {
    runs(&render(state, WIDTH, HEIGHT))
        .into_iter()
        .map(|(_, text)| text)
        .collect()
}

/// The one highlighted row of a table, checked to cover all of it.
fn highlighted_row(state: &mut TuiState) -> String {
    let runs = runs(&render(state, WIDTH, HEIGHT));
    let [(at, text)] = runs.as_slice() else {
        panic!("not one row: {runs:?}");
    };
    assert_eq!((at.x, text.chars().count()), (1, ROW), "{text:?}");
    text.clone()
}

fn press(state: &mut TuiState, code: KeyCode) -> Option<String> {
    state.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn click(state: &mut TuiState, on: &str) -> Option<String> {
    let at = find(&render(state, WIDTH, HEIGHT), on);
    state.click(at)
}

/// Moves the last copy `by` into the past.
fn age(state: &mut TuiState, by: Duration) {
    let (_, at) = state.toast.as_mut().expect("a notice");
    *at = Instant::now().checked_sub(by).expect("an earlier instant");
}

fn logged(millis: i64, message: &str) -> LogLine {
    LogLine {
        at: DateTime::<Utc>::from_timestamp_millis(millis).unwrap(),
        level: Level::Warn,
        target: String::new(),
        message: message.to_string(),
    }
}

/// A click or `a` highlights the address, prompt, endpoint or folder alone.
#[test]
fn a_box_or_tile_highlights_only_what_was_copied() {
    let mut state = running();
    assert!(highlights(&mut state).is_empty());
    for (on, copied) in [
        (DASHBOARD, DASHBOARD),
        (PRIMER, PRIMER),
        ("paste it into", PRIMER),
        ("REST http", REST),
        ("MCP  http", MCP),
        ("Folder", "/srv/memory"),
    ] {
        assert_eq!(click(&mut state, on).as_deref(), Some(copied), "{on}");
        assert_eq!(highlights(&mut state), [copied], "{on}");
    }
    press(&mut state, KeyCode::Char('a'));
    assert_eq!(highlights(&mut state), [PRIMER]);
}

/// `c` highlights what the focused box holds, as a click does.
#[test]
fn c_highlights_what_the_focused_box_holds() {
    let mut state = running();
    render(&mut state, WIDTH, HEIGHT);
    for copied in [PRIMER, MCP, "/srv/memory"] {
        press(&mut state, KeyCode::Tab);
        press(&mut state, KeyCode::Char('c'));
        assert_eq!(highlights(&mut state), [copied]);
    }
}

/// A chain is highlighted across its row of the list, also from the thoughts.
#[test]
fn a_copied_chain_highlights_its_row_of_the_list() {
    for pane in [FocusedPane::Main, FocusedPane::Thoughts] {
        let mut state = running();
        render(&mut state, WIDTH, HEIGHT);
        state.focused_pane = pane;
        assert_eq!(
            press(&mut state, KeyCode::Char('c')).as_deref(),
            Some("alpha")
        );
        let buffer = render(&mut state, WIDTH, HEIGHT);
        let runs = runs(&buffer);
        let [(at, text)] = runs.as_slice() else {
            panic!("not one row: {runs:?}");
        };
        assert!(text.starts_with("› alpha (12)"), "{text:?}");
        // The list ends at its scrollbar column, left of the divider.
        let divider = line(&buffer, at.y).chars().skip(1).position(|c| c == '│');
        assert_eq!(Some(text.chars().count() + 1), divider, "{text:?}");
    }
}

/// An agent, skill or log line is highlighted across its whole row, coloured
/// cells and the gaps between cells included.
#[test]
fn a_copied_agent_skill_or_log_line_highlights_its_whole_row() {
    let mut state = running();
    state.add_log(logged(1_000, "disk is slow"));
    for (tab, copied, shown) in [
        (1, "id-of-Ash", "Ash"),
        (2, "review", "review"),
        (3, "[WRN] disk is slow", "disk is slow"),
    ] {
        state.tab_index = tab;
        if tab == 2 {
            state.skill_table_state.select(Some(1));
        }
        // The first draw of a table selects its first row.
        render(&mut state, WIDTH, HEIGHT);
        let text = press(&mut state, KeyCode::Char('c')).unwrap();
        assert!(text.ends_with(copied), "{text:?}");
        let row = highlighted_row(&mut state);
        assert!(row.contains(shown), "{row:?}");
    }
}

/// The next copy moves the highlight, and a repeated one starts its time again.
#[test]
fn the_highlight_moves_to_the_last_copy_and_restarts() {
    let mut state = running();
    press(&mut state, KeyCode::Char('a'));
    click(&mut state, "REST http");
    assert_eq!(highlights(&mut state), [REST]);
    age(&mut state, Duration::from_secs(2));
    click(&mut state, "REST http");
    age(&mut state, Duration::from_secs(2));
    assert_eq!(highlights(&mut state), [REST]);
}

/// The notice and the highlight stay for three seconds and go together.
#[test]
fn the_highlight_and_the_notice_last_three_seconds() {
    let mut state = running();
    press(&mut state, KeyCode::Char('a'));
    age(&mut state, Duration::from_millis(2_500));
    assert_eq!(highlights(&mut state), [PRIMER]);
    age(&mut state, Duration::from_secs(3));
    assert!(highlights(&mut state).is_empty());
    assert!(state.toast.is_none());
}

/// Esc, or anything else that drops the notice, drops the highlight.
#[test]
fn the_highlight_goes_with_the_notice() {
    let mut state = running();
    press(&mut state, KeyCode::Char('a'));
    press(&mut state, KeyCode::Esc);
    assert!(highlights(&mut state).is_empty());

    press(&mut state, KeyCode::Char('a'));
    assert_eq!(highlights(&mut state), [PRIMER]);
    state.toast = None;
    assert!(highlights(&mut state).is_empty());
    state.toast = Some(("Copied: elsewhere".to_string(), Instant::now()));
    assert!(highlights(&mut state).is_empty());
}

/// A copy with nothing to highlight still ends the highlight before it.
#[test]
fn a_copy_without_a_highlight_ends_the_last_one() {
    let mut state = running();
    press(&mut state, KeyCode::Char('a'));
    press(&mut state, KeyCode::Char('e'));
    click(&mut state, "MENTISDB_VERBOSE");
    assert_eq!(
        press(&mut state, KeyCode::Char('c')).as_deref(),
        Some("MENTISDB_VERBOSE=true")
    );
    press(&mut state, KeyCode::Char('e'));
    assert!(highlights(&mut state).is_empty());
    assert!(state.toast.is_some());
}

/// The environment table marks its own row, so a copy adds only the notice.
#[test]
fn the_environment_table_and_a_while_it_is_open_add_only_the_notice() {
    let mut state = running();
    press(&mut state, KeyCode::Char('e'));
    click(&mut state, "MENTISDB_VERBOSE");
    let before = reversed(&render(&mut state, WIDTH, HEIGHT));
    assert!(!before.is_empty());
    for key in ['c', 'a'] {
        press(&mut state, KeyCode::Char(key));
        let buffer = render(&mut state, WIDTH, HEIGHT);
        assert_eq!(reversed(&buffer), before, "{key}");
        find(&buffer, " Copied: ");
    }
}

/// A newer log line moves the copied one down, and the highlight with it. Two
/// lines of one second with the same text stay apart.
#[test]
fn the_highlight_follows_its_log_line() {
    let mut state = running();
    state.tab_index = 3;
    state.add_log(logged(1_100, "retrying"));
    state.add_log(logged(1_200, "retrying"));
    assert!(highlights(&mut state).is_empty());
    press(&mut state, KeyCode::Char('c'));
    let before = runs(&render(&mut state, WIDTH, HEIGHT));
    assert_eq!(before.len(), 1, "{before:?}");

    state.add_log(logged(2_000, "arrived later"));
    let after = runs(&render(&mut state, WIDTH, HEIGHT));
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(after[0].0.y, before[0].0.y + 1);
    assert!(after[0].1.contains("retrying"), "{after:?}");
}

/// Sorting, searching and new tables leave the highlight on its agent, and draw
/// nothing while it is not on screen.
#[test]
fn the_highlight_follows_its_row() {
    let mut state = running();
    state.tab_index = 1;
    render(&mut state, WIDTH, HEIGHT);
    press(&mut state, KeyCode::Char('c'));
    let top = runs(&render(&mut state, WIDTH, HEIGHT))[0].0.y;

    press(&mut state, KeyCode::Char('S'));
    let sorted = runs(&render(&mut state, WIDTH, HEIGHT));
    assert_eq!(sorted[0].0.y, top + 1);
    assert!(highlighted_row(&mut state).contains("Ash"));

    press(&mut state, KeyCode::Char('/'));
    press(&mut state, KeyCode::Char('B'));
    press(&mut state, KeyCode::Char('r'));
    assert!(highlights(&mut state).is_empty());
    press(&mut state, KeyCode::Backspace);
    press(&mut state, KeyCode::Backspace);
    assert!(highlighted_row(&mut state).contains("Ash"));

    state.tab_index = 2;
    assert!(highlights(&mut state).is_empty());
    state.tab_index = 1;

    let tables = |agents| Tables {
        chains: vec![chain("alpha")],
        agents,
        skills: Vec::new(),
    };
    state.set_tables(tables(vec![
        agent("Aaron", "active", 20),
        agent("Ash", "revoked", 9),
    ]));
    assert!(highlighted_row(&mut state).contains("Ash"));
    state.set_tables(tables(vec![agent("Aaron", "active", 20)]));
    assert!(highlights(&mut state).is_empty());
}

/// A box that a narrow screen drops is not drawn, and is highlighted again when
/// the screen widens. No size panics.
#[test]
fn a_resize_keeps_the_highlight_on_what_was_copied() {
    let mut state = running();
    click(&mut state, "Folder");
    assert!(runs(&render(&mut state, 80, 24)).is_empty());
    for (width, height) in [(1, 1), (10, 5), (40, 10), (200, 60)] {
        render(&mut state, width, height);
    }
    assert_eq!(highlights(&mut state), ["/srv/memory"]);
}

/// Text cut to fit is highlighted where it shows, and copied whole.
#[test]
fn cut_text_is_highlighted_as_far_as_it_shows() {
    let mut state = running();
    let buffer = render(&mut state, 60, HEIGHT);
    assert_eq!(state.click(find(&buffer, "MCP")).as_deref(), Some(MCP));
    let runs = runs(&render(&mut state, 60, HEIGHT));
    let [(_, shown)] = runs.as_slice() else {
        panic!("not one run: {runs:?}");
    };
    let start = shown.strip_suffix('…').expect("a cut mark");
    assert!(MCP.starts_with(start) && start.len() < MCP.len(), "{shown}");
}

/// The colour of the notice that reads `text`, which is drawn reversed.
fn notice_colour(buffer: &Buffer, text: &str) -> Color {
    let cell = &buffer[find(buffer, text)];
    assert!(cell.modifier.contains(Modifier::REVERSED), "{text}");
    cell.fg
}

/// A copy the clipboard did not take says so in yellow, names nothing that was
/// copied and highlights nothing, whether it came from a box, a row or a
/// setting.
#[test]
fn an_unconfirmed_copy_says_so_and_highlights_nothing() {
    type Arrange = fn(&mut TuiState);
    let from: [(&str, char, Arrange); 3] = [
        ("a box", 'a', |_| {}),
        ("a row", 'c', |state| state.tab_index = 1),
        ("a setting", 'c', |state| {
            press(state, KeyCode::Char('e'));
            click(state, "MENTISDB_VERBOSE");
        }),
    ];
    for (what, key, arrange) in from {
        let mut state = running();
        arrange(&mut state);
        render(&mut state, WIDTH, HEIGHT);
        let unmarked = reversed(&render(&mut state, WIDTH, HEIGHT));
        let copied = press(&mut state, KeyCode::Char(key)).expect(what);
        state.copy_unconfirmed();
        let (notice, _) = state.toast.as_ref().expect(what);
        assert_eq!(notice, UNCONFIRMED, "{what}");
        assert!(!notice.contains(&copied), "{what}");
        let buffer = render(&mut state, WIDTH, HEIGHT);
        assert_eq!(reversed(&buffer), unmarked, "{what}");
        assert_eq!(notice_colour(&buffer, UNCONFIRMED), Color::Yellow);
        assert!((0..HEIGHT).all(|y| !line(&buffer, y).contains("Copied")));
    }
}

/// The next copy that is taken is confirmed in green and highlighted.
#[test]
fn the_next_copy_is_confirmed_again() {
    let mut state = running();
    press(&mut state, KeyCode::Char('a'));
    state.copy_unconfirmed();
    press(&mut state, KeyCode::Char('a'));
    let buffer = render(&mut state, WIDTH, HEIGHT);
    assert_eq!(notice_colour(&buffer, "Copied: "), Color::Green);
    assert_eq!(highlights(&mut state), [PRIMER]);
}

/// Esc closes the unconfirmed notice, and so do three seconds.
#[test]
fn the_unconfirmed_notice_closes_as_the_other_does() {
    let mut state = running();
    press(&mut state, KeyCode::Char('a'));
    state.copy_unconfirmed();
    press(&mut state, KeyCode::Esc);
    assert!(state.toast.is_none());

    press(&mut state, KeyCode::Char('a'));
    state.copy_unconfirmed();
    age(&mut state, Duration::from_millis(2_500));
    find(&render(&mut state, WIDTH, HEIGHT), UNCONFIRMED);
    age(&mut state, Duration::from_secs(3));
    render(&mut state, WIDTH, HEIGHT);
    assert!(state.toast.is_none());
}

/// With nothing copied there is no notice to change.
#[test]
fn nothing_is_said_without_a_copy() {
    let mut state = running();
    state.copy_unconfirmed();
    assert!(state.toast.is_none());
}

/// Text dragged over stands out from the highlight of a copy, so that what the
/// drag takes can be seen.
#[test]
fn a_drag_shows_over_the_highlight() {
    let mut state = running();
    click(&mut state, "REST http");
    let before = reversed(&render(&mut state, WIDTH, HEIGHT));
    let start = before[0];
    let end = Position::new(start.x + 3, start.y);
    state.drag_start = Some(start);
    state.drag_current = Some(end);
    let during = reversed(&render(&mut state, WIDTH, HEIGHT));
    let rest: Vec<Position> = before.into_iter().filter(|at| at.x > end.x).collect();
    assert!(!rest.is_empty());
    assert_eq!(during, rest);
}
