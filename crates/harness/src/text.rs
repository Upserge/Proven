//! Text that came from a model or a file, made safe to show.

/// Characters that change how text looks without being seen: controls, direction overrides,
/// zero-width characters and similar. A command can use them to look like a different command.
pub fn is_hidden(c: char) -> bool {
    let n = c as u32;
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(n,
            0xAD | 0x34F | 0x61C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F
            | 0x200B..=0x200F | 0x2800 | 0x2028..=0x202E | 0x2060..=0x206F | 0x3164
            | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

/// Replace every hidden character with a visible code such as `<U+202E>`.
pub fn reveal(s: &str) -> String {
    replace(s, is_hidden)
}

/// Like `reveal`, for what the person is asked to approve. It also shows spaces that are not the
/// ordinary one: they look the same, but a command treats them as part of a name. Replies keep them,
/// because French and Japanese text uses them.
pub fn exact(s: &str) -> String {
    replace(s, |c| is_hidden(c) || (c.is_whitespace() && !matches!(c, ' ' | '\n' | '\t')))
}

fn replace(s: &str, hidden: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if hidden(c) {
            out.push_str(&format!("<U+{:04X}>", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// Like `reveal`, for names and other text that must stay on one line, so that it cannot write lines
/// of its own into a warning. Long runs of spaces are counted instead of shown: a terminal would wrap
/// them, which looks like a new line.
pub fn line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut spaces = 0;
    for c in reveal(s).chars().chain(['\0']) {
        if c == ' ' {
            spaces += 1;
            continue;
        }
        if spaces > 3 {
            out.push_str(&format!("<{spaces} spaces>"));
        } else {
            out.extend(std::iter::repeat_n(' ', spaces));
        }
        spaces = 0;
        match c {
            '\0' => {}
            c if c.is_whitespace() => out.push_str(&format!("<U+{:04X}>", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

/// The widest line shown, so that a terminal of ordinary width never has to wrap one.
const WIDTH: usize = 76;

/// Shows text from outside with a mark before every line, so that it cannot pass itself off as ours.
/// Long lines are broken here, because a line that the terminal breaks would go on without the mark.
/// Only whole lines come out: the person may be typing, so where the cursor is cannot be known, and
/// half a line could be continued anywhere.
pub struct Quote {
    mark: &'static str,
    line: String,
    columns: usize,
}

impl Quote {
    pub fn new(mark: &'static str) -> Self {
        Self { mark, line: String::new(), columns: 0 }
    }

    /// Takes the next part and returns the lines that are now complete.
    pub fn add(&mut self, s: &str) -> String {
        let mut out = String::new();
        for c in reveal(s).chars() {
            // Tabs vary in width, and characters outside plain English can be two columns wide.
            let wide = match c {
                '\n' => {
                    self.finish(&mut out);
                    continue;
                }
                '\t' => 4,
                c if c.is_ascii() => 1,
                _ => 2,
            };
            if self.mark.len() + self.columns + wide > WIDTH {
                self.finish(&mut out);
            }
            self.columns += wide;
            if c == '\t' {
                self.line.push_str("    ");
            } else {
                self.line.push(c);
            }
        }
        out
    }

    /// The last line, if it is not finished yet.
    pub fn end(&mut self) -> String {
        let mut out = String::new();
        if !self.line.is_empty() {
            self.finish(&mut out);
        }
        out
    }

    fn finish(&mut self, out: &mut String) {
        out.push_str(self.mark);
        out.push_str(&self.line);
        out.push('\n');
        self.line.clear();
        self.columns = 0;
    }
}

/// A whole text with a mark before every line.
pub fn block(mark: &'static str, s: &str) -> String {
    let mut q = Quote::new(mark);
    let mut out = q.add(s);
    out.push_str(&q.end());
    out
}

/// The start of a long text, saying how much is left out.
pub fn short(s: &str, most: usize) -> String {
    match s.char_indices().nth(most) {
        Some((at, _)) => format!("{} <{} more characters>", &s[..at], s[at..].chars().count()),
        None => s.to_string(),
    }
}

pub fn path(p: &std::path::Path) -> String {
    line(&p.to_string_lossy())
}
