//! What each key press does to the terminal view.

use super::{FocusedPane, TuiState};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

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
    /// assert!(state.focused_pane == FocusedPane::Logs);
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
            KeyCode::Esc => self.toast = None,
            KeyCode::Char('c') | KeyCode::Char('C') => return self.selected_item_text(),
            KeyCode::Tab => self.focused_pane = self.focused_pane.next(),
            KeyCode::BackTab => self.focused_pane = self.focused_pane.prev(),
            KeyCode::Up => match self.focused_pane {
                FocusedPane::TopLeft => self.scroll_left_up(),
                FocusedPane::TopRight => self.scroll_right_up(),
                FocusedPane::Logs => self.scroll_logs_up(),
                FocusedPane::Prime => {}
                FocusedPane::Tables => self.select_row_prev(),
            },
            KeyCode::Down => match self.focused_pane {
                FocusedPane::TopLeft => self.scroll_left_down(),
                FocusedPane::TopRight => self.scroll_right_down(),
                FocusedPane::Logs => self.scroll_logs_down(),
                FocusedPane::Prime => {}
                FocusedPane::Tables => self.select_row_next(),
            },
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

    /// Moves the focused pane by one page of what it showed when last drawn.
    fn page(&mut self, forward: bool) {
        let (area, chrome) = match self.focused_pane {
            FocusedPane::TopLeft => (self.last_top_left_area, 2),
            FocusedPane::TopRight => (self.last_top_right_area, 2),
            FocusedPane::Logs => (self.last_logs_area, 2),
            // The tab bar, the table's borders and its column headings.
            FocusedPane::Tables => (self.last_tables_area, 6),
            FocusedPane::Prime => return,
        };
        let rows = usize::from(area.height.saturating_sub(chrome)).max(1);
        if self.focused_pane == FocusedPane::Tables {
            return self.page_selection(rows, forward);
        }
        for _ in 0..rows {
            match (self.focused_pane, forward) {
                (FocusedPane::TopLeft, true) => self.scroll_left_down(),
                (FocusedPane::TopLeft, false) => self.scroll_left_up(),
                (FocusedPane::TopRight, true) => self.scroll_right_down(),
                (FocusedPane::TopRight, false) => self.scroll_right_up(),
                (FocusedPane::Logs, true) => self.scroll_logs_down(),
                (FocusedPane::Logs, false) => self.scroll_logs_up(),
                (FocusedPane::Prime | FocusedPane::Tables, _) => {}
            }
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
        if len == 0 {
            return;
        }
        let at = table.selected().unwrap_or(0);
        let to = if forward {
            at.saturating_add(rows)
        } else {
            at.saturating_sub(rows)
        };
        table.select(Some(to.min(len - 1)));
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
