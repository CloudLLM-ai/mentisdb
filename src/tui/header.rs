//! The banner and the row of figures under it.

use super::data::format_bytes;
use super::{Copied, Hit, TuiState};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
    Frame,
};

const MENTIS_PART: [&str; 6] = [
    "███╗   ███╗███████╗███╗   ██╗████████╗██╗███████╗",
    "████╗ ████║██╔════╝████╗  ██║╚══██╔══╝██║██╔════╝",
    "██╔████╔██║█████╗  ██╔██╗ ██║   ██║   ██║███████╗",
    "██║╚██╔╝██║██╔══╝  ██║╚██╗██║   ██║   ██║╚════██║",
    "██║ ╚═╝ ██║███████╗██║ ╚████║   ██║   ██║███████║",
    "╚═╝     ╚═╝╚══════╝╚═╝  ╚═══╝   ╚═╝   ╚═╝╚══════╝",
];

/// "DB" in the same letters, led by the gap between the two words.
const DB_PART: [&str; 6] = [
    " ██████╗ ██████╗ ",
    " ██╔══██╗██╔══██╗",
    " ██║  ██║██████╔╝",
    " ██║  ██║██╔══██╗",
    " ██████╔╝██████╔╝",
    " ╚═════╝ ╚═════╝ ",
];

/// Who makes it, on the banner's lower border.
const MAKER: &str = " made by MentisWare · mentisware.com ";

/// Columns the block letters take.
const BANNER_WIDTH: u16 = 66;

/// Rows of the banner, borders included.
pub(super) fn banner_height(area: Rect) -> u16 {
    if area.height >= 31 && area.width >= BANNER_WIDTH + 4 {
        MENTIS_PART.len() as u16 + 2
    } else {
        3
    }
}

pub(super) fn draw_banner(frame: &mut Frame, state: &TuiState, area: Rect) {
    let version = Span::styled(
        format!(" v{} ", state.version),
        Style::new().fg(Color::Reset).add_modifier(Modifier::BOLD),
    );
    let maker = Span::styled(MAKER, Style::new().fg(Color::DarkGray));
    let block = panel(false)
        .title_top(Line::from(version).right_aligned())
        .title_bottom(Line::from(maker).right_aligned());
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let green = Style::new().fg(Color::Green);
    let cyan = Style::new().fg(Color::Cyan);
    let (lines, width): (Vec<Line>, u16) = if area.height > 3 {
        let lines = MENTIS_PART
            .iter()
            .zip(DB_PART)
            .map(|(mentis, db)| {
                Line::from(vec![Span::styled(*mentis, green), Span::styled(db, cyan)])
            })
            .collect();
        (lines, BANNER_WIDTH)
    } else {
        let title = Line::from(vec![
            Span::styled("M E N T I S", green.add_modifier(Modifier::BOLD)),
            Span::raw("   "),
            Span::styled("D B", cyan.add_modifier(Modifier::BOLD)),
        ]);
        (vec![title], 17)
    };
    // The letters are placed as one picture, not centred line by line.
    let left = inner.width.saturating_sub(width) / 2;
    let letters = Rect {
        x: inner.x + left,
        width: inner.width - left,
        ..inner
    };
    frame.render_widget(Paragraph::new(lines), letters);
}

/// The tiles: dashboard address, thoughts, storage and uptime.
pub(super) fn draw_tiles(frame: &mut Frame, state: &mut TuiState, area: Rect) {
    let thoughts: usize = state.chains.iter().map(|chain| chain.thoughts).sum();
    let storage: u64 = state.chains.iter().map(|chain| chain.storage_bytes).sum();
    let up = state.started_at.elapsed().as_secs();
    let dashboard = match &state.dashboard_url {
        Some(url) => url.clone(),
        None if state.started => "off".to_string(),
        None => "starting".to_string(),
    };
    let tiles = [
        ("DASHBOARD", dashboard),
        ("THOUGHTS", grouped(thoughts)),
        ("STORAGE", format_bytes(storage)),
        (
            "UPTIME",
            format!("{:02}:{:02}:{:02}", up / 3600, up / 60 % 60, up % 60),
        ),
    ];
    let areas = Layout::horizontal(tile_widths(&tiles, area.width)).split(area);
    for ((label, value), area) in tiles.into_iter().zip(areas.iter().copied()) {
        let bold = Style::new().fg(Color::Reset).add_modifier(Modifier::BOLD);
        let value = if label == "DASHBOARD" {
            let dot = if state.dashboard_url.is_some() {
                Span::styled("● ", bold.fg(Color::Green))
            } else {
                Span::styled("○ ", Style::new().fg(Color::DarkGray))
            };
            state.hits.push((area, Hit::Dashboard));
            let link = state.highlighted(bold, &Copied::Dashboard);
            Line::from(vec![dot, Span::styled(value, link)])
        } else {
            Line::from(Span::styled(value, bold))
        };
        let block = panel(false).title(Span::styled(format!(" {label} "), bold));
        frame.render_widget(Paragraph::new(value).centered().block(block), area);
    }
}

/// Each tile gets what its title and value need and a share of the spare
/// columns; the dashboard address gets the largest share.
fn tile_widths(tiles: &[(&str, String); 4], total: u16) -> [Constraint; 4] {
    const SHARES: [usize; 4] = [6, 4, 3, 3];
    let needs: Vec<usize> = tiles
        .iter()
        .map(|(label, value)| {
            // The dashboard address follows a two-column status dot.
            let dot = if *label == "DASHBOARD" { 2 } else { 0 };
            (Line::raw(value.as_str()).width() + dot).max(label.len() + 2) + 4
        })
        .collect();
    let Some(spare) = usize::from(total).checked_sub(needs.iter().sum()) else {
        return SHARES.map(|share| Constraint::Fill(share as u16));
    };
    let mut widths = SHARES.map(|share| Constraint::Fill(share as u16));
    for (i, need) in needs.iter().enumerate().take(3) {
        widths[i] = Constraint::Length((need + spare * SHARES[i] / 16) as u16);
    }
    widths[3] = Constraint::Fill(1);
    widths
}

/// A count with a comma between each three digits.
fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A rounded box, yellow when it has the focus.
pub(super) fn panel(focused: bool) -> Block<'static> {
    let border = if focused {
        Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(Color::DarkGray)
    };
    Block::bordered()
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(border)
}
