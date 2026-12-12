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
    reason = "DEC-55 tier 3"
)]

use std::{collections::HashMap, path::PathBuf, process::ExitCode};

use lsp_server::{Connection, ErrorCode, Message, Notification, Request, RequestId, Response};
use lsp_types::{
    CompletionItem, CompletionOptions, CompletionParams, CompletionResponse,
    Diagnostic as LspDiagnostic, DiagnosticSeverity, DidChangeTextDocumentParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, GotoDefinitionParams,
    GotoDefinitionResponse, InitializeParams, InitializeResult, Position, ReferenceParams,
    ServerCapabilities, TextDocumentSyncCapability, TextDocumentSyncKind, Uri,
};

use bn_frontend::{
    editor_cache::EditorCache, frontend_session::FrontendSession, lexer::lex, parser::parse_named,
    semantic::analyze,
};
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
#[cfg(test)]
pub(crate) use diagnostics::{graph_diagnostics, to_lsp};
use diagnostics::{lsp_range, publish_diagnostics, uri_to_path};
#[cfg(test)]
pub(crate) use lsp_types::NumberOrString;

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
        // A header line is read at most one byte past its ceiling (DEC-71).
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
    write!(output, "Content-Length: {}\r\n\r\n", payload.len())?;
    output.write_all(&payload)?;
    output.flush()
}

/// Where the session stands in the LSP lifecycle: after `shutdown` every
/// request is refused and only `exit` is acted on (LSP 3.17).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lifecycle {
    Running,
    ShutDown,
}

impl Lifecycle {
    /// The process status `exit` ends with: success after `shutdown`, failure
    /// without it (LSP 3.17, `exit`).
    fn exit_code(self) -> ExitCode {
        match self {
            Self::ShutDown => ExitCode::SUCCESS,
            Self::Running => ExitCode::FAILURE,
        }
    }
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
#[allow(clippy::too_many_lines)]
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
    let workspace_root = workspace_root(&initialize);
    let capabilities = ServerCapabilities {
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
    };
    let initialize_result = InitializeResult {
        capabilities,
        server_info: None,
    };
    connection
        .initialize_finish(
            initialize_id,
            serde_json::to_value(initialize_result).map_err(|error| error.to_string())?,
        )
        .map_err(|error| format!("LSP initialize response failed: {error}"))?;

