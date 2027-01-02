//! The JSON lines `claude` writes and reads. Written from observed traffic.
use crate::change::change;
use proven_core::approval::Approval;
use proven_core::modes::{Mode, ModePermit};
use proven_core::tools::UsePermit;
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
    /// `claude` is about to use a tool, whether or not it would ask, and waits to hear if it may go on.
    ToolUse {
        request: String,
        tool: String,
        input: Value,
        call: String,
        /// The folder it is in.
        now: String,
        /// The file in which it keeps this session.
        transcript: String,
    },
    /// The same, but it does not say enough about it.
    OddUse {
        request: String,
    },
    /// Has `claude` nothing left to do, its helpers in the background included? Said only when it is started with
    /// `SAYS_IDLE` (seen with 2.1.128 and 2.1.358). Commands in the background only count with the older one.
    Idle(bool),
    /// `claude` has read the message with this id from the person.
    Heard(String),
    /// `claude` no longer needs an answer.
    RequestCancelled {
        request: String,
    },
    /// `claude` is talking to a tool server that this app said it carries itself. The message inside is
    /// JSON-RPC, as for any other tool server.
    ServerMessage {
        request: String,
        server: String,
        message: Value,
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
        /// The mode that `claude` says it is in now, after a change of mode.
        mode: Option<String>,
        /// How much of the conversation fits, if it was asked: what is used, and all there is.
        context: Option<(u64, u64)>,
        /// How much `claude` thinks before it answers, if it was asked.
        effort: Option<String>,
    },
    /// How much of the person's plan is used, for each limit that `claude` named.
    Limits(Vec<Limit>),
    /// `claude` is in this mode now.
    Mode(String),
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
        /// How many tokens fit into a conversation with each model that was used.
        room: Vec<(String, u64)>,
    },
    /// The model service begins to answer in the main conversation.
    Counted(Read),
    /// The answer has this many tokens so far.
    Written(u64),
    /// Known to be harmless, or new. Never treated as permission for anything.
    Other(String),
    /// Not a message at all.
    Garbage,
}

/// What the model service read for one answer, which is all of the conversation.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub model: String,
    pub tokens: u64,
}

impl Read {
    /// How many tokens fit. `claude` can add to the name of a model, such as "[1m]" or a date.
    pub fn room(&self, all: &[(String, u64)]) -> Option<u64> {
        let same = |name: &str| {
            let name = name.split('[').next().unwrap_or_default();
            !name.is_empty() && (self.model.starts_with(name) || name.starts_with(&self.model))
        };
        all.iter().filter(|(name, room)| *room > 0 && same(name)).map(|(_, room)| *room).max()
    }
}

/// How much of a plan is used, as the model service counts it.
#[derive(Debug, Clone, PartialEq)]
pub struct Limit {
    /// Such as "five_hour".
    pub name: String,
    pub percent: u32,
    /// Seconds since 1970, when it begins again.
    pub resets: u64,
}

