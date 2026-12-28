// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::cell::RefCell;
use std::ffi::{CStr, c_char};
use std::io::{self, IsTerminal, Write};
use std::sync::{Mutex, PoisonError};

use crate::terminal::{ensure_vt_enabled, terminal_dimensions, terminal_num_colors};
pub use bn_core_text::console_buffer::MAX_RGB_COLOR;
use bn_core_text::console_buffer::{ShadowScreen, TRUECOLOR_COUNT, write_sgr_color};
use bn_core_text::output_tail::OutputTail;

const CLS: &str = "\x1b[2J\x1b[H";
const BEEP: &str = "\x07";
const HIDE_CURSOR: &str = "\x1b[?25l";
const SHOW_CURSOR: &str = "\x1b[?25h";
const SGR_RESET: &str = "\x1b[0m";
const SGR_DEFAULT_FG: &str = "\x1b[39m";
pub const MAX_PENDING_CONSOLE_BYTES: usize = 64 * 1024;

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
    OutOfRange(u32),
    Output(io::Error),
    Overflow,
}

impl ConsoleError {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unavailable(_) => bn_catalog::console::CODE_HOST_CAPABILITY_UNAVAILABLE,
            Self::OutOfBounds { .. } => "INDEX_OUT_OF_BOUNDS",
            Self::OutOfRange(_) => bn_catalog::console::CODE_OUT_OF_RANGE,
            Self::Output(_) => "OUTPUT_ERROR",
            Self::Overflow => "NUMERIC_OVERFLOW",
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Unavailable(message) => (*message).into(),
            Self::OutOfBounds { .. } => "console coordinate is outside the window".into(),
            Self::OutOfRange(value) => format_color_out_of_range(*value),
            Self::Output(error) => error.to_string(),
            Self::Overflow => bn_catalog::text("frontend", "msg.result_overflows_integer").into(),
        }
    }

    /// The failure with its identity's facts, for both backends (`bni`
    /// builds its diagnostic from it; natively the call site prints it).
    #[must_use]
    pub fn failure(&self) -> crate::RuntimeFailure {
        let mod_text = |key| bn_catalog::text("modules", key).to_owned();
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
                ("cause", mod_text("index_bounds.cause")),
                ("help", mod_text("index_bounds.help")),
            ],
            Self::OutOfRange(value) => vec![("detail", format_color_out_of_range(*value))],
            Self::Output(error) => vec![("message", cannot_write_output(error))],
            Self::Overflow => vec![("operation", "converting the window size to INTEGER".into())],
        };
        crate::RuntimeFailure {
            code: self.code(),
            facts,
        }
    }
}

fn format_color_out_of_range(value: u32) -> String {
    bn_catalog::fill(
        "console",
        "err.color_out_of_range",
        &[("value", &format!("0x{value:08X}"))],
    )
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
    (color <= MAX_RGB_COLOR)
        .then_some(())
        .ok_or(ConsoleError::OutOfRange(color))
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
        ensure_vt_enabled();
        if self.sgr_dirty {
            write!(out, "{SGR_RESET}{CLS}").map_err(ConsoleError::Output)?;
            self.sgr_dirty = false;
            self.active_fg = None;
            self.active_bg = None;
        } else {
            write!(out, "{CLS}").map_err(ConsoleError::Output)?;
        }
        self.shadow.clear();
        Ok(())
    }

    /// Clear display with background `color` (`0x00RRGGBB`).
    ///
    /// # Errors
    ///
    /// Returns [`ConsoleError::OutOfRange`] or [`ConsoleError::Output`].
    pub fn cls_color(&mut self, out: &mut dyn Write, color: u32) -> Result<(), ConsoleError> {
        validate_color(color)?;
        ensure_vt_enabled();
        let emitted = write_sgr_color(out, color, false, Self::effective_colors())
            .map_err(ConsoleError::Output)?;
        write!(out, "{CLS}").map_err(ConsoleError::Output)?;
        self.shadow.clear();
        self.active_bg = Some(color);
        if emitted {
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
            ensure_vt_enabled();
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
            ensure_vt_enabled();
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
        ensure_vt_enabled();
        let emitted = write_sgr_color(out, color, true, Self::effective_colors())
            .map_err(ConsoleError::Output)?;
        self.active_fg = Some(color);
        if emitted {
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
        ensure_vt_enabled();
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
        let cols_usize = usize::try_from(cols).unwrap_or(usize::MAX);
        let rows_usize = usize::try_from(rows).unwrap_or(usize::MAX);
        self.shadow
            .resize_preserving(cols_usize, rows_usize)
            .map_err(|_| ConsoleError::Unavailable(bn_catalog::console::ERR_SHADOW_TOO_LARGE))?;
        let max_colors = terminal_num_colors();
        if let Some(rgb) = color
            && max_colors > 0
        {
            write_sgr_color(out, rgb, true, max_colors).map_err(ConsoleError::Output)?;
            write!(out, "\x1b[{row};{column}H{text}").map_err(ConsoleError::Output)?;
            match self.active_fg {
                Some(active) => {
                    write_sgr_color(out, active, true, max_colors).map_err(ConsoleError::Output)?;
                }
                None => write!(out, "{SGR_DEFAULT_FG}").map_err(ConsoleError::Output)?,
            }
        } else {
            write!(out, "\x1b[{row};{column}H{text}").map_err(ConsoleError::Output)?;
        }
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
        self.shadow
            .resize_preserving(cols_usize, rows_usize)
            .map_err(|_| ConsoleError::Unavailable(bn_catalog::console::ERR_SHADOW_TOO_LARGE))?;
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
        shadow: ShadowScreen::new(),
    },
    pending: Vec::new(),
});

