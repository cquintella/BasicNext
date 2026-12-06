// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A task's output keeps the order and the stream of each part.

use std::io::Write;

use bn_ir::OutputStream;

use super::TaskOutput;

#[test]
fn parts_keep_their_order_and_join_runs_of_one_stream() {
    let output = TaskOutput::default();
    let mut standard = output.writer(OutputStream::Standard);
    let mut error = output.writer(OutputStream::Error);
    standard.write_all(b"a").unwrap();
    standard.write_all(b"b").unwrap();
    error.write_all(b"e").unwrap();
    standard.write_all(b"c").unwrap();
    assert_eq!(
        output.take(),
        vec![
            (OutputStream::Standard, b"ab".to_vec()),
            (OutputStream::Error, b"e".to_vec()),
            (OutputStream::Standard, b"c".to_vec()),
        ]
    );
    assert!(output.take().is_empty());
}