/// Newer versions list every limit. Older ones name only the one that matters most (2.1.128).
fn limits(v: &Value) -> Vec<Limit> {
    let info = v.get("rate_limit_info").unwrap_or(&Value::Null);
    let one = |name: &str, w: &Value| {
        let used = w.get("utilization")?.as_f64().filter(|u| (0.0..100.0).contains(u))?;
        let resets = w.get("resetsAt")?.as_u64()?;
        Some(Limit { name: name.to_owned(), percent: (used * 100.0).round() as u32, resets })
    };
    match info.get("unifiedWindows").and_then(Value::as_object) {
        Some(all) => all.iter().filter_map(|(name, w)| one(name, w)).collect(),
        None => field(info, "rateLimitType").and_then(|name| one(&name, info)).into_iter().collect(),
    }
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
    /// What it changed in a file, line by line.
    pub change: Option<String>,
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
            if let ("mcp_message", Some(server), Some(message)) =
                (kind.as_str(), field(body, "server_name"), body.get("message").filter(|m| m.is_object()))
            {
                return Incoming::ServerMessage { request, server, message: message.clone() };
            }
            if kind == "hook_callback" {
                let about = body.get("input").unwrap_or(&Value::Null);
                let before = field(body, "callback_id").as_deref() == Some(BEFORE)
                    && field(about, "hook_event_name").as_deref() == Some("PreToolUse");
                let input = about.get("tool_input").filter(|i| i.is_object());
                let call = field(about, "tool_use_id").filter(|c| !c.is_empty());
                return match (field(about, "tool_name"), input, call) {
                    (Some(tool), Some(input), Some(call)) if before => Incoming::ToolUse {
                        request,
                        tool,
                        input: input.clone(),
                        call,
                        now: text(about, "cwd"),
                        transcript: text(about, "transcript_path"),
                    },
                    _ => Incoming::OddUse { request },
                };
            }
            // Anything incomplete is refused, never shown as a half-filled card.
            let call = field(body, "tool_use_id").filter(|c| !c.is_empty());
            let input = body.get("input").and_then(Value::as_object);
            match (kind.as_str(), field(body, "tool_name"), input, call) {
                ("can_use_tool", Some(tool), Some(input), Some(call)) => {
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
                Some(request) => Incoming::Response {
                    request,
                    ok: text(r, "subtype") == "success",
                    mode: r.get("response").and_then(|r| field(r, "mode")),
                    context: r.get("response").and_then(|r| {
                        let n = |k: &str| r.get(k).and_then(Value::as_u64);
                        Some((n("totalTokens")?, n("maxTokens").filter(|n| *n > 0)?))
                    }),
                    effort: r.pointer("/response/applied").and_then(|r| field(r, "effort")),
                },
                None => Incoming::Garbage,
            }
        }
        "rate_limit_event" => Incoming::Limits(limits(&v)),
        "system" if text(&v, "subtype") == "init" => Incoming::Init {
            session: text(&v, "session_id"),
            version: text(&v, "claude_code_version"),
            mode: text(&v, "permissionMode"),
        },
        "system" if text(&v, "subtype") == "compact_boundary" => Incoming::Compacted,
        "system" if text(&v, "subtype") == "session_state_changed" => match text(&v, "state").as_str() {
            "idle" => Incoming::Idle(true),
            _ => Incoming::Idle(false),
        },
        "system" if text(&v, "subtype") == "status" => match field(&v, "permissionMode") {
            Some(mode) => Incoming::Mode(mode),
            None => Incoming::Other(kind),
        },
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
            let mut done: Vec<_> = parts(&v, "tool_result")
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
                    change: None,
                })
                .collect();
            // It does not say which tool it is about, so only one can have finished.
            if let [one] = &mut done[..] {
                one.change = v.get("tool_use_result").filter(|_| one.ok).and_then(change);
            }
            if done.is_empty() {
                match field(&v, "uuid") {
                    Some(id) if v.get("isReplay") == Some(&Value::Bool(true)) => Incoming::Heard(id),
                    _ => Incoming::Other(kind),
                }
            } else {
                Incoming::ToolsDone(done)
            }
        }
        "stream_event" => {
            // Text from a helper agent carries a parent id and does not belong in the main reply.
            let main = v.get("parent_tool_use_id").is_none_or(Value::is_null);
            let event = v.get("event").unwrap_or(&Value::Null);
            let count = |at: &str| event.pointer(at).and_then(Value::as_u64);
            match text(event, "type").as_str() {
                "message_start" if main => {
                    let parts = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"];
                    let tokens = parts.iter().filter_map(|p| count(&format!("/message/usage/{p}")));
                    let tokens = tokens.fold(0, u64::saturating_add);
                    let model = event.get("message").map(|m| text(m, "model")).unwrap_or_default();
                    return Incoming::Counted(Read { model, tokens });
                }
                "message_delta" if main => {
                    return count("/usage/output_tokens").map_or(Incoming::Other(kind), Incoming::Written);
                }
                _ => {}
            }
            let delta = event.get("delta").unwrap_or(&Value::Null);
            match (main, text(delta, "type").as_str(), field(delta, "text")) {
                (true, "text_delta", Some(t)) => Incoming::Text(t),
                _ => Incoming::Other(kind),
            }
        }
        "result" => Incoming::TurnEnded {
            session: text(&v, "session_id"),
            ok: v.get("is_error").and_then(Value::as_bool) == Some(false),
            reason: text(&v, "subtype"),
            room: v
                .get("modelUsage")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(name, m)| Some((name.clone(), m.get("contextWindow")?.as_u64()?)))
                .collect(),
        },
        _ => Incoming::Other(kind),
    }
}

