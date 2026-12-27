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

pub(super) fn render_toast(frame: &mut Frame, msg: &str, anchor: Rect) {
    let width = (msg.len() as u16 + 4).min(anchor.width.max(24)).max(24);
    let height = 3u16;
    let x = anchor.x + anchor.width.saturating_sub(width) / 2;
    let y = anchor.y + 1;
    let full = frame.area();
    let area = Rect {
        x: x.min(full.width.saturating_sub(width)),
        y: y.min(full.height.saturating_sub(height)),
        width,
        height,
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Green));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    let paragraph = Paragraph::new(Span::styled(
        msg,
        Style::default()
            .fg(Color::Green)
            .add_modifier(Modifier::BOLD),
    ))
    .alignment(ratatui::layout::Alignment::Center);
    frame.render_widget(paragraph, inner);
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
            "Check the Logs pane for details.  Press q to quit.",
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
        y: full_area.height.saturating_sub(box_height) / 2,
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
