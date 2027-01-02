// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Native runtime diagnostics. `bnc` renders each trap
//! site's diagnostic from the shared catalog at compile time; the runtime
//! only fills the facts known when the trap fires and prints the text. No
//! catalog text lives here.

use crate::task_abi::{STATUS_STOPPED, STATUS_TASK_FAILED};
use bn_abi::callback::BnCallbackError;
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char};
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set when a runtime trap terminates the process: live locals and handles at
/// a trap exit are expected and must not raise a second `INVALID_IR` report.
static TRAPPED: AtomicBool = AtomicBool::new(false);

pub(crate) fn mark_trapped() {
    TRAPPED.store(true, Ordering::Release);
}

pub(crate) fn has_trapped() -> bool {
    TRAPPED.load(Ordering::Acquire)
}

/// A failure inside a runtime function: its registry code and named facts
/// (the identity's schema arguments). `bni` builds its diagnostic from the
/// same record; natively the calling site prints it
/// (`bn_rt_trap_report_failure`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeFailure {
    pub code: &'static str,
    pub facts: Vec<(&'static str, String)>,
}

thread_local! {
    static LAST_FAILURE: RefCell<Option<RuntimeFailure>> = const { RefCell::new(None) };
}

/// Records `failure` for the calling site to report.
pub(crate) fn record_failure(failure: RuntimeFailure) {
    LAST_FAILURE.with(|last| *last.borrow_mut() = Some(failure));
}

/// Whether a runtime function recorded a failure the calling site has still to
/// report: 1 or 0. A site asks after a call whose result cannot say it.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_failed() -> i32 {
    crate::ffi_boundary_abi::guarded(1, || {
        LAST_FAILURE.with(|last| i32::from(last.borrow().is_some()))
    })
}

/// The value of `outcome`, or the default after recording why there is none
/// ([`bn_rt_failed`]).
pub(crate) fn value_or_failure<T: Default>(outcome: Result<T, RuntimeFailure>) -> T {
    LAST_FAILURE.with(|last| last.borrow_mut().take());
    outcome.unwrap_or_else(|failure| {
        record_failure(failure);
        T::default()
    })
}

/// The failures that end the program wherever they occur (0.7.md, "Isolation
/// and conformance"): the state every copy depends on can no longer be
/// trusted.
const FATAL_CODES: [&str; 2] = [
    crate::arc_abi::INVALID_IR_CODE,
    crate::library_stop_abi::CONTRACT_BROKEN,
];

/// Whether the diagnostic `code` ends the program, also in a task.
#[must_use]
pub fn ends_program(code: &str) -> bool {
    FATAL_CODES.contains(&code)
}

/// What was current when a run began, back when it ends.
struct OuterRun {
    /// The call site ([`LIBRARY_CALL_SITE`]).
    site: *const c_char,
    /// The diagnostic that is ending the run around it ([`ENDED`]).
    ended: Option<String>,
}

thread_local! {
    /// The runs a diagnostic ends alone that are under way on this thread, a
    /// task or a callback a library called.
    static RUNS: RefCell<Vec<OuterRun>> = const { RefCell::new(Vec::new()) };
    /// The first line of the diagnostic that ended the innermost run.
    static ENDED: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Whether this thread takes down the objects of a program that ended.
    static TAKING_DOWN: Cell<bool> = const { Cell::new(false) };
}

/// Runs `take_down`, which destroys what a program that ended still held: a
/// native destructor calls no function of it meanwhile
/// ([`refuses_callbacks`]).
pub fn taking_down<T>(take_down: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = TAKING_DOWN.try_with(|flag| flag.set(self.0));
        }
    }
    let _restore = Restore(
        TAKING_DOWN
            .try_with(|flag| flag.replace(true))
            .unwrap_or(true),
    );
    take_down()
}

