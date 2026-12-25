// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The program's terminal in the editor (ide-tooling.md; BDFL decision,
//! 2026-12-06): a loopback listener and a random secret, written in a file
//! of a directory only the user can open, for `bni dap-console` to read.
//! The directory is removed once the console connects, and when the
//! channel is dropped at the end of the session.

use super::{ProgramOutput, SharedSession};
use bn_interpret_driver::dap_console::CHANNEL_FILE;
use bn_limits::debug::{CHANNEL_SECRET_BYTES, CONSOLE_CONNECT_SECONDS};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a connection may take to send the secret.
const SECRET_WAIT: Duration = Duration::from_secs(2);
/// How often the listener is polled while the console is awaited.
const ACCEPT_POLL: Duration = Duration::from_millis(20);
/// How often a console with nothing to read, or no room to write, is asked
/// again; the end of the session is checked each time.
const CONSOLE_POLL: Duration = Duration::from_millis(20);
/// How long the end of the program waits for the console to close its side
/// of the connection.
const CONSOLE_CLOSE_WAIT: Duration = Duration::from_secs(2);
/// The buffer the console's unread input is drained through.
const CONSOLE_DRAIN_BYTES: usize = 4096;
/// Attempts at a fresh directory name before giving up.
const DIRECTORY_ATTEMPTS: usize = 8;

pub(super) struct Channel {
    directory: PathBuf,
    listener: TcpListener,
    secret: String,
}

/// `bytes` random bytes from the system, as hex.
fn random_hex(bytes: usize) -> io::Result<String> {
    use ring::rand::SecureRandom as _;
    let mut buffer = vec![0_u8; bytes];
    ring::rand::SystemRandom::new()
        .fill(&mut buffer)
        .map_err(|_| io::Error::other(bn_catalog::text("protocol", "debug.no_randomness")))?;
    Ok(buffer.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    }))
}

/// A new directory only the user can open, under the temporary directory.
fn private_directory() -> io::Result<PathBuf> {
    #[cfg(unix)]
    let builder = {
        let mut builder = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
    };
    #[cfg(not(unix))]
    let builder = std::fs::DirBuilder::new();
    let mut last = io::Error::from(io::ErrorKind::AlreadyExists);
    for _ in 0..DIRECTORY_ATTEMPTS {
        let name = format!("bn-dap-{}-{}", std::process::id(), random_hex(8)?);
        let directory = std::env::temp_dir().join(name);
        match builder.create(&directory) {
            Ok(()) => return Ok(directory),
            Err(error) => last = error,
        }
    }
    Err(last)
}

impl Channel {
    /// Listens on an ephemeral port of `127.0.0.1` and writes the port and
    /// a fresh secret into the channel file.
    pub(super) fn open() -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let secret = random_hex(CHANNEL_SECRET_BYTES)?;
        let directory = private_directory()?;
        let channel = Self {
            directory,
            listener,
            secret,
        };
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(channel.file())?;
        let port = channel.listener.local_addr()?.port();
        write!(file, "{port}\n{}\n", channel.secret)?;
        Ok(channel)
    }

    /// The channel file `bni dap-console` is given.
    pub(super) fn file(&self) -> PathBuf {
        self.directory.join(CHANNEL_FILE)
    }

    /// Waits for the console: the first connection that sends the secret,
    /// within [`CONSOLE_CONNECT_SECONDS`]. `None` when the client refused
    /// the terminal, the session ends, or the time is up.
    pub(super) fn connect(&self, session: &SharedSession) -> Option<TcpStream> {
        self.listener.set_nonblocking(true).ok()?;
        let deadline = Instant::now() + Duration::from_secs(CONSOLE_CONNECT_SECONDS);
        while Instant::now() < deadline {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let admission = deadline.min(Instant::now() + SECRET_WAIT);
                    if let Some(stream) = self.admitted(stream, admission) {
                        self.remove();
                        return Some(stream);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    let given_up = session
                        .0
                        .lock()
                        .map_or(true, |state| state.terminal_refused || state.terminate);
                    if given_up {
                        return None;
                    }
                    std::thread::sleep(ACCEPT_POLL);
                }
                Err(_) => return None,
            }
        }
        None
    }

    /// `stream` when its first line is the secret, sent before `deadline`;
    /// anything else is closed. The deadline bounds the whole line, so a
    /// connection that sends a byte at a time holds the channel no longer.
    fn admitted(&self, mut stream: TcpStream, deadline: Instant) -> Option<TcpStream> {
        stream.set_nonblocking(false).ok()?;
        let mut line = Vec::with_capacity(self.secret.len() + 1);
        let mut byte = [0_u8];
        while line.len() <= self.secret.len() {
            let left = deadline
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())?;
            stream.set_read_timeout(Some(left)).ok()?;
            match stream.read(&mut byte) {
                Ok(1) if byte[0] == b'\n' => break,
                Ok(1) => line.push(byte[0]),
                _ => return None,
            }
        }
        // Every byte is compared, so the time taken does not tell how much
        // of a guess was right.
        let matches = line.len() == self.secret.len()
            && line
                .iter()
                .zip(self.secret.as_bytes())
                .fold(0_u8, |differ, (left, right)| differ | (left ^ right))
                == 0;
        if !matches {
            return None;
        }
        stream.set_read_timeout(None).ok()?;
        let _ = stream.flush();
        Some(stream)
    }

    fn remove(&self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.remove();
    }
}

