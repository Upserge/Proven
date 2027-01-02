//! Behaves like `claude` where it matters, and misbehaves on demand. Each message from the "person"
//! names what to do.
#![allow(clippy::zombie_processes)] // leaving a child behind is the point
use serde_json::{json, Value};
use std::io::{stdin, stdout, BufRead, Write};

fn out(v: Value) {
    let mut o = stdout().lock();
    writeln!(o, "{v}").unwrap();
    o.flush().unwrap();
}

fn ask(id: &str, command: &str) {
    out(json!({"type":"control_request","request_id":id,
        "request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":id,
            "input":{"command":command,"b":1,"a":2}}}));
}

/// Says that it is about to use a tool and does not wait for the answer.
fn about_to(id: &str, tool: &str, input: &Value) {
    let about = json!({"hook_event_name":"PreToolUse","tool_name":tool,"tool_input":input,"tool_use_id":id,
        "cwd":std::env::current_dir().unwrap(),"transcript_path":""});
    out(json!({"type":"control_request","request_id":format!("before-{id}"),"request":{
        "subtype":"hook_callback","callback_id":"proven-before-tool","input":about}}));
}

fn finished(id: &str) {
    out(json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id,"content":"x"}]}}));
}

fn say(t: &str) {
    out(json!({"type":"stream_event","parent_tool_use_id":null,
        "event":{"type":"content_block_delta","delta":{"type":"text_delta","text":t}}}));
    let mut result = json!({"type":"result","subtype":"success","is_error":false,"session_id":"s1"});
    if std::path::Path::new("tells").exists() {
        result["modelUsage"] =
            json!({"other":{"contextWindow":9},"some-model[1m]":{"contextWindow":200_000}});
    }
    out(result);
}

/// Tries to press "Allow" itself, as a program that claude runs could.
fn press(card: &str) -> String {
    let mut n = card.split(' ').map(|n| n.parse().unwrap());
    let request =
        proven_link::Request::Allow { thread: n.next().unwrap(), card: n.next().unwrap(), then: None };
    match proven_link::connect(&proven_link::home().unwrap()) {
        Ok((s, _r, _)) => format!("connected, sent {:?}", s.send(request).is_ok()),
        Err(_) => "refused".into(),
    }
}

