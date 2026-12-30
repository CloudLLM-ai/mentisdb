//! The rows of the main panel's tabs: which are shown, in what order, and
//! which one is selected.

use super::logger::without_stamp;
use super::{wall_time, LogLine, TuiState};
use log::Level;
use ratatui::widgets::TableState;
use std::cmp::Reverse;

/// The tabs of the main panel, in the order of `TuiState::tab_index`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Chains,
    Agents,
    Skills,
    Logs,
}

/// The tabs that hold a table.
const TABLES: [Tab; 3] = [Tab::Chains, Tab::Agents, Tab::Skills];

impl Tab {
    pub(super) fn of(index: usize) -> Option<Self> {
        [Self::Chains, Self::Agents, Self::Skills, Self::Logs]
            .get(index)
            .copied()
    }

    pub(super) fn columns(self) -> &'static [Column] {
        match self {
            Self::Chains => CHAIN_COLUMNS,
            Self::Agents => AGENT_COLUMNS,
            Self::Skills => SKILL_COLUMNS,
            Self::Logs => &[],
        }
    }
}

const fn text(title: &'static str, width: u16) -> Column {
    Column {
        title,
        width,
        numeric: false,
        grows: false,
    }
}

const fn name(title: &'static str, width: u16) -> Column {
    Column {
        grows: true,
        ..text(title, width)
    }
}

const fn count(title: &'static str, width: u16) -> Column {
    Column {
        numeric: true,
        ..text(title, width)
    }
}

/// The chains are a list of keys, which is what the search matches.
const CHAIN_COLUMNS: &[Column] = &[name("CHAIN", 0)];

const AGENT_COLUMNS: &[Column] = &[
    name("AGENT", 12),
    name("CHAIN", 16),
    text("STATUS", 10),
    count("MEMORIES", 12),
    text("DESCRIPTION", 0),
];

const SKILL_COLUMNS: &[Column] = &[
    name("SKILL", 20),
    text("STATUS", 13),
    count("VERSIONS", 12),
    name("ADDED BY", 11),
    text("TAGS", 0),
];

/// A column of one of the tables.
pub(super) struct Column {
    pub(super) title: &'static str,
    /// Columns it takes, spacing included; zero takes what is left.
    pub(super) width: u16,
    /// Holds a number: sorted largest first to begin with.
    pub(super) numeric: bool,
    /// Holds a name: widens to show the longest in full when there is room.
    pub(super) grows: bool,
}

/// What a cell shows. Cells order by their number when they have one, and by
/// their text otherwise.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct CellValue {
    number: Option<u64>,
    pub(super) text: String,
}

fn words(text: impl Into<String>) -> CellValue {
    CellValue {
        number: None,
        text: text.into(),
    }
}

fn number(number: u64, text: impl Into<String>) -> CellValue {
    CellValue {
        number: Some(number),
        text: text.into(),
    }
}

/// The column a table is sorted by.
#[derive(Clone, Copy)]
pub(super) struct Sort {
    pub(super) column: usize,
    pub(super) descending: bool,
}

/// Which log lines are shown.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum LogFilter {
    #[default]
    All,
    Warnings,
    Errors,
}

impl LogFilter {
    fn next(self) -> Self {
        match self {
            Self::All => Self::Warnings,
            Self::Warnings => Self::Errors,
            Self::Errors => Self::All,
        }
    }

    /// What the tab's title adds while the filter hides lines.
    pub(super) fn suffix(self) -> &'static str {
        match self {
            Self::All => "",
            Self::Warnings => " WARN+",
            Self::Errors => " ERROR",
        }
    }
}

