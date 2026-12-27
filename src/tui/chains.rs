//! The Chains tab: the list of chains, the agents on the selected one and its
//! latest thoughts. It draws what the background reader left in the view and
//! touches no chain.

use super::data::format_bytes;
use super::lists::Tab;
use super::panel::{
    accent, dim, draw_scrollbar, mark_row, nothing, put, scroll_to_selection, strong,
};
use super::text::{fit, one_line, wrap};
use super::{wall_time, AgentInfo, ChainInfo, Hit, ThoughtInfo, TuiState};
use chrono::{DateTime, FixedOffset, NaiveDateTime, Utc};
use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    Frame,
};

/// A write this recent colours the chain's count.
const FRESH_SECONDS: i64 = 10;

/// Columns of the time before a thought, with the space after it.
const INDENT: u16 = 7;

/// Columns a chain's name keeps in its title.
const NAME_KEPT: usize = 12;

pub(super) fn draw_chains(frame: &mut Frame, state: &mut TuiState, area: Rect) {
    if area.height == 0 {
        return;
    }
    let left = (u32::from(area.width) * 32 / 100).clamp(24, 34) as u16;
    let left = left.min(area.width);
    let height = usize::from(area.height);
    let list_height = if height >= 6 {
        ((height * 46 + 50) / 100).max(3)
    } else {
        height
    };
    for y in area.y..area.bottom() {
        put(
            frame,
            area,
            area.x + left.saturating_sub(1),
            y,
            1,
            Line::styled("│", dim()),
        );
    }
    let list = Rect {
        width: left.saturating_sub(1),
        height: list_height as u16,
        ..area
    };
    draw_list(frame, state, list);

    let Some(chain) = state.selected_chain().cloned() else {
        return;
    };
    let below = Rect {
        y: list.bottom(),
        height: area.height - list.height,
        ..list
    };
    draw_agents(frame, state, &chain, below);
    let right = Rect {
        x: area.x.saturating_add(left + 1),
        width: area.width.saturating_sub(left + 1),
        ..area
    };
    draw_thoughts(frame, state, &chain, right.intersection(area));
}

fn draw_list(frame: &mut Frame, state: &mut TuiState, area: Rect) {
    let room = usize::from(area.height);
    state.page_rows = room;
    let rows = state.visible(Tab::Chains);
    let first = scroll_to_selection(&mut state.chain_table_state, rows.len(), room);
    if rows.is_empty() {
        let line = nothing(state);
        put(frame, area, area.x + 1, area.y, area.width, line);
    }
    let selected = state.chain_table_state.selected();
    let now = Utc::now();
    for (y, (row, &item)) in (area.y..area.bottom()).zip(rows.iter().enumerate().skip(first)) {
        let chosen = selected == Some(row);
        mark_row(frame, state, area, y, row, chosen);
        let chain = &state.chains[item];
        let count = format!("({})", chain.thoughts);
        // The mark, a space before the count and the scrollbar.
        let room = usize::from(area.width).saturating_sub(count.len() + 4);
        let key = fit(&one_line(&chain.key), room);
        let written = chain
            .latest
            .first()
            .is_some_and(|thought| (now - thought.at).num_seconds() < FRESH_SECONDS);
        let count_style = if written {
            Style::new().fg(Color::Green)
        } else {
            dim()
        };
        let key_style = if chosen { strong() } else { Style::new() };
        let line = Line::from(vec![
            Span::styled(key, key_style),
            Span::raw(" "),
            Span::styled(count, count_style),
        ]);
        put(
            frame,
            area,
            area.x + 2,
            y,
            area.width.saturating_sub(3),
            line,
        );
    }
    draw_scrollbar(frame, area, rows.len(), first);
}

/// A rule with a title, then the chain's agents, most memories first.
fn draw_agents(frame: &mut Frame, state: &TuiState, chain: &ChainInfo, area: Rect) {
    if area.height == 0 {
        return;
    }
    let rule = "─".repeat(usize::from(area.width));
    put(
        frame,
        area,
        area.x,
        area.y,
        area.width,
        Line::styled(rule, dim()),
    );
    let title = if chain.private {
        " Agents ".to_string()
    } else {
        format!(" Agents on it ({}) ", chain.agents)
    };
    // A line's style covers its whole cell, so the cell is the title's width
    // and the rule after it stays dim.
    let width = (Line::raw(title.as_str()).width() as u16).min(area.width.saturating_sub(2));
    put(
        frame,
        area,
        area.x + 1,
        area.y,
        width,
        Line::styled(title, strong()),
    );

    let body = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    let note = if chain.private {
        Some("Not shown.")
    } else if chain.unread {
        Some("Enter reads them.")
    } else {
        None
    };
    if let Some(note) = note {
        put(
            frame,
            body,
            body.x + 2,
            body.y,
            body.width,
            Line::styled(note, dim()),
        );
        return;
    }
    let mut agents: Vec<&AgentInfo> = state
        .agents
        .iter()
        .filter(|agent| agent.chain_key == chain.key)
        .collect();
    agents.sort_by(|a, b| b.memories.cmp(&a.memories).then_with(|| a.id.cmp(&b.id)));
    let room = usize::from(body.height);
    let shown = if agents.len() > room {
        room.saturating_sub(1)
    } else {
        agents.len()
    };
    for (y, agent) in (body.y..).zip(&agents[..shown]) {
        let active = agent.status == "active";
        let (value, value_style) = if active {
            (agent.memories.to_string(), dim())
        } else {
            (one_line(&agent.status), Style::new().fg(Color::Red))
        };
        // Two columns before the name, one after it and one after the value.
        let width = Line::raw(value.as_str()).width() as u16;
        let room = body.width.saturating_sub(width + 4);
        let name = fit(&one_line(&agent.name), usize::from(room));
        let name_style = if active { Style::new() } else { dim() };
        put(
            frame,
            body,
            body.x + 2,
            y,
            room,
            Line::styled(name, name_style),
        );
        let x = body.right().saturating_sub(width + 1);
        put(frame, body, x, y, width, Line::styled(value, value_style));
    }
    if shown < agents.len() && room > 0 {
        let more = format!("+{} more", agents.len() - shown);
        let y = body.y + shown as u16;
        put(
            frame,
            body,
            body.x + 2,
            y,
            body.width,
            Line::styled(more, dim()),
        );
    }
}

