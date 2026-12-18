// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! TTY window size. Same ioctl/Win32 query the interpreter used.

/// Columns and rows of stdout when it is a terminal.
#[cfg(all(
    unix,
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd"
    )
))]
#[must_use]
#[allow(unsafe_code)] // Narrow ioctl TIOCGWINSZ; no Rust memory is retained by the kernel.
pub(crate) fn terminal_dimensions() -> Option<(i128, i128)> {
    use std::os::raw::{c_int, c_ulong};

    #[repr(C)]
    struct WinSize {
        row: u16,
        col: u16,
        xpixel: u16,
        ypixel: u16,
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    const TIOCGWINSZ: c_ulong = 0x5413;
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    const TIOCGWINSZ: c_ulong = 0x4008_7468;

    // SAFETY: the foreign signature matches the C or system function this module calls.
    unsafe extern "C" {
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    }

    let mut size = WinSize {
        row: 0,
        col: 0,
        xpixel: 0,
        ypixel: 0,
    };
    // SAFETY: the call queries this process's stdout console and does not keep the pointer.
    if unsafe { ioctl(1, TIOCGWINSZ, &raw mut size) } != 0 || size.col == 0 || size.row == 0 {
        return None;
    }
    Some((i128::from(size.col), i128::from(size.row)))
}

#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd"
    ))
))]
#[must_use]
pub(crate) fn terminal_dimensions() -> Option<(i128, i128)> {
    None
}

#[cfg(windows)]
#[allow(unsafe_code)] // Narrow BDFL-approved Win32 console queries; no Rust memory is retained by Windows.
mod win32 {
    use std::ffi::c_void;
    use std::sync::Once;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    #[repr(C)]
    struct Coord {
        x: i16,
        y: i16,
    }

    #[repr(C)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }

    #[repr(C)]
    struct ConsoleScreenBufferInfo {
        size: Coord,
        cursor_position: Coord,
        attributes: u16,
        window: SmallRect,
        maximum_window_size: Coord,
    }

    const STD_OUTPUT_HANDLE: u32 = u32::MAX - 10;
    const STD_INPUT_HANDLE: u32 = u32::MAX - 9;
    pub(super) const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;
    const ENABLE_PROCESSED_INPUT: u32 = 0x0001;
    const ENABLE_LINE_INPUT: u32 = 0x0002;
    const ENABLE_ECHO_INPUT: u32 = 0x0004;
    const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x0200;
    const KEY_EVENT_TYPE: u16 = 0x0001;
    const FOCUS_EVENT_TYPE: u16 = 0x0010;

    static WIN_KB_ACTIVE: AtomicBool = AtomicBool::new(false);
    static WIN_KB_SAVED_MODE: AtomicU32 = AtomicU32::new(0);
    static WIN_CTRL_HANDLER_INSTALLED: Once = Once::new();

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeyEventRecord {
        key_down: i32,
        repeat_count: u16,
        virtual_key_code: u16,
        virtual_scan_code: u16,
        unicode_char: u16,
        control_key_state: u32,
    }

    #[repr(C)]
    union EventUnion {
        key_event: KeyEventRecord,
        /// `FOCUS_EVENT_RECORD.bSetFocus`.
        focus_set: i32,
        _padding: [u32; 4],
    }

    #[repr(C)]
    struct InputRecord {
        event_type: u16,
        _reserved: u16,
        event: EventUnion,
    }

    const _: () = {
        assert!(std::mem::size_of::<KeyEventRecord>() == 16);
        assert!(std::mem::size_of::<InputRecord>() == 20);
    };

