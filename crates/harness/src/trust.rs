//! What a folder would make `claude` run by itself, shown before the folder is trusted.
//! Anything not known to be harmless is listed, so a setting added to `claude` later is shown too.
use serde_json::Value;
use std::path::Path;

/// Settings that cannot start a program or let Claude do more.
const HARMLESS: &[&str] = &[
    "$schema",
    "attribution",
    "cleanupPeriodDays",
    "includeCoAuthoredBy",
    "language",
    "model",
    "outputStyle",
    "spinnerTipsEnabled",
];

/// Folders whose files can bring their own commands.
const EXTRAS: &[&str] = &["agents", "commands", "hooks", "output-styles", "plugins", "skills", "workflows"];

/// Plain descriptions of everything found. An unreadable file is reported, not skipped.
pub fn scan(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for name in [".claude/settings.json", ".claude/settings.local.json", ".mcp.json"] {
        let text = match std::fs::read_to_string(folder.join(name)) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                found.push(format!("{name} could not be read, so it may start anything: {e}"));
                continue;
            }
        };
        // Windows programs often start a file with this mark, and `claude` may accept it.
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
        let Ok(Value::Object(settings)) = serde_json::from_str(text) else {
            found.push(format!("{name} could not be understood, so it may start anything"));
            continue;
        };
        for (key, v) in &settings {
            match (key.as_str(), v) {
                ("hooks", Value::Object(hooks)) => {
                    found.extend(hooks.iter().map(|(event, h)| format!("{name} runs on {event}: {h}")));
                }
                ("mcpServers", Value::Object(servers)) => {
                    let servers = servers.iter();
                    found.extend(servers.map(|(s, v)| format!("{name} connects tool server {s}: {v}")));
                }
                ("permissions", Value::Object(p)) => permissions(name, p, &mut found),
                (k, _) if HARMLESS.contains(&k) => {}
                _ => found.push(format!("{name} sets {key}: {v}")),
            }
        }
    }
    for extra in EXTRAS {
        let name = format!(".claude/{extra}");
        // Anything other than "not there" counts as there.
        if !matches!(folder.join(&name).try_exists(), Ok(false)) {
            found.push(format!("{name} is there, and its files can bring their own commands"));
        }
    }
    found.iter().map(|s| crate::text::line(s)).collect()
}

fn permissions(name: &str, p: &serde_json::Map<String, Value>, found: &mut Vec<String>) {
    for (key, v) in p {
        match key.as_str() {
            "deny" | "ask" => {}
            "allow" if v.as_array().is_some_and(Vec::is_empty) => {}
            "allow" => found.push(format!("{name} lets Claude use these without asking: {v}")),
            "defaultMode" => found.push(format!("{name} sets the permission mode: {v}")),
            _ => found.push(format!("{name} sets permissions.{key}: {v}")),
        }
    }
}