/// Whether a function of the program that a native destructor calls now is left
/// out (0.7.md, "Zero strong → destructor"): a diagnostic is ending the run
/// around the call, or its program has ended.
#[must_use]
pub fn refuses_callbacks() -> bool {
    TAKING_DOWN.try_with(Cell::get).unwrap_or(true)
        || ENDED.with_borrow(Option::is_some)
        || RUNS.with_borrow(|runs| runs.last().is_some_and(|run| run.ended.is_some()))
}

/// Begins a task or a callback on this thread: until [`bn_rt_run_leave`], a
/// run-time diagnostic ends that run only.
#[allow(unsafe_code)] // C ABI export for the trampolines.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_run_enter() {
    crate::ffi_boundary_abi::guarded((), || {
        let site = LIBRARY_CALL_SITE.replace(std::ptr::null());
        let ended = ENDED.take();
        RUNS.with_borrow_mut(|runs| runs.push(OuterRun { site, ended }));
    });
}

/// Ends what [`bn_rt_run_enter`] began. A run that ended inside a library
/// member left that call's site behind: the caller's is current again.
#[allow(unsafe_code)] // C ABI export for the trampolines.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_run_leave() {
    crate::ffi_boundary_abi::guarded((), || {
        let outer = RUNS.with_borrow_mut(Vec::pop);
        ENDED.set(outer.and_then(|run| {
            LIBRARY_CALL_SITE.set(run.site);
            run.ended
        }));
    });
}

/// Whether the diagnostic just reported ended this run only: 1, and the
/// emitted code returns to its trampoline; or 0, and the program ends.
#[allow(unsafe_code)] // C ABI export for emitted trap exits.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_run_ended() -> i32 {
    crate::ffi_boundary_abi::guarded(0, || {
        ENDED
            .try_with(|ended| i32::from(ended.borrow().is_some()))
            .unwrap_or_default()
    })
}

/// The first line of the diagnostic that ended this run, once.
pub(crate) fn take_ended() -> Option<String> {
    ENDED.with(|ended| ended.borrow_mut().take())
}

/// Prints the diagnostic `text` and marks that it ended the run on this
/// thread, or, when none is under way, the program.
fn end_run_or_program(text: &str) {
    // A thread that ends its storage runs nothing of the program.
    let running = RUNS
        .try_with(|runs| !runs.borrow().is_empty())
        .unwrap_or(false);
    if !running {
        stop_program(text);
        return;
    }
    crate::console::write_task_error(format!("{text}\n").as_bytes());
    ENDED.with(|ended| *ended.borrow_mut() = Some(text.to_owned()));
}

/// Writes a line of the runtime itself to the error stream. A program that has
/// none gets no report: the number of the stream may name one of its own files.
pub(crate) fn write_report(text: &str) {
    let line = format!("{text}\n");
    let _ = crate::console::StandardStream::Error.write_all(line.as_bytes());
}

/// Prints the diagnostic `text`, the last output of the program.
fn stop_program(text: &str) {
    mark_trapped();
    before_report();
    write_report(text);
}

/// `Cause` of a task or a callback the diagnostic `text` ended: its code and
/// message, `CODE: message`, from its first line. The lines after it name the
/// source and stay out.
#[must_use]
pub fn diagnostic_cause(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    let line = line.replace('\0', "\\0");
    line.strip_prefix("error[")
        .and_then(|rest| rest.split_once("]: "))
        .map_or_else(
            || line.clone(),
            |(code, message)| format!("{code}: {message}"),
        )
}

/// Opens a named slot in rendered text: `\u{1}name\u{2}`.
const NAMED_END: char = '\u{2}';
/// Separates the entries of a site's set; an entry is `CODE\u{1e}text`.
const ENTRY: char = '\u{1d}';
const CODE_END: char = '\u{1e}';

/// Prints `failure` directly to stderr without reading or writing thread-local
/// storage, safe to invoke from `atexit` or TLS teardown handlers.
pub(crate) fn write_failure(failure: &RuntimeFailure) {
    before_report();
    write_report(&failure_text("", failure));
}

