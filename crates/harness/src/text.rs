//! Text that came from a model or a file, made safe to show.

/// Characters that change how text looks without being seen: controls, direction overrides,
/// zero-width characters and similar. A command can use them to look like a different command.
pub fn is_hidden(c: char) -> bool {
    let n = c as u32;
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(n,
            0xAD | 0x34F | 0x61C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F
            | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0x3164
            | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB | 0xE0000..=0xE0FFF)
}

/// Replace every hidden character with a visible code such as `<U+202E>`.
pub fn reveal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if is_hidden(c) {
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
        if c != '\n' && c != '\t' && c.is_whitespace() {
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
            '\n' | '\t' => out.push_str(&format!("<U+{:04X}>", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

/// Claude's own words, with a mark before every line that nothing else on the screen has, so that a
/// reply cannot pass itself off as a card. `fresh` says whether the next character starts a line.
pub fn quote(s: &str, fresh: &mut bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if std::mem::replace(fresh, c == '\n') {
            out.push_str("| ");
        }
        out.push(c);
    }
    out
}

pub fn path(p: &std::path::Path) -> String {
    line(&p.to_string_lossy())
}
