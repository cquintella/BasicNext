// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Resource limits for core networking and async dispatch, parsed once from
//! the embedded `config/limits.toml` registry.

use std::sync::OnceLock;

/// Limits of the toolchain on the source text it reads. A program past a
/// limit is a diagnostic, never a stack overflow.
pub mod source {
    /// Nesting levels of source text the parser accepts: a block, a
    /// parenthesized expression, an argument list, an index or a vector
    /// literal each opens one level. A chain of binary operators is not
    /// nesting. Past it the parser reports `NESTING_TOO_DEEP`.
    pub const NESTING_DEPTH: usize = 256;

    /// Bytes of one source file the toolchain reads: the executable module,
    /// an imported module or an editor buffer. Past it the file is
    /// `SOURCE_TOO_LARGE`, refused before its text is buffered (BDFL decision,
    /// 2026-11-26: the LSP document ceiling, 8 MiB).
    pub const SOURCE_BYTES: usize = 8 * 1024 * 1024;

    /// Distinct modules loaded in one module graph (executable module plus
    /// every transitive `IMPORT`). Past it the loader refuses the importing
    /// edge with `MODULE_LIMIT` before reading the file (BDFL decision,
    /// 2026-12-03).
    pub const MAX_MODULES: usize = 512;
}

/// Limits of the interactive session protocol (`bni eval --session`): one
/// JSON request per line.
pub mod session {
    /// Bytes JSON may spend on one source byte: a control character is
    /// written as `\u00XX`.
    const JSON_ESCAPE_BYTES: usize = 6;

    /// Bytes of a request besides its `source` text: the action, the field
    /// names and the quotes.
    const ENVELOPE_BYTES: usize = 64 * 1024;

    /// Bytes of one request line, newline excluded: a `submit` of the largest
    /// source the toolchain reads, every byte escaped, plus its envelope.
    /// Past it the server answers once and ends the session (BDFL decision,
    /// 2026-12-05).
    pub const REQUEST_LINE_BYTES: usize =
        super::source::SOURCE_BYTES * JSON_ESCAPE_BYTES + ENVELOPE_BYTES;
}

/// Limits of the debug adapter (`bni dap`).
pub mod debug {
    /// Bytes of program output one `output` event carries: escaped six
    /// times over it still fits the 1 MiB message bound.
    pub const OUTPUT_EVENT_BYTES: usize = 64 * 1024;

    /// Bytes of program output the adapter holds before the program waits
    /// for the client to read (ide-tooling.md).
    pub const OUTPUT_PENDING_BYTES: usize = 1024 * 1024;

    /// Events the adapter holds before a new thread waits for the client to
    /// read (ide-tooling.md).
    pub const THREAD_EVENTS_PENDING: usize = 1024;

    /// Milliseconds a request waits for a thread of a stopped program to come
    /// to its next statement (ide-tooling.md).
    pub const THREAD_STOP_MILLISECONDS: u64 = 1000;

    /// Bytes of an expression `evaluate` reads (ide-tooling.md).
    pub const EXPRESSION_BYTES: usize = 4096;

    /// Levels of an expression `evaluate` reads: evaluating one is a
    /// recursion on the stack of the paused program (ide-tooling.md).
    pub const EXPRESSION_DEPTH: usize = 256;

    /// Bytes of an answer of `evaluate`: escaped six times over it still
    /// fits the 1 MiB message bound.
    pub const ANSWER_BYTES: usize = 64 * 1024;

    /// Bytes of the reason a breakpoint is refused: those of every breakpoint
    /// of a request fit one message (ide-tooling.md).
    pub const REFUSAL_BYTES: usize = 256;

    /// Bytes the breakpoints of a session take, those of a source that is not a
    /// file yet too (ide-tooling.md).
    pub const BREAKPOINTS_BYTES: usize = 16 * 1024 * 1024;

    /// Seconds a launched program waits for `bni dap-console` to connect
    /// before it runs with output events instead (ide-tooling.md).
    pub const CONSOLE_CONNECT_SECONDS: u64 = 30;

    /// Bytes of the channel file `bni dap-console` reads: a port and the
    /// secret, one per line.
    pub const CHANNEL_FILE_BYTES: u64 = 1024;