    let mut documents = HashMap::<String, SourceFile>::new();
    let mut paths = HashMap::<String, PathBuf>::new();
    let mut session = FrontendSession::default();
    let mut cache = EditorCache::default();
    let mut navigation = NavigationSnapshot::default();
    let mut active: Option<Uri> = None;
    let mut lifecycle = Lifecycle::Running;
    let mut pending = None;
    while let Some(message) = pending.take().or_else(|| connection.receiver.recv().ok()) {
        match message {
            Message::Notification(notification) if notification.method == "exit" => break,
            Message::Request(request) if lifecycle == Lifecycle::ShutDown => respond_error(
                &connection,
                request.id,
                ErrorCode::InvalidRequest,
                bn_catalog::text("protocol", "language.after_shutdown").to_owned(),
            )?,
            Message::Notification(_) | Message::Response(_) if lifecycle == Lifecycle::ShutDown => {
            }
            Message::Request(request) if request.method == "shutdown" => {
                lifecycle = Lifecycle::ShutDown;
                connection
                    .sender
                    .send(Message::Response(Response::new_ok(
                        request.id,
                        serde_json::Value::Null,
                    )))
                    .map_err(|error| error.to_string())?;
            }
            Message::Request(request) if request.method == "textDocument/completion" => {
                respond_completion(&connection, request, &documents, workspace_root.as_ref())?;
            }
            Message::Request(request) if request.method == "textDocument/definition" => {
                respond_definition(&connection, request, &navigation)?;
            }
            Message::Request(request) if request.method == "textDocument/references" => {
                respond_references(&connection, request, &navigation)?;
            }
            Message::Request(request) if request.method == "textDocument/hover" => {
                respond_hover(&connection, request, &navigation)?;
            }
            Message::Request(request) if request.method == "textDocument/documentSymbol" => {
                respond_document_symbols(&connection, request, &documents)?;
            }
            Message::Request(request) if request.method == "textDocument/foldingRange" => {
                respond_folding_range(&connection, request, &documents)?;
            }
            Message::Request(request) => respond_unsupported(&connection, request)?,
            Message::Notification(notification) if notification.method == "initialized" => {}
            Message::Notification(notification)
                if notification.method == "textDocument/didOpen" =>
            {
                let Some(params) = decode::<DidOpenTextDocumentParams>(notification) else {
                    continue;
                };
                let uri = params.text_document.uri;
                if !navigation.contains_document(uri.as_str()) {
                    active = Some(uri.clone());
                }
                apply_document(&mut documents, &mut paths, &uri, params.text_document.text);
                publish(
                    &connection,
                    &documents,
                    &paths,
                    &mut session,
                    &mut cache,
                    &mut navigation,
                    active.as_ref().unwrap_or(&uri),
                )?;
            }
            Message::Notification(notification)
                if notification.method == "textDocument/didChange" =>
            {
                let (latest, next) =
                    apply_queued_changes(&connection, &mut documents, &mut paths, notification);
                pending = next;
                if let Some(uri) = latest {
                    if !navigation.contains_document(uri.as_str()) {
                        active = Some(uri.clone());
                    }
                    publish(
                        &connection,
                        &documents,
                        &paths,
                        &mut session,
                        &mut cache,
                        &mut navigation,
                        active.as_ref().unwrap_or(&uri),
                    )?;
                }
            }
            Message::Notification(notification)
                if notification.method == "textDocument/didClose" =>
            {
                let Some(params) = decode::<DidCloseTextDocumentParams>(notification) else {
                    continue;
                };
                close_document(
                    &connection,
                    &params.text_document.uri,
                    &mut documents,
                    &mut paths,
                    &mut session,
                    &mut cache,
                    &mut navigation,
                    &mut active,
                )?;
            }
            Message::Notification(_) | Message::Response(_) => {}
        }
    }
    drop(connection);
    let _ = reader_thread
        .join()
        .map_err(|error| format!("LSP I/O thread failed: {error:?}"))?;
    let _ = writer_thread.join().map_err(|error| format!("{error:?}"))?;
    Ok(lifecycle.exit_code())
}

/// The params of a notification, or `None` when they do not decode: a
/// notification has no answer, so a malformed one is dropped (DEC-70).
fn decode<T: serde::de::DeserializeOwned>(notification: Notification) -> Option<T> {
    serde_json::from_value(notification.params).ok()
}

/// The id and params of a request. Params that do not decode answer the
/// request with `InvalidParams` and give `None`; the session goes on.
fn request_params<T: serde::de::DeserializeOwned>(
    connection: &Connection,
    request: Request,
) -> Result<Option<(RequestId, T)>, String> {
    match serde_json::from_value(request.params) {
        Ok(params) => Ok(Some((request.id, params))),
        Err(error) => {
            let message = bn_catalog::fill(
                "protocol",
                "language.invalid_params",
                &[("method", &request.method), ("error", &error)],
            );
            respond_error(connection, request.id, ErrorCode::InvalidParams, message)?;
            Ok(None)
        }
    }
}

fn respond_error(
    connection: &Connection,
    id: RequestId,
    code: ErrorCode,
    message: String,
) -> Result<(), String> {
    connection
        .sender
        .send(Message::Response(Response::new_err(
            id,
            code as i32,
            message,
        )))
        .map_err(|error| error.to_string())
}

/// Applies only changes already queued when the batch started. A request or
/// lifecycle notification is a barrier and remains next in protocol order.
fn apply_queued_changes(
    connection: &Connection,
    documents: &mut HashMap<String, SourceFile>,
    paths: &mut HashMap<String, PathBuf>,
    first: Notification,
) -> (Option<Uri>, Option<Message>) {
    let queued = connection.receiver.len();
    let mut latest = apply_change(documents, paths, first);
    for _ in 0..queued {
        match connection.receiver.try_recv() {
            Ok(Message::Notification(change)) if change.method == "textDocument/didChange" => {
                if let Some(uri) = apply_change(documents, paths, change) {
                    latest = Some(uri);
                }
            }
            Ok(other) => return (latest, Some(other)),
            Err(_) => break,
        }
    }
    (latest, None)
}

