// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `bni dap-console <channel>`: the program terminal of a debug session
//! (ide-tooling.md). The editor runs it at the request of `bni dap`; it
//! reads the channel file (a port of `127.0.0.1` and a secret), connects,
//! sends the secret, then copies the program's output to its standard
//! output and its standard input to the program's `INPUT()`.

use bn_limits::debug::CHANNEL_FILE_BYTES;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpStream};
use std::path::Path;
use std::process::ExitCode;

/// The name of the channel file inside the channel directory.
pub const CHANNEL_FILE: &str = "channel";

/// The port and the secret (hex) a channel file holds.
///
/// # Errors
///
/// The file cannot be read, is longer than its bound, or is not a port line
/// then a secret line.
pub fn read_channel(path: &Path) -> Result<(u16, String), String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(CHANNEL_FILE_BYTES + 1).read_to_string(&mut text))
        .map_err(|error| error.to_string())?;
    let malformed = || bn_catalog::text("cli", "msg.dap_console_malformed").to_owned();
    if u64::try_from(text.len()).map_or(true, |length| length > CHANNEL_FILE_BYTES) {
        return Err(malformed());
    }
    let mut lines = text.lines();
    let port = lines
        .next()
        .and_then(|line| line.parse::<u16>().ok())
        .ok_or_else(malformed)?;
    let secret = lines
        .next()
        .filter(|secret| !secret.is_empty() && secret.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(malformed)?;
    Ok((port, secret.to_owned()))
}

/// Connects to the session `channel` names and relays until the program
/// ends: `input` to the program, the program's output to `output`. The end
/// of `input` is the program's `EOF`.
///
/// # Errors
///
/// The channel cannot be read or the session cannot be reached.
pub fn relay<R: Read + Send + 'static, W: Write>(
    channel: &Path,
    mut input: R,
    output: &mut W,
) -> Result<(), String> {
    let (port, secret) = read_channel(channel)?;
    let mut stream =
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(|error| error.to_string())?;
    stream
        .write_all(format!("{secret}\n").as_bytes())
        .map_err(|error| error.to_string())?;
    let mut to_program = stream.try_clone().map_err(|error| error.to_string())?;
    // The terminal may never reach its end: the thread is not joined, and
    // the process ends with the program.
    std::thread::spawn(move || {
        let _ = io::copy(&mut input, &mut to_program);
        let _ = to_program.shutdown(Shutdown::Write);
    });
    io::copy(&mut stream, output).map_err(|error| error.to_string())?;
    output.flush().map_err(|error| error.to_string())
}

/// `bni dap-console <channel>`.
#[must_use]
pub fn command(arguments: &[String]) -> ExitCode {
    let [channel] = arguments else {
        bn_cli::error_line!("{}", bn_catalog::text("cli", "msg.dap_console_usage"));
        return ExitCode::from(bn_cli::output::TOOL_ERROR_STATUS);
    };
    match relay(Path::new(channel), io::stdin(), &mut io::stdout()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            bn_cli::error_line!(
                "{}",
                bn_catalog::fill(
                    "cli",
                    "msg.dap_console_failed",
                    &[("channel", &channel), ("error", &error)],
                )
            );
            ExitCode::from(bn_cli::output::TOOL_ERROR_STATUS)
        }
    }
}

#[cfg(test)]
#[path = "dap_console_tests.rs"]
mod tests;