/// What the program printed, and what finished tasks wrote, comes before a
/// report, as under `bni`: the report follows it and the stop loses nothing.
fn before_report() {
    crate::console::restore_process_console();
    let _ = crate::console::libc_fflush();
    crate::console::forward_task_output();
    let _ = crate::console::libc_fflush();
}

/// Prints the recorded failure with the calling site's diagnostic for its
/// code (`set`: the texts `bnc` rendered for each identity the call can
/// raise, with named slots), or `error[CODE]: facts` when the set has none.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_trap_report_failure(set: *const c_char) {
    crate::ffi_boundary_abi::guarded((), || {
        // The null set is a broken invariant of the runtime itself.
        let fatal = set.is_null();
        let Some(failure) = LAST_FAILURE.with(|last| last.borrow_mut().take()) else {
            mark_trapped();
            return;
        };
        let fatal = fatal || ends_program(failure.code);
        let set = if set.is_null() {
            String::new()
        } else {
            // SAFETY: emitted code passes a NUL-terminated constant.
            unsafe { CStr::from_ptr(set) }
                .to_string_lossy()
                .into_owned()
        };
        let text = failure_text(&set, &failure);
        if fatal {
            stop_program(&text);
        } else {
            end_run_or_program(&text);
        }
    });
}

/// The text for `failure`: the set's entry for its code with the facts in
/// its slots, or `error[CODE]: facts` when the set has no such entry. The place
/// of a failure in a library body is filled before the facts, which may hold
/// any character.
fn failure_text(set: &str, failure: &RuntimeFailure) -> String {
    set.split(ENTRY)
        .find_map(|entry| {
            let (code, text) = entry.split_once(CODE_END)?;
            (code == failure.code).then(|| fill_named(&at_call_site(text), &failure.facts))
        })
        .unwrap_or_else(|| {
            let facts = failure
                .facts
                .iter()
                .map(|(_, value)| value.as_str())
                .collect::<Vec<_>>()
                .join("; ");
            format!("error[{}]: {facts}", failure.code)
        })
}

/// `text` with each named slot replaced by its fact.
fn fill_named(text: &str, facts: &[(&'static str, String)]) -> String {
    let mut filled = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(SLOT) {
        filled.push_str(&rest[..start]);
        let after = &rest[start + SLOT.len_utf8()..];
        let Some(end) = after.find(NAMED_END) else {
            filled.push_str(after);
            return filled;
        };
        let name = &after[..end];
        if let Some((_, value)) = facts.iter().find(|(fact, _)| *fact == name) {
            filled.push_str(value);
        }
        rest = &after[end + NAMED_END.len_utf8()..];
    }
    filled.push_str(rest);
    filled
}

/// Marks runtime fact `n` in rendered text: `\u{1}` followed by `0` or `1`.
const SLOT: char = '\u{1}';

/// `text` with each slot replaced by its fact.
fn fill(text: &str, facts: [i128; 2]) -> String {
    let mut filled = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != SLOT {
            filled.push(character);
            continue;
        }
        match characters.next() {
            Some('0') => filled.push_str(&facts[0].to_string()),
            Some('1') => filled.push_str(&facts[1].to_string()),
            Some(other) => filled.push(other),
            None => {}
        }
    }
    filled
}

/// Marks, in a trap a library member written in BN raises, where the
/// location block of the program's call goes (error.md; BDFL decision,
/// 2026-11-26).
const CALL_SITE: char = '\u{3}';
/// Starts a note line of such a trap: it takes the call site's indent.
const NOTE_INDENT: char = '\u{4}';
/// Ends the label that follows the call-site placeholder.
const LABEL_END: char = '\u{6}';
/// Separates a call site's location block from its note indent.
const SITE_FIELD: char = '\u{1f}';

thread_local! {
    /// This thread's call into a library member written in BN,
    /// `encoded location, indent, member and label offset`: its location and how a stop names it, set by emitted code around the call. Each
    /// thread has its own: an `ASYNC` task's call never moves the place a
    /// trap on another thread is reported at.
    static LIBRARY_CALL_SITE: Cell<*const c_char> = const { Cell::new(std::ptr::null()) };
    static LIBRARY_DESTRUCTOR: Cell<*const c_char> = const { Cell::new(std::ptr::null()) };
}

/// Sets the calling thread's call site, the one a trap inside a library body
/// on that thread is reported at; returns the previous one, which the caller
/// restores after the call.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_library_call_site(site: *const c_char) -> *const c_char {
    crate::ffi_boundary_abi::guarded(std::ptr::null(), || {
        LIBRARY_CALL_SITE.with(|slot| slot.replace(site))
    })
}