fn apply_change(
    documents: &mut HashMap<String, SourceFile>,
    paths: &mut HashMap<String, PathBuf>,
    notification: Notification,
) -> Option<Uri> {
    let params = decode::<DidChangeTextDocumentParams>(notification)?;
    let change = params.content_changes.into_iter().last()?;
    let uri = params.text_document.uri;
    apply_document(documents, paths, &uri, change.text);
    Some(uri)
}

fn apply_document(
    documents: &mut HashMap<String, SourceFile>,
    paths: &mut HashMap<String, PathBuf>,
    uri: &Uri,
    text: String,
) {
    let key = uri.to_string();
    if !paths.contains_key(&key)
        && let Some(path) = uri_to_path(uri)
    {
        paths.insert(key.clone(), path.canonicalize().unwrap_or(path));
    }
    documents.insert(key.clone(), SourceFile::new(key, text));
}

fn respond_unsupported(connection: &Connection, request: Request) -> Result<(), String> {
    respond_error(
        connection,
        request.id,
        ErrorCode::MethodNotFound,
        bn_catalog::text("protocol", "language.not_implemented").to_owned(),
    )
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

fn respond_completion(
    connection: &Connection,
    request: Request,
    documents: &HashMap<String, SourceFile>,
    workspace_root: Option<&PathBuf>,
) -> Result<(), String> {
    let Some((id, params)) = request_params::<CompletionParams>(connection, request)? else {
        return Ok(());
    };
    let items = documents
        .get(&params.text_document_position.text_document.uri.to_string())
        .map(|source| {
            completion_items(
                source,
                params.text_document_position.position,
                documents,
                workspace_root.map(PathBuf::as_path),
            )
        })
        .unwrap_or_default();
    let result = serde_json::to_value(CompletionResponse::Array(items))
        .map_err(|error| error.to_string())?;
    connection
        .sender
        .send(Message::Response(Response::new_ok(id, result)))
        .map_err(|error| error.to_string())
}

fn respond_hover(
    connection: &Connection,
    request: Request,
    navigation: &NavigationSnapshot,
) -> Result<(), String> {
    let Some((id, params)) = request_params::<lsp_types::HoverParams>(connection, request)? else {
        return Ok(());
    };
    let uri = params
        .text_document_position_params
        .text_document
        .uri
        .to_string();
    let position = params.text_document_position_params.position;
    let result = navigation.hover(&uri, position).map(|text| {
        serde_json::json!({
            "contents": {"kind": "markdown", "value": text}
        })
    });
    connection
        .sender
        .send(Message::Response(Response::new_ok(
            id,
            serde_json::to_value(result).map_err(|error| error.to_string())?,
        )))
        .map_err(|error| error.to_string())
}

fn respond_document_symbols(
    connection: &Connection,
    request: Request,
    documents: &HashMap<String, SourceFile>,
) -> Result<(), String> {
    let Some((id, params)) =
        request_params::<lsp_types::DocumentSymbolParams>(connection, request)?
    else {
        return Ok(());
    };
    let symbols = documents
        .get(&params.text_document.uri.to_string())
        .map_or_else(Vec::new, document_symbols);
    connection
        .sender
        .send(Message::Response(Response::new_ok(
            id,
            serde_json::Value::Array(symbols),
        )))
        .map_err(|error| error.to_string())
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
                    "range": lsp_range(span.start.line, span.start.column, span.end.line, span.end.column),
                    "selectionRange": lsp_range(span.start.line, span.start.column, span.end.line, span.end.column)
                })),
                bn_frontend::ast::Item::Import { .. } | bn_frontend::ast::Item::Constant { .. } => None,
            }).collect::<Vec<_>>()
}

fn respond_definition(
    connection: &Connection,
    request: Request,
    navigation: &NavigationSnapshot,
) -> Result<(), String> {
    let Some((id, params)) = request_params::<GotoDefinitionParams>(connection, request)? else {
        return Ok(());
    };
    let uri = params
        .text_document_position_params
        .text_document
        .uri
        .to_string();
    let locations = navigation.definition(&uri, params.text_document_position_params.position);
    let result = GotoDefinitionResponse::Array(locations);
    let value = serde_json::to_value(result).map_err(|error| error.to_string())?;
    connection
        .sender
        .send(Message::Response(Response::new_ok(id, value)))
        .map_err(|error| error.to_string())
}

