//! What the terminal view draws and how it answers keys, rendered into a
//! `TestBackend`.
#![cfg(feature = "server")]

use mentisdb::tui::{draw, AgentInfo, TuiState};
use ratatui::{backend::TestBackend, buffer::Buffer, style::Modifier, Terminal};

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
