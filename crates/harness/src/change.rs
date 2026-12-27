//! What `claude` changed in a file, as text that can be saved and shown:
//!
//! ```text
//! +2 -1 /work/app/src/main.rs
//! @@ -2,3 +2,4 @@
//!  a line that is still the same
//! -an old one
//! +a new one
//! +and another
//! \ Something about the lines, not one of them
//! ```
//!
//! Where only zeros say which lines these are, that is not known.
use crate::text::{line, reveal, short};
use serde_json::Value;

/// More lines, or longer ones, are counted but left out.
const LINES: usize = 4000;
const LETTERS: usize = 1000;

/// `result` is `tool_use_result` in the message that says how a tool went. The tools that edit and write
/// files say there what they changed (seen with 2.1.128 and 2.1.358). `None` for any other.
pub fn change(result: &Value) -> Option<String> {
    let file = result.get("filePath")?.as_str()?;
    let parts = result.get("structuredPatch")?.as_array()?;
    // With no lines the file is the same as before, or too long to compare. Then what it was is not there.
    let create = result.get("type").and_then(Value::as_str) == Some("create");
    let text = |k: &str| result.get(k).and_then(Value::as_str);
    let same = text("content").is_some() && text("content") == text("originalFile");
    if parts.is_empty() && !create && !same {
        return None;
    }
    let mut all = Lines::default();
    if create && parts.is_empty() {
        // All of a new file is new, so `claude` only sends what is in it.
        let content = result.get("content")?.as_str()?;
        all.push(format!("@@ -0,0 +1,{} @@", content.lines().count()));
        content.lines().for_each(|l| all.add(&format!("+{l}")));
    }
    for p in parts {
        let n = |k: &str| p.get(k).and_then(Value::as_u64);
        let (a, b, c, d) = (n("oldStart")?, n("oldLines")?, n("newStart")?, n("newLines")?);
        all.push(format!("@@ -{a},{b} +{c},{d} @@"));
        p.get("lines")?.as_array()?.iter().filter_map(Value::as_str).for_each(|l| all.add(l));
    }
    Some(all.text(file))
}

/// The same from what `claude` asked a tool to do, for when it does not say what came of it. It does not
/// for helper agents and notebooks. `None` for a tool that does not edit files.
pub fn asked(tool: &str, input: &Value) -> Option<String> {
    let text = |k: &str| input.get(k).and_then(Value::as_str);
    let (file, old, new, note) = match tool {
        "Edit" => {
            let all = input.get("replace_all").and_then(Value::as_bool) == Some(true);
            let note = if all { "Everywhere in the file" } else { "Claude did not say where in the file" };
            (text("file_path")?, text("old_string")?, text("new_string")?, note)
        }
        "Write" => (text("file_path")?, "", text("content")?, "Claude did not say what was there before"),
        "NotebookEdit" => {
            let gone = text("edit_mode") == Some("delete");
            let new = text("new_source").filter(|_| !gone).unwrap_or_default();
            let cell = "One cell. Claude did not say what was there before";
            (text("notebook_path")?, "", new, if gone { "One cell was deleted" } else { cell })
        }
        _ => return None,
    };
    let mut all = Lines::default();
    all.push("@@ -0,0 +0,0 @@".to_owned());
    all.push(format!("\\ {note}"));
    old.lines().for_each(|l| all.add(&format!("-{l}")));
    new.lines().for_each(|l| all.add(&format!("+{l}")));
    Some(all.text(file))
}

#[derive(Default)]
struct Lines {
    lines: Vec<String>,
    count: usize,
    added: usize,
    removed: usize,
}

impl Lines {
    fn text(mut self, file: &str) -> String {
        let left = self.count.saturating_sub(self.lines.len());
        if left > 0 {
            self.lines.push(format!("\\ {left} more lines are not shown"));
        }
        let head = format!("+{} -{} {}", self.added, self.removed, line(file));
        [head].into_iter().chain(self.lines).collect::<Vec<_>>().join("\n")
    }

    fn push(&mut self, l: String) {
        self.count += 1;
        if self.lines.len() < LINES {
            self.lines.push(l);
        }
    }

    /// One line of a file. It cannot look like anything but that.
    fn add(&mut self, l: &str) {
        if !l.starts_with([' ', '+', '-', '\\']) {
            return;
        }
        self.added += usize::from(l.starts_with('+'));
        self.removed += usize::from(l.starts_with('-'));
        self.push(reveal(&short(l, LETTERS)).replace('\n', " "));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    #[test]
    fn an_edit_is_told_line_by_line() {
        let part = json!({"oldStart":2,"oldLines":3,"newStart":2,"newLines":3,
            "lines":[" same","-old","+new\tone","@@ -1,1 +1,1 @@","+two\n-lines","+\u{202e}x","\\ No newline at end of file"]});
        let v = json!({"filePath":"/a b/c.rs","structuredPatch":[part]});
        let text = "+3 -1 /a b/c.rs\n@@ -2,3 +2,3 @@\n same\n-old\n+new\tone\n+two -lines\n+<U+202E>x\n\\ No newline at end of file";
        assert_eq!(change(&v).unwrap(), text);
    }

    #[test]
    fn a_new_file_is_all_new() {
        let v = json!({"type":"create","filePath":"/n","content":"x\ny","structuredPatch":[]});
        assert_eq!(change(&v).unwrap(), "+2 -0 /n\n@@ -0,0 +1,2 @@\n+x\n+y");
        let long =
            json!({"type":"create","filePath":"/n","content":"x\n".repeat(LINES + 9),"structuredPatch":[]});
        let text = change(&long).unwrap();
        assert!(text.starts_with("+4009 -0 /n\n") && text.ends_with("\n\\ 10 more lines are not shown"));
    }

    #[test]
    fn other_tools_change_nothing() {
        for v in
            [json!("Error: nope"), json!({"file":{"filePath":"/a"}}), json!({"stdout":"","filePath":"/a"})]
        {
            assert_eq!(change(&v), None);
        }
        assert_eq!(asked("Read", &json!({"file_path":"/a"})), None);
    }

    #[test]
    fn what_was_asked_for_counts_when_nothing_else_is_known() {
        let edit = json!({"file_path":"/a","old_string":"x\ny","new_string":"z"});
        let text = "+1 -2 /a\n@@ -0,0 +0,0 @@\n\\ Claude did not say where in the file\n-x\n-y\n+z";
        assert_eq!(asked("Edit", &edit).unwrap(), text);
        assert!(asked("Write", &json!({"file_path":"/a","content":"x"})).unwrap().ends_with("before\n+x"));
        let cell = json!({"notebook_path":"/n.ipynb","cell_id":"1","new_source":"x"});
        assert!(asked("NotebookEdit", &cell).unwrap().starts_with("+1 -0 /n.ipynb\n"));
        let long = json!({"type":"update","filePath":"/a","structuredPatch":[],"originalFile":null});
        assert_eq!(change(&long), None);
        let same =
            json!({"type":"update","filePath":"/a","structuredPatch":[],"originalFile":"x","content":"x"});
        assert_eq!(change(&same).unwrap(), "+0 -0 /a");
        let gone = json!({"notebook_path":"/n","cell_id":"1","new_source":"x","edit_mode":"delete"});
        assert!(asked("NotebookEdit", &gone).unwrap().ends_with("One cell was deleted"));
    }
}
