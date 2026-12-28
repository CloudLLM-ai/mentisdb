//! The newest thoughts of the selected chain: laid out in lines, and scrolled.

use super::panel::{draw_scrollbar, put, strong};
use super::text::{fit, one_line, wrap};
use super::{wall_time, FocusedPane, Hit, ThoughtInfo, TuiState};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, Utc};
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    Frame,
};
use std::sync::Arc;

/// Columns of the time before a thought, with the space after it.
const INDENT: u16 = 7;

/// Where the thoughts are scrolled to.
#[derive(Default)]
pub(super) struct ThoughtPane {
    /// The chain the position belongs to.
    chain: String,
    /// The first line shown.
    first: usize,
    /// The lines as last laid out.
    laid: Option<Laid>,
    /// Where they were last drawn, and the last line that could be first
    /// there: zero when everything fits.
    area: Rect,
    last: usize,
}

/// Thoughts broken into lines, kept until they or the pane change.
struct Laid {
    thoughts: Arc<[ThoughtInfo]>,
    width: u16,
    gap: bool,
    offset: Option<FixedOffset>,
    today: NaiveDate,
    lines: Vec<Line<'static>>,
    /// The first line of each thought.
    starts: Vec<usize>,
}

impl Laid {
    fn new(
        thoughts: Arc<[ThoughtInfo]>,
        width: u16,
        gap: bool,
        offset: Option<FixedOffset>,
        now: DateTime<Utc>,
    ) -> Self {
        let today = wall_time(offset, now);
        let room = usize::from(width.saturating_sub(INDENT));
        let mut lines = Vec::new();
        let mut starts = Vec::with_capacity(thoughts.len());
        for thought in thoughts.iter() {
            if gap && !lines.is_empty() {
                lines.push(Line::default());
            }
            starts.push(lines.len());
            let kind = one_line(&thought.kind);
            lines.push(Line::from(vec![
                Span::styled(
                    format!(
                        "{:<indent$}",
                        when(wall_time(offset, thought.at), today),
                        indent = usize::from(INDENT)
                    ),
                    Style::new().add_modifier(Modifier::DIM),
                ),
                Span::styled(
                    fit(&one_line(&thought.agent), room),
                    strong().fg(Color::Green),
                ),
                Span::raw("  "),
                Span::styled(kind.clone(), Style::new().fg(kind_colour(&kind))),
            ]));
            for text in wrap(&one_line(&thought.text), room) {
                let indent = usize::from(INDENT);
                lines.push(Line::raw(format!("{:indent$}{text}", "")));
            }
        }
        Self {
            thoughts,
            width,
            gap,
            offset,
            today: today.date(),
            lines,
            starts,
        }
    }

    /// The thought that holds `line`, and how far into it the line is.
    fn place(&self, line: usize) -> (usize, usize) {
        let thought = self.starts.partition_point(|&start| start <= line);
        let thought = thought.saturating_sub(1);
        (
            thought,
            line - self.starts.get(thought).copied().unwrap_or(0),
        )
    }
}

impl ThoughtPane {
    /// Forgets where the thoughts were drawn, before a new frame.
    pub(super) fn hide(&mut self) {
        self.area = Rect::default();
        self.last = 0;
    }

    /// The thoughts did not all fit when last drawn.
    pub(super) fn scrolls(&self) -> bool {
        self.last > 0
    }

    pub(super) fn holds(&self, at: ratatui::layout::Position) -> bool {
        self.area.contains(at)
    }

    /// Moves `lines` down or up, as far as the ends.
    pub(super) fn scroll(&mut self, lines: usize, down: bool) {
        self.first = if down {
            self.first.saturating_add(lines).min(self.last)
        } else {
            self.first.saturating_sub(lines)
        };
    }

    /// The lines that fit when last drawn.
    pub(super) fn page(&self) -> usize {
        usize::from(self.area.height).max(1)
    }

    /// Lays `thoughts` out for `area`. The newest stay in view while they are;
    /// otherwise the line at the top stays there as thoughts arrive or the
    /// pane changes size.
    fn lay_out(
        &mut self,
        chain: &str,
        thoughts: &Arc<[ThoughtInfo]>,
        area: Rect,
        offset: Option<FixedOffset>,
        now: DateTime<Utc>,
    ) {
        if self.chain != chain {
            self.chain = chain.to_string();
            self.first = 0;
            self.laid = None;
        }
        // The scrollbar takes a column.
        let width = area.width.saturating_sub(1);
        let gap = area.height > 14;
        let today = wall_time(offset, now).date();
        let current = self.laid.as_ref().is_some_and(|laid| {
            Arc::ptr_eq(&laid.thoughts, thoughts)
                && (laid.width, laid.gap, laid.offset, laid.today) == (width, gap, offset, today)
        });
        if !current {
            let laid = Laid::new(Arc::clone(thoughts), width, gap, offset, now);
            if let Some(before) = self.laid.take().filter(|_| self.first > 0) {
                let (thought, into) = before.place(self.first);
                let top = before.thoughts.get(thought);
                self.first = top
                    .and_then(|top| laid.thoughts.iter().position(|thought| thought == top))
                    .map_or(usize::MAX, |found| laid.starts[found] + into);
            }
            self.laid = Some(laid);
        }
        let len = self.laid.as_ref().map_or(0, |laid| laid.lines.len());
        self.area = area;
        self.last = len.saturating_sub(usize::from(area.height));
        self.first = self.first.min(self.last);
    }
}

/// Draws the thoughts of `chain` into `area`, from where they are scrolled to.
pub(super) fn draw_latest(
    frame: &mut Frame,
    state: &mut TuiState,
    chain: &str,
    thoughts: &Arc<[ThoughtInfo]>,
    area: Rect,
) {
    if area.is_empty() {
        return;
    }
    let offset = state.utc_offset;
    let pane = &mut state.thought_pane;
    pane.lay_out(chain, thoughts, area, offset, Utc::now());
    let Some(laid) = &pane.laid else {
        return;
    };
    for (y, line) in (area.y..area.bottom()).zip(laid.lines.iter().skip(pane.first)) {
        put(
            frame,
            area,
            area.x,
            y,
            area.width.saturating_sub(1),
            line.clone(),
        );
    }
    draw_scrollbar(frame, area, laid.lines.len(), pane.first);
    if pane.scrolls() {
        state.hits.push((area, Hit::Thoughts));
    }
}

impl TuiState {
    /// Moves the focus to the thoughts, when there are more than fit.
    pub(super) fn focus_thoughts(&mut self) {
        if self.thought_pane.scrolls() {
            self.focused_pane = FocusedPane::Thoughts;
        }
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

fn kind_colour(kind: &str) -> Color {
    match kind {
        "LessonLearned" => Color::Yellow,
        "Constraint" => Color::Magenta,
        _ => Color::Cyan,
    }
}
