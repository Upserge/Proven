//! Stands in for `claude`, to try the window without an account. It answers with a fixed reply, a
//! little at a time, and asks before it uses a tool.
use serde_json::{json, Value};
use std::io::{stdin, stdout, BufRead, Write};
use std::time::Duration;

const REPLY: &str = "I found **two** problems in `src/export.rs`:\n\n1. The file is written *after* the dialog closes.\n2. Errors are ignored, so nothing tells you that it failed.\n\n## The fix\n\nWrite the file first, then close the dialog:\n\n```rust\nfn export(name: &str, data: &[u8]) -> io::Result<()> {\n    let mut file = File::create(name)?;\n    file.write_all(data)\n}\n```\n\n| Browser | Before | After |\n|---|:-:|---|\n| Safari | fails | works |\n| Firefox | works | works |\n\n> Only Safari was affected.\n\nSee [the notes](https://example.com/notes) for more. 日本語 is fine too. ✅";

const PLAN: &str = "# Fix the export in Safari\n\n1. Write the file before the dialog closes.\n2. Show an error when it cannot be written.\n3. Add a test that exports an empty list.\n\nOnly `src/export.rs` and its test change.";

fn out(v: Value) {
    println!("{v}");
    let _ = stdout().flush();
}

fn write(text: &str) {
    for piece in text.split_inclusive(' ') {
        out(json!({"type":"stream_event","parent_tool_use_id":null,
            "event":{"type":"content_block_delta","delta":{"type":"text_delta","text":piece}}}));
        std::thread::sleep(Duration::from_millis(12));
    }
    out(
        json!({"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"text","text":text}]}}),
    );
}

/// It also says that it is about to use a tool, as `claude` does. It names one that is never asked about,
/// because this stand-in asks by itself where it wants to show that.
fn use_tool(call: &str, tool: &str, input: &Value) {
    let about = json!({"hook_event_name":"PreToolUse","tool_name":"TodoWrite","tool_input":{},"tool_use_id":call,
        "cwd":std::env::current_dir().unwrap_or_default(),"transcript_path":""});
    out(json!({"type":"control_request","request_id":format!("before-{call}"),"request":{
        "subtype":"hook_callback","callback_id":"proven-before-tool","input":about}}));
    out(json!({"type":"assistant","parent_tool_use_id":null,"message":{"content":[
        {"type":"tool_use","id":call,"name":tool,"input":input}]}}));
}

fn used(call: &str, bad: bool, text: &str) {
    out(json!({"type":"user","message":{"content":[
        {"type":"tool_result","tool_use_id":call,"is_error":bad,"content":text}]}}));
}

/// A file that was changed, with what `claude` says about it.
fn changed(call: &str, file: &str, mut how: Value) {
    use_tool(call, "Edit", &json!({"file_path":file,"old_string":"…","new_string":"…"}));
    how["filePath"] = json!(file);
    out(json!({"type":"user","tool_use_result":how,"message":{"content":[
        {"type":"tool_result","tool_use_id":call,"content":"The file has been updated."}]}}));
}

/// Changes two files, one of them twice.
fn change(turn: u32) {
    let folder = std::env::current_dir().unwrap_or_default();
    let at = |name: &str| folder.join(name).display().to_string();
    let part = |old: u32, new: u32, lines: &[&str]| {
        let count = |but: char| lines.iter().filter(|l| !l.starts_with(but)).count();
        json!({"oldStart":old,"oldLines":count('+'),"newStart":new,"newLines":count('-'),"lines":lines})
    };
    let first = part(
        11,
        11,
        &[
            " fn export(name: &str, data: &[u8]) -> io::Result<()> {",
            "-    dialog.close();",
            "-    let _ = write(name, data);",
            "+    let mut file = File::create(name)?;",
            "+    file.write_all(data)?;",
            "+    dialog.close();",
            "     Ok(())",
            " }",
        ],
    );
    let second = part(
        40,
        41,
        &[" // Buttons", "-const EXPORT: &str = \"Export\";", "+const EXPORT: &str = \"Export…\";"],
    );
    changed(&format!("a{turn}"), &at("export.rs"), json!({"structuredPatch":[first, second]}));
    let more = part(1, 1, &["+use std::fs::File;", " use std::io::{self, Write};"]);
    changed(&format!("b{turn}"), &at("export.rs"), json!({"structuredPatch":[more]}));
    let test =
        "#[test]\nfn an_empty_list_can_be_exported() {\n    export(\"list.csv\", b\"\").unwrap();\n}\n";
    let new = json!({"type":"create","content":test,"structuredPatch":[]});
    changed(&format!("c{turn}"), &at("docs/tests.rs"), new);
    write("I changed two files.");
}

fn done(session: &str) {
    out(json!({"type":"result","subtype":"success","is_error":false,"session_id":session,
        "modelUsage":{"demo":{"contextWindow":200_000}}}));
}

/// The session to go on with, or one that no other chat has.
fn session() -> String {
    let mut args = std::env::args().skip_while(|a| a != "--resume").skip(1);
    args.next().unwrap_or_else(|| format!("00000000-0000-4000-8000-{:012}", std::process::id()))
}

/// All that the person said, and what the app put with it.
fn said(content: &Value) -> String {
    let parts = content.as_array().into_iter().flatten().filter_map(|c| c["text"].as_str());
    content.as_str().into_iter().chain(parts).collect::<Vec<_>>().join("\n")
}

fn main() {
    let session = session();
    let mut turn = 0;
    let began = std::env::args().find_map(|a| a.strip_prefix("--permission-mode=").map(str::to_owned));
    let mut mode = began.unwrap_or_else(|| "default".into());
    let mut effort = "medium".to_owned();
    for line in stdin().lock().lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        match v["type"].as_str() {
            Some("control_request") => {
                if let Some(e) = v["request"]["settings"]["effortLevel"].as_str() {
                    e.clone_into(&mut effort);
                }
                if let Some(m) = v["request"]["mode"].as_str() {
                    m.clone_into(&mut mode);
                }
                out(json!({"type":"control_response","response":{"subtype":"success",
                    "request_id":v["request_id"],"response":{"mode":mode,"applied":{"effort":effort}}}}));
                if v["request"]["subtype"] == "interrupt" {
                    done(&session);
                }
            }
            Some("user") => {
                turn += 1;
                out(json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_start",
                    "message":{"model":"demo","usage":{"input_tokens":21_000 + turn * 43_000}}}}));
                let hour = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                out(json!({"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{
                    "five_hour":{"utilization":0.38,"resetsAt":hour + 9000},
                    "seven_day":{"utilization":0.12,"resetsAt":hour + 300_000}}}}));
                out(json!({"type":"system","subtype":"init","session_id":session,
                    "claude_code_version":"demo","permissionMode":mode}));
                let text = said(&v["message"]["content"]);
                // The saved text of a chat that goes on.
                if text.starts_with("This continues an earlier conversation") {
                    write("I read what was said before.");
                    done(&session);
                    continue;
                }
                // Notes can stand above it, and files below it.
                let words = text.lines().rfind(|l| !l.is_empty() && !l.starts_with("@\""));
                let text = words.unwrap_or_default();
                // Notes: ones that can be shared at once, and ones from a chat that read the web.
                if text.contains("remember") {
                    if text.contains("web") {
                        use_tool("web", "WebFetch", &json!({"url":"https://example.com/safari"}));
                        used("web", false, "Safari 19 needs a longer wait.");
                    }
                    for (i, fact) in text.split(':').skip(1).enumerate() {
                        let input = json!({"fact":fact.trim()});
                        let call = format!("note{turn}-{i}");
                        use_tool(&call, "mcp__proven-memory__remember", &input);
                        out(
                            json!({"type":"control_request","request_id":call,"request":{"subtype":"mcp_message",
                            "server_name":"proven-memory","message":{"jsonrpc":"2.0","id":i,"method":"tools/call",
                            "params":{"name":"remember","arguments":input}}}}),
                        );
                        used(&call, false, "Saved.");
                    }
                    write("I saved that for the other chats.");
                    done(&session);
                    continue;
                }
                if text.contains("edit") {
                    change(turn);
                    done(&session);
                    continue;
                }
                if text.contains("long") {
                    for i in 1..=60 {
                        write(&format!(
                            "Paragraph {i}. This goes on for a while, to see that the end stays in view.\n\n"
                        ));
                    }
                    done(&session);
                    continue;
                }
                if mode == "plan" {
                    let call = format!("plan{turn}");
                    let input = json!({"plan":PLAN,"planFilePath":"/home/me/.claude/plans/export.md"});
                    write("I looked at how the export works.");
                    use_tool(&call, "ExitPlanMode", &input);
                    out(
                        json!({"type":"control_request","request_id":call,"request":{"subtype":"can_use_tool",
                        "tool_name":"ExitPlanMode","input":input,"tool_use_id":call}}),
                    );
                    continue;
                }
                let call = format!("read{turn}");
                use_tool(&call, "Read", &json!({"file_path":"src/export.rs"}));
                used(&call, false, "fn export() {\n    dialog.close();\n}");
                write(REPLY);
                let call = format!("run{turn}");
                let input = json!({"command":"cargo test export","description":"Check the fix"});
                use_tool(&call, "Bash", &input);
                out(json!({"type":"control_request","request_id":call,"request":{"subtype":"can_use_tool",
                    "tool_name":"Bash","input":input,"tool_use_id":call}}));
            }
            Some("control_response") => {
                let r = &v["response"];
                let call = r["request_id"].as_str().unwrap_or_default();
                if call.starts_with("note") || call.starts_with("before-") {
                    continue;
                }
                let yes = r["response"]["behavior"] == "allow";
                if call.starts_with("plan") {
                    used(call, !yes, if yes { "The plan is approved." } else { "The person said no." });
                    write(&if yes {
                        format!("I begin in the mode {mode}.")
                    } else {
                        "What shall I change?".into()
                    });
                    done(&session);
                    continue;
                }
                used(call, !yes, if yes { "test result: ok. 12 passed" } else { "The person said no." });
                write(if yes { "All 12 tests pass now." } else { "I did not run the tests." });
                done(&session);
            }
            _ => {}
        }
    }
}
