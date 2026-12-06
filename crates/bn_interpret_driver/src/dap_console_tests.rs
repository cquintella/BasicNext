// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The channel file `bni dap-console` reads, and its usage.

use super::{command, read_channel, relay};
use bn_limits::debug::CHANNEL_FILE_BYTES;
use std::process::ExitCode;

fn channel(label: &str, text: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("bn-dap-console-{label}-{}", std::process::id()));
    std::fs::write(&path, text).expect("write the channel");
    path
}

#[test]
fn a_channel_is_a_port_then_a_hex_secret() {
    let path = channel("good", "4321\nabc123\n");
    assert_eq!(read_channel(&path), Ok((4321, "abc123".to_owned())));
    std::fs::remove_file(path).expect("clean up");
}

#[test]
fn a_malformed_or_oversized_channel_is_refused() {
    let malformed = bn_catalog::text("cli", "msg.dap_console_malformed").to_owned();
    let long = format!(
        "1\n{}\n",
        "a".repeat(usize::try_from(CHANNEL_FILE_BYTES).expect("size"))
    );
    for (label, text) in [
        ("port", "port\nabc\n"),
        ("secret", "4321\nnot hex\n"),
        ("empty", ""),
        ("long", long.as_str()),
    ] {
        let path = channel(label, text);
        assert_eq!(read_channel(&path), Err(malformed.clone()), "{label}");
        let mut shown = Vec::new();
        assert!(relay(&path, &b""[..], &mut shown).is_err());
        std::fs::remove_file(path).expect("clean up");
    }
}

#[test]
fn the_command_takes_exactly_one_channel() {
    let status = ExitCode::from(bn_cli::output::TOOL_ERROR_STATUS);
    assert_eq!(command(&[]), status);
    assert_eq!(command(&["a".into(), "b".into()]), status);
    let missing = std::env::temp_dir().join("bn-dap-console-missing-channel");
    assert_eq!(command(&[missing.display().to_string()]), status);
}