/// The call-site constant currently in use, whose storage is in the executable.
pub(crate) fn current_library_call_site() -> *const c_char {
    LIBRARY_CALL_SITE
        .try_with(Cell::get)
        .unwrap_or(std::ptr::null())
}

/// Names the destructor running for an implicit release, and returns the
/// previous name. An explicit call site still takes precedence.
#[allow(unsafe_code, reason = "C ABI export")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_library_destructor(member: *const c_char) -> *const c_char {
    crate::ffi_boundary_abi::guarded(std::ptr::null(), || {
        LIBRARY_DESTRUCTOR
            .try_with(|slot| slot.replace(member))
            .unwrap_or(std::ptr::null())
    })
}

#[allow(unsafe_code, reason = "reads a generated diagnostic constant")]
fn constant_text(text: *const c_char) -> String {
    if text.is_null() || !text.is_aligned() {
        return String::new();
    }
    // SAFETY: emitted code passes a NUL-terminated constant that lives
    // as long as the program.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

fn call_site_text() -> String {
    constant_text(current_library_call_site())
}

/// The name of the explicitly called member, or the destructor an implicit
/// release reached when there is no explicitly called member.
pub(crate) fn called_member() -> Option<String> {
    call_site_text()
        .split(SITE_FIELD)
        .nth(2)
        .filter(|member| !member.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            let member = constant_text(
                LIBRARY_DESTRUCTOR
                    .try_with(Cell::get)
                    .unwrap_or(std::ptr::null()),
            );
            (!member.is_empty()).then_some(member)
        })
}

/// `text` with a library trap's marks replaced by the current call site.
fn at_call_site(text: &str) -> String {
    if !text.contains(CALL_SITE) {
        return text.to_owned();
    }
    let site = call_site_text();
    let mut fields = site.split(SITE_FIELD);
    let mut block = fields
        .next()
        .and_then(bn_types::text::unhex)
        .unwrap_or_default();
    let indent = fields.next().unwrap_or("  ");
    let offset = fields
        .nth(1)
        .and_then(|offset| offset.parse::<usize>().ok());
    let (head, rest) = text.split_once(CALL_SITE).unwrap_or((text, ""));
    let (label, notes) = rest.split_once(LABEL_END).unwrap_or(("", rest));
    if let Some(offset) = offset.filter(|offset| block.is_char_boundary(*offset)) {
        block.insert_str(offset, label);
    }
    let notes = notes.replace(NOTE_INDENT, indent);
    format!("{head}{block}{notes}")
}

/// Prints the diagnostic of a trap site to standard error. The emitted code
/// then leaves through its trap exit (status 1), as `bni` does. Each runtime
/// fact arrives as two 64-bit halves: an `i128` argument has no common C ABI
/// (Win64 LLVM and Rust disagree on it; the call crashed).
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_trap_report(
    text: *const c_char,
    first_low: u64,
    first_high: i64,
    second_low: u64,
    second_high: i64,
) {
    crate::ffi_boundary_abi::guarded((), || {
        report(
            text,
            [join(first_low, first_high), join(second_low, second_high)],
        );
    });
}

/// The `i128` whose low and high 64 bits are `low` and `high`.
const fn join(low: u64, high: i64) -> i128 {
    ((high as i128) << 64) | (low as i128)
}

