//! The dialogs and the copy notice drawn over the view.

use super::TuiState;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap},
    Frame,
};

pub(super) fn render_startup_overlay(frame: &mut Frame, state: &TuiState, full_area: Rect) {
    let lines = vec![
        Line::from(Span::styled(
            &state.startup_status,
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "Press q to quit during startup.",
            Style::default().add_modifier(Modifier::DIM),
        )),
    ];

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(Color::Yellow))
        .title(" Startup ");

    let box_width = 50u16.min(full_area.width);
    let box_height = lines.len() as u16 + 4;
    let popup = Rect {
        x: full_area.width.saturating_sub(box_width) / 2,
        y: full_area.height.saturating_sub(box_height) / 2,
        width: box_width,
        height: box_height,
    };

    let inner = block.inner(popup);
    frame.render_widget(Clear, popup);
    frame.render_widget(block, popup);

    let inner_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(lines.len() as u16)])
        .split(inner);

    let paragraph = Paragraph::new(lines)
        .alignment(ratatui::layout::Alignment::Center)
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, inner_layout[0]);
}

pub(super) fn render_update_dialog_overlay(frame: &mut Frame, state: &TuiState, full_area: Rect) {
    let Some((ref current, ref latest, ref url)) = state.update_dialog else {
        return;
    };

    let lines = vec![
        Line::from(Span::styled(
            "mentisdb update available",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(format!("Current core version: {current}")),
        Line::from(format!("Latest release tag : {latest}")),
        Line::from(format!("Release page       : {url}")),
        Line::from(""),
        Line::from(Span::styled(
            "Install release and restart now? [y/N]",
            Style::default().add_modifier(Modifier::BOLD),
        )),
    ];

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(Color::Yellow))
        .title(" Update ");

    let box_width = 80u16.min(full_area.width);
    let box_height = (lines.len() + 4) as u16;
    let popup = Rect {
        x: full_area.width.saturating_sub(box_width) / 2,
        y: full_area.height.saturating_sub(box_height) / 2,
        width: box_width,
        height: box_height,
    };

    let inner = block.inner(popup);
    frame.render_widget(Clear, popup);
    frame.render_widget(block, popup);

    let inner_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(lines.len() as u16)])
        .split(inner);

    let paragraph = Paragraph::new(lines)
        .alignment(ratatui::layout::Alignment::Center)
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, inner_layout[0]);
}

pub(super) fn render_update_success_overlay(frame: &mut Frame, state: &TuiState, full_area: Rect) {
    let Some(ref relaunch_cmd) = state.update_success else {
        return;
    };

    let lines = vec![
        Line::from(Span::styled(
            "Update installed successfully",
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "Press r to restart now, or q to quit and relaunch manually:",
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            format!("  {relaunch_cmd}"),
            Style::default().fg(Color::Cyan),
        )),
        Line::from(""),
    ];

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(Color::Green))
        .title(Span::styled(
            " Update Complete ",
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ));

    let box_width = 80u16.min(full_area.width);
    let box_height = (lines.len() + 4) as u16;
    let popup = Rect {
        x: full_area.width.saturating_sub(box_width) / 2,
        y: full_area.height.saturating_sub(box_height) / 2,
        width: box_width,
        height: box_height,
    };

    let inner = block.inner(popup);
    frame.render_widget(Clear, popup);
    frame.render_widget(block, popup);

    let inner_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(lines.len() as u16)])
        .split(inner);

    let paragraph = Paragraph::new(lines)
        .alignment(ratatui::layout::Alignment::Center)
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, inner_layout[0]);
}

