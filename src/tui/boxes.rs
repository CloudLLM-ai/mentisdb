//! The boxes under the main panel, the environment table that takes their
//! place, and the line of key hints.

use super::header::panel;
use super::lists::Tab;
use super::text::{fit, home_relative, plain};
use super::{Copied, FocusedPane, Hit, TuiState, HIGHLIGHT_STYLE};
use crossterm::event::KeyCode;
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Cell, Padding, Paragraph, Row, Table},
    Frame,
};

/// The width from which the data folder has a box of its own.
pub(super) const DATA_BOX_FROM: u16 = 110;

/// Rows the boxes, or the environment table, take.
pub(super) fn boxes_height(state: &TuiState, screen: Rect) -> u16 {
    if state.show_env {
        if screen.height >= 31 {
            10
        } else {
            6
        }
    } else {
        state.endpoints.len().max(2) as u16 + 2
    }
}

fn secondary() -> Style {
    Style::new().fg(Color::DarkGray)
}

fn strong() -> Style {
    // The colour is set so that bold text over a border does not take its.
    Style::new().fg(Color::Reset).add_modifier(Modifier::BOLD)
}

fn titled(state: &TuiState, pane: FocusedPane, title: &'static str) -> Block<'static> {
    let focused = state.focused_pane == pane;
    let style = if focused {
        strong().fg(Color::Yellow)
    } else {
        strong()
    };
    panel(focused).title(Span::styled(format!(" {title} "), style))
}

/// The agent prompt, the endpoints and, where there is room, the data folder.
pub(super) fn draw_boxes(frame: &mut Frame, state: &mut TuiState, area: Rect) {
    let three = area.width >= DATA_BOX_FROM;
    let prompt_width = if three { 42 } else { 40 };
    let rest = area.width.saturating_sub(prompt_width);
    let [prompt, endpoints, data] = Layout::horizontal([
        Constraint::Length(prompt_width),
        Constraint::Length(if three { rest / 2 } else { rest }),
        Constraint::Fill(1),
    ])
    .areas(area);

    let lines = vec![
        Line::from(vec![
            Span::raw(" "),
            Span::styled(
                plain(&state.primer_text),
                state.highlighted(strong(), &Copied::Prompt),
            ),
        ]),
        Line::from(Span::styled(
            " paste it into your agent · a copies",
            secondary(),
        )),
    ];
    let block = titled(state, FocusedPane::Prompt, "AGENT PROMPT");
    frame.render_widget(Paragraph::new(lines).block(block), prompt);
    state.hits.push((prompt, Hit::Prompt));

    let block = titled(state, FocusedPane::Endpoints, "ENDPOINTS");
    let inner = block.inner(endpoints);
    frame.render_widget(block, endpoints);
    let selected = state.focused_pane == FocusedPane::Endpoints;
    for (i, (endpoint, y)) in state
        .endpoints
        .iter()
        .zip(inner.top()..inner.bottom())
        .enumerate()
    {
        let mark = if selected && i == state.endpoint_index {
            "›"
        } else {
            " "
        };
        let line = Line::from(vec![
            Span::styled(mark, strong().fg(Color::Yellow)),
            Span::styled(format!(" {:<5}", endpoint.name), secondary()),
            Span::styled(
                fit(
                    &plain(&endpoint.url),
                    usize::from(inner.width.saturating_sub(7)),
                ),
                state.highlighted(strong(), &Copied::Endpoint(i)),
            ),
        ]);
        let row = Rect {
            y,
            height: 1,
            ..inner
        };
        frame.render_widget(line, row);
        state.hits.push((row, Hit::Endpoint(i)));
    }

    if three {
        let room = usize::from(data.width.saturating_sub(12));
        let folder = fit(&plain(&home_relative(&state.data_dir)), room);
        let lines = vec![
            Line::from(vec![
                Span::styled(" Folder   ", secondary()),
                Span::styled(folder, state.highlighted(strong(), &Copied::DataFolder)),
            ]),
            Line::from(vec![
                Span::styled(" Default  ", secondary()),
                Span::styled(fit(&plain(&state.default_chain), room), strong()),
            ]),
        ];
        let block = titled(state, FocusedPane::Data, "DATA");
        frame.render_widget(Paragraph::new(lines).block(block), data);
        state.hits.push((data, Hit::Data));
    }
}

/// The settings the daemon reads from its environment. It cannot change them.
pub(super) fn draw_env(frame: &mut Frame, state: &mut TuiState, area: Rect) {
    // The names have a fixed column; the value and the default share the rest.
    const NAMES: u16 = 30;
    let rest = area.width.saturating_sub(NAMES + 5);
    let values = (rest / 2).max(20.min(rest));
    let defaults = rest - values;
    let fitted = |text: &str, width: u16| fit(&plain(text), usize::from(width));

    let header = Row::new(["VARIABLE", "VALUE", "DEFAULT"]).style(strong().fg(Color::Yellow));
    let rows = state.env.iter().map(|var| {
        let (name, value) = match &var.value {
            Some(value) => (
                Cell::from(Span::styled(var.name.as_str(), strong())),
                Span::styled(fitted(value, values), Style::new().fg(Color::Cyan)),
            ),
            None => (
                Cell::from(var.name.as_str()),
                Span::styled("(default)", secondary()),
            ),
        };
        let default = Span::styled(fitted(&var.default, defaults), secondary());
        Row::new([name, Cell::from(value), Cell::from(default)])
    });
    let widths = [
        Constraint::Length(NAMES),
        Constraint::Length(values),
        Constraint::Fill(1),
    ];
    let block = titled(state, FocusedPane::Env, "Environment").padding(Padding::left(1));
    let body = block.inner(area);
    let mut table = Table::new(rows, widths).header(header).block(block);
    if state.focused_pane == FocusedPane::Env {
        table = table.row_highlight_style(HIGHLIGHT_STYLE);
    }
    frame.render_stateful_widget(table, area, &mut state.env_table_state);
    let first = state.env_table_state.offset();
    for (y, i) in (body.top().saturating_add(1)..body.bottom()).zip(first..state.env.len()) {
        let row = Rect {
            y,
            height: 1,
            ..body
        };
        state.hits.push((row, Hit::EnvRow(i)));
    }
}

/// The keys that do something here. A hint that does not fit is left out whole.
pub(super) fn draw_hints(frame: &mut Frame, state: &mut TuiState, area: Rect) {
    let mut hints: Vec<(&str, &str, Option<KeyCode>)> = Vec::new();
    // While the thoughts are scrolled, Esc leaves them first.
    if !state.warnings.is_empty() && state.focused_pane != FocusedPane::Thoughts {
        hints.push(("Esc", "hide warnings", Some(KeyCode::Esc)));
    }
    match state.focused_pane {
        FocusedPane::Main => {
            match Tab::of(state.tab_index) {
                Some(Tab::Logs) => hints.extend([
                    ("↑↓", "scroll", None),
                    ("l", "level", Some(KeyCode::Char('l'))),
                ]),
                Some(Tab::Agents | Tab::Skills) => hints.extend([
                    ("↑↓", "select row", None),
                    ("s", "sort", Some(KeyCode::Char('s'))),
                ]),
                Some(Tab::Chains) | None => {
                    hints.push(("↑↓", "chain", None));
                    if state.selected_chain().is_some_and(|chain| chain.unread) {
                        hints.push(("Enter", "read", Some(KeyCode::Enter)));
                    } else if state.thought_pane.scrolls() {
                        hints.push(("Enter", "scroll thoughts", Some(KeyCode::Enter)));
                    }
                }
            }
            hints.extend([
                ("←→", "tab", None),
                ("/", "search", Some(KeyCode::Char('/'))),
            ]);
        }
        FocusedPane::Endpoints | FocusedPane::Env => hints.push(("↑↓", "select", None)),
        FocusedPane::Thoughts => {
            hints.extend([("↑↓", "scroll", None), ("Esc", "back", Some(KeyCode::Esc))])
        }
        FocusedPane::Prompt | FocusedPane::Data => {}
    }
    let env = if state.show_env { "hide env" } else { "env" };
    hints.extend([
        ("c", "copy", Some(KeyCode::Char('c'))),
        ("Tab", "next pane", Some(KeyCode::Tab)),
        ("e", env, Some(KeyCode::Char('e'))),
        ("q", "quit", Some(KeyCode::Char('q'))),
        ("a", "agent prompt", Some(KeyCode::Char('a'))),
    ]);
    if state.typing {
        // The keys go into the search.
        hints = vec![
            ("Enter", "keep", Some(KeyCode::Enter)),
            ("Esc", "clear", Some(KeyCode::Esc)),
        ];
    }

    let mut x = area.x;
    for (key, what, code) in hints {
        let gap = if x == area.x { "" } else { "  ·  " };
        let width = Line::raw(format!("{gap}{key} {what}")).width() as u16;
        if x.saturating_add(width) > area.right() {
            break;
        }
        let line = Line::from(vec![
            Span::styled(gap, secondary()),
            Span::raw(key),
            Span::styled(format!(" {what}"), secondary()),
        ]);
        frame.render_widget(line, Rect { x, width, ..area });
        if let Some(code) = code {
            let gap = Line::raw(gap).width() as u16;
            let hint = Rect {
                x: x + gap,
                width: width - gap,
                ..area
            };
            state.hits.push((hint, Hit::Key(code)));
        }
        x += width;
    }
}
