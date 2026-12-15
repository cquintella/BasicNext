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
    pub(super) const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;

    // SAFETY: foreign signatures match the Win32 Kernel32 ABI.
    unsafe extern "system" {
        fn GetStdHandle(standard_handle: u32) -> *mut c_void;
        fn GetConsoleMode(console_handle: *mut c_void, mode: *mut u32) -> i32;
        fn SetConsoleMode(console_handle: *mut c_void, mode: u32) -> i32;
        fn GetConsoleScreenBufferInfo(
            console_output: *mut c_void,
            console_screen_buffer_info: *mut ConsoleScreenBufferInfo,
        ) -> i32;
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
