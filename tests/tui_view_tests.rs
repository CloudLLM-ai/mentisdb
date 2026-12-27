//! What the terminal view draws and how it answers keys, rendered into a
//! `TestBackend`.
#![cfg(feature = "server")]

use mentisdb::tui::{draw, TuiState};
use ratatui::{backend::TestBackend, buffer::Buffer, Terminal};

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
