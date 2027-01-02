//! Reads plainly written shell commands. Whoever uses this must treat everything else as unknown.

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    /// All of it was in quotes, so the shell does not replace a `*` or `~` in it.
    pub quoted: bool,
    /// The shell can put something else in its place, such as the names of files for a `*`. zsh also puts
    /// the path of a program for `=name`.
    pub open: bool,
}

/// One program in a command.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Part {
    /// The program and its arguments.
    pub words: Vec<Word>,
    /// The files that its output goes to.
    pub writes: Vec<Word>,
    /// It reads what the program before it says.
    pub piped: bool,
}

/// Splits a command into programs with their arguments. `None` if it uses anything but plain words,
/// quotes around whole words, and `;`, `|`, `&&` or a new line between programs. Whatever the two
/// shells could read in another way than this does is refused.
pub fn parts(command: &str, powershell: bool) -> Option<Vec<Part>> {
    let mut parts = vec![];
    let mut part = Part::default();
    let mut word = String::new();
    // The next word is a file to write to, not an argument.
    let mut to_file = false;
    let add = |bare: String, inside: Option<&str>, to_file: &mut bool, part: &mut Part| {
        let open = bare.starts_with('=') || bare.contains(['*', '?', '[']);
        let quoted = inside.is_some() && bare.is_empty();
        let word = Word { text: bare + inside.unwrap_or_default(), quoted, open };
        if std::mem::take(to_file) {
            part.writes.push(word);
        } else {
            part.words.push(word);
        }
    };
    let mut rest = command;
    while let Some(c) = rest.chars().next() {
        // Where errors go.
        if word.is_empty() {
            let shown = ["2>&1", "2>/dev/null", "2>$null"].iter().find_map(|s| rest.strip_prefix(s));
            if let Some(after) = shown.filter(|after| ends_word(after)) {
                rest = after;
                continue;
            }
        }
        rest = &rest[c.len_utf8()..];
        match c {
            // Without a backslash or `$` in Bash, or a backtick or `$` in PowerShell, nothing in quotes
            // is special. PowerShell also takes curly quotes as quotes.
            '\'' | '"' if word.is_empty() || word.ends_with('=') => {
                let (inside, after) = rest.split_once(c)?;
                let joins = !powershell && (inside.contains("\\\n") || inside.contains("\\\\"));
                let special = c == '"' && (inside.contains(['$', '`']) || inside.ends_with('\\') || joins);
                // Its older versions also pass on quotes inside quotes wrongly.
                let curly =
                    powershell && inside.contains(|c| c == '"' || ('\u{2018}'..='\u{201F}').contains(&c));
                // Those also let a last backslash escape the quote that they add themselves.
                let open = powershell && inside.ends_with('\\') && inside.contains(char::is_whitespace);
                if special || curly || open || !ends_word(after) {
                    return None;
                }
                add(std::mem::take(&mut word), Some(inside), &mut to_file, &mut part);
                rest = after;
            }
            ' ' | '\t' | ';' | '|' | '\n' | '&' => {
                if !word.is_empty() {
                    add(std::mem::take(&mut word), None, &mut to_file, &mut part);
                }
                if c == '&' {
                    rest = rest.strip_prefix('&')?;
                }
                if !matches!(c, ' ' | '\t') {
                    if to_file {
                        return None;
                    }
                    let empty = part.words.is_empty() && part.writes.is_empty();
                    let piped = c == '|' || (empty && part.piped);
                    parts.push(std::mem::replace(&mut part, Part { piped, ..Part::default() }));
                }
            }
            // Writing to a file.
            '>' if word.is_empty() && !to_file => {
                rest = rest.strip_prefix('>').unwrap_or(rest);
                to_file = true;
            }
            '\\' if powershell => word.push(c),
            // `~+` is the current folder, and `~name` someone's home. Later in a word, as in `HEAD~1`, it
            // is an ordinary character.
            '~' if word.is_empty() && !rest.starts_with('/') && !ends_word(rest) => return None,
            c if c.is_ascii_alphanumeric() || "-_./=,:+*?~[]".contains(c) => word.push(c),
            _ => return None,
        }
    }
    if !word.is_empty() {
        add(word, None, &mut to_file, &mut part);
    }
    if to_file {
        return None;
    }
    parts.push(part);
    parts.retain(|p| !p.words.is_empty() || !p.writes.is_empty());
    Some(parts)
}

fn ends_word(rest: &str) -> bool {
    rest.chars().next().is_none_or(|c| matches!(c, ' ' | '\t' | ';' | '|' | '\n' | '&'))
}