/// The time of a thought: the hour today, the date before that.
/// Both times are on the clock the view shows.
fn when(at: NaiveDateTime, now: NaiveDateTime) -> String {
    if at.date() == now.date() {
        at.format("%H:%M").to_string()
    } else {
        at.format("%b %d").to_string()
    }
}

fn ago(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    match (now - at).num_seconds() {
        ..60 => "just now".to_string(),
        seconds @ 60..3600 => format!("{}m ago", seconds / 60),
        seconds @ 3600..86400 => format!("{}h ago", seconds / 3600),
        seconds => format!("{}d ago", seconds / 86400),
    }
}

fn noun(thoughts: usize) -> &'static str {
    if thoughts == 1 {
        "thought"
    } else {
        "thoughts"
    }
}

fn kind_colour(kind: &str) -> Color {
    match kind {
        "LessonLearned" => Color::Yellow,
        "Constraint" => Color::Magenta,
        _ => Color::Cyan,
    }
}

/// The chain's name and its totals. A long name is cut before the totals are,
/// and the time of the last write is left out when it does not fit.
fn title(chain: &ChainInfo, width: u16, now: DateTime<Utc>) -> Line<'static> {
    let columns = |text: &str| Line::raw(text).width();
    let count = chain.thoughts;
    let mut totals = if chain.private {
        format!("  {count} public {} · private", noun(count))
    } else {
        let size = format_bytes(chain.storage_bytes);
        format!("  {count} {} · {size}", noun(count))
    };
    let width = usize::from(width);
    let room = width.saturating_sub(columns(&totals)).max(NAME_KEPT);
    let name = fit(&one_line(&chain.key), room.min(width));
    if let Some(thought) = chain.latest.first().filter(|_| !chain.private) {
        let wrote = format!(" · last write {}", ago(thought.at, now));
        if columns(&name) + columns(&totals) + columns(&wrote) <= width {
            totals.push_str(&wrote);
        }
    }
    Line::from(vec![
        Span::styled(name, strong()),
        Span::styled(totals, dim()),
    ])
}

/// The chain's title, then its newest thoughts.
fn draw_thoughts(frame: &mut Frame, state: &mut TuiState, chain: &ChainInfo, area: Rect) {
    let now = Utc::now();
    put(
        frame,
        area,
        area.x,
        area.y,
        area.width,
        title(chain, area.width, now),
    );

    let body = Rect {
        y: area.y.saturating_add(2),
        height: area.height.saturating_sub(2),
        ..area
    }
    .intersection(area);
    let mut say = |y: u16, text: &str, style: Style| {
        put(
            frame,
            body,
            body.x,
            y,
            body.width,
            Line::styled(text.to_string(), style),
        );
    };
    if chain.private {
        say(body.y, "Private chain.", dim());
        say(body.y + 1, "Only its public thought count is shown.", dim());
    } else if chain.unread {
        if state.requested.as_deref() == Some(chain.key.as_str()) {
            say(body.y, "Reading…", dim());
        } else {
            say(body.y, "Enter reads its thoughts.", accent());
            let line = Rect { height: 1, ..body }.intersection(body);
            state.hits.push((line, Hit::Read));
        }
    } else if chain.latest.is_empty() {
        say(body.y, "No thoughts yet.", dim());
    } else {
        draw_latest(frame, &chain.latest, body, state.utc_offset, now);
    }
}

/// As many whole thoughts as fit; the newest is cut if it alone does not.
fn draw_latest(
    frame: &mut Frame,
    thoughts: &[ThoughtInfo],
    area: Rect,
    offset: Option<FixedOffset>,
    now: DateTime<Utc>,
) {
    let today = wall_time(offset, now);
    let width = area.width.saturating_sub(INDENT);
    let gap = u16::from(area.height > 14);
    let mut y = area.y;
    for (i, thought) in thoughts.iter().enumerate() {
        let room = usize::from(area.bottom().saturating_sub(y));
        let mut text = wrap(&one_line(&thought.text), usize::from(width));
        if text.len() + 1 > room {
            if i > 0 || room < 2 {
                return;
            }
            text.truncate(room - 1);
            if let Some(last) = text.last_mut() {
                *last = fit(&format!("{last} …"), usize::from(width));
            }
        }
        let kind = one_line(&thought.kind);
        let head = Line::from(vec![
            Span::styled(
                fit(&one_line(&thought.agent), usize::from(width)),
                strong().fg(Color::Green),
            ),
            Span::raw("  "),
            Span::styled(kind.clone(), Style::new().fg(kind_colour(&kind))),
        ]);
        put(
            frame,
            area,
            area.x,
            y,
            INDENT,
            Line::styled(when(wall_time(offset, thought.at), today), dim()),
        );
        put(frame, area, area.x + INDENT, y, width, head);
        y += 1;
        for line in text {
            put(frame, area, area.x + INDENT, y, width, Line::raw(line));
            y += 1;
        }
        y = y.saturating_add(gap);
    }
}