    // SAFETY: foreign signatures match the Win32 Kernel32 ABI.
    unsafe extern "system" {
        fn GetStdHandle(standard_handle: u32) -> *mut c_void;
        fn GetConsoleMode(console_handle: *mut c_void, mode: *mut u32) -> i32;
        fn SetConsoleMode(console_handle: *mut c_void, mode: u32) -> i32;
        fn SetConsoleCtrlHandler(
            handler_routine: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
        fn GetConsoleScreenBufferInfo(
            console_output: *mut c_void,
            console_screen_buffer_info: *mut ConsoleScreenBufferInfo,
        ) -> i32;
        fn GetNumberOfConsoleInputEvents(console_input: *mut c_void, count: *mut u32) -> i32;
        fn ReadConsoleInputW(
            console_input: *mut c_void,
            buffer: *mut InputRecord,
            length: u32,
            events_read: *mut u32,
        ) -> i32;
    }

    fn stdin_handle() -> Option<*mut c_void> {
        let invalid = std::ptr::without_provenance_mut::<c_void>(usize::MAX);
        // SAFETY: GetStdHandle expects STD_INPUT_HANDLE constant.
        let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if handle.is_null() || handle == invalid {
            None
        } else {
            Some(handle)
        }
    }

    unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> i32 {
        if WIN_KB_ACTIVE.swap(false, Ordering::AcqRel)
            && let Some(handle) = stdin_handle()
        {
            let original = WIN_KB_SAVED_MODE.load(Ordering::Acquire);
            // SAFETY: best-effort restore of previously saved stdin console mode.
            let _ = unsafe { SetConsoleMode(handle, original) };
        }
        // Return FALSE (0) so default process termination proceeds.
        0
    }

    pub(super) fn enable_keyboard_raw() -> std::io::Result<u32> {
        let Some(handle) = stdin_handle() else {
            return Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
        };
        let mut original = 0_u32;
        // SAFETY: `original` is a stack-local u32 out slot.
        if unsafe { GetConsoleMode(handle, &raw mut original) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let raw = (original
            & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_VIRTUAL_TERMINAL_INPUT))
            | ENABLE_PROCESSED_INPUT;
        // SAFETY: updates console input mode on this process's stdin handle.
        if unsafe { SetConsoleMode(handle, raw) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        WIN_KB_SAVED_MODE.store(original, Ordering::Release);
        WIN_KB_ACTIVE.store(true, Ordering::Release);
        WIN_CTRL_HANDLER_INSTALLED.call_once(|| {
            // SAFETY: registers process-wide Win32 console control handler for Ctrl+C/Break/Close.
            let _ = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), 1) };
        });
        Ok(original)
    }

    pub(super) fn restore_keyboard_raw(original: u32) {
        WIN_KB_ACTIVE.store(false, Ordering::Release);
        if let Some(handle) = stdin_handle() {
            // SAFETY: best-effort restore of previously captured stdin console mode.
            let _ = unsafe { SetConsoleMode(handle, original) };
        }
    }

    pub(super) fn drain_keyboard_events(
        state: &mut bn_core_text::keyboard::KeyboardState,
    ) -> std::io::Result<()> {
        const MAX_EVENTS_PER_DRAIN: u32 = 256;
        const CHUNK_CAP: u32 = 64;
        let Some(handle) = stdin_handle() else {
            return Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
        };
        let mut total_read = 0_u32;
        while total_read < MAX_EVENTS_PER_DRAIN {
            let mut available = 0_u32;
            // SAFETY: re-queried before every read to eliminate TOCTOU blocking.
            if unsafe { GetNumberOfConsoleInputEvents(handle, &raw mut available) } == 0 {
                return Err(std::io::Error::last_os_error());
            }
            if available == 0 {
                break;
            }
            let chunk = available
                .min(CHUNK_CAP)
                .min(MAX_EVENTS_PER_DRAIN - total_read);
            let mut records = std::mem::MaybeUninit::<[InputRecord; 64]>::uninit();
            let mut read = 0_u32;
            // SAFETY: `records` has capacity 64 >= `chunk`, and `read` is stack-local.
            if unsafe {
                ReadConsoleInputW(handle, records.as_mut_ptr().cast(), chunk, &raw mut read)
            } == 0
            {
                return Err(std::io::Error::last_os_error());
            }
            if read == 0 {
                break;
            }
            let count = usize::try_from(read).unwrap_or(0).min(64);
            let base = records.as_ptr().cast::<InputRecord>();
            for idx in 0..count {
                // SAFETY: `idx < count <= read`, so `base.add(idx)` was initialized by ReadConsoleInputW.
                let record = unsafe { base.add(idx).read() };
                if record.event_type == KEY_EVENT_TYPE {
                    // SAFETY: `event_type == KEY_EVENT_TYPE` guarantees `key_event` is active.
                    let key = unsafe { record.event.key_event };
                    let repeats = key.repeat_count.clamp(1, 16);
                    for _ in 0..repeats {
                        state.feed_win32_record(bn_core_text::keyboard::Win32KeyRecord {
                            virtual_key: key.virtual_key_code,
                            scan_code: key.virtual_scan_code,
                            unicode_char: key.unicode_char,
                            key_down: key.key_down != 0,
                            control_key_state: key.control_key_state,
                        });
                    }
                } else if record.event_type == FOCUS_EVENT_TYPE {
                    // SAFETY: `event_type == FOCUS_EVENT_TYPE` guarantees `focus_set` is active.
                    if unsafe { record.event.focus_set } == 0 {
                        // No key-up arrives for keys held when focus leaves.
                        state.release_all_keys();
                    }
                }
            }
            total_read = total_read.saturating_add(read);
        }
        Ok(())
    }

    fn stdout_handle() -> Option<*mut c_void> {
        let invalid = std::ptr::without_provenance_mut::<c_void>(usize::MAX);
        // SAFETY: GetStdHandle expects STD_OUTPUT_HANDLE constant.
        let handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        if handle.is_null() || handle == invalid {
            None
        } else {
            Some(handle)
        }
    }

    pub(super) fn console_mode() -> Option<u32> {
        let handle = stdout_handle()?;
        let mut mode = 0_u32;
        // SAFETY: `mode` is a stack-local u32 out slot.
        if unsafe { GetConsoleMode(handle, &raw mut mode) } == 0 {
            return None;
        }
        Some(mode)
    }

    pub(super) fn enable_vt_once() {
        static ENABLED: Once = Once::new();
        ENABLED.call_once(|| {
            if let Some(handle) = stdout_handle() {
                let mut mode = 0_u32;
                // SAFETY: `mode` is a stack-local u32 out slot.
                if unsafe { GetConsoleMode(handle, &raw mut mode) } != 0
                    && (mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING) == 0
                {
                    // SAFETY: best-effort enable of VT processing on this process stdout handle.
                    let _ = unsafe {
                        SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING)
                    };
                }
            }
        });
    }

    pub(super) fn buffer_dimensions() -> Option<(i128, i128)> {
        let handle = stdout_handle()?;
        let mut info = std::mem::MaybeUninit::<ConsoleScreenBufferInfo>::uninit();
        // SAFETY: queries stdout buffer dimensions without retaining the pointer.
        if unsafe { GetConsoleScreenBufferInfo(handle, info.as_mut_ptr()) } == 0 {
            return None;
        }
        // SAFETY: GetConsoleScreenBufferInfo succeeded and initialized `info`.
        let info = unsafe { info.assume_init() };
        let cols = i128::from(info.window.right) - i128::from(info.window.left) + 1;
        let rows = i128::from(info.window.bottom) - i128::from(info.window.top) + 1;
        if cols <= 0 || rows <= 0 {
            return None;
        }
        Some((cols, rows))
    }
}

