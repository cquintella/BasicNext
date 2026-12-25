// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What a debugged program writes, sent to the client as bounded `output`
//! events (ide-tooling.md): at most
//! [`OUTPUT_EVENT_BYTES`](bn_limits::debug::OUTPUT_EVENT_BYTES) of text per
//! event, cut between characters, and at most
//! [`OUTPUT_PENDING_BYTES`](bn_limits::debug::OUTPUT_PENDING_BYTES) held
//! for the client; past that the program's thread waits.

use super::{SessionState, SharedSession};
use bn_limits::debug::{OUTPUT_EVENT_BYTES, OUTPUT_PENDING_BYTES};
use serde_json::{Value, json};
use std::io;

/// Queues `text` as one `output` event of `category` and counts it as held
/// until the event thread has sent it.
pub(super) fn push_output(state: &mut SessionState, category: &str, text: &str) {
    state.output_pending = state.output_pending.saturating_add(text.len());
    state.events.push(json!({
        "type": "event",
        "event": "output",
        "body": {"category": category, "output": text},
    }));
}

/// Bytes of program text `events` carry in their `output` events.
pub(super) fn output_bytes(events: &[Value]) -> usize {
    events
        .iter()
        .filter(|event| event["event"] == "output")
        .filter_map(|event| event["body"]["output"].as_str())
        .map(str::len)
        .sum()
}

/// The event thread sent `bytes` of output: a program waiting to write may
/// go on.
pub(super) fn output_sent(session: &SharedSession, bytes: usize) {
    let (lock, condvar) = &**session;
    if bytes > 0
        && let Ok(mut state) = lock.lock()
    {
        state.output_pending = state.output_pending.saturating_sub(bytes);
        condvar.notify_all();
    }
}

/// The program's standard output under the debugger.
pub(super) struct ProgramOutput {
    session: SharedSession,
    category: &'static str,
    /// The start of a character a write cut (at most 3 bytes).
    carry: Vec<u8>,
}

impl ProgramOutput {
    pub(super) fn new(session: SharedSession, category: &'static str) -> Self {
        Self {
            session,
            category,
            carry: Vec::new(),
        }
    }

    /// Queues `text` in events of at most [`OUTPUT_EVENT_BYTES`], each once
    /// the client holds room for it; an ending session drops it.
    pub(super) fn send(&self, text: &str) {
        let (lock, condvar) = &*self.session;
        let mut rest = text;
        while !rest.is_empty() {
            let mut cut = rest.len().min(OUTPUT_EVENT_BYTES);
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            let (piece, after) = rest.split_at(cut);
            rest = after;
            let Ok(mut state) = lock.lock() else { return };
            while state.output_pending > 0
                && state.output_pending.saturating_add(piece.len()) > OUTPUT_PENDING_BYTES
                && !state.terminate
                && !state.events_closed
            {
                state = match condvar.wait(state) {
                    Ok(state) => state,
                    Err(_) => return,
                };
            }
            if state.terminate || state.events_closed {
                return;
            }
            push_output(&mut state, self.category, piece);
            condvar.notify_all();
        }
    }
}

impl io::Write for ProgramOutput {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        for piece in buf.chunks(OUTPUT_EVENT_BYTES) {
            let mut bytes = std::mem::take(&mut self.carry);
            bytes.extend_from_slice(piece);
            // A character cut at the end waits for the next write; bytes
            // that are not UTF-8 are shown as U+FFFD.
            let complete = match std::str::from_utf8(&bytes) {
                Err(error) if error.error_len().is_none() => error.valid_up_to(),
                _ => bytes.len(),
            };
            self.carry = bytes.split_off(complete);
            self.send(&String::from_utf8_lossy(&bytes));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;
