//! What a click and the wheel do to the terminal view.

use super::{FocusedPane, Hit, TuiState};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};

impl TuiState {
    /// Applies one click, at a cell of the view as last drawn. Returns the
    /// text to put on the clipboard when the click asked for a copy.
    ///
    /// A click does nothing while the view is starting or a dialog is open.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::tui::TuiState;
    /// use ratatui::layout::Position;
    ///
    /// let mut state = TuiState::new("1.0.0");
    /// assert_eq!(state.click(Position::new(0, 0)), None);
    /// ```
    pub fn click(&mut self, at: Position) -> Option<String> {
        if !self.started || self.dialog_open() {
            return None;
        }
        let hit = self
            .hits
            .iter()
            .find(|(area, _)| area.contains(at))
            .map(|(_, hit)| *hit);
        match hit {
            Some(Hit::Dashboard) => return self.dashboard_url.clone(),
            Some(Hit::Prompt) => {
                self.focused_pane = FocusedPane::Prompt;
                return self.selected_item_text();
            }
            Some(Hit::Endpoint(i)) => {
                self.focused_pane = FocusedPane::Endpoints;
                self.endpoint_index = i;
                return self.selected_item_text();
            }
            Some(Hit::Data) => {
                self.focused_pane = FocusedPane::Data;
                return self.selected_item_text();
            }
            Some(Hit::EnvRow(i)) => {
                self.focused_pane = FocusedPane::Env;
                self.env_table_state.select(Some(i));
            }
            Some(Hit::Key(code)) => {
                return self.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
            }
            None => self.click_main_panel(at),
        }
        None
    }

    fn click_main_panel(&mut self, at: Position) {
        if self.last_logs_area.contains(at) {
            self.focused_pane = FocusedPane::Logs;
        } else if self.last_tables_area.contains(at) {
            self.focused_pane = FocusedPane::Tables;
            if self.last_tabs_area.contains(at) {
                if let Some(tab) = tab_at(&self.tab_titles, self.last_tabs_area, at.x) {
                    self.tab_index = tab;
                }
            }
        }
    }

    /// Scrolls whatever is under the wheel.
    pub fn wheel(&mut self, at: Position, down: bool) {
        let code = if down { KeyCode::Down } else { KeyCode::Up };
        let pane = if self.last_logs_area.contains(at) {
            FocusedPane::Logs
        } else if self.last_tables_area.contains(at) {
            FocusedPane::Tables
        } else if self
            .hits
            .iter()
            .any(|(area, hit)| area.contains(at) && matches!(hit, Hit::EnvRow(_)))
        {
            FocusedPane::Env
        } else {
            return;
        };
        if self.dialog_open() {
            return;
        }
        // The wheel moves what it is over without taking the focus there.
        let focus = std::mem::replace(&mut self.focused_pane, pane);
        self.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        self.focused_pane = focus;
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.confirm_quit
            || self.update_dialog.is_some()
            || self.update_success.is_some()
            || self.startup_error.is_some()
    }
}

/// The tab whose title covers column `x` of the tab bar.
fn tab_at(titles: &[&str], tabs: Rect, x: u16) -> Option<usize> {
    let mut left = tabs.x + 1;
    for (i, title) in titles.iter().enumerate() {
        let width = title.len() as u16 + 2;
        if x >= left && x < left + width {
            return Some(i);
        }
        left += width + 1;
    }
    None
}