#[cfg(windows)]
#[must_use]
pub(crate) fn terminal_dimensions() -> Option<(i128, i128)> {
    win32::buffer_dimensions()
}

#[cfg(not(any(unix, windows)))]
#[must_use]
pub(crate) fn terminal_dimensions() -> Option<(i128, i128)> {
    None
}

/// Supported color count from standard environment variables (`NO_COLOR`,
/// `COLORTERM`, `TERM`): `0`, `16`, `256`, or `16777216`.
#[must_use]
pub(crate) fn num_colors_from_env(
    no_color: Option<&str>,
    colorterm: Option<&str>,
    term: Option<&str>,
) -> i32 {
    if no_color.is_some_and(|value| !value.is_empty()) {
        return 0;
    }
    if colorterm.is_some_and(|value| {
        value.eq_ignore_ascii_case("truecolor") || value.eq_ignore_ascii_case("24bit")
    }) {
        return 16_777_216;
    }
    if term.is_some_and(|value| value.to_ascii_lowercase().contains("256color")) {
        return 256;
    }
    if term.is_none_or(|value| value.is_empty() || value.eq_ignore_ascii_case("dumb")) {
        return 0;
    }
    16
}

/// Enables ANSI/VT escape processing on Windows consoles once (no-op elsewhere).
pub(crate) fn ensure_vt_enabled() {
    #[cfg(windows)]
    win32::enable_vt_once();
}

/// Whether `NO_COLOR` is set to a non-empty value (including non-UTF-8).
fn no_color_set() -> bool {
    let policy = bn_host_env::Policy { allowed: true };
    match bn_host_env::get(bn_catalog::console::ENV_NO_COLOR, &policy) {
        Ok(value) => !value.is_empty(),
        Err(failure) => failure.code == bn_host_env::INVALID_UTF8,
    }
}

