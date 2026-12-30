//! The main panel: its tabs, the warnings, the tables and the log.

use super::chains::draw_chains;
use super::header::panel;
use super::lists::{LogFilter, Tab};
use super::logger::without_stamp;
use super::text::{fit, fit_end, one_line, plain, wrap};
use super::{wall_time, FocusedPane, Hit, TuiState};
use log::Level;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, TableState},
    Frame,
};

/// Columns the selection mark takes at the left of a row.
const MARK: u16 = 2;

pub(super) fn dim() -> Style {
    Style::new().fg(Color::DarkGray)
}

pub(super) fn strong() -> Style {
    // The colour is set so that bold text over a border does not take its.
    Style::new().fg(Color::Reset).add_modifier(Modifier::BOLD)
}

pub(super) fn accent() -> Style {
    strong().fg(Color::Yellow)
}

/// Draws `span` on the row of `area` that starts at `x`, `width` wide.
pub(super) fn put(frame: &mut Frame, area: Rect, x: u16, y: u16, width: u16, line: Line) {
    let cell = Rect {
        x,
        y,
        width,
        height: 1,
    };
    frame.render_widget(line, cell.intersection(area));
}

pub(super) fn draw_panel(frame: &mut Frame, state: &mut TuiState, area: Rect) {
    let block = panel(matches!(
        state.focused_pane,
        FocusedPane::Main | FocusedPane::Thoughts
    ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    state.main_area = area;
    draw_tabs(frame, state, area);
    let inner = draw_warnings(frame, state, inner);
    match Tab::of(state.tab_index) {
        Some(Tab::Chains) => draw_chains(frame, state, inner),
        Some(Tab::Logs) => draw_log(frame, state, inner),
        Some(tab) => draw_table(frame, state, tab, inner),
        None => {}
    }
}

/// Columns the search takes over the tabs when there is less room beside them.
const SEARCH_ROOM: u16 = 24;

/// The tab titles and the search, on the panel's top border.
fn draw_tabs(frame: &mut Frame, state: &mut TuiState, area: Rect) {
    let right = area.right().saturating_sub(1);
    let mut x = area.x + 1;
    let titles = state.tab_titles.clone();
    for (i, title) in titles.into_iter().enumerate() {
        let label = match Tab::of(i) {
            Some(Tab::Logs) if state.tab_index == i => {
                format!(" {title}{} ", state.log_filter.suffix())
            }
            Some(Tab::Chains) => format!(" {title} ({}) ", state.chains.len()),
            Some(Tab::Agents) => format!(" {title} ({}) ", state.agents.len()),
            Some(Tab::Skills) => format!(" {title} ({}) ", state.skills.len()),
            _ => format!(" {title} "),
        };
        if i > 0 {
            put(frame, area, x, area.y, 1, Line::styled("│", dim()));
            x += 1;
        }
        let width = Line::raw(label.as_str()).width() as u16;
        if x.saturating_add(width) > right {
            break;
        }
        let style = match (state.tab_index == i, state.focused_pane) {
            (true, FocusedPane::Main) => accent(),
            (true, _) => strong(),
            (false, _) => dim(),
        };
        put(frame, area, x, area.y, width, Line::styled(label, style));
        let hit = Rect {
            x,
            y: area.y,
            width,
            height: 1,
        };
        state.hits.push((hit, Hit::Tab(i)));
        x += width;
    }

    let searching = state.typing || !state.query.is_empty();
    let mut room = right.saturating_sub(x + 1);
    let (notes, style) = if searching {
        // What is typed must stay in sight: a long search shows its end, and
        // one with little room beside the tabs covers some of them.
        room = room.max((right.saturating_sub(area.x + 1) / 2).min(SEARCH_ROOM));
        let cursor = if state.typing { "▏" } else { "" };
        let around = Line::raw(cursor).width() + " /  ".len();
        let query = fit_end(
            &plain(&state.query),
            usize::from(room).saturating_sub(around),
        );
        (
            vec![format!(" / {query}{cursor} ")],
            Style::new().fg(Color::Yellow),
        )
    } else {
        let notes = [" ? help  ←→ switch tab ", " ? help "];
        (notes.map(String::from).to_vec(), dim())
    };
    let columns = |note: &String| Line::raw(note.as_str()).width() as u16;
    if let Some(note) = notes.into_iter().find(|note| columns(note) <= room) {
        let width = columns(&note);
        // A tab that is covered cannot be clicked.
        state
            .hits
            .retain(|(hit, _)| hit.y != area.y || hit.right() <= right - width);
        put(
            frame,
            area,
            right - width,
            area.y,
            width,
            Line::styled(note, style),
        );
    }
}

/// What a short warning ends in when it leaves something out.
const MORE: &str = " · details in Logs";

/// The warnings, one line each; the Logs tab shows them whole.
fn draw_warnings(frame: &mut Frame, state: &TuiState, area: Rect) -> Rect {
    let width = usize::from(area.width.saturating_sub(2));
    let whole = Tab::of(state.tab_index) == Some(Tab::Logs);
    let lines: Vec<Line> = state
        .warnings
        .iter()
        .flat_map(|warning| {
            if whole {
                wrap(&format!("! {}", one_line(warning)), width)
            } else {
                vec![short_warning(warning, width)]
            }
        })
        .map(|line| Line::styled(format!(" {line}"), accent()))
        .collect();
    let height = (lines.len() as u16).min(area.height / 2);
    frame.render_widget(Paragraph::new(lines), Rect { height, ..area });
    Rect {
        y: area.y + height,
        height: area.height - height,
        ..area
    }
}

/// The first clause of `warning` on one line of `width` columns, the home
/// folder written `~`.
fn short_warning(warning: &str, width: usize) -> String {
    let mut text = one_line(warning);
    if let Some(home) = std::env::var("HOME").ok().filter(|home| home.len() > 1) {
        text = text.replace(&format!("{home}/"), "~/");
    }
    let end = ["; ", ". ", ", so "]
        .iter()
        .filter_map(|mark| text.find(mark))
        .min();
    let clause = format!("! {}", &text[..end.unwrap_or(text.len())]);
    let columns = |text: &str| Line::raw(text).width();
    if end.is_none() && columns(&clause) <= width {
        return clause;
    }
    format!(
        "{}{MORE}",
        fit(&clause, width.saturating_sub(columns(MORE)))
    )
}

/// Scrolls so that the selection is among the `room` rows shown of `len`,
/// selecting the first row if none is. Returns the first row to show.
pub(super) fn scroll_to_selection(table: &mut TableState, len: usize, room: usize) -> usize {
    if len == 0 {
        table.select(None);
        return 0;
    }
    let at = table.selected().unwrap_or(0).min(len - 1);
    table.select(Some(at));
    let first = table
        .offset()
        .min(at)
        .max((at + 1).saturating_sub(room.max(1)))
        .min(len.saturating_sub(room));
    *table.offset_mut() = first;
    first
}

/// A thumb on the right edge when there are more rows than fit.
pub(super) fn draw_scrollbar(frame: &mut Frame, area: Rect, len: usize, first: usize) {
    let room = usize::from(area.height);
    if room == 0 || len <= room {
        return;
    }
    let size = ((room * room + len / 2) / len).max(1);
    let at = ((room - size) * first + (len - room) / 2) / (len - room);
    let x = area.right().saturating_sub(1);
    for y in (area.y + at as u16..).take(size) {
        put(frame, area, x, y, 1, Line::styled("█", dim()));
    }
}

pub(super) fn nothing(state: &TuiState) -> Line<'static> {
    let text = if state.query.is_empty() {
        "Nothing here yet.".to_string()
    } else {
        format!(
            "Nothing matches \"{}\". Esc clears it.",
            plain(&state.query)
        )
    };
    Line::styled(text, dim())
}

/// The mark and the click target of one row, at `y`.
pub(super) fn mark_row(
    frame: &mut Frame,
    state: &mut TuiState,
    area: Rect,
    y: u16,
    row: usize,
    selected: bool,
) {
    if selected {
        let style = if state.focused_pane == FocusedPane::Main {
            accent()
        } else {
            dim().add_modifier(Modifier::BOLD)
        };
        put(frame, area, area.x, y, MARK, Line::styled("› ", style));
    }
    let hit = Rect {
        y,
        height: 1,
        ..area
    };
    state.hits.push((hit, Hit::Row(row)));
}

fn status_colour(status: &str) -> Color {
    match status {
        "active" => Color::Green,
        "revoked" => Color::Red,
        _ => Color::Yellow,
    }
}

/// The widest a name column grows.
const NAME_LIMIT: usize = 32;

/// The least the last column keeps when names are long.
const REST_KEPT: u16 = 24;

/// The width of each column of `tab` in `room` columns. A name column grows to
/// its longest value, and the column of width zero takes what is left.
fn column_widths(state: &TuiState, tab: Tab, rows: &[usize], room: u16) -> Vec<u16> {
    let columns = tab.columns();
    let fixed: u16 = columns.iter().map(|column| column.width).sum();
    let has_rest = columns.iter().any(|column| column.width == 0);
    let mut spare = room
        .saturating_sub(fixed)
        .saturating_sub(if has_rest { REST_KEPT } else { 0 });
    let mut widths: Vec<u16> = columns
        .iter()
        .enumerate()
        .map(|(i, column)| {
            if !column.grows {
                return column.width;
            }
            let longest = rows
                .iter()
                .map(|&item| Line::raw(one_line(&state.cell(tab, item, i).text)).width())
                .max()
                .unwrap_or(0);
            // One column of space follows the text.
            let wanted = (longest.min(NAME_LIMIT) as u16 + 1).saturating_sub(column.width);
            let added = wanted.min(spare);
            spare -= added;
            column.width + added
        })
        .collect();
    let used: u16 = widths.iter().sum();
    for (width, column) in widths.iter_mut().zip(columns) {
        if column.width == 0 {
            *width = room.saturating_sub(used);
        }
    }
    widths
}

fn draw_table(frame: &mut Frame, state: &mut TuiState, tab: Tab, area: Rect) {
    if area.height == 0 {
        return;
    }
    let columns = tab.columns();
    let rows = state.visible(tab);
    // Where each column starts and how wide it is; the last column is left
    // for the scrollbar.
    let end = area.right().saturating_sub(1);
    let widths = column_widths(state, tab, &rows, end.saturating_sub(area.x + MARK));
    let mut x = area.x + MARK;
    let places: Vec<(u16, u16)> = widths
        .into_iter()
        .map(|width| {
            let place = (x, width.min(end.saturating_sub(x)));
            x = x.saturating_add(width);
            place
        })
        .collect();
    let sort = state.sort_of(tab);
    for (i, (column, &(x, width))) in columns.iter().zip(&places).enumerate() {
        let arrow = match sort {
            Some(sort) if sort.column == i && sort.descending => " ▼",
            Some(sort) if sort.column == i => " ▲",
            _ => "",
        };
        let title = format!("{}{arrow}", column.title);
        // One column is left empty after a cell.
        let cell = width.saturating_sub(1);
        put(frame, area, x, area.y, cell, Line::styled(title, accent()));
        if sort.is_some() {
            let hit = Rect {
                x,
                y: area.y,
                width,
                height: 1,
            };
            state.hits.push((hit, Hit::Heading(i)));
        }
    }

    let body = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    let room = usize::from(body.height);
    state.page_rows = room;
    let first = scroll_to_selection(state.selection_mut(tab), rows.len(), room);
    if rows.is_empty() && room > 0 {
        let line = nothing(state);
        put(frame, body, body.x + MARK, body.y, body.width, line);
    }
    let selected = state.selection_mut(tab).selected();
    for (y, (row, &item)) in (body.y..body.bottom()).zip(rows.iter().enumerate().skip(first)) {
        let chosen = selected == Some(row);
        mark_row(frame, state, body, y, row, chosen);
        for (i, (column, &(x, width))) in columns.iter().zip(&places).enumerate() {
            let value = state.cell(tab, item, i).text;
            let mut style = Style::new();
            if column.title == "STATUS" {
                style = style.fg(status_colour(&value));
            }
            if chosen {
                style = style.add_modifier(Modifier::BOLD);
            }
            let cell = width.saturating_sub(1);
            let text = fit(&one_line(&value), usize::from(cell));
            put(frame, body, x, y, cell, Line::styled(text, style));
        }
        let drawn = Rect {
            y,
            height: 1,
            ..body
        };
        state.highlight_row(frame, tab, item, drawn);
    }
    draw_scrollbar(frame, body, rows.len(), first);
}

fn level_word(level: Level) -> (&'static str, Color) {
    match level {
        Level::Error => ("ERROR", Color::Red),
        Level::Warn => ("WARN", Color::Yellow),
        Level::Info => ("INFO", Color::Green),
        Level::Debug => ("DEBUG", Color::DarkGray),
        Level::Trace => ("TRACE", Color::DarkGray),
    }
}

/// The log, newest first: time of day (UTC), level and message. A module
/// outside mentisdb is named before its message.
fn draw_log(frame: &mut Frame, state: &mut TuiState, area: Rect) {
    let room = usize::from(area.height);
    state.page_rows = room;
    let rows = state.visible(Tab::Logs);
    let first = scroll_to_selection(&mut state.log_state, rows.len(), room);
    if rows.is_empty() && room > 0 {
        let line = match state.log_filter {
            LogFilter::All => nothing(state),
            _ => Line::styled("Nothing at this level. l changes it.", dim()),
        };
        put(frame, area, area.x + MARK, area.y, area.width, line);
    }
    let selected = state.log_state.selected();
    for (y, (row, &item)) in (area.y..area.bottom()).zip(rows.iter().enumerate().skip(first)) {
        let chosen = selected == Some(row);
        mark_row(frame, state, area, y, row, chosen);
        let line = &state.log_lines[item];
        let time = wall_time(state.utc_offset, line.at)
            .format("%H:%M:%S")
            .to_string();
        let (level, colour) = level_word(line.level);
        let message = without_stamp(&line.message);
        let text = if line.target.is_empty() || line.target.starts_with("mentisdb") {
            message.to_string()
        } else {
            format!("{}: {message}", line.target)
        };
        let room = area.width.saturating_sub(MARK + 18);
        let style = if chosen { strong() } else { Style::new() };
        let text = fit(&one_line(&text), usize::from(room));
        put(frame, area, area.x + MARK, y, 8, Line::styled(time, dim()));
        put(
            frame,
            area,
            area.x + MARK + 10,
            y,
            5,
            Line::styled(level, strong().fg(colour)),
        );
        put(
            frame,
            area,
            area.x + MARK + 17,
            y,
            room,
            Line::from(Span::styled(text, style)),
        );
        let drawn = Rect {
            y,
            height: 1,
            ..area
        };
        state.highlight_row(frame, Tab::Logs, item, drawn);
    }
    draw_scrollbar(frame, area, rows.len(), first);
}
