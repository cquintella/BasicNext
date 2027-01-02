//! Language Server Protocol adapter over the shared frontend: document
//! snapshots, diagnostics (≡ `check`), completion, definition and references.
//! Frontend-only; no backend crate is reachable from here.
#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "third-tier lint"
)]

use std::{collections::HashMap, path::PathBuf, process::ExitCode};

use lsp_server::{Connection, Message, Notification};
use lsp_types::{
    CompletionItem, CompletionOptions, InitializeParams, InitializeResult, Position,
    ServerCapabilities, TextDocumentSyncCapability, TextDocumentSyncKind,
};
#[cfg(test)]
use lsp_types::{DiagnosticSeverity, Uri};

use bn_frontend::{lexer::lex, parser::parse_named, semantic::analyze};
use bn_source::SourceFile;

#[path = "lsp/completion.rs"]
pub mod completion;
pub use completion::completion_items;

#[path = "lsp/file_uri.rs"]
mod file_uri;
use file_uri::file_uri_to_path;

#[path = "lsp/position.rs"]
mod position;
pub use position::lsp_pos_to_scalar;

#[path = "lsp/folding.rs"]
mod folding;
pub use folding::compute_folding_ranges;

#[path = "lsp/navigation.rs"]
mod navigation;
use navigation::NavigationSnapshot;

#[path = "lsp/diagnostics.rs"]
mod diagnostics;
pub use diagnostics::diagnostics_for_documents;
use diagnostics::lsp_range;
#[cfg(test)]
pub(crate) use diagnostics::{graph_diagnostics, to_lsp};
#[cfg(test)]
pub(crate) use lsp_types::NumberOrString;

mod dispatch;
use dispatch::{Dispatcher, Handled};

mod session;
use session::EditorSession;

use lsp_types::notification::{DidChangeTextDocument, Notification as _};

const MAX_DOCUMENT_BYTES: usize = bn_limits::source::SOURCE_BYTES;

/// Bytes of one transport header line, its `\r\n` included.
const MAX_HEADER_LINE_BYTES: usize = 1024;

/// The stdio connection and its reader and writer threads.
type Transport = (
    Connection,
    std::thread::JoinHandle<std::io::Result<()>>,
    std::thread::JoinHandle<std::io::Result<()>>,
);

fn bounded_transport() -> std::io::Result<Transport> {
    let (client, server) = Connection::memory();
    let reader = std::thread::Builder::new().spawn(move || {
        let stdin = std::io::stdin();
        let mut input = stdin.lock();
        while let Some(msg) = read_bounded_message(&mut input)? {
            let is_exit = matches!(&msg, Message::Notification(n) if n.method == "exit");
            if client.sender.send(msg).is_err() {
                break;
            }
            if is_exit {
                break;
            }
        }
        Ok(())
    })?;
    let writer = std::thread::Builder::new().spawn(move || {
        let stdout = std::io::stdout();
        let mut output = stdout.lock();
        for msg in client.receiver {
            write_bounded_message(&mut output, &msg)?;
        }
        Ok(())
    })?;
    Ok((server, reader, writer))
}

fn read_bounded_message(input: &mut impl std::io::BufRead) -> std::io::Result<Option<Message>> {
    let mut length = None;
    let mut line = String::new();
    loop {
        line.clear();
        // A header line is read at most one byte past its ceiling.
        let cap = u64::try_from(MAX_HEADER_LINE_BYTES).unwrap_or(u64::MAX);
        let read = std::io::BufRead::read_line(
            &mut std::io::Read::take(&mut *input, cap.saturating_add(1)),
            &mut line,
        )?;
        if read == 0 {
            return Ok(None);
        }
        if read > MAX_HEADER_LINE_BYTES {
            return Err(std::io::Error::from(std::io::ErrorKind::InvalidData));
        }
        if !line.ends_with("\r\n") {
            return Err(std::io::Error::from(std::io::ErrorKind::InvalidData));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, val)) = trimmed.split_once(": ")
            && name.eq_ignore_ascii_case("Content-Length")
        {
            let parsed = val
                .trim()
                .parse::<usize>()
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
            if parsed > MAX_DOCUMENT_BYTES {
                return Err(std::io::Error::from(std::io::ErrorKind::InvalidData));
            }
            length = Some(parsed);
        }
    }
    let Some(length) = length else {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidData));
    };
    let mut payload = vec![0u8; length];
    input.read_exact(&mut payload)?;
    serde_json::from_slice(&payload)
        .map(Some)
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))
}

fn write_bounded_message(output: &mut impl std::io::Write, msg: &Message) -> std::io::Result<()> {
    let payload = serde_json::to_vec(msg)
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
    write!(
        output,
        "{}\r\n\r\n",
        bn_catalog::fill(
            "protocol",
            "transport.content_length",
            &[("bytes", &payload.len())]
        )
    )?;
    output.write_all(&payload)?;
    output.flush()
}