/// Registers the console's restore with the terminal session owner.
fn register_console_exit_hook() {
    crate::terminal::session::register_console(restore_console_output);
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

/// Restores the terminal on exit or trap: keyboard mode, then buffered console
/// output with cursor visibility and SGR.
pub fn restore_process_console() {
    crate::terminal::session::restore_all();
}

/// Flushes buffered console output and restores cursor visibility / SGR on a TTY.
fn restore_console_output() {
    let bytes = {
        let mut guard = match PROCESS_CONSOLE.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return,
        };
        let mut combined = std::mem::take(&mut guard.pending);
        if io::stdout().is_terminal() && guard.session.needs_restore() {
            let _ = guard.session.restore(&mut combined);
        }
        combined
    };
    if !bytes.is_empty() {
        let _ = libc_write_stdout(&bytes);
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
        Err(lost_output(io::Error::last_os_error()))
    }
}

/// The first failure of a write to a standard stream. A program that lost text
/// ends with an error (console.md, "Stream macros"), also when no statement is
/// left to stop at.
static LOST_OUTPUT: Mutex<Option<io::Error>> = Mutex::new(None);

/// Keeps `error`, of a write to a standard stream, for the end of the program.
fn lost_output(error: io::Error) -> io::Error {
    let kept = error
        .raw_os_error()
        .map_or_else(|| error.kind().into(), io::Error::from_raw_os_error);
    LOST_OUTPUT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert(kept);
    error
}

/// Reports, when the program ends with no other error, that text it printed was
/// lost: whether it was.
#[must_use]
pub fn report_lost_output() -> bool {
    let lost = LOST_OUTPUT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(error) = lost else {
        return false;
    };
    crate::trap_abi::write_failure(&ConsoleError::Output(error).failure());
    true
}

/// A standard stream of the process that text of the program goes to.
#[derive(Clone, Copy, Debug)]
pub enum StandardStream {
    Output,
    Error,
}

impl StandardStream {
    /// The number of the stream's descriptor.
    const fn descriptor(self) -> i32 {
        match self {
            Self::Output => 1,
            Self::Error => 2,
        }
    }

    /// Refuses a stream nobody could write to when the process started. The Rust
    /// library drops the text of such a stream, and the number of a closed one may
    /// name another file by now, or the null device the Rust runtime opens there.
    fn check_open(self) -> io::Result<()> {
        if unwritable_at_start::contains(self.descriptor()) {
            return Err(lost_output(io::Error::from_raw_os_error(libc::EBADF)));
        }
        Ok(())
    }
}

impl Write for StandardStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.check_open()?;
        match self {
            Self::Output => io::stdout().write(bytes),
            Self::Error => io::stderr().write(bytes),
        }
        .map_err(lost_output)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Output => io::stdout().flush(),
            Self::Error => io::stderr().flush(),
        }
        .map_err(lost_output)
    }
}

/// Which standard streams were closed, or open for reading only, when the
/// process started. It is read
/// before `main`, because the runtime of a Rust program opens the null device in
/// their place.
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[allow(unsafe_code)] // A function the loader calls, and fcntl, have no safe API.
mod unwritable_at_start {
    use std::sync::atomic::{AtomicI32, Ordering};