pub(super) fn render_quit_overlay(frame: &mut Frame, full_area: Rect) {
    let lines = vec![
        Line::from(Span::styled(
            "Stop mentisdb?",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from("The daemon and all its servers stop."),
        Line::from(Span::styled(
            "[y/N]",
            Style::default().add_modifier(Modifier::BOLD),
        )),
    ];
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(Color::Yellow))
        .title(" Quit ");

    let box_width = 44u16.min(full_area.width);
    let box_height = (lines.len() as u16 + 2).min(full_area.height);
    let popup = Rect {
        x: full_area.width.saturating_sub(box_width) / 2,
        y: full_area.height.saturating_sub(box_height) / 2,
        width: box_width,
        height: box_height,
    };
    let inner = block.inner(popup);
    frame.render_widget(Clear, popup);
    frame.render_widget(block, popup);
    frame.render_widget(
        Paragraph::new(lines).alignment(ratatui::layout::Alignment::Center),
        inner,
    );
}

/// The keys the view takes, and what each does.
const KEYS: [(&str, &str); 14] = [
    ("← →", "switch tab"),
    ("↑ ↓", "move or scroll one line"),
    ("PgUp, PgDn", "move one page"),
    ("Home, End", "first or last row"),
    ("Tab", "next panel"),
    ("Enter", "read or scroll thoughts"),
    ("/", "search this tab"),
    ("s, S", "sort by next column, reverse"),
    ("l", "log level"),
    ("c", "copy what is selected"),
    ("a", "copy the agent prompt"),
    ("e", "show the environment"),
    ("Esc", "close or clear, never stops"),
    ("q", "stop the server, asks first"),
];

pub(super) fn render_help_overlay(frame: &mut Frame, full_area: Rect) {
    let lines: Vec<Line> = KEYS
        .iter()
        .map(|(key, does)| {
            Line::from(vec![
                Span::styled(
                    format!("  {key:<14}"),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::raw(*does),
            ])
        })
        .collect();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(Color::Yellow))
        .title(" Keys ");

    let box_width = 48u16.min(full_area.width);
    let box_height = (lines.len() as u16 + 2).min(full_area.height);
    let popup = Rect {
        x: full_area.width.saturating_sub(box_width) / 2,
        y: full_area.height.saturating_sub(box_height) / 2,
        width: box_width,
        height: box_height,
    };
    let inner = block.inner(popup);
    frame.render_widget(Clear, popup);
    frame.render_widget(block, popup);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// The copy notice, on the last line of `over`.
pub(super) fn render_toast(frame: &mut Frame, msg: &str, colour: Color, over: Rect) {
    if over.height == 0 {
        return;
    }
    let text = format!(" {msg} ");
    let width = (Line::raw(text.as_str()).width() as u16).min(over.width);
    let area = Rect {
        x: over.x + (over.width - width) / 2,
        y: over.bottom() - 1,
        width,
        height: 1,
    };
    let style = Style::new()
        .fg(colour)
        .add_modifier(Modifier::REVERSED | Modifier::BOLD);
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(Span::styled(text, style)), area);
}

pub(super) fn render_crash_overlay(frame: &mut Frame, err: &str, full_area: Rect) {
    let lines = vec![
        Line::from(Span::styled(
            "mentisdb startup failed",
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(err, Style::default().fg(Color::Red))),
        Line::from(""),
        Line::from(Span::styled(
            "Check the Logs tab for details.  Press q to quit.",
            Style::default().add_modifier(Modifier::DIM),
        )),
    ];

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(Color::Red))
        .title(Span::styled(
            " Startup Error ",
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        ));

    let box_width = 72u16.min(full_area.width);
    let box_height = (lines.len() as u16 + 4).min(full_area.height);
    let popup = Rect {
        x: full_area.width.saturating_sub(box_width) / 2,
        // At the foot, so the newest log lines above it can be read.
        y: full_area.bottom().saturating_sub(box_height),
        width: box_width,
        height: box_height,
    };

    let inner = block.inner(popup);
    frame.render_widget(Clear, popup);
    frame.render_widget(block, popup);

    let paragraph = Paragraph::new(lines)
        .alignment(ratatui::layout::Alignment::Center)
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, inner);
}
