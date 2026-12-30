//! Terminal user interface for mentisdb.
//!
//! A banner, a row of figures, a main panel with the chains, agents, skills and
//! log, boxes with the agent prompt, the endpoints and the data folder, and a
//! line of key hints. Only the terminal's own palette colours are used, so the
//! view reads on dark and light backgrounds.

#![allow(missing_docs)]

mod boxes;
mod chains;
mod data;
mod header;
mod keys;
mod lists;
mod logger;
mod mouse;
mod overlays;
mod panel;
mod terminal;
mod text;
mod thoughts;

pub(crate) use data::keep_tables_current;
pub use data::{TableReader, Tables};

pub use logger::{init_tui_logger, LogLine, TuiLogger, LOG_CHANNEL_CAPACITY};
pub use terminal::{run_tui, tui_can_run};

use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, Utc};
use crossterm::event::KeyCode;
use lists::{LogFilter, Sort, Tab};
use log::Level;
use overlays::{
    render_crash_overlay, render_help_overlay, render_quit_overlay, render_startup_overlay,
    render_toast, render_update_dialog_overlay, render_update_success_overlay,
};
use ratatui::{
    layout::{Constraint, Layout, Position, Rect},
    style::{Color, Modifier, Style},
    widgets::TableState,
    Frame,
};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Standard 8-color palette — adapts to the terminal's own color theme.
/// On dark backgrounds these render as bright/saturated; on light backgrounds
/// they render as darker/muted — readable either way.
/// Never use Color::Indexed(N) or Color::Rgb(r,g,b) — those are fixed-palette
/// and become invisible or harsh on light/white backgrounds.
const HIGHLIGHT_STYLE: Style = Style::new()
    .add_modifier(Modifier::REVERSED)
    .add_modifier(Modifier::BOLD);

/// How long what was copied stays highlighted, with the notice on screen.
const COPY_SHOWN: Duration = Duration::from_secs(3);

/// The notice of a copy that the system clipboard did not take.
const UNCONFIRMED: &str = "Not confirmed: paste to check";

/// The look of what was copied, patched over what is drawn there. The colours
/// are reset so that every cell of it reverses to the same one.
const COPIED_STYLE: Style = Style::new()
    .fg(Color::Reset)
    .bg(Color::Reset)
    .add_modifier(Modifier::REVERSED)
    .remove_modifier(Modifier::DIM);

/// What was copied, as the thing to highlight rather than its place on screen.
#[derive(Clone, PartialEq, Eq)]
enum Copied {
    Dashboard,
    Prompt,
    Endpoint(usize),
    DataFolder,
    /// A row of the chains, agents or skills, told apart as the selection is.
    Row(Tab, (String, String)),
    /// The whole line: its text alone repeats.
    LogLine(LogLine),
}

#[derive(Clone, PartialEq, Eq)]
pub struct ChainInfo {
    pub key: String,
    pub thoughts: usize,
    pub agents: usize,
    /// Bytes of the chain file and its sidecars; zero for a private chain.
    pub storage_bytes: u64,
    /// The chain has private segments: `thoughts` counts the public ones, and
    /// its agents, size and thoughts are not shown.
    pub private: bool,
    /// The newest public thoughts, newest first; empty for a private chain.
    pub latest: Arc<[ThoughtInfo]>,
    /// The counts are the registry's: the chain itself has not been read, so
    /// its agents and thoughts are not known until it is asked for.
    pub unread: bool,
}

/// `at` on the clock the view shows.
fn wall_time(offset: Option<FixedOffset>, at: DateTime<Utc>) -> NaiveDateTime {
    match offset {
        Some(offset) => at.with_timezone(&offset).naive_local(),
        None => at.with_timezone(&Local).naive_local(),
    }
}

/// A thought, as the Chains tab shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThoughtInfo {
    /// When it was appended.
    pub at: DateTime<Utc>,
    /// The writer's display name.
    pub agent: String,
    /// The thought's type.
    pub kind: String,
    /// Its content, cut when very long.
    pub text: String,
}

#[derive(Clone)]
pub struct AgentInfo {
    pub chain_key: String,
    pub name: String,
    pub id: String,
    pub status: String,
    pub memories: usize,
    pub description: String,
}

#[derive(Clone)]
pub struct SkillInfo {
    pub name: String,
    pub status: String,
    pub versions: usize,
    pub tags: Vec<String>,
    pub uploaded_by: String,
}

/// A listener of the daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// `MCP` or `REST`; the address says whether it is served over TLS.
    pub name: String,
    /// The address clients use.
    pub url: String,
}

