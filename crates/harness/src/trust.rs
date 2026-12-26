//! What a folder would make `claude` run by itself, shown before the folder is trusted.
use serde_json::Value;
use std::path::Path;

/// Plain descriptions of everything found. An unreadable file is reported, not skipped.
pub fn scan(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for name in [".claude/settings.json", ".claude/settings.local.json", ".mcp.json"] {
        let path = folder.join(name);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                found.push(format!("{name} could not be read: {e}"));
                continue;
            }
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            found.push(format!("{name} is not valid JSON"));
            continue;
        };
        if let Some(hooks) = v.get("hooks").and_then(Value::as_object) {
            for (event, h) in hooks {
                found.push(format!("{name} runs on {event}: {h}"));
            }
        }
        if let Some(servers) = v.get("mcpServers").and_then(Value::as_object) {
            for (server, s) in servers {
                found.push(format!("{name} connects tool server {server}: {s}"));
            }
        }
        for key in [
            "env",
            "apiKeyHelper",
            "statusLine",
            "awsAuthRefresh",
            "awsCredentialExport",
            "otelHeadersHelper",
        ] {
            if let Some(x) = v.get(key) {
                found.push(format!("{name} sets {key}: {x}"));
            }
        }
        if let Some(allow) = v.pointer("/permissions/allow").and_then(Value::as_array) {
            if !allow.is_empty() {
                found.push(format!(
                    "{name} lets Claude use these without asking: {}",
                    Value::from(allow.clone())
                ));
            }
        }
        if let Some(mode) = v.pointer("/permissions/defaultMode") {
            found.push(format!("{name} sets the permission mode: {mode}"));
        }
    }
    found.iter().map(|s| crate::text::reveal(s)).collect()
}