    /// Bytes of the random secret of a console channel; it travels as hex.
    pub const CHANNEL_SECRET_BYTES: usize = 32;
}

const LIMITS_REGISTRY: &str = include_str!("../../../config/limits.toml");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetLimits {
    pub socket_handles_max: usize,
    pub resolved_addresses_max: usize,
    pub datagram_max_bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DispatchLimits {
    pub worker_count: usize,
    pub worker_count_max: usize,
    pub pending_tickets: usize,
    pub pending_tickets_max: usize,
    /// Worker threads of all the live queues of a program.
    pub queue_threads_max: usize,
    pub timeout_min_ms: i128,
    pub timeout_max_ms: i128,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CoreLimits {
    net: NetLimits,
    dispatch: DispatchLimits,
}

#[must_use]
pub fn net_limits() -> &'static NetLimits {
    &core_limits().net
}

#[must_use]
pub fn dispatch_limits() -> &'static DispatchLimits {
    &core_limits().dispatch
}

fn core_limits() -> &'static CoreLimits {
    static LIMITS: OnceLock<CoreLimits> = OnceLock::new();
    LIMITS.get_or_init(|| {
        parse_registry(LIMITS_REGISTRY).unwrap_or(CoreLimits {
            net: NetLimits {
                socket_handles_max: 256,
                resolved_addresses_max: 16,
                datagram_max_bytes: 65_536,
            },
            dispatch: DispatchLimits {
                worker_count: 8,
                worker_count_max: 64,
                pending_tickets: 1_024,
                pending_tickets_max: 4_096,
                queue_threads_max: 256,
                timeout_min_ms: 1,
                timeout_max_ms: 60_000,
            },
        })
    })
}

fn get_parsed<T: std::str::FromStr>(
    pairs: &std::collections::BTreeMap<String, String>,
    section: &str,
    key: &str,
) -> Result<T, String> {
    let raw = pairs
        .get(&format!("{section}.{key}"))
        .ok_or_else(|| format!("missing registry value {section}.{key}"))?;
    raw.parse::<T>()
        .map_err(|_| format!("invalid integer for {section}.{key}"))
}

fn parse_registry(text: &str) -> Result<CoreLimits, String> {
    let mut section = String::new();
    let mut pairs = std::collections::BTreeMap::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_string();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("invalid registry line: {line}"));
        };
        pairs.insert(
            format!("{section}.{}", key.trim()),
            value.trim().to_string(),
        );
    }

    let get_usize = |section: &str, key: &str| get_parsed::<usize>(&pairs, section, key);
    let get_i128 = |section: &str, key: &str| get_parsed::<i128>(&pairs, section, key);

    let limits = CoreLimits {
        net: NetLimits {
            socket_handles_max: get_usize("net", "socket_handles_max")?,
            resolved_addresses_max: get_usize("net", "resolved_addresses_max")?,
            datagram_max_bytes: get_usize("net", "datagram_max_bytes")?,
        },
        dispatch: DispatchLimits {
            worker_count: get_usize("dispatch", "worker_count_default")?,
            worker_count_max: get_usize("dispatch", "worker_count_max")?,
            pending_tickets: get_usize("dispatch", "pending_tickets_default")?,
            pending_tickets_max: get_usize("dispatch", "pending_tickets_max")?,
            queue_threads_max: get_usize("dispatch", "queue_threads_max")?,
            timeout_min_ms: get_i128("dispatch", "timeout_min_ms")?,
            timeout_max_ms: get_i128("dispatch", "timeout_max_ms")?,
        },
    };

    if limits.net.socket_handles_max == 0
        || limits.net.datagram_max_bytes == 0
        || limits.net.resolved_addresses_max == 0
        || limits.dispatch.worker_count > limits.dispatch.worker_count_max
        || limits.dispatch.pending_tickets > limits.dispatch.pending_tickets_max
        || limits.dispatch.timeout_min_ms > limits.dispatch.timeout_max_ms
        || limits.dispatch.worker_count_max > limits.dispatch.queue_threads_max
    {
        return Err("registry default exceeds maximum".into());
    }

    Ok(limits)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
