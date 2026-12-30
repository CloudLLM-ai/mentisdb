//! What each key press does to the terminal view.

use super::lists::{move_selection, Tab};
use super::{Copied, FocusedPane, Hit, TuiState};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

impl TuiState {
    /// Applies one key press to the view.
    ///
    /// Ctrl+C stops the view at once. Otherwise an open dialog takes every key
    /// until it is answered, and the search takes what is typed into it. `q`
    /// asks before stopping the daemon, and Esc only closes things. Returns
    /// the text to put on the clipboard when the key asked for a copy, which
    /// the next draw shows as copied. When the clipboard does not take it, call
    /// [`TuiState::copy_unconfirmed`] before that draw.
    ///
    /// # Examples
    ///
    /// ```
    /// use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    /// use mentisdb::tui::{FocusedPane, TuiState};
    ///
    /// let mut state = TuiState::new("1.0.0");
    /// state.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    /// assert_eq!(state.focused_pane, FocusedPane::Prompt);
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
        } else if self.help {
            self.help = false;
        } else if !(self.typing && self.type_search(key)) {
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

    /// Takes a key into the search. Returns whether the search used it; the
    /// arrows and paging keys still move through what it finds.
    fn type_search(&mut self, key: KeyEvent) -> bool {
        let mut query = self.query.clone();
        match key.code {
            KeyCode::Enter => self.typing = false,
            KeyCode::Esc => {
                self.typing = false;
                self.set_query(String::new());
            }
            KeyCode::Backspace => {
                query.pop();
                self.set_query(query);
            }
            // A letter held with Control or Alt is neither text nor a command.
            KeyCode::Char(_)
                if key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {}
            KeyCode::Char(c) => {
                query.push(c);
                self.set_query(query);
            }
            _ => return false,
        }
        true
    }

    fn handle_view_key(&mut self, code: KeyCode) -> Option<String> {
        match code {
            // After a failed startup there is no daemon to keep running.
            KeyCode::Char('q') if self.startup_error.is_some() => self.should_quit = true,
            KeyCode::Char('q') => self.confirm_quit = true,
            KeyCode::Esc => self.close(),
            KeyCode::Char('c') | KeyCode::Char('C') => return self.copy_focused(),
            KeyCode::Char('a') if !self.primer_text.is_empty() => {
                return Some(self.copy(self.primer_text.clone(), Some(Copied::Prompt)));
            }
            KeyCode::Char('e') => self.toggle_env(),
            KeyCode::Tab => self.move_focus(1),
            KeyCode::BackTab => self.move_focus(-1),
            KeyCode::Up => self.step(false),
            KeyCode::Down => self.step(true),
            KeyCode::Left if self.focused_pane == FocusedPane::Main => {
                self.open_tab(self.tab_index + self.tab_titles.len() - 1);
            }
            KeyCode::Right if self.focused_pane == FocusedPane::Main => {
                self.open_tab(self.tab_index + 1);
            }
            KeyCode::Left if self.focused_pane == FocusedPane::Thoughts => {
                self.focused_pane = FocusedPane::Main;
            }
            KeyCode::PageUp => self.page(false),
            KeyCode::PageDown => self.page(true),
            KeyCode::Home => self.go_to_end(false),
            KeyCode::End => self.go_to_end(true),
            KeyCode::Enter if self.focused_pane == FocusedPane::Main => {
                self.request_thoughts();
                self.focus_thoughts();
            }
            KeyCode::Char('?') if self.started && !self.dialog_open() => self.help = true,
            KeyCode::Char('/') => {
                self.focused_pane = FocusedPane::Main;
                self.typing = true;
            }
            KeyCode::Char('s') => self.sort_by_next(),
            KeyCode::Char('S') => self.reverse_sort(),
            KeyCode::Char('l') if Tab::of(self.tab_index) == Some(Tab::Logs) => {
                self.next_log_filter();
            }
            _ => {}
        }
        None
    }

    /// Copies the text of the focused item, when there is one.
    pub(super) fn copy_focused(&mut self) -> Option<String> {
        let (text, what) = self.focused_item()?;
        Some(self.copy(text, what))
    }

    /// Asks for the thoughts of the selected chain, when they have not been
    /// read.
    pub(super) fn request_thoughts(&mut self) {
        if Tab::of(self.tab_index) == Some(Tab::Chains) {
            if let Some(chain) = self.selected_chain().filter(|chain| chain.unread) {
                self.requested = Some(chain.key.clone());
            }
        }
    }

    /// Esc closes one thing: the search, the thoughts being scrolled, the
    /// warnings, then the environment table, and otherwise returns the focus to
    /// the main panel. It never stops the daemon.
    fn close(&mut self) {
        self.toast = None;
        if !self.query.is_empty() {
            self.set_query(String::new());
        } else if self.focused_pane == FocusedPane::Thoughts {
            self.focused_pane = FocusedPane::Main;
        } else if !self.warnings.is_empty() {
            self.warnings.clear();
        } else if self.show_env {
            self.toggle_env();
        } else {
            self.focused_pane = FocusedPane::Main;
        }
    }

    fn toggle_env(&mut self) {
        self.show_env = !self.show_env;
        self.focused_pane = FocusedPane::Main;
    }

    /// Moves the focus `by` panes among those on screen.
    fn move_focus(&mut self, by: isize) {
        let mut panes = vec![FocusedPane::Main];
        if self.thought_pane.scrolls() {
            panes.push(FocusedPane::Thoughts);
        }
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
            FocusedPane::Main => self.move_rows(1, forward),
            FocusedPane::Thoughts => self.thought_pane.scroll(1, forward),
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
            FocusedPane::Main => self.move_rows(self.page_rows.max(1), forward),
            FocusedPane::Thoughts => self.thought_pane.scroll(self.thought_pane.page(), forward),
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

    /// Selects the first or the last row of the focused pane.
    fn go_to_end(&mut self, last: bool) {
        match self.focused_pane {
            FocusedPane::Main => self.move_rows(usize::MAX, last),
            FocusedPane::Thoughts => self.thought_pane.scroll(usize::MAX, last),
            FocusedPane::Env => {
                move_selection(&mut self.env_table_state, self.env.len(), usize::MAX, last)
            }
            FocusedPane::Endpoints | FocusedPane::Prompt | FocusedPane::Data => {}
        }
    }
}