/// What we call the question that `claude` asks before every tool.
const BEFORE: &str = "proven-before-tool";

/// The variable that makes `claude` say when it is idle.
pub const SAYS_IDLE: &str = "CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS";

/// Also tells `claude` to ask before every tool, whatever its settings allow. Seen with 2.1.128, 2.1.352 and
/// 2.1.358: it does so for the tools of helper agents too, no setting turns it off, and without an answer
/// the tool does not run.
pub fn hello(id: &str) -> Value {
    json!({"type":"control_request","request_id":id,"request":{"subtype":"initialize",
        "hooks":{"PreToolUse":[{"matcher":"","hookCallbackIds":[BEFORE]}]}}})
}

pub fn interrupt(id: &str) -> Value {
    json!({"type":"control_request","request_id":id,"request":{"subtype":"interrupt"}})
}

/// Asks how full the conversation is, in the short form that needs nothing from the model service.
pub fn context(id: &str) -> Value {
    json!({"type":"control_request","request_id":id,"request":{"subtype":"get_context_usage","detail":"summary"}})
}

/// Does this version of `claude` know the short form? 2.1.352 and 2.1.358 do. 2.1.128 does not, and sends
/// many requests to the model service instead.
pub fn knows_summary(version: &str) -> bool {
    let mut parts = version.split('.').map(|n| n.parse::<u32>().ok());
    let mut next = || parts.next().flatten();
    matches!((next(), next(), next()), (Some(a), Some(b), Some(c)) if (a, b, c) >= (2, 1, 352))
}

/// Asks which settings count. Only what `Incoming::Response` has is read from the answer.
pub fn applied(id: &str) -> Value {
    json!({"type":"control_request","request_id":id,"request":{"subtype":"get_settings"}})
}

/// Chooses how much `claude` thinks before it answers. It says yes even if its model cannot.
/// The other settings that this app gave it stay (seen with 2.1.128 and 2.1.358).
pub fn set_effort(id: &str, level: &str) -> Value {
    json!({"type":"control_request","request_id":id,
        "request":{"subtype":"apply_flag_settings","settings":{"effortLevel":level}}})
}

/// What `claude` calls this mode.
fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Plan => "plan",
        Mode::Ask => "default",
        Mode::Edits => "acceptEdits",
    }
}

/// `None` for every mode that this app does not offer. `claude` also takes "manual" for "default".
pub fn mode(name: &str) -> Option<Mode> {
    match name {
        "plan" => Some(Mode::Plan),
        "default" | "manual" => Some(Mode::Ask),
        "acceptEdits" => Some(Mode::Edits),
        _ => None,
    }
}

/// The only two places that tell `claude` which mode to be in: when it starts, and later. Each uses up a
/// permit, which only the proven core can make.
pub(crate) fn mode_argument(p: ModePermit) -> String {
    format!("--permission-mode={}", mode_name(p.mode()))
}

pub(crate) fn set_mode(p: ModePermit, id: &str) -> Value {
    json!({"type":"control_request","request_id":id,
        "request":{"subtype":"set_permission_mode","mode":mode_name(p.mode())}})
}

/// The tool with which `claude` shows a finished plan and asks to leave plan mode.
pub const PLAN: &str = "ExitPlanMode";