/// Queries the terminal's supported color count (`0`, `16`, `256`, or `16777216`).
#[cfg(unix)]
#[must_use]
pub(crate) fn terminal_num_colors() -> i32 {
    if no_color_set() {
        return 0;
    }
    let policy = bn_host_env::Policy { allowed: true };
    let colorterm = bn_host_env::get(bn_catalog::console::ENV_COLORTERM, &policy).ok();
    let term = bn_host_env::get(bn_catalog::console::ENV_TERM, &policy).ok();
    num_colors_from_env(None, colorterm.as_deref(), term.as_deref())
}

#[cfg(windows)]
#[must_use]
pub(crate) fn terminal_num_colors() -> i32 {
    if no_color_set() {
        return 0;
    }
    let policy = bn_host_env::Policy { allowed: true };
    let colorterm = bn_host_env::get(bn_catalog::console::ENV_COLORTERM, &policy).ok();
    if colorterm.as_deref().is_some_and(|value| {
        value.eq_ignore_ascii_case("truecolor") || value.eq_ignore_ascii_case("24bit")
    }) {
        win32::enable_vt_once();
        return 16_777_216;
    }
    win32::enable_vt_once();
    match win32::console_mode() {
        Some(mode) if (mode & win32::ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0 => 16_777_216,
        Some(_) => 16,
        None => 0,
    }
}

#[cfg(not(any(unix, windows)))]
#[must_use]
pub(crate) fn terminal_num_colors() -> i32 {
    0
}

// Flags 1 (disambiguate) | 2 (report event types) | 4 (report alternate keys) | 8 (report all keys).
const KITTY_PUSH_EVENTS: &[u8] = b"\x1b[>15u";
const KITTY_POP_EVENTS: &[u8] = b"\x1b[<u";

#[cfg(unix)]
#[allow(unsafe_code)] // Async-signal-safe POSIX signal restoration for active raw terminal mode.
mod posix_signal {
    use std::cell::UnsafeCell;
    use std::mem::MaybeUninit;
    use std::sync::Once;
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

    use super::KITTY_POP_EVENTS;

    // 0 = inactive, 1 = updating, 2 = active, 3 = restoring (terminal state on signal)
    static STATE: AtomicU8 = AtomicU8::new(0);
    static KITTY_ACTIVE: AtomicBool = AtomicBool::new(false);
    static INSTALLED: Once = Once::new();

    struct SavedTermios(UnsafeCell<MaybeUninit<libc::termios>>);

    // SAFETY: `SavedTermios` is written only under the process keyboard mutex after an
    // atomic `0 -> 1` transition, and read by the signal handler only after an atomic
    // `2 -> 3` (terminal) transition with `Ordering::Acquire`. Because state `3` never
    // returns to `0`, no concurrent write can race with the signal handler's read.
    unsafe impl Sync for SavedTermios {}

    static SAVED: SavedTermios = SavedTermios(UnsafeCell::new(MaybeUninit::uninit()));

    extern "C" fn handle_termination_signal(sig: libc::c_int) {
        if STATE
            .compare_exchange(2, 3, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            if KITTY_ACTIVE.swap(false, Ordering::AcqRel) {
                // SAFETY: `write(2)` is async-signal-safe; writes static bytes to fd 1.
                let _ = unsafe {
                    libc::write(
                        libc::STDOUT_FILENO,
                        KITTY_POP_EVENTS.as_ptr().cast(),
                        KITTY_POP_EVENTS.len(),
                    )
                };
            }
            // SAFETY: `STATE == 2 -> 3` (Acquire, terminal) guarantees `SAVED` is
            // initialized and will never be mutated again.
            let ptr = unsafe { (*SAVED.0.get()).as_ptr() };
            // SAFETY: `tcsetattr` is async-signal-safe and `ptr` points to initialized `termios`.
            let _ = unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, ptr) };
        }
        // SAFETY: `libc::sigaction` is a C POD struct whose all-zero state is valid.
        let mut sa: libc::sigaction = unsafe { std::mem::zeroed() };
        sa.sa_sigaction = libc::SIG_DFL;
        // SAFETY: `sa.sa_mask` is a valid stack-local `sigset_t`; async-signal-safe.
        unsafe { libc::sigemptyset(&raw mut sa.sa_mask) };
        // SAFETY: `sigaction` is async-signal-safe; resets `sig` to `SIG_DFL`.
        let _ = unsafe { libc::sigaction(sig, &raw const sa, std::ptr::null_mut()) };
        // SAFETY: `raise` is async-signal-safe; re-raises `sig` under default disposition.
        let _ = unsafe { libc::raise(sig) };
    }

    pub(super) fn publish(original: libc::termios, kitty_enabled: bool) {
        if STATE
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        // SAFETY: caller holds the process keyboard mutex and the atomic `0 -> 1`
        // transition guarantees exclusive access to `SAVED`.
        unsafe {
            (*SAVED.0.get()).write(original);
        }
        KITTY_ACTIVE.store(kitty_enabled, Ordering::Release);
        STATE.store(2, Ordering::Release);
        INSTALLED.call_once(|| {
            let signals = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];
            for sig in signals {
                // SAFETY: `libc::sigaction` is a C POD struct whose all-zero state is valid.
                let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
                // SAFETY: queries current signal disposition into stack-local `old`.
                if unsafe { libc::sigaction(sig, std::ptr::null(), &raw mut old) } == 0
                    && old.sa_sigaction == libc::SIG_DFL
                {
                    // SAFETY: `libc::sigaction` is a C POD struct whose all-zero state is valid.
                    let mut sa: libc::sigaction = unsafe { std::mem::zeroed() };
                    sa.sa_sigaction = handle_termination_signal as *const () as usize;
                    // SAFETY: `sa.sa_mask` is a valid stack-local `sigset_t`.
                    unsafe { libc::sigemptyset(&raw mut sa.sa_mask) };
                    for masked in signals {
                        // SAFETY: blocks sibling termination signals so restore cannot be preempted.
                        unsafe { libc::sigaddset(&raw mut sa.sa_mask, masked) };
                    }
                    sa.sa_flags = libc::SA_RESETHAND;
                    // SAFETY: installs async-signal-safe termination handler for `sig`.
                    let _ = unsafe { libc::sigaction(sig, &raw const sa, std::ptr::null_mut()) };
                }
            }
        });
    }

    pub(super) fn set_kitty_active(active: bool) {
        KITTY_ACTIVE.store(active, Ordering::Release);
    }

    pub(super) fn clear() {
        if STATE
            .compare_exchange(2, 0, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            KITTY_ACTIVE.store(false, Ordering::Release);
        }
    }

    pub(super) fn raise_sigint() {
        // SAFETY: standard POSIX self-signal.
        let _ = unsafe { libc::raise(libc::SIGINT) };
    }
}

