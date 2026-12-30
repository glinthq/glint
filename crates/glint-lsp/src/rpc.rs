//! JSON-RPC 2.0 envelopes: requests, notifications and responses.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The id of a request (servers may use strings for theirs).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    /// A number (ours are numbers from 1).
    Int(i64),
    /// A string.
    Str(String),
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RequestId::Int(n) => write!(f, "{n}"),
            RequestId::Str(s) => write!(f, "{s:?}"),
        }
    }
}

/// An error answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResponseError {
    /// One of [`codes`], or the server's own.
    pub code: i64,
    /// What went wrong, in the server's words.
    pub message: String,
    /// Extra data (pull diagnostics: whether to ask again).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ResponseError {
    /// An error with `code` and `message`.
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

impl fmt::Display for ResponseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

/// Error codes of JSON-RPC and LSP.
pub mod codes {
    /// The method is not known.
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// The params do not fit the method.
    pub const INVALID_PARAMS: i64 = -32602;
    /// Something broke on the answering side.
    pub const INTERNAL_ERROR: i64 = -32603;
    /// The request was cancelled by its sender (`$/cancelRequest`).
    pub const REQUEST_CANCELLED: i64 = -32800;
    /// The document changed while the server worked on it.
    pub const CONTENT_MODIFIED: i64 = -32801;
    /// The server cancelled the request itself.
    pub const SERVER_CANCELLED: i64 = -32802;
    /// The request was valid but failed.
    pub const REQUEST_FAILED: i64 = -32803;
}

/// One message, either way.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A request: must be answered.
    Request {
        /// Its id.
        id: RequestId,
        /// The method (`textDocument/completion`).
        method: String,
        /// The params (`Null` when absent).
        params: Value,
    },
    /// A notification: no answer.
    Notification {
        /// The method (`textDocument/publishDiagnostics`).
        method: String,
        /// The params (`Null` when absent).
        params: Value,
    },
    /// The answer to a request.
    Response {
        /// The request's id.
        id: RequestId,
        /// The result (`Null` when the server sent neither result nor error)
        /// or the error.
        result: Result<Value, ResponseError>,
    },
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    id: Option<RequestId>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<ResponseError>,
}

/// Why a body is not a JSON-RPC message.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The parser retains the line and column.
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    /// Neither a call nor a response.
    #[error("neither an id nor a method")]
    MissingFields,
}

impl Message {
    /// Reads a message body.
    pub fn parse(body: &[u8]) -> Result<Self, Error> {
        let raw: Raw = serde_json::from_slice(body)?;
        match (raw.id, raw.method) {
            (Some(id), Some(method)) => Ok(Message::Request {
                id,
                method,
                params: raw.params.unwrap_or(Value::Null),
            }),
            (None, Some(method)) => Ok(Message::Notification {
                method,
                params: raw.params.unwrap_or(Value::Null),
            }),
            (Some(id), None) => Ok(Message::Response {
                id,
                result: match raw.error {
                    Some(error) => Err(error),
                    // A response with neither is a `null` result.
                    None => Ok(raw.result.unwrap_or(Value::Null)),
                },
            }),
            (None, None) => Err(Error::MissingFields),
        }
    }

    /// The message as JSON text.
    pub fn to_bytes(&self) -> Vec<u8> {
        let value = match self {
            Message::Request { id, method, params } => {
                let mut v = json!({ "jsonrpc": "2.0", "id": id, "method": method });
                if !params.is_null() {
                    v["params"] = params.clone();
                }
                v
            }
            Message::Notification { method, params } => {
                let mut v = json!({ "jsonrpc": "2.0", "method": method });
                if !params.is_null() {
                    v["params"] = params.clone();
                }
                v
            }
            Message::Response { id, result } => match result {
                Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
            },
        };
        // Serializing a `Value` cannot fail.
        serde_json::to_vec(&value).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each kind of message, from its text and to it. A response without a result is null, and the
    /// error of a body that is no JSON says where.
    #[test]
    fn json_rpc_messages_are_read_and_written() {
        let response = |id, result| Message::Response { id, result };
        let no = ResponseError::new(codes::METHOD_NOT_FOUND, "no");
        for (body, message) in [
            (
                json!({"jsonrpc": "2.0", "id": "a1", "method": "workspace/configuration", "params": {"items": []}}),
                Message::Request {
                    id: RequestId::Str("a1".into()),
                    method: "workspace/configuration".into(),
                    params: json!({"items": []}),
                },
            ),
            (
                json!({"jsonrpc": "2.0", "id": 1, "method": "shutdown"}),
                Message::Request {
                    id: RequestId::Int(1),
                    method: "shutdown".into(),
                    params: Value::Null,
                },
            ),
            (
                json!({"jsonrpc": "2.0", "method": "initialized"}),
                Message::Notification {
                    method: "initialized".into(),
                    params: Value::Null,
                },
            ),
            (
                json!({"jsonrpc": "2.0", "id": 3, "result": {"x": 1}}),
                response(RequestId::Int(3), Ok(json!({"x": 1}))),
            ),
            (
                json!({"jsonrpc": "2.0", "id": 5, "result": null}),
                response(RequestId::Int(5), Ok(Value::Null)),
            ),
            (
                json!({"jsonrpc": "2.0", "id": "x", "error": {"code": -32601, "message": "no"}}),
                response(RequestId::Str("x".into()), Err(no)),
            ),
        ] {
            let text = body.to_string();
            let read = Message::parse(text.as_bytes()).expect("a message");
            assert_eq!(read, message, "{text}");
            let written: Value = serde_json::from_slice(&message.to_bytes()).expect("JSON");
            assert_eq!(written, body);
        }
        let without = Message::parse(br#"{"jsonrpc":"2.0","id":5}"#).expect("a message");
        assert_eq!(without, response(RequestId::Int(5), Ok(Value::Null)));
        Message::parse(br#"{"jsonrpc":"2.0"}"#).expect_err("no kind of message");
        let Err(Error::Json(source)) = Message::parse(b"{\n  !}") else {
            panic!("an error of the JSON");
        };
        assert_eq!((source.line(), source.column()), (2, 3));
    }
}