fn respond_folding_range(
    connection: &Connection,
    request: Request,
    documents: &HashMap<String, SourceFile>,
) -> Result<(), String> {
    let Some((id, params)) = request_params::<lsp_types::FoldingRangeParams>(connection, request)?
    else {
        return Ok(());
    };
    let ranges = if let Some(source) = documents.get(&params.text_document.uri.to_string()) {
        compute_folding_ranges(source)
    } else {
        Vec::new()
    };
    let value = serde_json::to_value(ranges).map_err(|error| error.to_string())?;
    connection
        .sender
        .send(Message::Response(Response::new_ok(id, value)))
        .map_err(|error| error.to_string())
}

fn respond_references(
    connection: &Connection,
    request: Request,
    navigation: &NavigationSnapshot,
) -> Result<(), String> {
    let Some((id, params)) = request_params::<ReferenceParams>(connection, request)? else {
        return Ok(());
    };
    let uri = params.text_document_position.text_document.uri.to_string();
    let locations = navigation.references(
        &uri,
        params.text_document_position.position,
        params.context.include_declaration,
    );
    let value = serde_json::to_value(locations).map_err(|error| error.to_string())?;
    connection
        .sender
        .send(Message::Response(Response::new_ok(id, value)))
        .map_err(|error| error.to_string())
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

/// `textDocument/didClose`: forgets the document, clears its diagnostics and
/// analyzes again from the document that stays active; with none open the
/// session starts afresh.
#[allow(clippy::too_many_arguments)]
fn close_document(
    connection: &Connection,
    uri: &Uri,
    documents: &mut HashMap<String, SourceFile>,
    paths: &mut HashMap<String, PathBuf>,
    session: &mut FrontendSession,
    cache: &mut EditorCache,
    navigation: &mut NavigationSnapshot,
    active: &mut Option<Uri>,
) -> Result<(), String> {
    let key = uri.to_string();
    documents.remove(&key);
    if let Some(path) = paths.remove(&key) {
        let source = SourceFile::new(path.display().to_string(), "").source_id;
        let _ = session.remove(source);
    }
    publish_diagnostics(connection, uri.clone(), Vec::new())?;
    if active.as_ref().is_some_and(|open| open.as_str() == key) {
        *active = paths.keys().min().and_then(|open| open.parse().ok());
    }
    if let Some(open) = active.as_ref() {
        publish(
            connection, documents, paths, session, cache, navigation, open,
        )
    } else {
        *session = FrontendSession::default();
        *cache = EditorCache::default();
        *navigation = NavigationSnapshot::default();
        Ok(())
    }
}

fn publish(
    connection: &Connection,
    documents: &HashMap<String, SourceFile>,
    paths: &HashMap<String, PathBuf>,
    session: &mut FrontendSession,
    cache: &mut EditorCache,
    navigation: &mut NavigationSnapshot,
    uri: &Uri,
) -> Result<(), String> {
    if documents
        .get(uri.as_str())
        .is_some_and(|source| source.text.len() > MAX_DOCUMENT_BYTES)
    {
        let diagnostics = vec![LspDiagnostic {
            range: lsp_range(1, 1, 1, 1),
            severity: Some(DiagnosticSeverity::ERROR),
            code: None,
            code_description: None,
            source: Some("bn".into()),
            message: "document exceeds 8 MiB".into(),
            related_information: None,
            tags: None,
            data: None,
        }];
        *navigation = NavigationSnapshot::default();
        return publish_diagnostics(connection, uri.clone(), diagnostics);
    }
    let Some(entry) = paths.get(uri.as_str()) else {
        return Ok(());
    };
    let analyzed = diagnostics::analyze_open_documents(entry, documents, paths, session, cache);
    *navigation = analyzed.navigation;
    // In URI order, so the client receives the notifications in the same
    // order on every run.
    let mut published = analyzed.diagnostics.into_iter().collect::<Vec<_>>();
    published.sort_by(|left, right| left.0.cmp(&right.0));
    for (open_uri, diagnostics) in published {
        let open_uri = open_uri
            .parse::<Uri>()
            .map_err(|error| format!("invalid open document URI: {error}"))?;
        publish_diagnostics(connection, open_uri, diagnostics)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