    /// One bit for each descriptor.
    static UNWRITABLE: AtomicI32 = AtomicI32::new(0);

    pub(super) fn contains(descriptor: i32) -> bool {
        UNWRITABLE.load(Ordering::Relaxed) & (1 << descriptor) != 0
    }

    extern "C" fn note() {
        for descriptor in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
            // SAFETY: `fcntl` with F_GETFL takes integers and touches no memory.
            let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL) };
            if flags == -1 || flags & libc::O_ACCMODE == libc::O_RDONLY {
                UNWRITABLE.fetch_or(1 << descriptor, Ordering::Relaxed);
            }
        }
    }

    // SAFETY: the section holds pointers to C functions the loader calls once,
    // before `main`; `note` allocates nothing and uses only system calls and an
    // atomic, so it needs no part of the Rust runtime.
    #[used]
    #[cfg_attr(
        target_vendor = "apple",
        unsafe(link_section = "__DATA,__mod_init_func")
    )]
    #[cfg_attr(target_os = "linux", unsafe(link_section = ".init_array"))]
    static NOTE: extern "C" fn() = note;
}

/// The other systems start a program with every standard stream it was given.
#[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
mod unwritable_at_start {
    pub(super) fn contains(_descriptor: i32) -> bool {
        false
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
    StandardStream::Output.check_open()?;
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
                lost_output(io::Error::last_os_error())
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

/// Writes a diagnostic to the standard error of the task this thread runs, or
/// to the program's in a callback, whose output is not held.
pub(crate) fn write_task_error(bytes: &[u8]) {
    if !to_task(true, bytes) {
        let _ = write_standard_error(bytes);
    }
}

/// Keeps the output of the task this thread runs from [`Self::enter`] until
/// it is dropped: it then puts back the output it replaced, also when the
/// task unwinds, and hands the task's output to [`FINISHED`].
pub(crate) struct TaskOutputScope(Option<OutputTail>);

impl TaskOutputScope {
    pub(crate) fn enter() -> Self {
        forward_task_output_at_exit();
        Self(TASK.with(|task| task.replace(Some(OutputTail::new()))))
    }
}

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
    let _scope = TaskOutputScope::enter();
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

/// Forwards what finished tasks wrote after an `AWAIT` of a library ticket,
/// as `bn_rt_core_async_await` does for a core `Task`.
#[allow(unsafe_code, reason = "C ABI export")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_task_output_forward() {
    let _ = std::panic::catch_unwind(forward_task_output);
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
    let mut error = StandardStream::Error;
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
/// keeps that stream's buffering. Returns 0, or 1 after recording the failure
/// of the write (`bn_rt_trap_report_failure` prints it).
#[allow(unsafe_code)] // C ABI export for LLVM-emitted PRINT; fwrite has no safe API.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_end(stdout: *mut libc::FILE) -> i32 {
    let Some((stream, bytes)) = LINE.try_with(RefCell::take).ok().flatten() else {
        return 0;
    };
    let error = stream == LINE_TO_STANDARD_ERROR;
    if to_task(error, &bytes) {
        return 0;
    }
    let written = if error {
        write_standard_error(&bytes).map_err(ConsoleError::Output)
    } else {
        write_print_line(&bytes, stdout)
    };
    match written {
        Ok(()) => 0,
        Err(failure) => {
            crate::emit_console_error(&failure);
            1
        }
    }
}

/// Writes a `PRINT` line to `stdout`, or to the descriptor when it is null.
#[allow(unsafe_code)] // fwrite has no safe API.
fn write_print_line(bytes: &[u8], stdout: *mut libc::FILE) -> Result<(), ConsoleError> {
    flush_pending_console_if_any()?;
    if stdout.is_null() {
        return libc_write_stdout(bytes).map_err(ConsoleError::Output);
    }
    StandardStream::Output
        .check_open()
        .map_err(ConsoleError::Output)?;
    // SAFETY: `bytes` is borrowed for the call and `stdout` is the C library's
    // standard output stream the caller loaded.
    let written = unsafe { libc::fwrite(bytes.as_ptr().cast(), 1, bytes.len(), stdout) };
    if written < bytes.len() {
        return Err(ConsoleError::Output(
            lost_output(io::Error::last_os_error()),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "console_tests.rs"]
mod tests;