/// The client answered a request of the adapter: a refused `runInTerminal`
/// leaves the program with output events.
pub(super) fn terminal_answer(session: &SharedSession, message: &Value) {
    let refused = message.get("command").and_then(Value::as_str) == Some("runInTerminal")
        && message.get("success").and_then(Value::as_bool) != Some(true);
    let (lock, condvar) = &**session;
    if refused && let Ok(mut state) = lock.lock() {
        state.terminal_refused = true;
        condvar.notify_all();
    }
}

/// Opens the program terminal's channel and asks the client to run
/// `bni dap-console` on it; `None` (output events) when it cannot be made.
pub(super) fn open_terminal(session: &SharedSession) -> Option<Channel> {
    let channel = Channel::open().ok()?;
    let console = std::env::current_exe()
        .ok()
        .and_then(|path| path.to_str().map(str::to_owned))?;
    let file = channel.file().to_str()?.to_owned();
    let (lock, condvar) = &**session;
    let mut state = lock.lock().ok()?;
    state.events.push(json!({
        "type": "request",
        "command": "runInTerminal",
        "arguments": {
            "kind": "integrated",
            "title": bn_catalog::text("protocol", "debug.terminal_title"),
            "args": [console, "dap-console", file],
        },
    }));
    condvar.notify_all();
    drop(state);
    Some(channel)
}

/// The console as the program reads and writes it. The socket is
/// non-blocking, so a program waiting on a console that sends nothing (in
/// `INPUT()`) or takes nothing (a full send buffer) asks again every
/// [`CONSOLE_POLL`] and sees the end the client asks for (`terminate`,
/// `disconnect`): a read then gets the end of input and a write is
/// dropped, and the program ends at its next statement. Waking a blocked
/// socket call from another thread is not portable (`shutdown` does not
/// wake a blocked `recv` on Windows).
struct Console {
    stream: TcpStream,
    session: SharedSession,
    /// The handle that closes the connection when the program is done
    /// with it (the writer; the reader is a second handle of it).
    closes: bool,
}

impl Console {
    fn new(stream: TcpStream, session: &SharedSession, closes: bool) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            session: Arc::clone(session),
            closes,
        })
    }

    /// Whether the client asked the session to end.
    fn ended(&self) -> bool {
        self.session.0.lock().map_or(true, |state| state.terminate)
    }
}

impl Drop for Console {
    /// Ends the connection without a reset: closing a socket that holds
    /// input the program did not read resets the connection, and the
    /// console would end with an error, losing output it had not read yet.
    /// The program's side is closed first; what the console still sends
    /// is read and dropped until the console closes its side, for at most
    /// [`CONSOLE_CLOSE_WAIT`] and only while the session goes on.
    fn drop(&mut self) {
        if !self.closes || self.stream.shutdown(Shutdown::Write).is_err() {
            return;
        }
        let deadline = Instant::now() + CONSOLE_CLOSE_WAIT;
        let mut unread = [0_u8; CONSOLE_DRAIN_BYTES];
        while Instant::now() < deadline {
            match self.stream.read(&mut unread) {
                Ok(0) => return,
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if self.ended() {
                        return;
                    }
                    std::thread::sleep(CONSOLE_POLL);
                }
                Err(_) => return,
            }
        }
    }
}

impl Read for Console {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.stream.read(buffer) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if self.ended() {
                        return Ok(0);
                    }
                    std::thread::sleep(CONSOLE_POLL);
                }
                done => return done,
            }
        }
    }
}

impl Write for Console {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        loop {
            match self.stream.write(bytes) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if self.ended() {
                        return Ok(bytes.len());
                    }
                    std::thread::sleep(CONSOLE_POLL);
                }
                done => return done,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// The program's input and output: the console when it connected, else
/// no input (`EOF`) and output events.
pub(super) fn program_streams(
    session: &SharedSession,
    console: Option<TcpStream>,
) -> (Box<dyn io::BufRead>, Box<dyn io::Write>) {
    if let Some(console) = console
        && let Ok(reader) = console.try_clone()
        && let Ok(reader) = Console::new(reader, session, false)
        && let Ok(writer) = Console::new(console, session, true)
    {
        return (Box::new(io::BufReader::new(reader)), Box::new(writer));
    }
    (
        Box::new(io::Cursor::new(Vec::<u8>::new())),
        Box::new(ProgramOutput::new(Arc::clone(session), "stdout")),
    )
}
