//! What a click and the wheel do to the terminal view.

use super::lists::{move_selection, Tab};
use super::{Copied, FocusedPane, Hit, TuiState};
use crossterm::event::{KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};

impl TuiState {
    /// Applies one click, at a cell of the view as last drawn. Returns the
    /// text to put on the clipboard when the click asked for a copy, which the
    /// next draw shows as copied. When the clipboard does not take it, call
    /// [`TuiState::copy_unconfirmed`] before that draw.
    ///
    /// A click closes the list of keys, and does nothing while the view is
    /// starting or a dialog is open.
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
        if self.help {
            self.help = false;
            return None;
        }
        if !self.started || self.dialog_open() {
            return None;
        }
        let hit = self
            .hits
            .iter()
            .find(|(area, _)| area.contains(at))
            .map(|(_, hit)| *hit);
        match hit {
            Some(Hit::Dashboard) => {
                let url = self.dashboard_url.clone()?;
                return Some(self.copy(url, Some(Copied::Dashboard)));
            }
            Some(Hit::Prompt) => {
                self.focused_pane = FocusedPane::Prompt;
                return self.copy_focused();
            }
            Some(Hit::Endpoint(i)) => {
                self.focused_pane = FocusedPane::Endpoints;
                self.endpoint_index = i;
                return self.copy_focused();
            }
            Some(Hit::Data) => {
                self.focused_pane = FocusedPane::Data;
                return self.copy_focused();
            }
            Some(Hit::EnvRow(i)) => {
                self.focused_pane = FocusedPane::Env;
                self.env_table_state.select(Some(i));
            }
            Some(Hit::Key(code)) => {
                return self.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
            }
            Some(Hit::Tab(i)) => {
                self.focused_pane = FocusedPane::Main;
                self.open_tab(i);
            }
            Some(Hit::Heading(column)) => {
                self.focused_pane = FocusedPane::Main;
                self.sort_by(column);
            }
            Some(Hit::Thoughts) => {
                self.focused_pane = FocusedPane::Thoughts;
            }
            Some(Hit::Read) => {
                self.focused_pane = FocusedPane::Main;
                self.request_thoughts();
            }
            Some(Hit::Row(row)) => {
                self.focused_pane = FocusedPane::Main;
                if let Some(tab) = Tab::of(self.tab_index) {
                    self.selection_mut(tab).select(Some(row));
                }
            }
            None if self.main_area.contains(at) => self.focused_pane = FocusedPane::Main,
            None => {}
        }
        None
    }

    /// Moves the selection of whatever is under the wheel by one row, without
    /// taking the focus there.
    pub fn wheel(&mut self, at: Position, down: bool) {
        if self.dialog_open() {
            return;
        }
        let over_env =
            |(area, hit): &(Rect, Hit)| area.contains(at) && matches!(hit, Hit::EnvRow(_));
        if self.thought_pane.holds(at) {
            self.thought_pane.scroll(1, down);
        } else if self.main_area.contains(at) {
            self.move_rows(1, down);
        } else if self.hits.iter().any(over_env) {
            move_selection(&mut self.env_table_state, self.env.len(), 1, down);
        }
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.confirm_quit
            || self.help
            || self.update_dialog.is_some()
            || self.update_success.is_some()
            || self.startup_error.is_some()
    }
}
