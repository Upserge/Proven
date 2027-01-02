//! Test helpers. Nothing here ships.
//!
//! `Api` stands in for the model service, so tests can run the real `claude` program without an
//! account, a network or any cost.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

pub struct Api {
    pub port: u16,
}

impl Api {
    pub fn start() -> Self {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                std::thread::spawn(move || {
                    // A dropped connection is normal when a reply is stopped.
                    let _ = serve(s);
                });
            }
        });
        Self { port }
    }
}

fn serve(s: TcpStream) -> std::io::Result<()> {
    let mut r = BufReader::new(s.try_clone()?);
    let mut o = s;
    let (mut first, mut line, mut len) = (String::new(), String::new(), 0);
    r.read_line(&mut first)?;
    while r.read_line(&mut line)? > 2 {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
        line.clear();
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if first.starts_with("HEAD") {
        return o.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
    }
    if !first.contains("/v1/messages") {
        return o.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
    }
    if first.contains("count_tokens") {
        return o.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 19\r\nconnection: close\r\n\r\n{\"input_tokens\":10}");
    }
    o.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n")?;
    reply(&mut o, &body)
}

/// The newest text starting with `DO ` says what the "model" does: `DO {"write": "path"}` or
/// `DO {"slow": true}`, `DO {"call": ["tool", {}]}`, or `DO {"find": "words"}` to hear whether the whole
/// conversation so far has these words, or `DO {"pictures": true}` to hear how many pictures it has.
/// More text can follow. After the tool has answered, or for other text, it says "ok".
fn reply(o: &mut TcpStream, body: &Value) -> std::io::Result<()> {
    let mut blocks = vec![];
    for m in body["messages"].as_array().into_iter().flatten() {
        match &m["content"] {
            Value::String(s) => blocks.push(json!({"type":"text","text":s})),
            Value::Array(a) => blocks.extend(a.iter().cloned()),
            _ => {}
        }
    }
    let at = blocks.iter().rposition(|b| b["text"].as_str().is_some_and(|t| t.starts_with("DO ")));
    let order: Value = at.and_then(|i| first(&blocks[i]["text"].as_str()?[3..])).unwrap_or(Value::Null);
    let answered = at.is_some_and(|i| blocks[i..].iter().any(|b| b["type"] == "tool_result"));
    static N: AtomicU32 = AtomicU32::new(1);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let (id, message) = (format!("toolu_{n}"), format!("msg_{n}")); // reusing either confuses claude
    let mut ev = |v: Value| -> std::io::Result<()> {
        write!(o, "event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap_or(""))?;
        o.flush()
    };
    ev(
        json!({"type":"message_start","message":{"id":message,"type":"message","role":"assistant","model":body["model"],
        "content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":1}}}),
    )?;
    let write = order["write"].as_str().map(|p| ("Write", json!({"file_path":p,"content":"hi\n"})));
    let call = order["call"][0].as_str().map(|t| (t, order["call"][1].clone()));
    let tool = write.or(call).filter(|_| !answered);
    let pictures = (order["pictures"] == true)
        .then(|| blocks.iter().filter(|b| b["type"] == "image").count().to_string());
    let found = order["find"].as_str().map(|words| {
        let here = |b: &Value| b["text"].as_str().is_some_and(|t| t.contains(words));
        if blocks[..at.unwrap_or(0)].iter().any(here) {
            "found".to_owned()
        } else {
            "missing".to_owned()
        }
    });
    let says = found.or(pictures).unwrap_or_else(|| "ok".into());
    if let Some((name, input)) = &tool {
        ev(
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":id,"name":name,"input":{}}}),
        )?;
        let input = input.to_string();
        ev(
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":input}}),
        )?;
    } else {
        ev(json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}))?;
        ev(json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":says}}))?;
        for _ in 0..if order["slow"] == true { 300 } else { 0 } {
            std::thread::sleep(Duration::from_millis(100));
            ev(json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":" tick"}}))?;
        }
    }
    ev(json!({"type":"content_block_stop","index":0}))?;
    ev(
        json!({"type":"message_delta","delta":{"stop_reason":if tool.is_some() {"tool_use"} else {"end_turn"},"stop_sequence":null},"usage":{"output_tokens":5}}),
    )?;
    ev(json!({"type":"message_stop"}))
}

/// The JSON value at the beginning of this text.
fn first(text: &str) -> Option<Value> {
    serde_json::Deserializer::from_str(text).into_iter().next()?.ok()
}

/// Does this process run? One that has ended but is still listed does not.
pub fn alive(pid: u32) -> bool {
    if cfg!(target_os = "linux") {
        return std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "));
    }
    let said = |c: &mut std::process::Command| {
        String::from_utf8_lossy(&c.output().expect("could not look for the process").stdout).into_owned()
    };
    if cfg!(windows) {
        said(std::process::Command::new("tasklist").args(["/NH", "/FI", &format!("PID eq {pid}")]))
            .contains(&pid.to_string())
    } else {
        let state = said(std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]));
        !state.trim().is_empty() && !state.contains('Z')
    }
}