/// A setting the daemon reads from its environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvVar {
    /// The variable's name.
    pub name: String,
    /// What it is set to, `None` when unset. Secrets are not put here.
    pub value: Option<String>,
    /// What applies when it is unset.
    pub default: String,
}

/// Which pane currently has keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusedPane {
    /// The main panel, whichever tab it shows.
    Main,
    /// The agent prompt box.
    Prompt,
    /// The endpoints box.
    Endpoints,
    /// The data folder box, on wide screens.
    Data,
    /// The environment table, while it takes the boxes' place.
    Env,
    /// The thoughts of the selected chain, while there are more than fit.
    Thoughts,
}

/// Something on the screen that answers a click.
#[derive(Clone, Copy)]
enum Hit {
    Dashboard,
    Prompt,
    Endpoint(usize),
    Data,
    EnvRow(usize),
    Key(KeyCode),
    Tab(usize),
    Heading(usize),
    Row(usize),
    /// Asks for the thoughts of the selected chain.
    Read,
    /// The thoughts, while they can be scrolled.
    Thoughts,
}

pub struct TuiState {
    pub version: String,
    pub started: bool,
    pub startup_status: String,
    /// If startup failed, this holds the error shown in a full-screen red
    /// overlay. The TUI stays running so the user can read the error and logs.
    pub startup_error: Option<String>,
    /// The dashboard's address, `None` when it is off.
    pub dashboard_url: Option<String>,
    /// The MCP and REST listeners.
    pub endpoints: Vec<Endpoint>,
    /// The data directory.
    pub data_dir: String,
    /// The chain used when a request names none.
    pub default_chain: String,
    /// The settings shown by `e`.
    pub env: Vec<EnvVar>,
    /// Warnings at the top of the main panel, one line each, whole on the log
    /// tab. Esc hides them, as leaving the log does.
    pub warnings: Vec<String>,
    /// The environment table takes the place of the boxes.
    pub show_env: bool,
    /// The endpoint that `c` copies from the endpoints box.
    pub endpoint_index: usize,
    pub chains: Vec<ChainInfo>,
    pub agents: Vec<AgentInfo>,
    pub skills: Vec<SkillInfo>,
    pub log_lines: Vec<LogLine>,
    pub primer_text: String,
    pub tab_index: usize,
    pub tab_titles: Vec<&'static str>,
    pub chain_table_state: TableState,
    pub agent_table_state: TableState,
    pub skill_table_state: TableState,
    pub focused_pane: FocusedPane,
    pub should_quit: bool,
    /// Set while the view asks whether to stop the daemon.
    confirm_quit: bool,
    /// The list of keys is open.
    help: bool,
    /// When Some, a modal update dialog is shown. Contains
    /// (current_version, latest_display, release_url).
    pub update_dialog: Option<(String, String, String)>,
    /// Sender to reply to the update dialog. The background startup
    /// thread waits on the paired receiver for the user's choice.
    pub update_response_tx: Option<mpsc::Sender<bool>>,
    /// When Some, the update succeeded and we show a success overlay with
    /// restart instructions.  Contains the exact relaunch command.
    pub update_success: Option<String>,
    /// Sender for the update-success dialog.  `true` = restart now,
    /// `false` = quit without restarting.
    pub update_success_tx: Option<mpsc::Sender<bool>>,
    /// The notice of the last copy and when it was made: what was copied, or
    /// that it is not confirmed. It is cleared, with the highlight of what was
    /// copied, by a draw three seconds later.
    pub toast: Option<(String, Instant)>,
    /// What the last copy took, when it is something the view can highlight.
    /// It counts only while there is a notice.
    copied: Option<Copied>,
    /// Active drag-select gesture: start and current screen positions.
    pub drag_start: Option<Position>,
    pub drag_current: Option<Position>,
    env_table_state: TableState,
    started_at: Instant,
    /// What answers a click in the view as last drawn.
    hits: Vec<(Rect, Hit)>,
    /// The data folder box was drawn, so it can take the focus.
    data_box_drawn: bool,
    /// The search, applied to the tab on screen.
    query: String,
    /// Keys are being typed into the search.
    typing: bool,
    /// How the agents and the skills are ordered.
    sorts: [Sort; 2],
    /// The chain whose thoughts were asked for and not yet read.
    requested: Option<String>,
    /// Where times are shown from UTC; `None` is the machine's time zone.
    utc_offset: Option<FixedOffset>,
    log_filter: LogFilter,
    log_state: TableState,
    /// The main panel as last drawn, and the rows it had room for.
    main_area: Rect,
    page_rows: usize,
    thought_pane: thoughts::ThoughtPane,
}

