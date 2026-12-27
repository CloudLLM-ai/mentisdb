//! What each key press does to the terminal view.

use super::{FocusedPane, Hit, TuiState};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::TableState;

/// Moves a selection by `rows`, stopping at the ends.
fn move_selection(table: &mut TableState, len: usize, rows: usize, forward: bool) {
    if len == 0 {
        return;
    }
    let to = match table.selected() {
        None => 0,
        Some(at) if forward => at.saturating_add(rows),
        Some(at) => at.saturating_sub(rows),
    };
    table.select(Some(to.min(len - 1)));
}

impl TuiState {
    /// Applies one key press to the view.
    ///
    /// Ctrl+C stops the view at once. Otherwise an open dialog takes every key
    /// until it is answered. `q` asks before
    /// stopping the daemon, and Esc only closes things. Returns the text to put
    /// on the clipboard when the key asked for a copy.
    ///
    /// # Examples
    ///
    /// ```
    /// use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    /// use mentisdb::tui::{FocusedPane, TuiState};
    ///
    /// let mut state = TuiState::new("1.0.0");
    /// state.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    /// assert_eq!(state.focused_pane, FocusedPane::Logs);
    /// ```
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<String> {
        // Raw mode delivers Ctrl+C as a key, not as a signal.
        let interrupt = key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'));
        if interrupt {
            self.quit();
        } else if self.update_dialog.is_some() {
            self.answer_update_dialog(key.code);
        } else if self.update_success.is_some() {
            self.answer_update_success(key.code);
        } else if self.confirm_quit {
            self.answer_quit(key.code);
        } else {
            return self.handle_view_key(key.code);
        }
        None
    }

    /// Ends the view. A startup thread waiting on an update dialog is released
    /// without an answer.
    pub(super) fn quit(&mut self) {
        self.should_quit = true;
        self.update_response_tx = None;
        self.update_success_tx = None;
    }

    fn answer_update_dialog(&mut self, code: KeyCode) {
        let install = match code {
            KeyCode::Char('y') | KeyCode::Char('Y') => true,
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Enter | KeyCode::Esc => false,
            _ => return,
        };
        if let Some(tx) = self.update_response_tx.take() {
            let _ = tx.send(install);
        }
        self.update_dialog = None;
    }

    fn answer_update_success(&mut self, code: KeyCode) {
        let restart = match code {
            KeyCode::Char('r') | KeyCode::Char('R') => true,
            KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => false,
            _ => return,
        };
        if let Some(tx) = self.update_success_tx.take() {
            let _ = tx.send(restart);
        }
        self.update_success = None;
        self.should_quit = true;
    }

