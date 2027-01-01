//! The JSON lines `claude` writes and reads, as far as this slice needs them.
use proven_core::approval::Approval;
use serde::Deserialize;
use serde_json::value::RawValue;
use std::borrow::Cow;

#[derive(Debug, PartialEq)]
pub enum Incoming<'a> {
    /// `claude` wants to use a tool and is waiting for an answer. `input` is the JSON exactly as it came.
    ToolRequest {
        request: Cow<'a, str>,
        tool: Cow<'a, str>,
        input: &'a str,
    },
    /// `claude` no longer needs an answer.
    RequestCancelled {
        request: Cow<'a, str>,
    },
    /// `claude` asked for something we do not support.
    OtherRequest {
        request: Cow<'a, str>,
        kind: Cow<'a, str>,
    },
    Text(Cow<'a, str>),
    TurnEnded(bool),
    /// Known to be harmless, or new. Never treated as permission for anything.
    Other,
    /// Not a message at all.
    Garbage,
}

/// The parts of a line that matter, each left as it came. Nothing here makes a line fail on its own.
#[derive(Deserialize)]
struct Line<'a> {
    #[serde(borrow, rename = "type")]
    kind: Option<&'a RawValue>,
    #[serde(borrow)]
    request_id: Option<&'a RawValue>,
    #[serde(borrow)]
    request: Option<&'a RawValue>,
    #[serde(borrow)]
    event: Option<&'a RawValue>,
    #[serde(borrow)]
    parent_tool_use_id: Option<&'a RawValue>,
    #[serde(borrow)]
    is_error: Option<&'a RawValue>,
}

#[derive(Deserialize, Default)]
struct Body<'a> {
    #[serde(borrow)]
    subtype: Option<&'a RawValue>,
    #[serde(borrow)]
    tool_name: Option<&'a RawValue>,
    #[serde(borrow)]
    input: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(borrow)]
    delta: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Delta<'a> {
    #[serde(borrow, rename = "type")]
    kind: Option<&'a RawValue>,
    #[serde(borrow)]
    text: Option<&'a RawValue>,
}

/// The text here, or nothing if it is missing or something other than text.
fn text<'a>(v: Option<&'a RawValue>) -> Option<Cow<'a, str>> {
    #[derive(Deserialize)]
    struct Text<'a>(#[serde(borrow)] Cow<'a, str>);
    serde_json::from_str::<Text>(v?.get()).ok().map(|t| t.0)
}

fn object<'a, T: Deserialize<'a>>(v: Option<&'a RawValue>) -> Option<T> {
    let v = v?.get();
    v.starts_with('{').then(|| serde_json::from_str(v).ok()).flatten()
}

pub fn parse(line: &[u8]) -> Incoming<'_> {
    let Ok(v) = serde_json::from_slice::<Line>(line) else { return Incoming::Garbage };
    let Some(kind) = text(v.kind) else { return Incoming::Garbage };
    match &*kind {
        "stream_event" => streamed(&v).unwrap_or(Incoming::Other),
        "control_request" => asked(&v),
        "control_cancel_request" => match text(v.request_id) {
            Some(request) => Incoming::RequestCancelled { request },
            None => Incoming::Garbage,
        },
        "result" => Incoming::TurnEnded(v.is_error.is_some_and(|e| e.get() == "false")),
        _ => Incoming::Other,
    }
}

fn streamed<'a>(v: &Line<'a>) -> Option<Incoming<'a>> {
    // Text from a helper agent carries a parent id and does not belong in the main reply.
    if v.parent_tool_use_id.is_some_and(|p| p.get() != "null") {
        return None;
    }
    let delta: Delta = object(object::<Event>(v.event)?.delta)?;
    (text(delta.kind)? == "text_delta").then(|| text(delta.text).map(Incoming::Text)).flatten()
}

fn asked<'a>(v: &Line<'a>) -> Incoming<'a> {
    let Some(request) = text(v.request_id) else { return Incoming::Garbage };
    let body: Body = object(v.request).unwrap_or_default();
    let kind = text(body.subtype).unwrap_or_default();
    // Anything incomplete is refused, never shown as a half-filled card.
    match (&*kind, text(body.tool_name), body.input.map(RawValue::get)) {
        ("can_use_tool", Some(tool), Some(input)) if input.starts_with('{') => {
            Incoming::ToolRequest { request, tool, input }
        }
        _ => Incoming::OtherRequest { request, kind },
    }
}

fn quoted(s: &str) -> String {
    serde_json::Value::from(s).to_string()
}

pub fn hello(id: &str) -> String {
    format!(
        "{{\"type\":\"control_request\",\"request_id\":{},\"request\":{{\"subtype\":\"initialize\"}}}}\n",
        quoted(id)
    )
}

pub fn user(words: &str) -> String {
    format!("{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":{}}},\"parent_tool_use_id\":null,\"session_id\":\"\"}}\n", quoted(words))
}

fn response(request: &str, body: &str) -> String {
    format!("{{\"type\":\"control_response\",\"response\":{{\"subtype\":\"success\",\"request_id\":{},\"response\":{body}}}}}\n", quoted(request))
}

/// The only place that tells claude "allowed". It uses up an `Approval`, which only the gate can make.
/// The input is sent back exactly as it arrived, so what runs is what the card showed.
pub fn allow(_permit: Approval, request: &str, input: &str) -> String {
    response(request, &format!("{{\"behavior\":\"allow\",\"updatedInput\":{input}}}"))
}

pub fn deny(request: &str, why: &str) -> String {
    response(request, &format!("{{\"behavior\":\"deny\",\"message\":{}}}", quoted(why)))
}

pub fn unsupported(request: &str, kind: &str) -> String {
    let why = quoted(&format!("This app does not support '{kind}'."));
    format!("{{\"type\":\"control_response\",\"response\":{{\"subtype\":\"error\",\"request_id\":{},\"error\":{why}}}}}\n", quoted(request))
}