impl TuiState {
    pub fn new(version: &str) -> Self {
        Self {
            version: version.to_string(),
            started: false,
            startup_status: "Starting…".to_string(),
            startup_error: None,
            dashboard_url: None,
            endpoints: Vec::new(),
            data_dir: String::new(),
            default_chain: String::new(),
            env: Vec::new(),
            warnings: Vec::new(),
            show_env: false,
            endpoint_index: 0,
            chains: Vec::new(),
            agents: Vec::new(),
            skills: Vec::new(),
            log_lines: Vec::new(),
            primer_text: String::new(),
            tab_index: 0,
            tab_titles: vec!["Chains", "Agents", "Skills", "Logs"],
            chain_table_state: TableState::default(),
            agent_table_state: TableState::default(),
            skill_table_state: TableState::default(),
            focused_pane: FocusedPane::Main,
            should_quit: false,
            confirm_quit: false,
            help: false,
            update_dialog: None,
            update_response_tx: None,
            update_success: None,
            update_success_tx: None,
            toast: None,
            copied: None,
            drag_start: None,
            drag_current: None,
            env_table_state: TableState::default(),
            started_at: Instant::now(),
            hits: Vec::new(),
            data_box_drawn: false,
            query: String::new(),
            typing: false,
            sorts: [
                // Agents by memories, most first; skills by name.
                Sort {
                    column: 3,
                    descending: true,
                },
                Sort {
                    column: 0,
                    descending: false,
                },
            ],
            requested: None,
            utc_offset: None,
            log_filter: LogFilter::default(),
            log_state: TableState::default(),
            main_area: Rect::default(),
            page_rows: 0,
            thought_pane: thoughts::ThoughtPane::default(),
        }
    }

    /// Shows times at `offset` from UTC in place of the machine's time zone.
    ///
    /// # Examples
    ///
    /// ```
    /// use chrono::FixedOffset;
    /// use mentisdb::tui::TuiState;
    ///
    /// let mut state = TuiState::new("1.0.0");
    /// state.set_utc_offset(FixedOffset::east_opt(0).unwrap());
    /// ```
    pub fn set_utc_offset(&mut self, offset: FixedOffset) {
        self.utc_offset = Some(offset);
    }

    /// The chain under the selection of the Chains tab.
    fn selected_chain(&self) -> Option<&ChainInfo> {
        let row = self.chain_table_state.selected()?;
        let item = *self.visible(Tab::Chains).get(row)?;
        self.chains.get(item)
    }

    /// The chain whose thoughts were asked for with Enter and are still to be
    /// read.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::tui::TuiState;
    ///
    /// assert_eq!(TuiState::new("1.0.0").requested_chain(), None);
    /// ```
    pub fn requested_chain(&self) -> Option<&str> {
        self.requested.as_deref()
    }

    /// Replaces the rows of the three tables, keeping each selection on the
    /// same chain, agent or skill, or at the nearest row if it has gone.
    pub fn set_tables(&mut self, tables: Tables) {
        self.keeping_selection(|state| {
            state.chains = tables.chains;
            state.agents = tables.agents;
            state.skills = tables.skills;
        });
    }

    pub fn add_log(&mut self, line: LogLine) {
        self.log_lines.push(line);
        if self.log_lines.len() > 5000 {
            let keep = self.log_lines.len() - 4000;
            self.log_lines.drain(0..keep);
        }
        self.follow_log();
    }

    /// Records what a setting is now set to, `None` for unset, keeping its
    /// default. A name the table does not hold is added.
    ///
    /// The value is shown as given: hide a secret before passing it.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::tui::TuiState;
    ///
    /// let mut state = TuiState::new("1.0.0");
    /// state.set_env("MENTISDB_VERBOSE", Some("false".to_string()));
    /// assert_eq!(state.env[0].value.as_deref(), Some("false"));
    /// ```
    pub fn set_env(&mut self, name: &str, value: Option<String>) {
        match self.env.iter_mut().find(|var| var.name == name) {
            Some(var) => var.value = value,
            None => self.env.push(EnvVar {
                name: name.to_string(),
                value,
                default: String::new(),
            }),
        }
    }

    /// Shows `message` as a warning until it is hidden, and logs it. A warning
    /// that is already in the log goes into [`TuiState::warnings`] instead.
    pub fn warn(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.add_log(LogLine::new(Level::Warn, "", message.clone()));
        self.warnings.push(message);
    }

