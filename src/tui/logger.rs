//! The logger that feeds the log pane.

use chrono::{DateTime, NaiveTime, Utc};
use log::{Level, Record};
use std::fmt;
use std::sync::mpsc;

/// One line of the log pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    /// When the line was logged.
    pub at: DateTime<Utc>,
    /// Severity, which decides the line's colour.
    pub level: Level,
    /// Module that logged it; empty for the daemon's own notices.
    pub target: String,
    /// The logged text.
    pub message: String,
}

impl LogLine {
    /// A line logged now.
    pub fn new(level: Level, target: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            at: Utc::now(),
            level,
            target: target.into(),
            message: message.into(),
        }
    }

    /// An informational notice from the daemon itself.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::tui::LogLine;
    ///
    /// let line = LogLine::info("mentisdb starting");
    /// assert!(line.to_string().ends_with("[INF] mentisdb starting"));
    /// ```
    pub fn info(message: impl Into<String>) -> Self {
        Self::new(Level::Info, "", message)
    }
}

impl LogLine {
    /// The line with `time` as its time of day, then level, module, message.
    pub(super) fn with_time(&self, time: NaiveTime) -> String {
        let level = match self.level {
            Level::Error => "ERR",
            Level::Warn => "WRN",
            Level::Info => "INF",
            Level::Debug => "DBG",
            Level::Trace => "TRC",
        };
        let time = time.format("%H:%M:%S");
        match self.target.as_str() {
            "" => format!("{time} [{level}] {}", self.message),
            target => format!("{time} [{level}] {target}: {}", self.message),
        }
    }
}

/// The line with its time of day in UTC.
impl fmt::Display for LogLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.with_time(self.at.time()))
    }
}

/// A custom logger that routes log records into the TUI's log buffer via a channel,
/// preventing raw stderr output from corrupting the ratatui alternate screen.
pub struct TuiLogger {
    tx: mpsc::SyncSender<LogLine>,
}

/// Capacity of the bounded log channel feeding the TUI log panel. When the UI
/// falls behind, new records are dropped instead of growing memory unboundedly.
pub const LOG_CHANNEL_CAPACITY: usize = 4096;

impl TuiLogger {
    /// Creates a logger that forwards records to `tx` without ever blocking;
    /// records are dropped when the channel is full.
    pub fn new(tx: mpsc::SyncSender<LogLine>) -> Self {
        Self { tx }
    }
}

impl log::Log for TuiLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            let line = LogLine::new(record.level(), record.target(), record.args().to_string());
            // Drop on full: logging must never block or balloon memory.
            let _ = self.tx.try_send(line);
        }
    }

    fn flush(&self) {}
}

/// Initialize the TUI-aware logger. Returns the receiver end of the channel
/// that the TUI event loop should drain to populate the log panel.
pub fn init_tui_logger() -> mpsc::Receiver<LogLine> {
    let (tx, rx) = mpsc::sync_channel(LOG_CHANNEL_CAPACITY);
    let logger = TuiLogger::new(tx);
    let _ = log::set_boxed_logger(Box::new(logger));
    log::set_max_level(log::LevelFilter::Info);
    rx
}