/// Settings that this app always gives. Without this one, a check that runs at the model service answers
/// in plan mode instead of the person (seen with 2.1.358).
pub fn settings() -> Value {
    json!({"useAutoModeDuringPlan":false})
}

/// In the middle of the ID of every message from this app. `claude` writes the ID it is given into its
/// transcript (seen with 2.1.128, 2.1.352 and 2.1.358), and those it makes up itself have a 4 where this
/// has the first 8.
const OURS: &str = "-8a99-8a99-";

/// An ID for a message. No two may be the same.
pub fn message_id(time: u64, count: u32) -> String {
    let t = format!("{time:016x}");
    format!("{}-{}{OURS}{}{count:08x}", &t[..8], &t[8..12], &t[12..])
}

/// Did this app send the message with this ID?
pub fn is_ours(id: &str) -> bool {
    id.get(13..24) == Some(OURS)
}

/// `before` goes in front as a part of its own, so it cannot be mistaken for the person's words.
pub fn user(id: &str, before: Option<&str>, text: &str) -> Value {
    let content = match before {
        None => Value::from(text),
        Some(b) => json!([{"type":"text","text":b},{"type":"text","text":text}]),
    };
    json!({"type":"user","uuid":id,"message":{"role":"user","content":content},
        "parent_tool_use_id":null,"session_id":""})
}

/// Tells `claude` in a file that this app carries this tool server itself. Seen to work with claude
/// 2.1.128, 2.1.352 and 2.1.358, and to win over a server of the same name in the project.
pub fn server_config(server: &str) -> Value {
    json!({"mcpServers":{server:{"type":"sdk","name":server}}})
}

/// Answers a message to our tool server. `id` is the one inside the message, `null` if it had none.
pub fn server_result(request: &str, id: &Value, result: Value) -> Value {
    response(request, json!({"mcp_response":{"jsonrpc":"2.0","id":id,"result":result}}))
}

pub fn server_error(request: &str, id: &Value) -> Value {
    let error = json!({"code":-32601,"message":"Method not found"});
    response(request, json!({"mcp_response":{"jsonrpc":"2.0","id":id,"error":error}}))
}

/// What one of our tools says.
pub fn tool_result(text: &str, failed: bool) -> Value {
    json!({"content":[{"type":"text","text":text}],"isError":failed})
}

fn response(request: &str, body: Value) -> Value {
    json!({"type":"control_response","response":{"subtype":"success","request_id":request,"response":body}})
}

/// The only place that tells claude "allowed". It uses up an `Approval`, which only the proven core
/// can make. The input is sent back exactly as it arrived, so what runs is what the card showed.
pub(crate) fn allow(_permit: Approval, request: &str, input: Map<String, Value>) -> Value {
    response(request, json!({"behavior":"allow","updatedInput":input}))
}

/// The app does not object to this use of a tool, so `claude` goes on as if it had not asked: its own rules
/// can still ask the person or refuse. It uses up a permit, which only the proven core can make.
pub(crate) fn go_on(_permit: UsePermit, request: &str) -> Value {
    response(request, json!({}))
}

fn before_tool(request: &str, decision: &str, why: &str) -> Value {
    response(
        request,
        json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":decision,
            "permissionDecisionReason":why}}),
    )
}

/// `claude` has to ask the person about this use, also when its settings allow it.
pub fn ask_first(request: &str) -> Value {
    before_tool(request, "ask", "Proven asks the person first.")
}

/// This use must not happen. `claude` reads an answer that it does not understand as "go on", so this says it
/// in full.
pub fn refuse_use(request: &str) -> Value {
    before_tool(request, "deny", "Proven could not tell what this would do.")
}

pub fn deny(request: &str, why: &str) -> Value {
    response(request, json!({"behavior":"deny","message":why}))
}

pub fn unsupported(request: &str, kind: &str) -> Value {
    json!({"type":"control_response","response":{"subtype":"error","request_id":request,
        "error":format!("This app does not support '{kind}'.")}})
}
