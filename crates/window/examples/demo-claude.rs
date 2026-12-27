//! Stands in for `claude`, to try the window without an account. It answers with a fixed reply, a
//! little at a time, and asks before it uses a tool.
use serde_json::{json, Value};
use std::io::{stdin, stdout, BufRead, Write};
use std::time::Duration;

const REPLY: &str = "I found **two** problems in `src/export.rs`:\n\n1. The file is written *after* the dialog closes.\n2. Errors are ignored, so nothing tells you that it failed.\n\n## The fix\n\nWrite the file first, then close the dialog:\n\n```rust\nfn export(name: &str, data: &[u8]) -> io::Result<()> {\n    let mut file = File::create(name)?;\n    file.write_all(data)\n}\n```\n\n| Browser | Before | After |\n|---|:-:|---|\n| Safari | fails | works |\n| Firefox | works | works |\n\n> Only Safari was affected.\n\nSee [the notes](https://example.com/notes) for more. 日本語 is fine too. ✅";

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

fn use_tool(call: &str, tool: &str, input: &Value) {
    out(json!({"type":"assistant","parent_tool_use_id":null,"message":{"content":[
        {"type":"tool_use","id":call,"name":tool,"input":input}]}}));
}

fn used(call: &str, bad: bool, text: &str) {
    out(json!({"type":"user","message":{"content":[
        {"type":"tool_result","tool_use_id":call,"is_error":bad,"content":text}]}}));
}

fn done() {
    out(json!({"type":"result","subtype":"success","is_error":false,"session_id":SESSION}));
}

const SESSION: &str = "00000000-0000-4000-8000-000000000001";

fn main() {
    let mut turn = 0;
    for line in stdin().lock().lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        match v["type"].as_str() {
            Some("control_request") => {
                out(json!({"type":"control_response","response":{"subtype":"success",
                    "request_id":v["request_id"],"response":{}}}));
                if v["request"]["subtype"] == "interrupt" {
                    done();
                }
            }
            Some("user") => {
                turn += 1;
                out(json!({"type":"system","subtype":"init","session_id":SESSION,
                    "claude_code_version":"demo","permissionMode":"default"}));
                if v["message"]["content"].as_str().is_some_and(|t| t.contains("long")) {
                    for i in 1..=60 {
                        write(&format!(
                            "Paragraph {i}. This goes on for a while, to see that the end stays in view.\n\n"
                        ));
                    }
                    done();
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
                let yes = r["response"]["behavior"] == "allow";
                used(call, !yes, if yes { "test result: ok. 12 passed" } else { "The person said no." });
                write(if yes { "All 12 tests pass now." } else { "I did not run the tests." });
                done();
            }
            _ => {}
        }
    }
}
