//! A synchronous stdio language server. Only protocol messages go to stdout.

mod analysis;
mod workspace;

use std::io;
use std::process::ExitCode;

use lsp_server::{ErrorCode, Message, Notification, Request, Response};
use lsp_types::{TextDocumentPositionParams, TextDocumentSyncKind};
use serde_json::{Value, json};

use workspace::Workspace;

#[derive(PartialEq)]
enum Phase {
    Starting,
    Running,
    Shutdown,
}

fn main() -> io::Result<ExitCode> {
    let (mut input, mut output) = (io::stdin().lock(), io::stdout().lock());
    let mut workspace = Workspace::default();
    let mut phase = Phase::Starting;
    while let Some(message) = Message::read(&mut input)? {
        match message {
            Message::Request(request) => {
                let reply = respond(&mut phase, &workspace, request);
                Message::from(reply).write(&mut output)?;
            }
            Message::Notification(n) if n.method == "exit" => {
                return Ok(if phase == Phase::Shutdown {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                });
            }
            Message::Notification(n) if phase == Phase::Running => {
                for diagnostics in workspace.update(n).unwrap_or_default() {
                    let notification =
                        Notification::new("textDocument/publishDiagnostics".into(), diagnostics);
                    Message::from(notification).write(&mut output)?;
                }
            }
            _ => {}
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn respond(phase: &mut Phase, workspace: &Workspace, request: Request) -> Response {
    let Request { id, method, params } = request;
    let result = match (&*phase, method.as_str()) {
        (Phase::Starting, "initialize") => {
            *phase = Phase::Running;
            json!({
                "serverInfo": {"name":"telos-lsp"},
                "capabilities": {
                    "positionEncoding":"utf-16",
                    "textDocumentSync": {"openClose": true, "change": TextDocumentSyncKind::FULL},
                    "hoverProvider": true,
                    "definitionProvider": true
                }
            })
        }
        (Phase::Starting, _) => {
            return Response::new_err(
                id,
                ErrorCode::ServerNotInitialized as i32,
                "Expected initialize".into(),
            );
        }
        (Phase::Shutdown, _) | (_, "initialize") => {
            return Response::new_err(
                id,
                ErrorCode::InvalidRequest as i32,
                "Invalid server state".into(),
            );
        }
        (_, "shutdown") => {
            *phase = Phase::Shutdown;
            Value::Null
        }
        (_, "textDocument/hover" | "textDocument/definition") => {
            let Ok(query) = serde_json::from_value::<TextDocumentPositionParams>(params) else {
                return Response::new_err(
                    id,
                    ErrorCode::InvalidParams as i32,
                    "Expected a document and position".into(),
                );
            };
            let Some((range, target)) = workspace.lookup(&query) else {
                return Response::new_ok(id, Value::Null);
            };
            if method == "textDocument/definition" {
                json!(target.location)
            } else {
                json!({"contents": {"kind":"plaintext", "value":target.description}, "range":range})
            }
        }
        _ => return Response::new_err(id, ErrorCode::MethodNotFound as i32, method),
    };
    Response::new_ok(id, result)
}
