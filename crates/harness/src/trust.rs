//! What a folder would make `claude` run by itself, shown before the folder is trusted.
//! Anything not known to be harmless is listed, so a setting added to `claude` later is shown too.
use crate::text::{line, short};
use serde_json::Value;
use std::io::ErrorKind;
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

/// Files in `.claude` that hold only words, or that are read here one by one.
const KNOWN: &[&str] = &[".gitignore", "CLAUDE.md", "settings.json", "settings.local.json"];

/// The most of one setting that is shown, so that a huge one cannot push the others off the screen.
const LONGEST: usize = 400;

/// Plain descriptions of everything found. An unreadable file is reported, not skipped.
/// `claude` also uses some files from the folders above, so those are looked at too. `home` and the
/// folders above it are left out, because the settings there are the person's own.
pub fn scan(folder: &Path, home: Option<&Path>) -> Vec<String> {
    let mut found = Vec::new();
    let above = folder.ancestors().skip(1).take_while(|f| home.is_none_or(|h| !h.starts_with(f)));
    for (i, f) in std::iter::once(folder).chain(above).enumerate() {
        let mut here = Vec::new();
        look(f, &mut here);
        let place = if i == 0 { String::new() } else { format!("In {}: ", f.display()) };
        found.extend(here.iter().map(|s| short(&line(&format!("{place}{s}")), LONGEST)));
    }
    found
}

fn look(folder: &Path, found: &mut Vec<String>) {
    for name in [".claude/settings.json", ".claude/settings.local.json", ".mcp.json"] {
        let text = match std::fs::read_to_string(folder.join(name)) {
            Ok(t) => t,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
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
                ("permissions", Value::Object(p)) => permissions(name, p, found),
                (k, _) if HARMLESS.contains(&k) => {}
                _ => found.push(format!("{name} sets {key}: {v}")),
            }
        }
    }
    match std::fs::read_dir(folder.join(".claude")) {
        Ok(entries) => {
            let names = entries.map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()));
            let mut names: Vec<_> =
                names.map(|n| n.unwrap_or_else(|e| format!("(something unreadable: {e})"))).collect();
            names.sort_unstable();
            names.retain(|n| !KNOWN.contains(&n.as_str()));
            found.extend(
                names.iter().map(|n| format!(".claude/{n} is there, and may bring its own commands")),
            );
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => found.push(format!(".claude could not be read, so it may start anything: {e}")),
    }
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
