// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::cell::RefCell;
use std::ffi::{CStr, c_char};
use std::io::{self, IsTerminal, Write};
use std::sync::{Mutex, PoisonError};

use crate::terminal::{terminal_dimensions, terminal_num_colors};
use bn_core_text::output_tail::OutputTail;

const CLS: &str = "\x1b[2J\x1b[H";
const BEEP: &str = "\x07";
const HIDE_CURSOR: &str = "\x1b[?25l";
const SHOW_CURSOR: &str = "\x1b[?25h";
const SGR_RESET: &str = "\x1b[0m";
const SGR_DEFAULT_FG: &str = "\x1b[39m";
pub const MAX_RGB_COLOR: u32 = 0x00FF_FFFF;
const TRUECOLOR_COUNT: i32 = 16_777_216;
const MAX_SHADOW_CELLS: usize = 1_000_000;

/// Console provider failure, with the same codes/messages as `bni run`.
#[derive(Debug)]
pub enum ConsoleError {
    Unavailable(&'static str),
    /// `PrintAt` or `ReadAt` outside the window (1-based position; window size).
    OutOfBounds {
        column: i128,
        row: i128,
        columns: i128,
        rows: i128,
    },
    OutOfRange,
    Output(io::Error),
    Overflow,
}

impl ConsoleError {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unavailable(_) => bn_catalog::console::CODE_HOST_CAPABILITY_UNAVAILABLE,
            Self::OutOfBounds { .. } => "INDEX_OUT_OF_BOUNDS",
            Self::OutOfRange => bn_catalog::console::CODE_OUT_OF_RANGE,
            Self::Output(_) => "OUTPUT_ERROR",
            Self::Overflow => "NUMERIC_OVERFLOW",
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Unavailable(message) => (*message).into(),
            Self::OutOfBounds { .. } => "console coordinate is outside the window".into(),
            Self::OutOfRange => bn_catalog::console::ERR_COLOR_OUT_OF_RANGE.into(),
            Self::Output(error) => error.to_string(),
            Self::Overflow => bn_catalog::text("frontend", "msg.result_overflows_integer").into(),
        }
    }
}

impl ConsoleError {
    /// The failure with its identity's facts, for both backends (`bni`
    /// builds its diagnostic from it; natively the call site prints it).
    #[must_use]
    pub fn failure(&self) -> crate::RuntimeFailure {
        let facts = match self {
            Self::Unavailable(detail) => vec![("detail", (*detail).to_owned())],
            Self::OutOfBounds {
                column,
                row,
                columns,
                rows,
            } => vec![
                ("index", format!("({column}, {row})")),
                ("bound", format!("{columns} columns by {rows} rows")),
                ("context", "the console window".to_owned()),
            ],
            Self::OutOfRange => vec![(
                "detail",
                bn_catalog::console::ERR_COLOR_OUT_OF_RANGE.to_owned(),
            )],
            Self::Output(error) => vec![("message", cannot_write_output(error))],
            Self::Overflow => vec![(
                "operation",
                "converting the window size to INTEGER".to_owned(),
            )],
        };
        crate::RuntimeFailure {
            code: self.code(),
            facts,
        }
    }
}

/// Format an input read error consistently across backends (`INPUT_ERROR`).
#[must_use]
pub fn cannot_read_input(error: &impl std::fmt::Display) -> String {
    bn_catalog::fill("console", "input.cannot_read", &[("error", error)])
}

/// Format an output write error consistently across backends.
#[must_use]
pub fn cannot_write_output(error: &impl std::fmt::Display) -> String {
    format!("cannot write output: {error}")
}

fn validate_color(color: u32) -> Result<(), ConsoleError> {
    if color > MAX_RGB_COLOR {
        Err(ConsoleError::OutOfRange)
    } else {
        Ok(())
    }
}

fn rgb_distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
    let dr = i32::from(a.0) - i32::from(b.0);
    let dg = i32::from(a.1) - i32::from(b.1);
    let db = i32::from(a.2) - i32::from(b.2);
    u32::try_from(dr * dr + dg * dg + db * db).unwrap_or(u32::MAX)
}

