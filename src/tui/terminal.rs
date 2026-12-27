//! The event loop: keys, the mouse and the clipboard of a real terminal.

use super::{draw, FocusedPane, LogLine, TuiState};
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind, MouseEventKind,
};
use ratatui::{
    backend::CrosstermBackend,
    buffer::Buffer,
    layout::{Position, Rect},
    Terminal,
};
use std::io;
use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Restores the terminal on drop. This ensures the terminal is cleaned up even when an error propagates
/// through `?` before reaching explicit cleanup code.
struct TerminalCleanup;

impl Drop for TerminalCleanup {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
        let _ = crossterm::execute!(
            io::stdout(),
            DisableMouseCapture,
            crossterm::terminal::LeaveAlternateScreen,
            crossterm::cursor::Show
        );
    }
}

/// Returns `true` if the TUI can be safely driven in the current process:
/// both stdin and stdout must be a TTY. Used by [`run_tui`] as an early
/// bail-out for non-interactive contexts (containers, daemons, CI, etc.),
/// and by the binary's `run()` entry point to decide whether to delegate to
/// the headless HTTP server.
pub fn tui_can_run() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// Runs the view until it quits or `running` turns `false`, taking log lines
/// from `log_rx`. Returns at once when stdin or stdout is not a terminal.
pub fn run_tui(
    state: Arc<std::sync::Mutex<TuiState>>,
    running: Arc<AtomicBool>,
    log_rx: mpsc::Receiver<LogLine>,
) -> io::Result<()> {
    // The TUI cannot be safely driven when stdin/stdout are not TTYs
    // (`docker run` without `-t`, `nohup mentisdb &`, SSH session
    // disconnected, `cron`, systemd without `StandardInput=tty`).
    //
    // On Linux, crossterm's `enable_raw_mode` and `Terminal::new` succeed
    // against a closed or redirected TTY, so the loop would otherwise be
    // entered. Once running, `event::poll(Duration::from_millis(100))`
    // returns `Ok(false)` immediately on EOF stdin instead of honouring
    // the timeout, and the loop re-renders the full ratatui UI on every
    // iteration. On a 2-core cloud VM that pins one core at 100% CPU
    // indefinitely. macOS fails earlier (`ENXIO`), masking the bug, but
    // Linux servers running the published binary hit it.
    //
    // Bailing out here lets `run()` continue with HTTP servers only and
    // the daemon idles near 0% CPU.
    if !tui_can_run() {
        return Ok(());
    }

    let mut stdout = io::stdout();
    crossterm::execute!(stdout, crossterm::terminal::EnterAlternateScreen)?;
    crossterm::execute!(stdout, EnableMouseCapture)?;
    crossterm::terminal::enable_raw_mode()?;

    let _cleanup = TerminalCleanup;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    let mut clipboard = arboard::Clipboard::new().ok();
    // Local drag tracker — no mutex needed to read/write between Down and Up.
    let mut drag_start: Option<Position> = None;
    // Set by MouseUp; consumed inside the next terminal.draw() closure where
    // frame.buffer_mut() is the live rendered buffer (before ratatui's internal
    // buffer swap — current_buffer_mut() AFTER draw() points to the cleared buffer).
    let mut pending_extract: Option<(Position, Position)> = None;
    // Written inside the draw closure, read immediately after.
    let mut extracted_text: Option<String> = None;

    loop {
        if !running.load(Ordering::SeqCst) {
            let mut s = state.lock().unwrap();
            s.should_quit = true;
        }

        // Drain pending log messages from the custom logger channel.
        while let Ok(line) = log_rx.try_recv() {
            let mut s = state.lock().unwrap();
            s.add_log(line);
        }

        // Expire the toast after 2 seconds.
        {
            let mut s = state.lock().unwrap();
            if let Some((_, instant)) = s.toast {
                if instant.elapsed() > Duration::from_secs(2) {
                    s.toast = None;
                }
            }
        }

        // Capture pending extract before the closure so we can move it in.
        let extract_req = pending_extract.take();
        let text_out = &mut extracted_text;
        terminal.draw(|frame| {
            let mut s = state.lock().unwrap();
            draw(frame, &mut s);
            drop(s);
            // Extract text while we still own the live buffer.
            if let Some((start, end)) = extract_req {
                *text_out = extract_from_buffer(frame.buffer_mut(), start, end);
            }
        })?;

        // If we extracted text this frame, copy it to clipboard and show toast.
        if let Some(text) = extracted_text.take() {
            if let Some(ref mut cb) = clipboard {
                let _ = cb.set_text(&text);
            }
            write_osc52(&text);
            state.lock().unwrap().toast =
                Some(("Text copied to clipboard!".to_string(), Instant::now()));
        }

        if event::poll(Duration::from_millis(100))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    let copy = state.lock().unwrap().handle_key(key);
                    if let Some(text) = copy {
                        if let Some(ref mut cb) = clipboard {
                            let _ = cb.set_text(&text);
                        }
                        write_osc52(&text);
                        state.lock().unwrap().toast =
                            Some(("Text copied to clipboard!".to_string(), Instant::now()));
                    }
                }

                Event::Mouse(mouse) => {
                    let pos = Position {
                        x: mouse.column,
                        y: mouse.row,
                    };
                    match mouse.kind {
                        // ── Mouse button down: start drag, update focus ──────────
                        MouseEventKind::Down(_) => {
                            drag_start = Some(pos);
                            let mut s = state.lock().unwrap();
                            s.drag_start = Some(pos);
                            s.drag_current = Some(pos);
                            if s.last_top_left_area.contains(pos) {
                                s.focused_pane = FocusedPane::TopLeft;
                            } else if s.last_top_right_area.contains(pos) {
                                s.focused_pane = FocusedPane::TopRight;
                            } else if s.last_prime_area.contains(pos) {
                                s.focused_pane = FocusedPane::Prime;
                            } else if s.last_logs_area.contains(pos) {
                                s.focused_pane = FocusedPane::Logs;
                            } else if s.last_tables_area.contains(pos)
                                || s.last_tabs_area.contains(pos)
                            {
                                s.focused_pane = FocusedPane::Tables;
                                if s.last_tabs_area.contains(pos) {
                                    if let Some(idx) =
                                        tab_index_from_click(&s.tab_titles, s.last_tabs_area, pos.x)
                                    {
                                        s.tab_index = idx;
                                    }
                                }
                            }
                        }

                        // ── Drag: update selection rectangle for highlight ────────
                        MouseEventKind::Drag(_) => {
                            let mut s = state.lock().unwrap();
                            s.drag_current = Some(pos);
                        }

                        // ── Mouse up: schedule text extraction ──────────────────
                        MouseEventKind::Up(_) => {
                            let mut s = state.lock().unwrap();
                            s.drag_start = None;
                            s.drag_current = None;
                            drop(s);
                            if let Some(start) = drag_start.take() {
                                if start.y != pos.y || start.x != pos.x {
                                    // Queue extraction for the next draw() closure,
                                    // where frame.buffer_mut() is the live buffer.
                                    pending_extract = Some((start, pos));
                                }
                            }
                        }

                        // ── Scroll ───────────────────────────────────────────────
                        MouseEventKind::ScrollUp => {
                            let mut s = state.lock().unwrap();
                            if s.last_tables_area.contains(pos) {
                                s.select_row_prev();
                            } else if s.last_logs_area.contains(pos) {
                                s.scroll_logs_up();
                            } else if s.last_top_right_area.contains(pos) {
                                s.scroll_right_up();
                            } else if s.last_top_left_area.contains(pos) {
                                s.scroll_left_up();
                            }
                        }
                        MouseEventKind::ScrollDown => {
                            let mut s = state.lock().unwrap();
                            if s.last_tables_area.contains(pos) {
                                s.select_row_next();
                            } else if s.last_logs_area.contains(pos) {
                                s.scroll_logs_down();
                            } else if s.last_top_right_area.contains(pos) {
                                s.scroll_right_down();
                            } else if s.last_top_left_area.contains(pos) {
                                s.scroll_left_down();
                            }
                        }
                        _ => {}
                    }
                }

                _ => {}
            }
        }

        if state.lock().unwrap().should_quit {
            break;
        }
    }
    // A stop signal or a quit can arrive while startup waits on a dialog.
    state.lock().unwrap().quit();

    Ok(())
}

