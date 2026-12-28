//! What Claude changed in the files, for the page that shows it line by line.
use crate::model::{short_folder, Item};

/// One change of one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub file: String,
    pub added: u32,
    pub removed: u32,
    /// The lines, as `proven_link::Kind::Changed` describes them.
    patch: String,
}

/// Every change of one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Changed {
    pub file: String,
    pub added: u32,
    pub removed: u32,
    pub changes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sign {
    Same,
    Added,
    Removed,
    /// Not a line of the file, but where the next ones are, or something about them.
    About,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub sign: Sign,
    /// Its number in the file before and after. 0 where it was not in there.
    pub old: u32,
    pub new: u32,
    pub text: String,
}

impl Change {
    /// Reads the text of an entry of kind `Changed`.
    pub fn read(text: &str) -> Option<Self> {
        let (head, patch) = text.split_once('\n').unwrap_or((text, ""));
        let (added, rest) = head.strip_prefix('+')?.split_once(" -")?;
        let (removed, file) = rest.split_once(' ')?;
        let (added, removed) = (added.parse().ok()?, removed.parse().ok()?);
        Some(Self { file: file.to_owned(), added, removed, patch: patch.to_owned() })
    }

    pub fn lines(&self) -> Vec<Line> {
        // Both are 0 as long as it is not known which lines these are.
        let (mut old, mut new) = (0_u32, 0_u32);
        let mut step = 0;
        let about = |text: &str| Line { sign: Sign::About, old: 0, new: 0, text: text.to_owned() };
        self.patch
            .lines()
            .filter(|l| *l != "@@ -0,0 +0,0 @@")
            .map(|l| {
                if let Some(at) = l.strip_prefix("@@ -") {
                    // "2,3 +2,4 @@"
                    let mut starts = at.split(" +").map(|p| p.split(',').next().and_then(|n| n.parse().ok()));
                    let mut next = || starts.next().flatten().unwrap_or(0);
                    (old, new) = (next(), next());
                    step = 1;
                    return about(&if new > 1 { format!("Line {new}") } else { "Start of the file".into() });
                }
                let text = l.get(1..).unwrap_or_default().to_owned();
                match l.as_bytes().first() {
                    Some(b'+') => {
                        new += step;
                        Line { sign: Sign::Added, old: 0, new: new - step, text }
                    }
                    Some(b'-') => {
                        old += step;
                        Line { sign: Sign::Removed, old: old - step, new: 0, text }
                    }
                    Some(b' ') => {
                        (old, new) = (old + step, new + step);
                        Line { sign: Sign::Same, old: old - step, new: new - step, text }
                    }
                    _ => about(text.trim()),
                }
            })
            .collect()
    }
}

fn all(items: &[Item]) -> impl Iterator<Item = &Change> {
    items.iter().filter_map(|i| if let Item::Tool { change, .. } = i { change.as_ref() } else { None })
}

/// The files that were changed in a chat, the first one first.
pub fn files(items: &[Item]) -> Vec<Changed> {
    let mut found: Vec<Changed> = vec![];
    for c in all(items) {
        if let Some(f) = found.iter_mut().find(|f| f.file == c.file) {
            f.added = f.added.saturating_add(c.added);
            f.removed = f.removed.saturating_add(c.removed);
            f.changes += 1;
        } else {
            let (added, removed) = (c.added, c.removed);
            found.push(Changed { file: c.file.clone(), added, removed, changes: 1 });
        }
    }
    found
}

/// Every change of this file, one after the other, as Claude made them.
pub fn lines(items: &[Item], file: &str) -> Vec<Line> {
    let mut found = vec![];
    let of: Vec<_> = all(items).filter(|c| c.file == file).collect();
    for (i, c) in of.iter().enumerate() {
        if of.len() > 1 {
            let text = format!("Change {} of {}", i + 1, of.len());
            found.push(Line { sign: Sign::About, old: 0, new: 0, text });
        }
        found.extend(c.lines());
    }
    found
}

/// The name of a file, and where it is, from the folder of the chat if it is in there.
pub fn place(file: &str, folder: &str) -> (String, String) {
    let ends = |c| c == '/' || c == '\\';
    let name = short_folder(file);
    let at = file.strip_suffix(name).unwrap_or_default().trim_end_matches(ends);
    (name.to_owned(), within(at, folder).unwrap_or(at).to_owned())
}

/// The path from this folder, if it is in there.
pub fn within<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let ends = |c| c == '/' || c == '\\';
    let folder = Some(folder.trim().trim_end_matches(ends)).filter(|f| !f.is_empty())?;
    let rest = path.strip_prefix(folder).filter(|r| r.is_empty() || r.starts_with(ends))?;
    Some(rest.trim_start_matches(ends))
}