/// Raises `SIGINT` on POSIX after restoring keyboard mode (used for Kitty-encoded `Ctrl+C`).
pub(crate) fn raise_sigint() {
    #[cfg(unix)]
    posix_signal::raise_sigint();
}

/// Whether standard input is attached to an interactive terminal.
#[must_use]
pub(crate) fn is_stdin_tty() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal()
}

/// Active OS keyboard raw/cbreak state saved for automatic restoration.
pub(crate) struct RawKeyboardMode {
    #[cfg(unix)]
    original: libc::termios,
    #[cfg(unix)]
    kitty_enabled: bool,
    /// Bytes the user typed while the runtime waited for the Kitty support answer.
    #[cfg(unix)]
    early_input: Vec<u8>,
    #[cfg(windows)]
    original: u32,
}

impl RawKeyboardMode {
    /// Takes the input read while the mode was being entered, for the decoder.
    #[must_use]
    pub(crate) fn take_early_input(&mut self) -> Vec<u8> {
        #[cfg(unix)]
        {
            std::mem::take(&mut self.early_input)
        }
        #[cfg(not(unix))]
        {
            Vec::new()
        }
    }

    #[must_use]
    pub(crate) const fn supports_key_up(&self) -> bool {
        #[cfg(unix)]
        {
            self.kitty_enabled
        }
        #[cfg(windows)]
        {
            true
        }
        #[cfg(not(any(unix, windows)))]
        {
            false
        }
    }
}

/// Value of `BN_KEYBOARD_KITTY` that opts in to the Kitty Keyboard Protocol.
#[cfg(unix)]
const KITTY_OPT_IN_VALUE: &str = "1";
/// How long the runtime waits for the terminal to answer the Kitty support query.
#[cfg(unix)]
const KITTY_QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1000);
/// Bound on the bytes read while waiting for that answer.
#[cfg(unix)]
const KITTY_QUERY_MAX_BYTES: usize = 512;
/// Size of one read from standard input.
#[cfg(unix)]
const STDIN_CHUNK_BYTES: usize = 64;