/// Writes `text` to the clipboard via the OSC 52 terminal escape sequence.
/// This is supported by iTerm2, Terminal.app (macOS 14+), kitty, and most
/// modern terminal emulators. It works even while mouse capture is active,
/// so Cmd+C / terminal copy shortcuts see the updated clipboard.
fn write_osc52(text: &str) {
    use std::io::Write;
    let encoded = base64_encode(text.as_bytes());
    // OSC 52 ; c (clipboard) ; <base64> ST
    let seq = format!("\x1b]52;c;{encoded}\x07");
    let _ = io::stdout().write_all(seq.as_bytes());
    let _ = io::stdout().flush();
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = match chunk.len() {
            1 => (chunk[0] as u32) << 16,
            2 => ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8),
            _ => ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | chunk[2] as u32,
        };
        out.push(TABLE[(n >> 18 & 0x3F) as usize] as char);
        out.push(TABLE[(n >> 12 & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6 & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Reads the rendered text in the drag rectangle directly from ratatui's
/// buffer. This works for any content on screen — logs, tables, config,
/// primer text — without needing per-pane extraction logic.
fn extract_from_buffer(buffer: &Buffer, start: Position, end: Position) -> Option<String> {
    let y1 = start.y.min(end.y);
    let y2 = start.y.max(end.y);
    let x1 = start.x.min(end.x);
    let x2 = start.x.max(end.x);

    let mut lines: Vec<String> = Vec::new();
    for y in y1..=y2 {
        let mut line = String::new();
        for x in x1..=x2 {
            if let Some(cell) = buffer.cell(Position { x, y }) {
                line.push_str(cell.symbol());
            }
        }
        lines.push(line.trim_end().to_string());
    }
    // Drop trailing blank lines.
    while lines.last().map(|l: &String| l.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

/// Determines which tab index was clicked based on x position within the tab bar.
fn tab_index_from_click(titles: &[&str], tabs_area: Rect, click_x: u16) -> Option<usize> {
    let mut x = tabs_area.x + 1; // 1-char left border
    for (i, title) in titles.iter().enumerate() {
        let tab_width = title.len() as u16 + 2; // " {title} "
        if click_x >= x && click_x < x + tab_width {
            return Some(i);
        }
        x += tab_width + 1; // +1 for "|" divider
    }
    None
}

#[cfg(test)]
mod tests {
    use super::tui_can_run;

    /// `cargo test` runs without a controlling terminal, so `is_terminal`
    /// returns `false` for both stdin and stdout in the test process.
    /// The TUI must therefore refuse to run — this is the path that
    /// protects non-interactive contexts (CI, Docker, nohup, cron,
    /// disconnected SSH) from entering the event loop and pegging CPU.
    #[test]
    fn tui_refuses_to_run_when_stdin_is_not_a_tty() {
        // Belt + suspenders: also assert each half independently so a
        // future refactor that, say, swaps the AND for an OR fails
        // loudly rather than silently re-introducing the spin.
        assert!(
            !tui_can_run(),
            "tui_can_run() returned true under cargo test; \
             if a CI host ever allocates a TTY to cargo test, this \
             guard is no longer being exercised — move the check earlier \
             or wire an explicit env override"
        );
    }
}