    /// Says on screen that `text` was copied, and highlights `what` it was.
    fn note_copy(&mut self, text: &str, what: Option<Copied>) {
        let shown = text::fit(&text::plain(text.lines().next().unwrap_or_default()), 44);
        self.toast = Some((format!("Copied: {shown}"), Instant::now()));
        self.copied = what;
    }

    /// Says that the last copy is not confirmed, in place of "Copied", and
    /// drops its highlight. Call it before the next draw when the system
    /// clipboard did not take the text that [`TuiState::click`] or
    /// [`TuiState::handle_key`] returned. The terminal may still have taken it,
    /// so the notice does not say that the copy failed.
    ///
    /// # Examples
    ///
    /// ```
    /// use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    /// use mentisdb::tui::TuiState;
    ///
    /// let mut state = TuiState::new("1.0.0");
    /// state.primer_text = "prime".to_string();
    /// state.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
    /// state.copy_unconfirmed();
    /// assert!(state.toast.unwrap().0.starts_with("Not confirmed"));
    /// ```
    pub fn copy_unconfirmed(&mut self) {
        if let Some((notice, _)) = &mut self.toast {
            *notice = UNCONFIRMED.to_string();
        }
        self.copied = None;
    }

    /// Notes the copy of `text` and hands it on to the clipboard.
    fn copy(&mut self, text: String, what: Option<Copied>) -> String {
        self.note_copy(&text, what);
        text
    }

    /// `style`, made the look of what was copied when `what` is that.
    fn highlighted(&self, style: Style, what: &Copied) -> Style {
        match &self.copied {
            Some(copied) if copied == what => style.patch(COPIED_STYLE),
            _ => style,
        }
    }

    /// Highlights `row`, drawn for `item` of `tab`, when it was copied.
    fn highlight_row(&self, frame: &mut Frame, tab: Tab, item: usize, row: Rect) {
        let copied = match &self.copied {
            Some(Copied::LogLine(line)) => tab == Tab::Logs && *line == self.log_lines[item],
            Some(Copied::Row(of, identity)) => *of == tab && *identity == self.identity(tab, item),
            _ => false,
        };
        if copied {
            // The last column is the scrollbar's.
            let row = Rect {
                width: row.width.saturating_sub(1),
                ..row
            };
            frame.buffer_mut().set_style(row, COPIED_STYLE);
        }
    }

    /// The row of `tab` that holds `item`, as something copied.
    fn row_of(&self, tab: Tab, item: usize) -> Copied {
        match tab {
            Tab::Logs => Copied::LogLine(self.log_lines[item].clone()),
            _ => Copied::Row(tab, self.identity(tab, item)),
        }
    }

    /// The text of the focused item, as `c` copies it: the selected row or log
    /// line, the agent prompt, the selected endpoint, the data folder or the
    /// selected setting.
    pub fn selected_item_text(&self) -> Option<String> {
        self.focused_item().map(|(text, _)| text)
    }

    /// The text of the focused item and what to highlight when it is copied.
    fn focused_item(&self) -> Option<(String, Option<Copied>)> {
        let filled = |text: &str| (!text.is_empty()).then(|| text.to_string());
        let (text, what) = match self.focused_pane {
            FocusedPane::Prompt => (filled(&self.primer_text)?, Some(Copied::Prompt)),
            FocusedPane::Endpoints => (
                self.endpoints.get(self.endpoint_index)?.url.clone(),
                Some(Copied::Endpoint(self.endpoint_index)),
            ),
            FocusedPane::Data => (filled(&self.data_dir)?, Some(Copied::DataFolder)),
            // The table already marks its row, so there is nothing to add.
            FocusedPane::Env => {
                let var = self.env.get(self.env_table_state.selected()?)?;
                let value = var.value.as_ref().unwrap_or(&var.default);
                (format!("{}={value}", var.name), None)
            }
            FocusedPane::Main | FocusedPane::Thoughts => {
                let (tab, item) = self.focused_row()?;
                (self.row_text(tab, item), Some(self.row_of(tab, item)))
            }
        };
        Some((text::plain(&text), what))
    }

    /// Request an in-TUI update dialog. Blocks until the user responds
    /// (y/N/Enter/Esc) or the TUI is quit. Returns `None` if the TUI
    /// was quit before the user made a choice.
    pub fn request_update_dialog(
        state: &Arc<std::sync::Mutex<TuiState>>,
        current_version: &str,
        latest_display: &str,
        release_url: &str,
    ) -> Option<bool> {
        let (tx, rx) = mpsc::channel();
        {
            let mut s = state.lock().unwrap();
            // Nobody is left to answer.
            if s.should_quit {
                return None;
            }
            s.update_dialog = Some((
                current_version.to_string(),
                latest_display.to_string(),
                release_url.to_string(),
            ));
            s.update_response_tx = Some(tx);
        }
        rx.recv().ok()
    }