/// Whether the user opted in to the Kitty Keyboard Protocol (`BN_KEYBOARD_KITTY=1`).
#[cfg(unix)]
fn kitty_opted_in() -> bool {
    let policy = bn_host_env::Policy { allowed: true };
    bn_host_env::get(bn_catalog::console::ENV_BN_KEYBOARD_KITTY, &policy)
        .is_ok_and(|value| value == KITTY_OPT_IN_VALUE)
}

/// Result of one bounded wait-and-read on standard input.
#[cfg(unix)]
enum StdinRead {
    /// This many bytes were read into the buffer.
    Bytes(usize),
    /// Nothing to read before the timeout, or the wait was interrupted.
    Idle,
}

/// Waits up to `timeout_ms` for standard input (fd 0) and reads at most `buf.len()` bytes.
#[cfg(unix)]
#[allow(unsafe_code)] // POSIX poll(2) + read(2) on fd 0 into the caller's bounded buffer.
fn read_stdin_within(buf: &mut [u8], timeout_ms: i32) -> std::io::Result<StdinRead> {
    let mut pfd = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `pfd` is a valid single-element pollfd owned by this frame.
    let ready = unsafe { libc::poll(&raw mut pfd, 1, timeout_ms) };
    if ready < 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::Interrupted {
            return Ok(StdinRead::Idle);
        }
        return Err(err);
    }
    if ready == 0 {
        return Ok(StdinRead::Idle);
    }
    if (pfd.revents & libc::POLLIN) == 0 {
        if (pfd.revents & (libc::POLLERR | libc::POLLNVAL | libc::POLLHUP)) != 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
        }
        return Ok(StdinRead::Idle);
    }
    // SAFETY: `buf` is a valid writable slice of `buf.len()` bytes borrowed for this call.
    let n = unsafe { libc::read(libc::STDIN_FILENO, buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 {
        let err = std::io::Error::last_os_error();
        if matches!(
            err.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
        ) {
            return Ok(StdinRead::Idle);
        }
        return Err(err);
    }
    match usize::try_from(n) {
        Ok(0) if (pfd.revents & libc::POLLHUP) != 0 => {
            Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
        }
        Ok(count) if count > 0 => Ok(StdinRead::Bytes(count.min(buf.len()))),
        _ => Ok(StdinRead::Idle),
    }
}

/// Asks the terminal whether it speaks the Kitty Keyboard Protocol. Returns the
/// answer and every other byte read while waiting, for the decoder.
#[cfg(unix)]
fn probe_kitty_support() -> (bool, Vec<u8>) {
    use bn_core_text::keyboard::{KITTY_SUPPORT_QUERY, KittyProbe, scan_kitty_probe};
    use std::io::Write;

    let mut received = Vec::new();
    {
        let mut stdout = std::io::stdout().lock();
        if stdout.write_all(KITTY_SUPPORT_QUERY).is_err() || stdout.flush().is_err() {
            return (false, received);
        }
    }
    let deadline = std::time::Instant::now() + KITTY_QUERY_TIMEOUT;
    let mut chunk = [0_u8; STDIN_CHUNK_BYTES];
    loop {
        if let KittyProbe::Answered { supported, other } = scan_kitty_probe(&received) {
            return (supported, other);
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() || received.len() >= KITTY_QUERY_MAX_BYTES {
            return (false, received);
        }
        let timeout_ms = i32::try_from(remaining.as_millis())
            .unwrap_or(i32::MAX)
            .max(1);
        match read_stdin_within(&mut chunk, timeout_ms) {
            Ok(StdinRead::Bytes(count)) => {
                received.extend_from_slice(chunk.get(..count).unwrap_or_default());
            }
            Ok(StdinRead::Idle) => {}
            Err(_) => return (false, received),
        }
    }
}

#[cfg(unix)]
#[allow(unsafe_code)] // Narrow POSIX termios cbreak setup on fd 0; no Rust memory retained.
pub(crate) fn enable_keyboard_raw() -> std::io::Result<RawKeyboardMode> {
    use std::io::{IsTerminal, Write};

    let mut original = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: queries termios of stdin (fd 0) into stack-local `original`.
    if unsafe { libc::tcgetattr(libc::STDIN_FILENO, original.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `tcgetattr` succeeded and initialized `original`.
    let original = unsafe { original.assume_init() };
    let mut raw = original;
    raw.c_iflag &= !libc::IXON;
    raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ECHONL);
    raw.c_cc[libc::VMIN] = 0;
    raw.c_cc[libc::VTIME] = 0;
    // Publish saved termios before mutating stdin so a signal arriving during
    // tcsetattr/Kitty setup still restores the original terminal mode.
    posix_signal::publish(original, false);
    // SAFETY: applies non-canonical no-echo mode (keeping ISIG) on stdin (fd 0).
    if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw const raw) } != 0 {
        let err = std::io::Error::last_os_error();
        posix_signal::clear();
        return Err(err);
    }
    let mut applied = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: verifies POSIX tcsetattr actually cleared ICANON and ECHO.
    let verified = unsafe { libc::tcgetattr(libc::STDIN_FILENO, applied.as_mut_ptr()) } == 0
        && (unsafe { applied.assume_init() }.c_lflag & (libc::ICANON | libc::ECHO)) == 0;
    if !verified {
        // SAFETY: best-effort restore of original termios on partial apply.
        let _ = unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw const original) };
        posix_signal::clear();
        return Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
    }
    let (supported, early_input) = if kitty_opted_in() && std::io::stdout().is_terminal() {
        probe_kitty_support()
    } else {
        (false, Vec::new())
    };
    let kitty_enabled = if supported {
        posix_signal::set_kitty_active(true);
        let mut stdout = std::io::stdout().lock();
        let ok = stdout.write_all(KITTY_PUSH_EVENTS).is_ok() && stdout.flush().is_ok();
        if !ok {
            posix_signal::set_kitty_active(false);
        }
        ok
    } else {
        false
    };
    Ok(RawKeyboardMode {
        original,
        kitty_enabled,
        early_input,
    })
}