/// [`bn_rt_trap_report`] for `bn_rt`'s own callers.
#[allow(unsafe_code)] // Reads the site's NUL-terminated constant.
pub fn report(text: *const c_char, [first, second]: [i128; 2]) {
    if text.is_null() {
        mark_trapped();
        return;
    }
    // SAFETY: emitted code passes a NUL-terminated constant.
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    end_run_or_program(&at_call_site(&fill(&text, [first, second])));
}

/// `Error.Message` of an `AWAIT` whose task ran `STOP code`, the same on
/// both backends.
#[must_use]
pub fn stopped_message(code: i32) -> String {
    bn_catalog::fill("frontend", "msg.core_task_stopped", &[("code", &code)])
}

/// Writes the outcome of a run a diagnostic ended to `out_error` and returns the
/// failing status its trampoline returns: `TASK_FAILED`, which no returned
/// `Error` gives as a status. `Cause` is the diagnostic's code and message.
/// `bnc`'s trampoline calls it, and `bni`'s through [`write_task_failure`].
#[allow(unsafe_code, reason = "C ABI export writing a caller-owned error cell")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_task_failed(out_error: *mut BnCallbackError) -> u32 {
    crate::ffi_boundary_abi::guarded(STATUS_TASK_FAILED.cast_unsigned(), || {
        let text = crate::trap_abi::take_ended().unwrap_or_default();
        write_task_failure(out_error, &crate::trap_abi::diagnostic_cause(&text))
    })
}

/// [`bn_rt_task_failed`] for a run whose diagnostic has `cause`.
#[allow(unsafe_code, reason = "writes a caller-owned error cell")]
pub fn write_task_failure(out_error: *mut BnCallbackError, cause: &str) -> u32 {
    if !out_error.is_null() && out_error.is_aligned() {
        let text =
            |text: &str| crate::string::c_string_from_bytes(bn_abi::report_prefix(text).as_bytes());
        // SAFETY: `out_error` is non-null, aligned and the trampoline's writable error cell.
        unsafe {
            *out_error = BnCallbackError {
                code: STATUS_TASK_FAILED.cast_unsigned(),
                cause: text(cause),
                ..BnCallbackError::empty()
            };
        }
    }
    STATUS_TASK_FAILED.cast_unsigned()
}

/// Writes the `STOPPED` outcome of a task that ran `STOP code` to
/// `out_error` and returns the failing status a task trampoline returns.
/// `bnc`'s trampoline calls it where the task's `$stopping` flag is set.
#[allow(unsafe_code, reason = "C ABI export writing a caller-owned error cell")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_task_stopped(out_error: *mut BnCallbackError, code: i32) -> u32 {
    crate::ffi_boundary_abi::guarded(STATUS_STOPPED.cast_unsigned(), || {
        if !out_error.is_null() {
            let message = stopped_message(code);
            let text = crate::string::c_string_from_bytes(message.as_bytes());
            let length = if text.is_null() {
                0
            } else {
                u32::try_from(message.len()).unwrap_or(u32::MAX)
            };
            // SAFETY: `out_error` is non-null and the trampoline's writable error cell.
            unsafe {
                *out_error = BnCallbackError {
                    code: STATUS_STOPPED.cast_unsigned(),
                    message: text,
                    message_length: length,
                    ..BnCallbackError::empty()
                };
            }
        }
        STATUS_STOPPED.cast_unsigned()
    })
}

#[cfg(test)]
#[path = "trap_abi_tests.rs"]
mod tests;

/// [`bn_core_memory::region_length`] for native code: `count` is the `i128`
/// split into its low and high halves. Returns 0 when the region may be
/// allocated, else 1 after recording the failure for the calling site
/// ([`bn_rt_trap_report_failure`]).
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_region_length(low: u64, high: i64, element_bytes: u64) -> i32 {
    crate::ffi_boundary_abi::guarded(1, || {
        let count = (i128::from(high) << 64) | i128::from(low);
        match bn_core_memory::region_length(count, element_bytes) {
            Ok(_) => 0,
            Err(failure) => {
                record_failure(RuntimeFailure {
                    code: failure.code,
                    facts: vec![("detail", failure.detail.to_owned())],
                });
                1
            }
        }
    })
}