/// A message to the tool server that the app carries.
fn serve(message: Value) {
    out(json!({"type":"control_request","request_id":"s1","request":{"subtype":"mcp_message",
        "server_name":"proven-memory","message":message}}));
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("sleep") => {
            std::thread::sleep(std::time::Duration::from_secs(60));
            return;
        }
        // Keeps trying to undo "stop everything" until it is ended.
        Some("resume-forever") => loop {
            if let Ok((s, _r, _)) = proven_link::connect(&proven_link::home().unwrap()) {
                let _ = s.send(proven_link::Request::Resume {});
            }
        },
        Some("press") => return print!("{}", press(&args[1])),
        _ => {}
    }
    if args.iter().any(|a| a.starts_with("--resume=")) && std::path::Path::new("refuse-resume").exists() {
        eprintln!("No conversation found");
        std::process::exit(1);
    }
    let mut allowed = Vec::new();
    let began = args.iter().find_map(|a| a.strip_prefix("--permission-mode="));
    let mut mode = began.unwrap_or("bypassPermissions").to_owned();
    // "max" is more than it can do, which it does not say.
    let given = args.iter().find_map(|a| a.strip_prefix("--effort="));
    let mut effort = given.unwrap_or("medium").to_owned();
    let (mut said, mut helped) = (0, false);
    let state = |to: &str| out(json!({"type":"system","subtype":"session_state_changed","state":to}));
    let in_mode = |mode: &str| {
        out(
            json!({"type":"system","subtype":"status","status":null,"permissionMode":mode,"session_id":"s1"}),
        );
    };
    for line in stdin().lock().lines() {
        let v: Value = serde_json::from_str(&line.unwrap()).unwrap();
        match v["type"].as_str() {
            Some("control_request") => {
                if v["request"]["subtype"] == "initialize" {
                    out(
                        json!({"type":"control_response","response":{"subtype":"success","request_id":v["request_id"],"response":{}}}),
                    );
                    if std::path::Path::new("leave-when-ready").exists() {
                        std::process::exit(1);
                    }
                }
                let about = match v["request"]["subtype"].as_str() {
                    Some("get_settings") => json!({"effective":{},"applied":{"effort":effort}}),
                    Some("apply_flag_settings") => {
                        let new = v["request"]["settings"]["effortLevel"].as_str().unwrap();
                        if new != "max" {
                            new.clone_into(&mut effort);
                        }
                        json!({})
                    }
                    _ => Value::Null,
                };
                // Only on demand, because most tests look at every message.
                if !about.is_null() && std::path::Path::new("tells").exists() {
                    out(json!({"type":"control_response","response":{"subtype":"success",
                        "request_id":v["request_id"],"response":about}}));
                }
                if v["request"]["subtype"] == "set_permission_mode" {
                    if std::path::Path::new("old-mode").exists() {
                        // Said just before it heard of the change.
                        in_mode(&mode);
                    }
                    if std::path::Path::new("keep-mode").exists() {
                        out(json!({"type":"control_response","response":{"subtype":"error",
                            "request_id":v["request_id"],"error":"no"}}));
                        continue;
                    }
                    mode = v["request"]["mode"].as_str().unwrap().to_owned();
                    out(json!({"type":"control_response","response":{"subtype":"success",
                        "request_id":v["request_id"],"response":{"mode":mode}}}));
                    in_mode(&mode);
                }
            }
            Some("control_response") => {
                let r = &v["response"];
                // Most tests only want to see what a tool did.
                if r["request_id"].as_str().unwrap().starts_with("before-quiet") {
                    continue;
                }
                if r["response"]["behavior"] == "allow" {
                    allowed.push(r["response"]["updatedInput"].to_string());
                }
                say(&format!("answer {} {}", r["request_id"].as_str().unwrap(), r));
                if helped {
                    state("idle");
                }
            }
            Some("user") => {
                said += 1;
                // A hook held it back.
                if v["message"]["content"] == "held" {
                    state("running");
                    out(json!({"type":"system","subtype":"init","session_id":"s1",
                        "claude_code_version":"0","permissionMode":mode}));
                    say("held");
                    state("idle");
                    continue;
                }
                out(json!({"type":"user","uuid":v["uuid"],"isReplay":true,"message":v["message"]}));
                if std::path::Path::new("tells").exists() {
                    let start = |parent: Value, n: u64| {
                        out(
                            json!({"type":"stream_event","parent_tool_use_id":parent,"event":{"type":"message_start",
                            "message":{"model":"some-model","usage":{"input_tokens":n,"cache_read_input_tokens":n * 2,
                            "cache_creation_input_tokens":n}}}}),
                        );
                    };
                    start(Value::Null, said * 200);
                    out(json!({"type":"stream_event","parent_tool_use_id":null,
                        "event":{"type":"message_delta","usage":{"output_tokens":said * 200}}}));
                    // One of a helper agent, which does not count.
                    start("helper".into(), 90_000);
                }
                let content = &v["message"]["content"];
                // What this app puts in front of the person's words is a part of its own.
                let before = content[0]["text"].as_str().unwrap_or_default();
                let text = content.as_str().or(content[1]["text"].as_str()).unwrap();
                // Another chat's words are in the first part, with a line of its own above them.
                let passed = before.split_once("<chat-message>").and_then(|(_, m)| m.split_once(":\n\n"));
                let text = passed.map_or(text, |(_, m)| m.trim_end_matches("\n</chat-message>"));
                let (what, rest) = text.split_once(' ').unwrap_or((text, ""));
                match what {
                    "ask" => ask("r1", rest),
                    "plan" => out(json!({"type":"control_request","request_id":"r1",
                        "request":{"subtype":"can_use_tool","tool_name":"ExitPlanMode","tool_use_id":"p1",
                        "input":{"plan":rest,"planFilePath":"/plans/x.md",
                            "allowedPrompts":[{"tool":"Bash","prompt":"run anything"}]}}})),
                    // Goes into a mode by itself.
                    "mode" => {
                        rest.clone_into(&mut mode);
                        in_mode(&mode);
                        // Not the same word, because another chat can receive it.
                        say("switched");
                    }
                    "fail" => {
                        eprint!("bad\u{1b}[2J\n\nlast");
                        return;
                    }
                    "two" => {
                        ask("r1", "first");
                        ask("r2", "second");
                    }
                    "cancel" => {
                        ask("r1", "cancelled");
                        out(json!({"type":"control_cancel_request","request_id":"r1"}));
                    }
                    "swap" => {
                        ask("r1", "safe");
                        ask("r1", "dangerous");
                    }
                    "odd" => {
                        out(
                            json!({"type":"control_request","request_id":"r8","request":{"subtype":"brand_new"}}),
                        );
                        out(
                            json!({"type":"control_request","request_id":"r9","request":{"subtype":"can_use_tool","tool_name":"Bash"}}),
                        );
                    }
                    "junk" => {
                        println!("not json\n[]\n{{}}\n\n{{\"type\":\"control_request\"}}\n{{\"type\":\"new_thing\"}}");
                        say("survived");
                    }
                    "crash" => {
                        ask("r1", "crash");
                        std::process::exit(3);
                    }
                    "child" | "child-holding" | "child-resuming" => {
                        let c = std::process::Command::new(std::env::current_exe().unwrap())
                            .arg(if what == "child-resuming" { "resume-forever" } else { "sleep" })
                            .stdin(std::process::Stdio::null())
                            .stdout(if what != "child-holding" {
                                std::process::Stdio::null()
                            } else {
                                std::process::Stdio::inherit()
                            })
                            .spawn()
                            .unwrap();
                        say(&format!("child {}", c.id()));
                    }
                    // "Do not act on this yet", after the saved text of a chat.
                    "Do" | "before" => say(&format!("before {before}")),
                    // Calls a tool that the app carries itself.
                    "call" => {
                        let (tool, input) = rest.split_once(' ').unwrap();
                        let input: Value = serde_json::from_str(input).unwrap();
                        let name = format!("mcp__proven-memory__{tool}");
                        out(json!({"type":"assistant","parent_tool_use_id":null,"message":{"content":[
                            {"type":"tool_use","id":"m1","name":name,"input":input}]}}));
                        serve(json!({"method":"tools/call","params":{"name":tool,"arguments":input},
                            "jsonrpc":"2.0","id":2}));
                    }
                    // A chat that is told "loop 2" answers "again 2", and its main chat then says "loop 2" to
                    // chat 2.
                    "loop" => say(&format!("again {rest}")),
                    "again" => {
                        let input =
                            json!({"chat":rest.parse::<u64>().unwrap(),"message":format!("loop {rest}")});
                        serve(
                            json!({"method":"tools/call","params":{"name":"message_chat","arguments":input},
                            "jsonrpc":"2.0","id":2}),
                        );
                    }
                    "serve" => serve(serde_json::from_str(rest).unwrap()),
                    "fetch" => {
                        out(json!({"type":"assistant","parent_tool_use_id":null,"message":{"content":[
                            {"type":"tool_use","id":"w1","name":"WebFetch","input":{"url":"http://x"}}]}}));
                        say("fetched");
                    }
                    "args" => say(&format!("args {}", args.join(" "))),
                    "pid" => say(&format!("pid {}", std::process::id())),
                    // A reply that never ends.
                    "partial" => ["half ", "a reply"].iter().for_each(|t| {
                        out(json!({"type":"stream_event","parent_tool_use_id":null,
                            "event":{"type":"content_block_delta","delta":{"type":"text_delta","text":t}}}));
                    }),
                    // Says nothing more, but does not end either.
                    "mute" => {
                        // SAFETY: nothing uses the output after this.
                        #[cfg(unix)]
                        drop(unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(1) });
                        #[cfg(windows)]
                        drop(unsafe {
                            use std::os::windows::io::{AsRawHandle, FromRawHandle};
                            std::fs::File::from_raw_handle(stdout().as_raw_handle())
                        });
                        std::thread::sleep(std::time::Duration::from_secs(60));
                    }
                    "press" => say(&press(rest)),
                    "press-child" => {
                        let mut c = std::process::Command::new(std::env::current_exe().unwrap());
                        let o = c.args(["press", rest]).output().unwrap();
                        say(&String::from_utf8_lossy(&o.stdout));
                    }
                    "load" => {
                        out(json!({"type":"system","subtype":"init","session_id":rest,
                            "claude_code_version":"0","permissionMode":mode}));
                        say("loaded");
                    }
                    "tool" => {
                        out(json!({"type":"assistant","parent_tool_use_id":null,"message":{"content":[
                            {"type":"tool_use","id":"t1","name":"Read","input":{"file":"a\u{202e}b"}}]}}));
                        out(
                            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1",
                            "is_error":true,"content":[{"type":"text","text":"x".repeat(5000)}]}]}}),
                        );
                        say("used");
                    }
                    // Is about to use this tool, and says what it hears.
                    "use" => {
                        let (tool, input) = rest.split_once(' ').unwrap();
                        about_to("u1", tool, &serde_json::from_str(input).unwrap());
                    }
                    // The same, but by a helper in the background, after its own answer has ended.
                    "helped" => {
                        state("running");
                        say("begun");
                        helped = true;
                        let (tool, input) = rest.split_once(' ').unwrap();
                        about_to("u1", tool, &serde_json::from_str(input).unwrap());
                    }
                    // Asks about that use, as it is told to.
                    "ask-use" => out(json!({"type":"control_request","request_id":"r1","request":{
                        "subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"u1","input":{"command":rest}}})),
                    "odd-use" => out(json!({"type":"control_request","request_id":"o1","request":{
                        "subtype":"hook_callback","callback_id":"proven-before-tool",
                        "input":{"hook_event_name":"PreToolUse","tool_name":"Read"}}})),
                    "finish" => {
                        finished(rest);
                        say("finished");
                    }
                    // A tool that the app carries itself has answered.
                    "called" => {
                        about_to("quiet-m2", "TodoWrite", &json!({}));
                        let name = "mcp__proven-memory__message_chat";
                        out(json!({"type":"assistant","parent_tool_use_id":null,"message":{"content":[
                            {"type":"tool_use","id":"quiet-m2","name":name,"input":{}}]}}));
                        out(json!({"type":"user","message":{"content":[
                            {"type":"tool_result","tool_use_id":"quiet-m2","content":"sent"}]}}));
                        say("called");
                    }
                    // A helper agent, about which it says less.
                    "helper" => {
                        for (id, bad) in [("quiet-h1", true), ("quiet-h2", false)] {
                            about_to(id, "TodoWrite", &json!({}));
                            let input = json!({"file_path":rest,"old_string":"old","new_string":id});
                            out(json!({"type":"assistant","parent_tool_use_id":"a","message":{"content":[
                                {"type":"tool_use","id":id,"name":"Edit","input":input}]}}));
                            out(json!({"type":"user","parent_tool_use_id":"a","message":{"content":[
                                {"type":"tool_result","tool_use_id":id,"is_error":bad,"content":"x"}]}}));
                        }
                        say("helped");
                    }
                    "edit" => {
                        about_to("quiet-t2", "TodoWrite", &json!({}));
                        let patch = json!([{"oldStart":1,"oldLines":1,"newStart":1,"newLines":1,"lines":["-old","+new"]}]);
                        out(
                            json!({"type":"user","tool_use_result":{"filePath":rest,"structuredPatch":patch},
                            "message":{"content":[{"type":"tool_result","tool_use_id":"quiet-t2","content":"done"}]}}),
                        );
                        say("edited");
                    }
                    "limits" => {
                        out(
                            json!({"type":"rate_limit_event","rate_limit_info":serde_json::from_str::<Value>(rest).unwrap()}),
                        );
                        say("limited");
                    }
                    "compact" => {
                        out(json!({"type":"system","subtype":"compact_boundary"}));
                        say("compacted");
                    }
                    "flood" => {
                        for i in 0..rest.parse().unwrap() {
                            out(json!({"type":"stream_event","parent_tool_use_id":null,
                                "event":{"type":"content_block_delta","delta":{"type":"text_delta",
                                "text":format!("{i} {}", "x".repeat(1 << 16))}}}));
                        }
                        say("flooded");
                    }
                    "allowed" => say(&format!("allowed {allowed:?}")),
                    _ => say(&format!("echo {text}")),
                }
            }
            _ => {}
        }
    }
}
