// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The program's output: cut into bounded events, and held back once the
//! client is behind.

use super::{ProgramOutput, output_bytes, output_sent};
use crate::{SessionState, SharedSession};
use bn_limits::debug::{OUTPUT_EVENT_BYTES, OUTPUT_PENDING_BYTES};
use std::io::Write;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Duration;

fn session() -> SharedSession {
    Arc::new((Mutex::new(SessionState::default()), Condvar::new()))
}

/// The texts of the queued events, which the event thread took and sent.
fn drain(session: &SharedSession) -> Vec<String> {
    let events = std::mem::take(&mut session.0.lock().expect("state").events);
    output_sent(session, output_bytes(&events));
    events
        .iter()
        .map(|event| event["body"]["output"].as_str().expect("text").to_owned())
        .collect()
}

#[test]
fn a_long_write_is_cut_between_characters() {
    let session = session();
    let mut output = ProgramOutput::new(Arc::clone(&session), "stdout");
    let text = "é".repeat(OUTPUT_EVENT_BYTES);
    output.write_all(text.as_bytes()).expect("write");
    let pieces = drain(&session);
    assert!(pieces.iter().all(|piece| piece.len() <= OUTPUT_EVENT_BYTES));
    assert_eq!(pieces.concat(), text);
}

#[test]
fn a_character_cut_by_two_writes_arrives_whole() {
    let session = session();
    let mut output = ProgramOutput::new(Arc::clone(&session), "stdout");
    let bytes = "aé".as_bytes();
    output.write_all(&bytes[..2]).expect("first half");
    output.write_all(&bytes[2..]).expect("second half");
    assert_eq!(drain(&session).concat(), "aé");
}

#[test]
fn a_program_ahead_of_the_client_waits_and_holds_a_bounded_amount() {
    let session = session();
    let mut output = ProgramOutput::new(Arc::clone(&session), "stdout");
    let (done, finished) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        output
            .write_all(&vec![b'x'; OUTPUT_PENDING_BYTES])
            .expect("fill");
        output.write_all(b"y").expect("one more");
        done.send(()).expect("report");
    });
    assert!(
        finished.recv_timeout(Duration::from_millis(300)).is_err(),
        "the write past the bound waits for the client"
    );
    assert!(session.0.lock().expect("state").output_pending <= OUTPUT_PENDING_BYTES);
    let first = drain(&session).concat();
    finished
        .recv_timeout(Duration::from_secs(5))
        .expect("the write goes on once the client read");
    writer.join().expect("writer");
    let text = first + &drain(&session).concat();
    assert_eq!(text, format!("{}y", "x".repeat(OUTPUT_PENDING_BYTES)));
}
