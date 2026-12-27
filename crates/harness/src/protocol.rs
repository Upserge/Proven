//! The JSON lines `claude` writes and reads. Written from observed traffic.
use proven_core::approval::Approval;
use serde_json::{json, Map, Value};

/// One line from `claude`.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// `claude` wants to use a tool and is waiting for an answer.
    ToolRequest {
        request: String,
        tool: String,
        input: Map<String, Value>,
        /// Which use of a tool this is about. Empty if claude did not say.
        call: String,
    },
    /// `claude` no longer needs an answer.
    RequestCancelled {
        request: String,
    },
    /// `claude` asked for something we do not support.
    OtherRequest {
        request: String,
        kind: String,
    },
    /// Answer to something we asked.
    Response {
        request: String,
        ok: bool,
    },
    /// A session began or a turn began. Lists what was loaded.
    Init {
        session: String,
        version: String,
        mode: String,
    },
    Text(String),
    /// Tools claude is using, whether or not it asks first.
    Tools(Vec<Call>),
    ToolsDone(Vec<Done>),
    /// claude replaced the conversation so far with a summary.
    Compacted,
    TurnEnded {
        session: String,
        ok: bool,
        reason: String,
    },
    /// Known to be harmless, or new. Never treated as permission for anything.
    Other(String),
    /// Not a message at all.
    Garbage,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub call: String,
    pub tool: String,
    pub input: Value,
}

/// A tool that has finished.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub call: String,
    pub ok: bool,
    pub result: String,
}

/// The parts of a message that have this type.
fn parts<'a>(v: &'a Value, kind: &'a str) -> impl Iterator<Item = &'a Value> {
    let all = v.pointer("/message/content").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    all.iter().filter(move |p| p.get("type").and_then(Value::as_str) == Some(kind))
}

fn field(v: &Value, k: &str) -> Option<String> {
    v.get(k)?.as_str().map(str::to_owned)
}

pub fn parse(line: &str) -> Incoming {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Incoming::Garbage };
    let Some(kind) = field(&v, "type") else { return Incoming::Garbage };
    let text = |v: &Value, k: &str| field(v, k).unwrap_or_default();
    match kind.as_str() {
        "control_request" => {
            let Some(request) = field(&v, "request_id") else { return Incoming::Garbage };
            let body = v.get("request").unwrap_or(&Value::Null);
            let kind = text(body, "subtype");
            // Anything incomplete is refused, never shown as a half-filled card.
            match (kind.as_str(), field(body, "tool_name"), body.get("input").and_then(Value::as_object)) {
                ("can_use_tool", Some(tool), Some(input)) => {
                    let call = text(body, "tool_use_id");
                    Incoming::ToolRequest { request, tool, input: input.clone(), call }
                }
                _ => Incoming::OtherRequest { request, kind },
            }
        }
        "control_cancel_request" => match field(&v, "request_id") {
            Some(request) => Incoming::RequestCancelled { request },
            None => Incoming::Garbage,
        },
        "control_response" => {
            let r = v.get("response").unwrap_or(&Value::Null);
            match field(r, "request_id") {
                Some(request) => Incoming::Response { request, ok: text(r, "subtype") == "success" },
                None => Incoming::Garbage,
            }
        }
        "system" if text(&v, "subtype") == "init" => Incoming::Init {
            session: text(&v, "session_id"),
            version: text(&v, "claude_code_version"),
            mode: text(&v, "permissionMode"),
        },
        "system" if text(&v, "subtype") == "compact_boundary" => Incoming::Compacted,
        "assistant" => {
            let calls: Vec<_> = parts(&v, "tool_use")
                .map(|p| Call {
                    call: text(p, "id"),
                    tool: text(p, "name"),
                    input: p.get("input").cloned().unwrap_or(Value::Null),
                })
                .collect();
            if calls.is_empty() {
                Incoming::Other(kind)
            } else {
                Incoming::Tools(calls)
            }
        }
        "user" => {
            let done: Vec<_> = parts(&v, "tool_result")
                .map(|p| Done {
                    call: text(p, "tool_use_id"),
                    ok: p.get("is_error").and_then(Value::as_bool) != Some(true),
                    result: match p.get("content") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Array(a)) => {
                            a.iter().filter_map(|c| field(c, "text")).collect::<Vec<_>>().join("\n")
                        }
                        _ => String::new(),
                    },
                })
                .collect();
            if done.is_empty() {
                Incoming::Other(kind)
            } else {
                Incoming::ToolsDone(done)
            }
        }
        "stream_event" => {
            // Text from a helper agent carries a parent id and does not belong in the main reply.
            let main = v.get("parent_tool_use_id").is_none_or(Value::is_null);
            let delta = v.pointer("/event/delta").unwrap_or(&Value::Null);
            match (main, text(delta, "type").as_str(), field(delta, "text")) {
                (true, "text_delta", Some(t)) => Incoming::Text(t),
                _ => Incoming::Other(kind),
            }
        }
        "result" => Incoming::TurnEnded {
            session: text(&v, "session_id"),
            ok: v.get("is_error").and_then(Value::as_bool) == Some(false),
            reason: text(&v, "subtype"),
        },
        _ => Incoming::Other(kind),
    }
}

pub fn hello(id: &str) -> Value {
    json!({"type":"control_request","request_id":id,"request":{"subtype":"initialize"}})
}

pub fn interrupt(id: &str) -> Value {
    json!({"type":"control_request","request_id":id,"request":{"subtype":"interrupt"}})
}

pub fn user(text: &str) -> Value {
    json!({"type":"user","message":{"role":"user","content":text},"parent_tool_use_id":null,"session_id":""})
}

fn response(request: &str, body: Value) -> Value {
    json!({"type":"control_response","response":{"subtype":"success","request_id":request,"response":body}})
}

/// The only place that tells claude "allowed". It uses up an `Approval`, which only the proven core
/// can make. The input is sent back exactly as it arrived, so what runs is what the card showed.
pub(crate) fn allow(_permit: Approval, request: &str, input: Map<String, Value>) -> Value {
    response(request, json!({"behavior":"allow","updatedInput":input}))
}

pub fn deny(request: &str, why: &str) -> Value {
    response(request, json!({"behavior":"deny","message":why}))
}

pub fn unsupported(request: &str, kind: &str) -> Value {
    json!({"type":"control_response","response":{"subtype":"error","request_id":request,
        "error":format!("This app does not support '{kind}'.")}})
}