/// Moves a selection by `rows`, stopping at the ends.
pub(super) fn move_selection(table: &mut TableState, len: usize, rows: usize, forward: bool) {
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
    fn item_count(&self, tab: Tab) -> usize {
        match tab {
            Tab::Chains => self.chains.len(),
            Tab::Agents => self.agents.len(),
            Tab::Skills => self.skills.len(),
            Tab::Logs => self.log_lines.len(),
        }
    }

    pub(super) fn cell(&self, tab: Tab, item: usize, column: usize) -> CellValue {
        match tab {
            Tab::Chains => words(self.chains[item].key.as_str()),
            Tab::Agents => {
                let agent = &self.agents[item];
                match column {
                    0 => words(agent.name.as_str()),
                    1 => words(agent.chain_key.as_str()),
                    2 => words(agent.status.as_str()),
                    3 => number(agent.memories as u64, agent.memories.to_string()),
                    _ if agent.description.is_empty() => words("-"),
                    _ => words(agent.description.as_str()),
                }
            }
            Tab::Skills => {
                let skill = &self.skills[item];
                match column {
                    0 => words(skill.name.as_str()),
                    1 => words(skill.status.as_str()),
                    2 => number(skill.versions as u64, skill.versions.to_string()),
                    3 => words(skill.uploaded_by.as_str()),
                    _ if skill.tags.is_empty() => words("-"),
                    _ => words(skill.tags.join(", ")),
                }
            }
            Tab::Logs => words(self.log_lines[item].to_string()),
        }
    }

    pub(super) fn sort_of(&self, tab: Tab) -> Option<Sort> {
        match tab {
            Tab::Agents => Some(self.sorts[0]),
            Tab::Skills => Some(self.sorts[1]),
            Tab::Chains | Tab::Logs => None,
        }
    }

    fn passes(&self, line: &LogLine, query: &str) -> bool {
        let loud = match self.log_filter {
            LogFilter::All => true,
            LogFilter::Warnings => line.level <= Level::Warn,
            LogFilter::Errors => line.level == Level::Error,
        };
        loud && (query.is_empty() || self.log_text(line).to_lowercase().contains(query))
    }

    /// A log line as it is searched and copied: on the view's clock, without a
    /// date of its own.
    fn log_text(&self, line: &LogLine) -> String {
        let time = wall_time(self.utc_offset, line.at).time();
        line.with_time(time, without_stamp(&line.message))
    }

    /// The items of `tab` that are shown, in the order shown: log lines newest
    /// first.
    pub(super) fn visible(&self, tab: Tab) -> Vec<usize> {
        let query = self.query.to_lowercase();
        if tab == Tab::Logs {
            return (0..self.log_lines.len())
                .rev()
                .filter(|&i| self.passes(&self.log_lines[i], &query))
                .collect();
        }
        let matches = |item: usize| {
            let found = |text: &str| text.to_lowercase().contains(&query);
            query.is_empty()
                || (0..tab.columns().len()).any(|c| found(&self.cell(tab, item, c).text))
                || (tab == Tab::Agents && found(&self.agents[item].id))
        };
        let mut rows: Vec<usize> = (0..self.item_count(tab)).filter(|&i| matches(i)).collect();
        match self.sort_of(tab) {
            Some(sort) if sort.descending => {
                rows.sort_by_cached_key(|&i| Reverse(self.cell(tab, i, sort.column)))
            }
            Some(sort) => rows.sort_by_cached_key(|&i| self.cell(tab, i, sort.column)),
            None => {}
        }
        rows
    }

    pub(super) fn selection_mut(&mut self, tab: Tab) -> &mut TableState {
        match tab {
            Tab::Chains => &mut self.chain_table_state,
            Tab::Agents => &mut self.agent_table_state,
            Tab::Skills => &mut self.skill_table_state,
            Tab::Logs => &mut self.log_state,
        }
    }

    fn selected_row(&self, tab: Tab) -> Option<usize> {
        match tab {
            Tab::Chains => self.chain_table_state.selected(),
            Tab::Agents => self.agent_table_state.selected(),
            Tab::Skills => self.skill_table_state.selected(),
            Tab::Logs => self.log_state.selected(),
        }
    }

    /// The item under the selection of `tab`.
    fn selected_item(&self, tab: Tab) -> Option<usize> {
        let row = self.selected_row(tab)?;
        self.visible(tab).get(row).copied()
    }

    /// What tells an item apart from the others when the tables are replaced.
    pub(super) fn identity(&self, tab: Tab, item: usize) -> (String, String) {
        match tab {
            Tab::Chains => (self.chains[item].key.clone(), String::new()),
            Tab::Agents => (
                self.agents[item].chain_key.clone(),
                self.agents[item].id.clone(),
            ),
            Tab::Skills => (self.skills[item].name.clone(), String::new()),
            Tab::Logs => (self.log_lines[item].to_string(), String::new()),
        }
    }

    /// Applies `change` to the rows, their order or the search, keeping each
    /// table's selection on the same item, or at the nearest row if it has
    /// gone.
    pub(super) fn keeping_selection(&mut self, change: impl FnOnce(&mut Self)) {
        let before = TABLES.map(|tab| {
            let item = self.selected_item(tab).map(|i| self.identity(tab, i));
            (tab, item, self.selected_row(tab))
        });
        change(self);
        for (tab, item, row) in before {
            let Some(row) = row else {
                continue;
            };
            let rows = self.visible(tab);
            let moved =
                item.and_then(|item| rows.iter().position(|&i| self.identity(tab, i) == item));
            let to = moved.or_else(|| rows.len().checked_sub(1).map(|last| row.min(last)));
            self.selection_mut(tab).select(to);
        }
    }

    /// Moves the selection of the active tab by `rows`, stopping at the ends.
    pub(super) fn move_rows(&mut self, rows: usize, forward: bool) {
        if let Some(tab) = Tab::of(self.tab_index) {
            let len = self.visible(tab).len();
            move_selection(self.selection_mut(tab), len, rows, forward);
        }
    }

    /// Shows the tab at `index`. Leaving the log, which shows the warnings
    /// whole, marks them as read.
    pub(super) fn open_tab(&mut self, index: usize) {
        let was = Tab::of(self.tab_index);
        self.tab_index = index % self.tab_titles.len();
        if was == Some(Tab::Logs) && Tab::of(self.tab_index) != was {
            self.warnings.clear();
        }
    }

    pub(super) fn set_query(&mut self, query: String) {
        self.keeping_selection(|state| state.query = query);
        self.log_state = TableState::default();
    }

    pub(super) fn next_log_filter(&mut self) {
        self.log_filter = self.log_filter.next();
        self.log_state = TableState::default();
    }

    /// Sorts the active table by `column`, or the other way round when it is
    /// already sorted by it.
    pub(super) fn sort_by(&mut self, column: usize) {
        let Some(tab) = Tab::of(self.tab_index) else {
            return;
        };
        let Some(sort) = self.sort_of(tab) else {
            return;
        };
        let descending = if sort.column == column {
            !sort.descending
        } else {
            tab.columns()[column].numeric
        };
        let slot = usize::from(tab == Tab::Skills);
        self.keeping_selection(|state| state.sorts[slot] = Sort { column, descending });
    }

    /// Sorts the active table by the column after the one it is sorted by.
    pub(super) fn sort_by_next(&mut self) {
        let next = Tab::of(self.tab_index).and_then(|tab| {
            self.sort_of(tab)
                .map(|sort| (sort.column + 1) % tab.columns().len())
        });
        if let Some(column) = next {
            self.sort_by(column);
        }
    }

    /// Turns the order of the active table round.
    pub(super) fn reverse_sort(&mut self) {
        if let Some(sort) = Tab::of(self.tab_index).and_then(|tab| self.sort_of(tab)) {
            self.sort_by(sort.column);
        }
    }

    /// Keeps the selected log line selected as `line`, the newest, arrives.
    /// With the newest line selected the view follows the log.
    pub(super) fn follow_log(&mut self) {
        let Some(at) = self.log_state.selected().filter(|&at| at > 0) else {
            return;
        };
        let query = self.query.to_lowercase();
        if self
            .log_lines
            .last()
            .is_some_and(|line| self.passes(line, &query))
        {
            self.log_state.select(Some(at + 1));
        }
    }

    /// The tab on screen and the item that `c` copies from it.
    pub(super) fn focused_row(&self) -> Option<(Tab, usize)> {
        let tab = Tab::of(self.tab_index)?;
        let row = self.selected_row(tab);
        let item = match tab {
            // The log has a line under the cursor before it is moved.
            Tab::Logs => self.visible(tab).get(row.unwrap_or(0)).copied(),
            _ => self.selected_item(tab),
        }?;
        Some((tab, item))
    }

    /// The text `c` copies for `item` of `tab`.
    pub(super) fn row_text(&self, tab: Tab, item: usize) -> String {
        match tab {
            Tab::Chains => self.chains[item].key.clone(),
            Tab::Agents => self.agents[item].id.clone(),
            Tab::Skills => self.skills[item].name.clone(),
            Tab::Logs => self.log_text(&self.log_lines[item]),
        }
    }
}