/// Runs the bounded LSP service over standard input/output and returns the
/// status the process ends with.
///
/// # Errors
///
/// Returns a protocol or I/O error when framing, initialization, or the
/// transport fails. Malformed params of a request or notification are not an
/// error: the request is answered with `InvalidParams`, the notification is
/// dropped, and the session goes on.
pub fn run_stdio() -> Result<ExitCode, String> {
    let (connection, reader_thread, writer_thread) = bounded_transport().map_err(|error| {
        bn_catalog::fill(
            "protocol",
            "transport.threads_failed",
            &[("protocol", &"LSP"), ("error", &error)],
        )
    })?;
    let (initialize_id, initialize_value) = connection
        .initialize_start()
        .map_err(|error| format!("LSP initialize read failed: {error}"))?;
    let initialize: InitializeParams = serde_json::from_value(initialize_value)
        .map_err(|error| format!("invalid initialize params: {error}"))?;
    let initialize_result = InitializeResult {
        capabilities: server_capabilities(),
        server_info: None,
    };
    connection
        .initialize_finish(
            initialize_id,
            serde_json::to_value(initialize_result).map_err(|error| error.to_string())?,
        )
        .map_err(|error| format!("LSP initialize response failed: {error}"))?;

    let mut dispatcher = Dispatcher::new(EditorSession::new(workspace_root(&initialize)));
    let mut status = None;
    let mut pending = None;
    while let Some(message) = pending.take().or_else(|| connection.receiver.recv().ok()) {
        let handled = match message {
            Message::Request(request) => {
                send(&connection, Message::Response(dispatcher.request(request)))?;
                continue;
            }
            Message::Notification(notification)
                if notification.method == DidChangeTextDocument::METHOD =>
            {
                let (batch, next) = queued_changes(&connection, notification);
                pending = next;
                dispatcher.changes(batch)?
            }
            Message::Notification(notification) => dispatcher.notification(notification)?,
            Message::Response(_) => continue,
        };
        match handled {
            Handled::Publish(notifications) => {
                for notification in notifications {
                    send(&connection, Message::Notification(notification))?;
                }
            }
            Handled::Exit(code) => {
                status = Some(code);
                break;
            }
        }
    }
    drop(connection);
    let _ = reader_thread
        .join()
        .map_err(|error| format!("LSP I/O thread failed: {error:?}"))?;
    let _ = writer_thread.join().map_err(|error| format!("{error:?}"))?;
    // A client that closes the stream without `exit` ends as `exit` would.
    Ok(status.unwrap_or_else(|| dispatcher.lifecycle().exit_code()))
}

/// The capabilities the server advertises in `initialize`.
fn server_capabilities() -> ServerCapabilities {
    ServerCapabilities {
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".into()]),
            ..CompletionOptions::default()
        }),
        definition_provider: Some(lsp_types::OneOf::Left(true)),
        references_provider: Some(lsp_types::OneOf::Left(true)),
        hover_provider: Some(lsp_types::HoverProviderCapability::Simple(true)),
        document_symbol_provider: Some(lsp_types::OneOf::Left(true)),
        folding_range_provider: Some(lsp_types::FoldingRangeProviderCapability::Simple(true)),
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        ..ServerCapabilities::default()
    }
}

fn send(connection: &Connection, message: Message) -> Result<(), String> {
    connection
        .sender
        .send(message)
        .map_err(|error| error.to_string())
}

/// `first` and the `textDocument/didChange` notifications already queued
/// behind it, applied as one batch. A request or another notification is a
/// barrier: it ends the batch and is returned to be handled next, in
/// protocol order.
fn queued_changes(
    connection: &Connection,
    first: Notification,
) -> (Vec<Notification>, Option<Message>) {
    let queued = connection.receiver.len();
    let mut batch = vec![first];
    for _ in 0..queued {
        match connection.receiver.try_recv() {
            Ok(Message::Notification(change)) if change.method == DidChangeTextDocument::METHOD => {
                batch.push(change);
            }
            Ok(other) => return (batch, Some(other)),
            Err(_) => break,
        }
    }
    (batch, None)
}

#[allow(deprecated)]
fn workspace_root(params: &InitializeParams) -> Option<PathBuf> {
    let uri = params
        .workspace_folders
        .as_ref()
        .and_then(|folders| folders.first())
        .map(|folder| folder.uri.as_str())
        .or_else(|| params.root_uri.as_ref().map(|uri| uri.as_str()))?;
    file_uri_to_path(uri)
}

/// The top-level declarations of `source` as LSP document symbols. A buffer
/// that does not lex or parse yet (the user is typing) has none: the error is
/// the diagnostics' to report, never the server's to die of.
fn document_symbols(source: &SourceFile) -> Vec<serde_json::Value> {
    let Ok(tokens) = lex(source) else {
        return Vec::new();
    };
    let Ok(program) = parse_named(&tokens, source.name.clone()) else {
        return Vec::new();
    };
    program.items.into_iter().filter_map(|item| match item {
                bn_frontend::ast::Item::Declaration { kind, name, span, .. } => Some(serde_json::json!({
                    "name": name,
                    "kind": match kind {
                        bn_frontend::ast::DeclarationKind::Function => 12,
                        bn_frontend::ast::DeclarationKind::Class => 5,
                        bn_frontend::ast::DeclarationKind::Struct => 23,
                        bn_frontend::ast::DeclarationKind::Interface => 11,
                    },
                    "range": lsp_range(span.start().line, span.start().column, span.end().line, span.end().column),
                    "selectionRange": lsp_range(span.start().line, span.start().column, span.end().line, span.end().column)
                })),
                bn_frontend::ast::Item::Import { .. } | bn_frontend::ast::Item::Constant { .. } => None,
            }).collect::<Vec<_>>()
}

#[cfg(test)]
pub(crate) fn word_prefix(source: &SourceFile, position: Position) -> String {
    source
        .text
        .lines()
        .nth(position.line as usize)
        .map(|line| {
            let mut units = 0;
            let prefix = line
                .chars()
                .take_while(|character| {
                    let width = if character.len_utf16() == 1 { 1 } else { 2 };
                    if units + width > position.character {
                        return false;
                    }
                    units += width;
                    true
                })
                .collect::<String>();
            prefix
                .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
                .next_back()
                .unwrap_or_default()
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
