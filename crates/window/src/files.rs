//! Files that go with what the person says. `claude` reads every file that is named as `@"path"` in a
//! message, and also shows itself pictures that way (seen with 2.1.128 and 2.1.358).
use crate::model::short_folder;
use std::path::Path;

/// More names than this are not looked at.
const MOST: usize = 50_000;
/// Folders that are full of files nobody wrote.
const SKIP: [&str; 7] = [".git", ".hg", ".svn", "node_modules", "target", ".venv", "__pycache__"];

/// Can this file be named in a message? A quotation mark or a new line would end its name, and `claude`
/// takes "#" for the beginning of a line number and then finds no such file.
pub fn may_attach(path: &str) -> bool {
    !path.is_empty() && !path.contains(['"', '#', '\n', '\r'])
}

/// What the person sees for a file. A pasted picture is only called by the time it was pasted at.
pub fn label(path: &str) -> &str {
    let name = short_folder(path);
    match name.strip_suffix(".png") {
        Some(n) if n.len() > 15 && n.bytes().all(|b| b.is_ascii_digit()) => "Pasted picture",
        _ => name,
    }
}

/// The person's words, and below them the files, one on each line.
pub fn join(words: &str, files: &[String]) -> String {
    let names = files.iter().map(|f| format!("@\"{f}\"")).collect::<Vec<_>>().join("\n");
    [words, &names].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// Takes apart what `join` put together.
pub fn split(said: &str) -> (&str, Vec<&str>) {
    let name = |l: &str| l.strip_prefix("@\"").and_then(|l| l.strip_suffix('"')).is_some_and(may_attach);
    let (words, names) = match said.rsplit_once("\n\n") {
        Some(parts) => parts,
        None => ("", said),
    };
    if names.is_empty() || !names.lines().all(name) {
        return (said, vec![]);
    }
    (words, names.lines().map(|l| &l[2..l.len() - 1]).collect())
}

/// Every file in this folder, by its path from there, with "/" between the parts.
pub fn names(folder: &Path) -> Vec<String> {
    let mut all = Vec::new();
    let mut todo = std::collections::VecDeque::from([(folder.to_owned(), String::new())]);
    // The ones nearest to the top first, so that those are here if there are too many.
    while let Some((at, from)) = todo.pop_front() {
        for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            // A link is not followed, because it could lead back here.
            let Ok(kind) = e.file_type() else { continue };
            let path = format!("{from}{name}");
            if kind.is_dir() {
                if !SKIP.contains(&name.as_str()) {
                    todo.push_back((e.path(), format!("{path}/")));
                }
            } else if may_attach(&path) {
                all.push(path);
                if all.len() >= MOST {
                    return all;
                }
            }
        }
    }
    all
}

/// The word that begins with "@" and ends at the cursor: where it begins, and what follows the "@".
pub fn asked(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let (before, after) = text.split_at_checked(cursor)?;
    if after.chars().next().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let at = before.rfind('@')?;
    let word = &before[at + 1..];
    let begins = before[..at].chars().next_back().is_none_or(char::is_whitespace);
    (begins && !word.contains(char::is_whitespace) && !word.starts_with('"')).then_some((at, word))
}

/// The files that fit best: those whose own name begins with the word, then those with it in their name,
/// then those with it in their path.
pub fn fitting<'a>(names: &'a [String], word: &str, most: usize) -> Vec<&'a str> {
    let word = word.to_lowercase().replace('\\', "/");
    let mut fit: Vec<_> = names
        .iter()
        .filter_map(|n| {
            let path = n.to_lowercase();
            let name = path.rsplit('/').next().unwrap_or(&path);
            let rank = if name.starts_with(&word) {
                0
            } else if name.contains(&word) {
                1
            } else if path.contains(&word) {
                2
            } else {
                return None;
            };
            Some((rank, n.matches('/').count(), n.len(), n.as_str()))
        })
        .collect();
    fit.sort_unstable();
    fit.into_iter().take(most).map(|f| f.3).collect()
}

/// Puts the file in the place of the word. Returns the new text and where the cursor goes.
pub fn put(text: &str, cursor: usize, file: &str) -> Option<(String, usize)> {
    let (at, _) = asked(text, cursor)?;
    // `claude` does not find every name without the quotation marks.
    let simple =
        file.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)) && !file.ends_with('-');
    let name = if simple { format!("@{file} ") } else { format!("@\"{file}\" ") };
    let rest = text[cursor..].strip_prefix(' ').unwrap_or(&text[cursor..]);
    Some((format!("{}{name}{rest}", &text[..at]), at + name.len()))
}