    fn answer_quit(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('y') | KeyCode::Char('Y') => self.should_quit = true,
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Enter | KeyCode::Esc => {
                self.confirm_quit = false;
            }
            _ => {}
        }
    }

    fn handle_view_key(&mut self, code: KeyCode) -> Option<String> {
        match code {
            // After a failed startup there is no daemon to keep running.
            KeyCode::Char('q') if self.startup_error.is_some() => self.should_quit = true,
            KeyCode::Char('q') => self.confirm_quit = true,
            KeyCode::Esc => self.close(),
            KeyCode::Char('c') | KeyCode::Char('C') => return self.selected_item_text(),
            KeyCode::Char('a') => {
                return (!self.primer_text.is_empty()).then(|| self.primer_text.clone())
            }
            KeyCode::Char('e') => self.toggle_env(),
            KeyCode::Tab => self.move_focus(1),
            KeyCode::BackTab => self.move_focus(-1),
            KeyCode::Up => self.step(false),
            KeyCode::Down => self.step(true),
            KeyCode::Left if self.focused_pane == FocusedPane::Tables => {
                let len = self.tab_titles.len();
                self.tab_index = (self.tab_index + len - 1) % len;
            }
            KeyCode::Right if self.focused_pane == FocusedPane::Tables => {
                self.tab_index = (self.tab_index + 1) % self.tab_titles.len();
            }
            KeyCode::PageUp => self.page(false),
            KeyCode::PageDown => self.page(true),
            _ => {}
        }
        None
    }

    /// Esc closes one thing: the warnings, then the environment table, and
    /// otherwise returns the focus to the main panel. It never stops the daemon.
    fn close(&mut self) {
        self.toast = None;
        if !self.warnings.is_empty() {
            self.warnings.clear();
        } else if self.show_env {
            self.toggle_env();
        } else {
            self.focused_pane = FocusedPane::Tables;
        }
    }

    fn toggle_env(&mut self) {
        self.show_env = !self.show_env;
        if !matches!(self.focused_pane, FocusedPane::Tables | FocusedPane::Logs) {
            self.focused_pane = FocusedPane::Tables;
        }
    }

    /// Moves the focus `by` panes among those on screen.
    fn move_focus(&mut self, by: isize) {
        let mut panes = vec![FocusedPane::Tables, FocusedPane::Logs];
        if self.show_env {
            panes.push(FocusedPane::Env);
        } else {
            panes.extend([FocusedPane::Prompt, FocusedPane::Endpoints]);
            if self.data_box_drawn {
                panes.push(FocusedPane::Data);
            }
        }
        let at = panes.iter().position(|pane| *pane == self.focused_pane);
        let at = at.map_or(0, |at| at as isize + by);
        self.focused_pane = panes[at.rem_euclid(panes.len() as isize) as usize];
    }

    /// Moves the focused pane by one row.
    fn step(&mut self, forward: bool) {
        match self.focused_pane {
            FocusedPane::Tables if forward => self.select_row_next(),
            FocusedPane::Tables => self.select_row_prev(),
            FocusedPane::Logs if forward => self.scroll_logs_down(),
            FocusedPane::Logs => self.scroll_logs_up(),
            FocusedPane::Endpoints => {
                let last = self.endpoints.len().saturating_sub(1);
                self.endpoint_index = if forward {
                    (self.endpoint_index + 1).min(last)
                } else {
                    self.endpoint_index.saturating_sub(1)
                };
            }
            FocusedPane::Env => {
                move_selection(&mut self.env_table_state, self.env.len(), 1, forward)
            }
            FocusedPane::Prompt | FocusedPane::Data => {}
        }
    }

    /// Moves the focused pane by one page of what it showed when last drawn.
    fn page(&mut self, forward: bool) {
        match self.focused_pane {
            // The tab bar, the table's borders and its column headings.
            FocusedPane::Tables => {
                let rows = usize::from(self.last_tables_area.height.saturating_sub(6)).max(1);
                self.page_selection(rows, forward);
            }
            FocusedPane::Logs => {
                let rows = usize::from(self.last_logs_area.height.saturating_sub(2)).max(1);
                for _ in 0..rows {
                    self.step(forward);
                }
            }
            FocusedPane::Env => {
                let shown = self
                    .hits
                    .iter()
                    .filter(|(_, hit)| matches!(hit, Hit::EnvRow(_)))
                    .count();
                move_selection(
                    &mut self.env_table_state,
                    self.env.len(),
                    shown.max(1),
                    forward,
                );
            }
            FocusedPane::Endpoints | FocusedPane::Prompt | FocusedPane::Data => {}
        }
    }

    /// Moves the selection of the active table by `rows`, stopping at the ends.
    fn page_selection(&mut self, rows: usize, forward: bool) {
        let (table, len) = match self.tab_index {
            0 => (&mut self.chain_table_state, self.chains.len()),
            1 => (&mut self.agent_table_state, self.agents.len()),
            2 => (&mut self.skill_table_state, self.skills.len()),
            _ => return,
        };
        move_selection(table, len, rows, forward);
    }

    /// Selects the previous row of the table on the active tab.
    pub(super) fn select_row_prev(&mut self) {
        match self.tab_index {
            0 => self.select_chain_prev(),
            1 => self.select_agent_prev(),
            2 => self.select_skill_prev(),
            _ => {}
        }
    }

    /// Selects the next row of the table on the active tab.
    pub(super) fn select_row_next(&mut self) {
        match self.tab_index {
            0 => self.select_chain_next(),
            1 => self.select_agent_next(),
            2 => self.select_skill_next(),
            _ => {}
        }
    }
}