fn nearest_ansi16(r: u8, g: u8, b: u8, foreground: bool) -> u8 {
    const PALETTE: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (128, 0, 0),
        (0, 128, 0),
        (128, 128, 0),
        (0, 0, 128),
        (128, 0, 128),
        (0, 128, 128),
        (192, 192, 192),
        (128, 128, 128),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (0, 0, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    let mut best_idx = 0_usize;
    let mut best_dist = u32::MAX;
    for (idx, entry) in PALETTE.iter().enumerate() {
        let dist = rgb_distance((r, g, b), *entry);
        if dist < best_dist {
            best_dist = dist;
            best_idx = idx;
        }
    }
    let base = if best_idx < 8 {
        if foreground { 30 } else { 40 }
    } else if foreground {
        90
    } else {
        100
    };
    base + u8::try_from(best_idx % 8).unwrap_or(0)
}

fn nearest_ansi256(r: u8, g: u8, b: u8) -> u8 {
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let mut best_idx = 16_u8;
    let mut best_dist = u32::MAX;
    for (ri, &rv) in CUBE.iter().enumerate() {
        for (gi, &gv) in CUBE.iter().enumerate() {
            for (bi, &bv) in CUBE.iter().enumerate() {
                let dist = rgb_distance((r, g, b), (rv, gv, bv));
                if dist < best_dist {
                    best_dist = dist;
                    best_idx = u8::try_from(16 + ri * 36 + gi * 6 + bi).unwrap_or(16);
                }
            }
        }
    }
    for gray in 0..24_u8 {
        let v = 8 + gray * 10;
        let dist = rgb_distance((r, g, b), (v, v, v));
        if dist < best_dist {
            best_dist = dist;
            best_idx = 232 + gray;
        }
    }
    best_idx
}

/// Formats an ANSI SGR foreground or background sequence for `rgb` (`0x00RRGGBB`),
/// quantizing automatically when `max_colors < 16_777_216`.
#[must_use]
pub(crate) fn format_sgr_color(rgb: u32, foreground: bool, max_colors: i32) -> String {
    if max_colors <= 0 {
        return String::new();
    }
    let r = u8::try_from((rgb >> 16) & 0xFF).unwrap_or(0);
    let g = u8::try_from((rgb >> 8) & 0xFF).unwrap_or(0);
    let b = u8::try_from(rgb & 0xFF).unwrap_or(0);
    let layer = if foreground { 38 } else { 48 };
    if max_colors >= TRUECOLOR_COUNT {
        format!("\x1b[{layer};2;{r};{g};{b}m")
    } else if max_colors >= 256 {
        let idx = nearest_ansi256(r, g, b);
        format!("\x1b[{layer};5;{idx}m")
    } else {
        let code = nearest_ansi16(r, g, b, foreground);
        format!("\x1b[{code}m")
    }
}

/// Process-local shadow screen grid preserving written characters across `PrintAt`
/// and clearing them on `Cls` so `ReadAt` works deterministically across TTYs.
#[derive(Debug, Default)]
pub(crate) struct ShadowScreen {
    cols: usize,
    rows: usize,
    cells: Vec<char>,
}

impl ShadowScreen {
    pub(crate) fn resize_preserving(&mut self, cols: usize, rows: usize) {
        if cols == 0 || rows == 0 {
            self.cols = 0;
            self.rows = 0;
            self.cells.clear();
            return;
        }
        let rows = rows.min((MAX_SHADOW_CELLS / cols).max(1));
        let cols = cols.min(MAX_SHADOW_CELLS);
        if self.cols == cols && self.rows == rows {
            return;
        }
        let mut next = vec![' '; cols.saturating_mul(rows)];
        let copy_rows = self.rows.min(rows);
        let copy_cols = self.cols.min(cols);
        for row in 0..copy_rows {
            let src_start = row * self.cols;
            let dst_start = row * cols;
            next[dst_start..dst_start + copy_cols]
                .copy_from_slice(&self.cells[src_start..src_start + copy_cols]);
        }
        self.cols = cols;
        self.rows = rows;
        self.cells = next;
    }

    pub(crate) fn clear(&mut self) {
        self.cells.fill(' ');
    }

    pub(crate) fn write_at(&mut self, column: usize, row: usize, text: &str) {
        if column == 0 || row == 0 {
            return;
        }
        let row_idx = row - 1;
        if row_idx >= self.rows {
            return;
        }
        for (col_idx, ch) in (column - 1..).zip(text.chars()) {
            if col_idx >= self.cols {
                break;
            }
            self.cells[row_idx * self.cols + col_idx] = ch;
        }
    }

    #[must_use]
    pub(crate) fn read_at(&self, column: usize, row: usize) -> char {
        if column == 0 || row == 0 {
            return ' ';
        }
        let row_idx = row - 1;
        let col_idx = column - 1;
        if row_idx < self.rows && col_idx < self.cols {
            self.cells[row_idx * self.cols + col_idx]
        } else {
            ' '
        }
    }
}

/// Session state shared by `bni` (`ConsoleProvider`) and `bnc` (`PROCESS_CONSOLE`).
#[derive(Debug, Default)]
pub struct ConsoleSession {
    cursor_hidden: bool,
    sgr_dirty: bool,
    active_fg: Option<u32>,
    active_bg: Option<u32>,
    shadow: ShadowScreen,
}

impl ConsoleSession {
    pub(crate) fn effective_colors() -> i32 {
        if io::stdout().is_terminal() {
            terminal_num_colors()
        } else {
            TRUECOLOR_COUNT
        }
    }

    #[must_use]
    pub const fn needs_restore(&self) -> bool {
        self.cursor_hidden || self.sgr_dirty
    }

    /// Clear display and home the cursor; resets active colors if set.
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::Output`] when writing fails.
    pub fn cls(&mut self, out: &mut dyn Write) -> Result<(), ConsoleError> {
        self.shadow.clear();
        if self.sgr_dirty {
            write!(out, "{SGR_RESET}").map_err(ConsoleError::Output)?;
            self.sgr_dirty = false;
            self.active_fg = None;
            self.active_bg = None;
        }
        write!(out, "{CLS}").map_err(ConsoleError::Output)
    }

    /// Clear display with background `color` (`0x00RRGGBB`).
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::OutOfRange`] or [`ConsoleError::Output`].
    pub fn cls_color(&mut self, out: &mut dyn Write, color: u32) -> Result<(), ConsoleError> {
        validate_color(color)?;
        let sgr = format_sgr_color(color, false, Self::effective_colors());
        write!(out, "{sgr}{CLS}").map_err(ConsoleError::Output)?;
        self.shadow.clear();
        self.active_bg = Some(color);
        if !sgr.is_empty() {
            self.sgr_dirty = true;
        }
        Ok(())
    }

    /// Emit BEL after flushing buffered output.
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::Output`] when writing fails.
    pub fn beep(&mut self, out: &mut dyn Write) -> Result<(), ConsoleError> {
        write!(out, "{BEEP}").map_err(ConsoleError::Output)?;
        out.flush().map_err(ConsoleError::Output)
    }

    /// Hide cursor when stdout is a TTY (no-op when piped).
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::Output`] when writing fails.
    pub fn hide_cursor(&mut self, out: &mut dyn Write) -> Result<(), ConsoleError> {
        if io::stdout().is_terminal() {
            write!(out, "{HIDE_CURSOR}").map_err(ConsoleError::Output)?;
            self.cursor_hidden = true;
        }
        Ok(())
    }

    /// Show cursor when stdout is a TTY (no-op when piped).
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::Output`] when writing fails.
    pub fn show_cursor(&mut self, out: &mut dyn Write) -> Result<(), ConsoleError> {
        if io::stdout().is_terminal() {
            write!(out, "{SHOW_CURSOR}").map_err(ConsoleError::Output)?;
            self.cursor_hidden = false;
        }
        Ok(())
    }

    /// Flush buffered console output to the stream.
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::Output`] when flushing fails.
    pub fn flush(&mut self, out: &mut dyn Write) -> Result<(), ConsoleError> {
        out.flush().map_err(ConsoleError::Output)
    }

    /// Set persistent foreground color (`0x00RRGGBB`).
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::OutOfRange`] or [`ConsoleError::Output`].
    pub fn set_foreground(&mut self, out: &mut dyn Write, color: u32) -> Result<(), ConsoleError> {
        validate_color(color)?;
        let sgr = format_sgr_color(color, true, Self::effective_colors());
        write!(out, "{sgr}").map_err(ConsoleError::Output)?;
        self.active_fg = Some(color);
        if !sgr.is_empty() {
            self.sgr_dirty = true;
        }
        Ok(())
    }

    /// Positioned write with optional one-shot foreground `color`; updates shadow buffer.
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::OutOfRange`], [`ConsoleError::Unavailable`],
    /// [`ConsoleError::OutOfBounds`], or [`ConsoleError::Output`].
    pub fn print_at(
        &mut self,
        out: &mut dyn Write,
        column: i128,
        row: i128,
        text: &str,
        color: Option<u32>,
    ) -> Result<(), ConsoleError> {
        if let Some(rgb) = color {
            validate_color(rgb)?;
        }
        require_tty("PrintAt requires a TTY")?;
        let (cols, rows) = dimensions()?;
        let width = i128::try_from(text.chars().count()).unwrap_or(i128::MAX);
        if column < 1 || row < 1 || row > rows || column > cols || width > cols - column + 1 {
            return Err(ConsoleError::OutOfBounds {
                column,
                row,
                columns: cols,
                rows,
            });
        }
        let max_colors = terminal_num_colors();
        if let Some(rgb) = color
            && max_colors > 0
        {
            let temp_sgr = format_sgr_color(rgb, true, max_colors);
            let restore_sgr = match self.active_fg {
                Some(active) => format_sgr_color(active, true, max_colors),
                None => SGR_DEFAULT_FG.to_owned(),
            };
            write!(out, "{temp_sgr}\x1b[{row};{column}H{text}{restore_sgr}")
                .map_err(ConsoleError::Output)?;
        } else {
            write!(out, "\x1b[{row};{column}H{text}").map_err(ConsoleError::Output)?;
        }
        let cols_usize = usize::try_from(cols).unwrap_or(usize::MAX);
        let rows_usize = usize::try_from(rows).unwrap_or(usize::MAX);
        self.shadow.resize_preserving(cols_usize, rows_usize);
        self.shadow.write_at(
            usize::try_from(column).unwrap_or(1),
            usize::try_from(row).unwrap_or(1),
            text,
        );
        Ok(())
    }

    /// Reads one character at 1-based `(column, row)` from the shadow buffer.
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::Unavailable`] or [`ConsoleError::OutOfBounds`].
    pub fn read_at(&mut self, column: i128, row: i128) -> Result<String, ConsoleError> {
        require_tty(bn_catalog::console::ERR_READ_AT_TTY)?;
        let (cols, rows) = dimensions()?;
        if column < 1 || row < 1 || row > rows || column > cols {
            return Err(ConsoleError::OutOfBounds {
                column,
                row,
                columns: cols,
                rows,
            });
        }
        let cols_usize = usize::try_from(cols).unwrap_or(usize::MAX);
        let rows_usize = usize::try_from(rows).unwrap_or(usize::MAX);
        self.shadow.resize_preserving(cols_usize, rows_usize);
        let ch = self.shadow.read_at(
            usize::try_from(column).unwrap_or(1),
            usize::try_from(row).unwrap_or(1),
        );
        Ok(ch.to_string())
    }

    /// Supported terminal color count (`0`, `16`, `256`, or `16777216`).
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::Unavailable`] when stdout is not a TTY.
    pub fn num_colors(&self) -> Result<i32, ConsoleError> {
        require_tty(bn_catalog::console::ERR_NUM_COLORS_TTY)?;
        Ok(terminal_num_colors())
    }

    /// Restores cursor visibility and default SGR attributes if dirty.
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::Output`] when writing fails.
    pub fn restore(&mut self, out: &mut dyn Write) -> Result<(), ConsoleError> {
        if self.cursor_hidden {
            self.cursor_hidden = false;
            write!(out, "{SHOW_CURSOR}").map_err(ConsoleError::Output)?;
        }
        if self.sgr_dirty {
            self.sgr_dirty = false;
            self.active_fg = None;
            self.active_bg = None;
            write!(out, "{SGR_RESET}").map_err(ConsoleError::Output)?;
        }
        out.flush().map_err(ConsoleError::Output)
    }
}

const MAX_PENDING_CONSOLE_BYTES: usize = 64 * 1024;

#[derive(Default)]
struct ProcessConsole {
    session: ConsoleSession,
    pending: Vec<u8>,
}

static PROCESS_CONSOLE: Mutex<ProcessConsole> = Mutex::new(ProcessConsole {
    session: ConsoleSession {
        cursor_hidden: false,
        sgr_dirty: false,
        active_fg: None,
        active_bg: None,
        shadow: ShadowScreen {
            cols: 0,
            rows: 0,
            cells: Vec::new(),
        },
    },
    pending: Vec::new(),
});

#[allow(unsafe_code, reason = "registers an exit handler; no safe API")]
fn register_console_exit_hook() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        // SAFETY: plain extern "C" fn with no arguments alive for the whole process.
        unsafe { libc::atexit(restore_process_console_on_exit) };
    });
}

extern "C" fn restore_process_console_on_exit() {
    crate::ffi_boundary_abi::guarded((), restore_process_console);
}

pub(crate) fn with_process_console<T>(
    operation: impl FnOnce(&mut ConsoleSession, &mut Vec<u8>) -> T,
) -> T {
    register_console_exit_hook();
    let mut guard = PROCESS_CONSOLE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let ProcessConsole { session, pending } = &mut *guard;
    operation(session, pending)
}

pub(crate) fn with_process_console_bounded(
    operation: impl FnOnce(&mut ConsoleSession, &mut Vec<u8>) -> Result<(), ConsoleError>,
) -> Result<(), ConsoleError> {
    register_console_exit_hook();
    let (result, overflow) = {
        let mut guard = PROCESS_CONSOLE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let ProcessConsole { session, pending } = &mut *guard;
        let result = operation(session, pending);
        let overflow = if pending.len() >= MAX_PENDING_CONSOLE_BYTES {
            std::mem::take(pending)
        } else {
            Vec::new()
        };
        (result, overflow)
    };
    if !overflow.is_empty() {
        libc_write_stdout(&overflow).map_err(ConsoleError::Output)?;
        libc_fflush().map_err(ConsoleError::Output)?;
    }
    result
}

/// Flushes buffered native `HOST.Console` output only when pending bytes exist,
/// preserving libc stream buffering for ordinary `PRINT` calls.
fn flush_pending_console_if_any() -> Result<(), ConsoleError> {
    let bytes = {
        let mut guard = PROCESS_CONSOLE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if guard.pending.is_empty() {
            return Ok(());
        }
        std::mem::take(&mut guard.pending)
    };
    libc_write_stdout(&bytes).map_err(ConsoleError::Output)?;
    libc_fflush().map_err(ConsoleError::Output)
}

/// Flushes buffered native `HOST.Console` output to stdout in one write.
///
/// # Errors
///
/// Returns [`ConsoleError::Output`] when writing or flushing fails.
pub fn flush_process_console() -> Result<(), ConsoleError> {
    let bytes = {
        let mut guard = PROCESS_CONSOLE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut guard.pending)
    };
    if !bytes.is_empty() {
        libc_write_stdout(&bytes).map_err(ConsoleError::Output)?;
    }
    libc_fflush().map_err(ConsoleError::Output)
}

/// Flushes buffered console output and restores cursor visibility / SGR on TTY exit.
pub fn restore_process_console() {
    let (pending, restore_bytes) = {
        let mut guard = match PROCESS_CONSOLE.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return,
        };
        let pending = std::mem::take(&mut guard.pending);
        let restore = if io::stdout().is_terminal() && guard.session.needs_restore() {
            let mut out = Vec::new();
            let _ = guard.session.restore(&mut out);
            out
        } else {
            Vec::new()
        };
        (pending, restore)
    };
    if !pending.is_empty() {
        let _ = libc_write_stdout(&pending);
    }
    if !restore_bytes.is_empty() {
        let _ = libc_write_stdout(&restore_bytes);
    }
    if !pending.is_empty() || !restore_bytes.is_empty() {
        let _ = libc_fflush();
    }
}

/// Write the CLS sequence (`ESC[2J ESC[H`).
///
/// # Errors
///
/// Returns [`ConsoleError::Output`] when the writer fails.
pub fn cls(out: &mut dyn Write) -> Result<(), ConsoleError> {
    let mut session = ConsoleSession::default();
    session.cls(out)?;
    session.flush(out)
}

/// Write the BEL character.
///
/// # Errors
///
/// Returns [`ConsoleError::Output`] when the writer fails.
pub fn beep(out: &mut dyn Write) -> Result<(), ConsoleError> {
    ConsoleSession::default().beep(out)
}

/// Positioned write; requires a TTY and in-window coordinates.
///
/// # Errors
///
/// Returns a TTY/bounds/output error matching the interpreter.
pub fn print_at(
    out: &mut dyn Write,
    column: i128,
    row: i128,
    text: &str,
) -> Result<(), ConsoleError> {
    let mut session = ConsoleSession::default();
    session.print_at(out, column, row, text, None)?;
    session.flush(out)
}

/// Terminal width in columns.
///
/// # Errors
///
/// Returns a TTY or overflow error matching the interpreter.
pub fn num_cols() -> Result<i32, ConsoleError> {
    require_tty("window size requires a TTY")?;
    let (cols, _) = dimensions()?;
    i32::try_from(cols).map_err(|_| ConsoleError::Overflow)
}

/// Terminal height in rows.
///
/// # Errors
///
/// Returns a TTY or overflow error matching the interpreter.
pub fn num_rows() -> Result<i32, ConsoleError> {
    require_tty("window size requires a TTY")?;
    let (_, rows) = dimensions()?;
    i32::try_from(rows).map_err(|_| ConsoleError::Overflow)
}

fn require_tty(message: &'static str) -> Result<(), ConsoleError> {
    if io::stdout().is_terminal() {
        Ok(())
    } else {
        Err(ConsoleError::Unavailable(message))
    }
}

fn dimensions() -> Result<(i128, i128), ConsoleError> {
    terminal_dimensions().ok_or(ConsoleError::Unavailable(
        "terminal dimensions are unavailable",
    ))
}

/// Flushes every open output stream of the C library.
///
/// # Errors
///
/// The operating-system error of `fflush`.
#[allow(unsafe_code)] // C ABI: flush libc stdout so PRINT and Console share order.
pub fn libc_fflush() -> io::Result<()> {
    // A null stream flushes all open output streams and avoids platform-specific
    // `stdout` symbols (`__stdoutp` on Darwin, unavailable on some libc targets).
    // SAFETY: fflush of a null stream flushes the C library's open output streams.
    let rc = unsafe { libc::fflush(std::ptr::null_mut()) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Writes `buf` to the standard output after flushing the C library's
/// streams, so it lands after what `printf` already wrote.
///
/// # Errors
///
/// The operating-system error of `write`.
#[allow(unsafe_code)] // C ABI: write(1) after flushing libc stdout used by LLVM printf.
pub fn libc_write_stdout(buf: &[u8]) -> io::Result<()> {
    if buf.is_empty() {
        return Ok(());
    }
    // A task's output goes to its caller (0.7.md, "Isolation and conformance").
    if to_task(false, buf) {
        return Ok(());
    }
    libc_fflush()?;
    let mut written = 0;
    while written < buf.len() {
        // Unix: STDOUT_FILENO + size_t count. Windows CRT: fd 1 + c_uint count.
        #[cfg(any(unix, target_os = "wasi"))]
        // SAFETY: the slice is borrowed for this call; fflush of a null stream flushes the C library's open output streams.
        let next = unsafe {
            libc::write(
                libc::STDOUT_FILENO,
                buf[written..].as_ptr().cast(),
                buf.len() - written,
            )
        };
        #[cfg(windows)]
        // SAFETY: the slice is borrowed for this call; fflush of a null stream flushes the C library's open output streams.
        let next = unsafe {
            let remaining = buf.len() - written;
            let chunk = u32::try_from(remaining).unwrap_or(u32::MAX);
            libc::write(1, buf[written..].as_ptr().cast(), chunk)
        };
        #[cfg(not(any(unix, windows, target_os = "wasi")))]
        compile_error!(concat!(
            "libc_write_stdout",
            " requires ",
            "unix",
            ", ",
            "windows",
            ", or ",
            "wasi"
        ));
        if next <= 0 {
            return Err(if next < 0 {
                io::Error::last_os_error()
            } else {
                io::Error::other("write to stdout returned 0")
            });
        }
        written += usize::try_from(next).unwrap_or(0);
    }
    Ok(())
}

/// The stream code of an `EPRINT` line (`bn_rt_print_begin`); `0` is `PRINT`.
const LINE_TO_STANDARD_ERROR: i32 = 1;

thread_local! {
    /// The `PRINT`/`EPRINT` line this thread is rendering: its stream code
    /// and its text so far.
    static LINE: RefCell<Option<(i32, Vec<u8>)>> = const { RefCell::new(None) };
    /// The output of the task this thread runs, kept in order until the
    /// caller forwards it.
    static TASK: RefCell<Option<OutputTail>> = const { RefCell::new(None) };
}

/// What finished tasks wrote, forwarded by the next `AWAIT`.
static FINISHED: Mutex<OutputTail> = Mutex::new(OutputTail::new());

/// Appends `bytes` to the output of the task this thread runs: whether it
/// runs one.
fn to_task(error: bool, bytes: &[u8]) -> bool {
    // After thread-local teardown (an exit handler) no task runs here.
    TASK.try_with(|task| {
        task.try_borrow_mut()
            .ok()
            .and_then(|mut slot| slot.as_mut().map(|output| output.push(error, bytes)))
            .is_some()
    })
    .unwrap_or(false)
}

/// Puts back the task output a [`run_task_capturing`] replaced, also when
/// the job unwinds, and hands the job's output to [`FINISHED`].
struct TaskOutputScope(Option<OutputTail>);

impl Drop for TaskOutputScope {
    fn drop(&mut self) {
        let previous = self.0.take();
        let mut written = TASK.with(|task| task.replace(previous)).unwrap_or_default();
        FINISHED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .append(written.take());
    }
}

/// Runs a task job on this thread with its output kept for its caller
/// (0.7.md, "Isolation and conformance"): what it prints and writes to the
/// console reaches the process streams at the caller's next `AWAIT`, in the
/// task's order.
pub(crate) fn run_task_capturing(job: impl FnOnce()) {
    let _scope = TaskOutputScope(TASK.with(|task| task.replace(Some(OutputTail::new()))));
    job();
}

/// Forwards what finished tasks wrote when the process exits, so output no
/// `AWAIT` forwarded is not lost; registered at the first task.
#[allow(unsafe_code, reason = "registers an exit handler; no safe API")]
pub(crate) fn forward_task_output_at_exit() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        // SAFETY: the handler is a plain `extern "C" fn` with no arguments
        // that lives for the whole process.
        unsafe { libc::atexit(forward_task_output_on_exit) };
    });
}

extern "C" fn forward_task_output_on_exit() {
    forward_task_output();
}

/// Writes what finished tasks wrote, each part to its stream in order;
/// standard output is flushed before a standard-error part (console.md).
/// In a task, the parts join that task's own output.
pub(crate) fn forward_task_output() {
    let finished = FINISHED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    // In a task, the parts and the count of dropped lines join its output.
    let in_task = TASK
        .try_with(|task| task.borrow().is_some())
        .unwrap_or(false);
    if in_task {
        TASK.with(|task| {
            if let Some(output) = task.borrow_mut().as_mut() {
                output.append(finished);
            }
        });
        return;
    }
    if let Some(notice) = finished.dropped_notice() {
        let _ = write_standard_error(notice.as_bytes());
    }
    for (error, bytes) in finished.parts {
        let _ = if error {
            write_standard_error(&bytes)
        } else {
            libc_write_stdout(&bytes)
        };
    }
}

/// Flushes standard output, then writes `bytes` whole to standard error.
fn write_standard_error(bytes: &[u8]) -> io::Result<()> {
    let _ = flush_process_console();
    libc_fflush()?;
    let mut error = io::stderr().lock();
    error.write_all(bytes)?;
    error.flush()
}

/// Text a print helper produced: part of the open `PRINT`/`EPRINT` line,
/// or, outside one, standard output.
///
/// # Errors
///
/// The operating-system error of the write.
pub fn write_print_bytes(bytes: &[u8]) -> io::Result<()> {
    let appended = LINE
        .try_with(|line| {
            line.borrow_mut()
                .as_mut()
                .map(|(_, text)| text.extend_from_slice(bytes))
                .is_some()
        })
        .unwrap_or(false);
    if appended {
        Ok(())
    } else {
        libc_write_stdout(bytes)
    }
}

/// Opens a `PRINT` line (`stream` 0) or an `EPRINT` line (`stream` 1) of a
/// compiled program; the print helpers add to it until [`bn_rt_print_end`].
#[allow(unsafe_code)] // C ABI export for LLVM-emitted PRINT and EPRINT.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_begin(stream: i32) {
    let _ = LINE.try_with(|line| line.replace(Some((stream, Vec::new()))));
}

/// Adds a NUL-terminated text to the open line.
#[allow(unsafe_code)] // C ABI export: reads a NUL-terminated string from LLVM code.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_cstr(text: *const c_char) {
    if text.is_null() {
        return;
    }
    // SAFETY: the caller passes a NUL-terminated string that outlives the call.
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
    let _ = write_print_bytes(bytes);
}

/// Adds a signed integer, in decimal, to the open line.
#[allow(unsafe_code)] // C ABI export for LLVM-emitted PRINT.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_int(value: i64) {
    let _ = write_print_bytes(value.to_string().as_bytes());
}

/// Adds an unsigned integer, in decimal, to the open line.
#[allow(unsafe_code)] // C ABI export for LLVM-emitted PRINT.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_uint(value: u64) {
    let _ = write_print_bytes(value.to_string().as_bytes());
}

/// Adds one byte (a separator, a bracket, the newline) to the open line.
#[allow(unsafe_code)] // C ABI export for LLVM-emitted PRINT.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_byte(byte: i32) {
    if let Ok(byte) = u8::try_from(byte) {
        let _ = write_print_bytes(&[byte]);
    }
}

/// Ends the open line and writes it: in a task, to the task's output; an
/// `EPRINT` line to standard error after flushing standard output; a
/// `PRINT` line to `stdout`, the C library's standard output stream, so it
/// keeps that stream's buffering. A failed write is not reported, as for
/// `PRINT` in a compiled program.
#[allow(unsafe_code)] // C ABI export for LLVM-emitted PRINT; fwrite has no safe API.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_end(stdout: *mut libc::FILE) {
    let Some((stream, bytes)) = LINE.try_with(RefCell::take).ok().flatten() else {
        return;
    };
    let error = stream == LINE_TO_STANDARD_ERROR;
    if to_task(error, &bytes) {
        return;
    }
    if error {
        let _ = write_standard_error(&bytes);
    } else if stdout.is_null() {
        let _ = flush_pending_console_if_any();
        let _ = libc_write_stdout(&bytes);
    } else {
        let _ = flush_pending_console_if_any();
        // SAFETY: `bytes` is borrowed for the call and `stdout` is the C
        // library's standard output stream the caller loaded.
        unsafe {
            libc::fwrite(bytes.as_ptr().cast(), 1, bytes.len(), stdout);
        }
    }
}

#[cfg(test)]
#[path = "console_tests.rs"]
mod tests;
