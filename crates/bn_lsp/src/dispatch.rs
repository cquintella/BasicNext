//! Request and notification dispatch of one LSP session (LSP 3.17): the
//! lifecycle, typed decoding of params, response encoding and per-request
//! errors. It turns a message into the messages to send back; the transport
//! stays in the adapter (`run_stdio`).

use std::process::ExitCode;

use lsp_server::{ErrorCode, Notification, Request, RequestId, Response};
use lsp_types::{
    PublishDiagnosticsParams,
    notification::{
        DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument, Exit,
        Notification as LspNotification, PublishDiagnostics,
    },
    request::{
        Completion, DocumentSymbolRequest, FoldingRangeRequest, GotoDefinition, HoverRequest,
        References, Request as LspRequest, Shutdown,
    },
};
use serde::{Serialize, de::DeserializeOwned};

use crate::session::{EditorSession, Publication};

/// Where the session stands in the LSP lifecycle: after `shutdown` every
/// request is refused and only `exit` is acted on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lifecycle {
    Running,
    ShutDown,
}

impl Lifecycle {
    /// The process status `exit` ends with: success after `shutdown`, failure
    /// without it (LSP 3.17, `exit`).
    pub(crate) fn exit_code(self) -> ExitCode {
        match self {
            Self::ShutDown => ExitCode::SUCCESS,
            Self::Running => ExitCode::FAILURE,
        }
    }
}

/// What a notification asks of the adapter.
#[derive(Debug)]
pub(crate) enum Handled {
    /// Send these notifications (diagnostics) and go on.
    Publish(Vec<Notification>),
    /// `exit`: end the session with this status.
    Exit(ExitCode),
}

/// The session's state machine: the editor state and the lifecycle.
pub(crate) struct Dispatcher {
    session: EditorSession,
    lifecycle: Lifecycle,
}

impl Dispatcher {
    pub(crate) fn new(session: EditorSession) -> Self {
        Self {
            session,
            lifecycle: Lifecycle::Running,
        }
    }

    pub(crate) fn lifecycle(&self) -> Lifecycle {
        self.lifecycle
    }

    #[cfg(test)]
    pub(crate) fn session(&self) -> &EditorSession {
        &self.session
    }

    /// The response to `request`. Params that do not decode answer
    /// `InvalidParams`; after `shutdown` every request answers
    /// `InvalidRequest`; an unknown method answers `MethodNotFound`.
    pub(crate) fn request(&mut self, request: Request) -> Response {
        if self.lifecycle == Lifecycle::ShutDown {
            return refusal(
                request.id,
                ErrorCode::InvalidRequest,
                bn_catalog::text("protocol", "language.after_shutdown").to_owned(),
            );
        }
        match request.method.as_str() {
            Shutdown::METHOD => {
                self.lifecycle = Lifecycle::ShutDown;
                Response::new_ok(request.id, serde_json::Value::Null)
            }
            Completion::METHOD => self.answer(request, EditorSession::completion),
            GotoDefinition::METHOD => self.answer(request, EditorSession::definition),
            References::METHOD => self.answer(request, EditorSession::references),
            HoverRequest::METHOD => self.answer(request, EditorSession::hover),
            DocumentSymbolRequest::METHOD => self.answer(request, EditorSession::document_symbols),
            FoldingRangeRequest::METHOD => self.answer(request, EditorSession::folding_ranges),
            _ => refusal(
                request.id,
                ErrorCode::MethodNotFound,
                bn_catalog::text("protocol", "language.not_implemented").to_owned(),
            ),
        }
    }

    /// Acts on `notification`. A notification has no answer, so one whose
    /// params do not decode is dropped (DEC-70); after `shutdown` only
    /// `exit` is acted on.
    ///
    /// # Errors
    ///
    /// An open document URI that does not parse back as a URI.
    pub(crate) fn notification(&mut self, notification: Notification) -> Result<Handled, String> {
        if notification.method == Exit::METHOD {
            return Ok(Handled::Exit(self.lifecycle.exit_code()));
        }
        if self.lifecycle == Lifecycle::ShutDown {
            return Ok(Handled::Publish(Vec::new()));
        }
        let published = match notification.method.as_str() {
            DidOpenTextDocument::METHOD => {
                match decode::<<DidOpenTextDocument as LspNotification>::Params>(notification) {
                    Some(params) => self
                        .session
                        .open(params.text_document.uri, params.text_document.text)?,
                    None => Vec::new(),
                }
            }
            DidChangeTextDocument::METHOD => return self.changes(vec![notification]),
            DidCloseTextDocument::METHOD => {
                match decode::<<DidCloseTextDocument as LspNotification>::Params>(notification) {
                    Some(params) => self.session.close(&params.text_document.uri)?,
                    None => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        Ok(Handled::Publish(diagnostics(published)))
    }

    /// Applies a batch of `textDocument/didChange` notifications queued
    /// together and analyzes once; malformed ones are dropped.
    ///
    /// # Errors
    ///
    /// An open document URI that does not parse back as a URI.
    pub(crate) fn changes(&mut self, batch: Vec<Notification>) -> Result<Handled, String> {
        if self.lifecycle == Lifecycle::ShutDown {
            return Ok(Handled::Publish(Vec::new()));
        }
        let changes = batch
            .into_iter()
            .filter_map(decode::<<DidChangeTextDocument as LspNotification>::Params>)
            .collect();
        Ok(Handled::Publish(diagnostics(self.session.change(changes)?)))
    }

    /// Decodes the params, runs `query` on the editor state and encodes its
    /// result as the response.
    fn answer<P: DeserializeOwned, R: Serialize>(
        &self,
        request: Request,
        query: impl FnOnce(&EditorSession, &P) -> R,
    ) -> Response {
        // The serde error quotes the client's value, up to the transport
        // ceiling: the answer names the method only.
        let Ok(params) = serde_json::from_value::<P>(request.params) else {
            let message = bn_catalog::fill(
                "protocol",
                "language.invalid_params",
                &[("method", &request.method)],
            );
            return refusal(request.id, ErrorCode::InvalidParams, message);
        };
        match serde_json::to_value(query(&self.session, &params)) {
            Ok(result) => Response::new_ok(request.id, result),
            Err(error) => refusal(request.id, ErrorCode::InternalError, error.to_string()),
        }
    }
}

fn refusal(id: RequestId, code: ErrorCode, message: String) -> Response {
    Response::new_err(id, code as i32, message)
}

fn decode<T: DeserializeOwned>(notification: Notification) -> Option<T> {
    serde_json::from_value(notification.params).ok()
}

/// `textDocument/publishDiagnostics` notifications for `published`.
fn diagnostics(published: Vec<Publication>) -> Vec<Notification> {
    published
        .into_iter()
        .map(|(uri, diagnostics)| {
            Notification::new(
                PublishDiagnostics::METHOD.to_owned(),
                PublishDiagnosticsParams {
                    uri,
                    diagnostics,
                    version: None,
                },
            )
        })
        .collect()
}