    /// Show a success overlay after a successful in-TUI update. Blocks
    /// until the user responds (r to restart, q/Esc to quit) or the TUI
    /// is quit. Returns `true` if the user chose to restart.
    pub fn request_update_success(
        state: &Arc<std::sync::Mutex<TuiState>>,
        relaunch_cmd: &str,
    ) -> bool {
        let (tx, rx) = mpsc::channel();
        {
            let mut s = state.lock().unwrap();
            if s.should_quit {
                return false;
            }
            s.update_success = Some(relaunch_cmd.to_string());
            s.update_success_tx = Some(tx);
        }
        rx.recv().unwrap_or(false)
    }
}

/// Draws the whole view into `frame`.
///
/// # Examples
///
/// ```
/// use mentisdb::tui::{draw, TuiState};
/// use ratatui::{backend::TestBackend, Terminal};
///
/// let mut state = TuiState::new("1.0.0");
/// let mut terminal = Terminal::new(TestBackend::new(120, 40))?;
/// terminal.draw(|frame| draw(frame, &mut state))?;
/// # Ok::<(), std::convert::Infallible>(())
/// ```
pub fn draw(frame: &mut Frame, state: &mut TuiState) {
    let full_area = frame.area();
    state.hits.clear();
    if state
        .toast
        .as_ref()
        .is_some_and(|(_, at)| at.elapsed() >= COPY_SHOWN)
    {
        state.toast = None;
    }
    if state.toast.is_none() {
        state.copied = None;
    }
    state.data_box_drawn = !state.show_env && full_area.width >= boxes::DATA_BOX_FROM;
    if state.focused_pane == FocusedPane::Data && !state.data_box_drawn {
        state.focused_pane = FocusedPane::Main;
    }
    if state.startup_error.is_some() {
        // The log says what went wrong.
        state.tab_index = 3;
    }

    let [banner, tiles, main, boxes, hints] = Layout::vertical([
        Constraint::Length(header::banner_height(full_area)),
        Constraint::Length(3),
        Constraint::Fill(1),
        Constraint::Length(boxes::boxes_height(state, full_area)),
        Constraint::Length(1),
    ])
    .areas(full_area);

    header::draw_banner(frame, state, banner);
    header::draw_tiles(frame, state, tiles);
    state.thought_pane.hide();
    panel::draw_panel(frame, state, main);
    if state.focused_pane == FocusedPane::Thoughts && !state.thought_pane.scrolls() {
        // Nothing to scroll: the border goes back with the focus next frame.
        state.focused_pane = FocusedPane::Main;
    }
    if state.show_env {
        boxes::draw_env(frame, state, boxes);
    } else {
        boxes::draw_boxes(frame, state, boxes);
    }
    boxes::draw_hints(frame, state, hints);

    // Overlays: at most one modal is shown at a time.
    if let Some(ref err) = state.startup_error {
        render_crash_overlay(frame, err, full_area);
    } else if state.update_success.is_some() {
        render_update_success_overlay(frame, state, full_area);
    } else if state.update_dialog.is_some() {
        render_update_dialog_overlay(frame, state, full_area);
    } else if !state.started {
        render_startup_overlay(frame, state, full_area);
    } else if state.help && !state.confirm_quit {
        render_help_overlay(frame, full_area);
    }
    let dialog_open = state.update_dialog.is_some() || state.update_success.is_some();
    if state.confirm_quit && !dialog_open {
        render_quit_overlay(frame, full_area);
    }

    // Selection highlight: invert the style of every cell in the drag rect.
    if let (Some(start), Some(end)) = (state.drag_start, state.drag_current) {
        let y1 = start.y.min(end.y);
        let y2 = start.y.max(end.y);
        let x1 = start.x.min(end.x);
        let x2 = start.x.max(end.x);
        if x2 >= x1 && y2 >= y1 {
            let sel = Rect {
                x: x1,
                y: y1,
                width: x2 - x1 + 1,
                height: y2 - y1 + 1,
            };
            // Toggled, so that it also shows over what is drawn reversed.
            let buffer = frame.buffer_mut();
            for at in sel.intersection(buffer.area).positions() {
                buffer[at].modifier.toggle(Modifier::REVERSED);
            }
        }
    }

    if let Some((ref msg, _)) = state.toast {
        let colour = if msg == UNCONFIRMED {
            Color::Yellow
        } else {
            Color::Green
        };
        render_toast(frame, msg, colour, main);
    }
}
