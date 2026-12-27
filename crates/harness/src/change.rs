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
    let mut all = Lines::default();
    if parts.is_empty() && result.get("type").and_then(Value::as_str) == Some("create") {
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
    let left = all.count.saturating_sub(all.lines.len());
    if left > 0 {
        all.lines.push(format!("\\ {left} more lines are not shown"));
    }
    let head = format!("+{} -{} {}", all.added, all.removed, line(file));
    Some([head].into_iter().chain(all.lines).collect::<Vec<_>>().join("\n"))
}

#[derive(Default)]
struct Lines {
    lines: Vec<String>,
    count: usize,
    added: usize,
    removed: usize,
}

impl Lines {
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
        self.push(reveal(&short(l.trim_end_matches('\r'), LETTERS)).replace('\n', " "));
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
            "lines":[" same","-old\r","+new\tone","@@ -1,1 +1,1 @@","+two\n-lines","+\u{202e}x","\\ No newline at end of file"]});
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
    }
}
