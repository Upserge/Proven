//! What a folder would make `claude` run by itself, shown before the folder is trusted.
//! Anything not known to be harmless is listed, so a setting added to `claude` later is shown too.
use crate::text::line;
use serde_json::Value;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

/// Settings that cannot start a program, let Claude do more or delete anything.
const HARMLESS: &[&str] = &[
    "$schema",
    "attribution",
    "includeCoAuthoredBy",
    "language",
    "model",
    "outputStyle",
    "spinnerTipsEnabled",
];

/// Files in `.claude` that hold only words, or that are read here one by one.
const KNOWN: &[&str] = &[".gitignore", "CLAUDE.md", "settings.json", "settings.local.json"];

/// Plain descriptions of everything found. An unreadable file is reported, not skipped.
/// `claude` also uses some files from the folders above, so those are looked at too. The settings
/// in `home` are left out, because those are the person's own.
pub fn scan(folder: &Path, home: Option<&Path>) -> Vec<String> {
    let mut found = Vec::new();
    let above = folder.ancestors().skip(1).filter(|f| home != Some(*f));
    for (i, f) in std::iter::once(folder).chain(above).enumerate() {
        let mut here = Vec::new();
        look(f, &mut here);
        let place = if i == 0 { String::new() } else { format!("In {}: ", f.display()) };
        found.extend(here.iter().map(|s| line(&format!("{place}{s}"))));
    }
    if let Some(main) = main_checkout(folder) {
        let mut here = Vec::new();
        settings(&main, ".claude/settings.local.json", &mut here);
        found.extend(here.iter().map(|s| line(&format!("In {}: {s}", main.display()))));
    }
    found
}

/// A linked git worktree borrows its personal settings from the main checkout, which can be anywhere.
fn main_checkout(folder: &Path) -> Option<PathBuf> {
    let git = folder.ancestors().map(|f| f.join(".git")).find(|g| g.exists())?;
    // In the main checkout this is a folder, not a file, and there is nothing to follow.
    let link = read(&git).ok()?;
    let own = git.parent()?.join(link.strip_prefix("gitdir:")?.trim());
    let shared = own.join(read(&own.join("commondir")).ok()?.trim()).canonicalize().ok()?;
    Some(shared.parent()?.to_path_buf())
}

fn look(folder: &Path, found: &mut Vec<String>) {
    for name in [".claude/settings.json", ".claude/settings.local.json", ".mcp.json"] {
        settings(folder, name, found);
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

fn settings(folder: &Path, name: &str, found: &mut Vec<String>) {
    let text = match read(&folder.join(name)) {
        Ok(t) => t,
        Err(e) if e.kind() == ErrorKind::NotFound => return,
        Err(e) => return found.push(format!("{name} could not be read, so it may start anything: {e}")),
    };
    // Windows programs often start a file with this mark, and `claude` may accept it.
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    let Ok(Value::Object(settings)) = serde_json::from_str(text) else {
        return found.push(format!("{name} could not be understood, so it may start anything"));
    };
    for (key, v) in &settings {
        match (key.as_str(), v) {
            ("hooks", Value::Object(hooks)) => {
                for (event, h) in hooks {
                    found.extend(each(h).map(|h| format!("{name} runs on {event}: {h}")));
                }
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

/// Reads an ordinary file of ordinary size. A project could link to something endless.
fn read(path: &Path) -> std::io::Result<String> {
    const MOST: u64 = 1 << 20;
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::other("it is not a file"));
    }
    let mut text = String::new();
    let size = std::fs::File::open(path)?.take(MOST).read_to_string(&mut text)?;
    if size as u64 == MOST {
        Err(std::io::Error::other("it is too big"))
    } else {
        Ok(text)
    }
}

fn permissions(name: &str, p: &serde_json::Map<String, Value>, found: &mut Vec<String>) {
    for (key, v) in p {
        match key.as_str() {
            "deny" | "ask" => {}
            "allow" if v.as_array().is_some_and(Vec::is_empty) => {}
            "allow" => {
                found.extend(each(v).map(|v| format!("{name} lets Claude use this without asking: {v}")))
            }
            "defaultMode" => found.push(format!("{name} sets the permission mode: {v}")),
            _ => found.push(format!("{name} sets permissions.{key}: {v}")),
        }
    }
}

/// The items of a list, or the value itself when it is not one.
fn each(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().map_or(std::slice::from_ref(v), Vec::as_slice).iter()
}