#[cfg(unix)]
#[allow(unsafe_code)] // Narrow POSIX termios restore on fd 0.
pub(crate) fn restore_keyboard_raw(mode: &RawKeyboardMode) {
    use std::io::{IsTerminal, Write};

    if mode.kitty_enabled && std::io::stdout().is_terminal() {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(KITTY_POP_EVENTS);
        let _ = stdout.flush();
    }
    // SAFETY: best-effort restore of original stdin termios captured before raw entry.
    let _ = unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw const mode.original) };
    // Clear signal state only after Kitty pop and tcsetattr complete (both are idempotent).
    posix_signal::clear();
}

#[cfg(unix)]
pub(crate) fn drain_keyboard_input(
    state: &mut bn_core_text::keyboard::KeyboardState,
    now_ms: u64,
) -> std::io::Result<()> {
    const MAX_CHUNKS: usize = 16;
    let mut buf = [0_u8; STDIN_CHUNK_BYTES];
    let mut saturated = true;
    for _ in 0..MAX_CHUNKS {
        match read_stdin_within(&mut buf, 0)? {
            StdinRead::Bytes(count) => {
                state.feed_bytes_at(buf.get(..count).unwrap_or_default(), now_ms);
            }
            StdinRead::Idle => {
                saturated = false;
                break;
            }
        }
    }
    if !saturated {
        state.finish_pending_escape_at(now_ms);
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn enable_keyboard_raw() -> std::io::Result<RawKeyboardMode> {
    let original = win32::enable_keyboard_raw()?;
    Ok(RawKeyboardMode { original })
}

#[cfg(windows)]
pub(crate) fn restore_keyboard_raw(mode: &RawKeyboardMode) {
    win32::restore_keyboard_raw(mode.original);
}

#[cfg(windows)]
pub(crate) fn drain_keyboard_input(
    state: &mut bn_core_text::keyboard::KeyboardState,
    _now_ms: u64,
) -> std::io::Result<()> {
    win32::drain_keyboard_events(state)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn enable_keyboard_raw() -> std::io::Result<RawKeyboardMode> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn restore_keyboard_raw(_mode: &RawKeyboardMode) {}

#[cfg(not(any(unix, windows)))]
pub(crate) fn drain_keyboard_input(
    _state: &mut bn_core_text::keyboard::KeyboardState,
    _now_ms: u64,
) -> std::io::Result<()> {
    Ok(())
}
