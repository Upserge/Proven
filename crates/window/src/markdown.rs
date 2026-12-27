//! Splits a reply into the parts that are drawn differently. Bold, links and lists inside a part are
//! left to the toolkit.

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// Inline Markdown.
    Text(String),
    /// 1 is the largest.
    Heading(u8, String),
    Quote(String),
    /// Shown exactly as written. Tables come here too, because their columns are lined up with spaces.
    Code {
        language: String,
        text: String,
    },
}

/// The fence that opens or closes a code block: which character, how many, and what follows.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let t = line.trim_start();
    let c = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.chars().take_while(|x| *x == c).count();
    let rest = t[n..].trim();
    (n >= 3 && line.len() - t.len() < 8 && !(c == '`' && rest.contains('`'))).then_some((c, n, rest))
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let n = line.bytes().take_while(|b| *b == b'#').count();
    let rest = line.get(n..)?;
    ((1..=6).contains(&n) && rest.starts_with(' '))
        .then(|| (n as u8, rest.trim().trim_end_matches('#').trim_end()))
}

fn rule(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3 && ["-", "*", "_"].iter().any(|c| t.replace(c, "").is_empty())
}

/// A reply that is still being written is fine: a code block without an end runs to the end.
pub fn blocks(s: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut text = String::new();
    let mut lines = s.lines().peekable();
    let flush = |text: &mut String, out: &mut Vec<Block>| {
        let t = text.trim_matches('\n');
        if !t.trim().is_empty() {
            out.push(Block::Text(t.to_owned()));
        }
        text.clear();
    };
    while let Some(line) = lines.next() {
        if let Some((c, n, language)) = fence(line) {
            flush(&mut text, &mut out);
            let indent = line.len() - line.trim_start().len();
            let mut code = Vec::new();
            for l in lines.by_ref() {
                if fence(l).is_some_and(|(c2, n2, rest)| c2 == c && n2 >= n && rest.is_empty()) {
                    break;
                }
                code.push(&l[spaces(l).min(indent)..]);
            }
            let language = language.split_whitespace().next().unwrap_or_default().to_owned();
            out.push(Block::Code { language, text: code.join("\n") });
        } else if let Some((n, h)) = heading(line) {
            flush(&mut text, &mut out);
            out.push(Block::Heading(n, h.to_owned()));
        } else if rule(line) {
            flush(&mut text, &mut out);
        } else if line.trim_start().starts_with('|') {
            flush(&mut text, &mut out);
            let mut rows = vec![line];
            while let Some(l) = lines.next_if(|l| l.trim_start().starts_with('|')) {
                rows.push(l);
            }
            out.push(Block::Code { language: String::new(), text: table(&rows) });
        } else if let Some(q) = line.strip_prefix('>') {
            flush(&mut text, &mut out);
            let mut quote = vec![q.trim_start()];
            while let Some(l) = lines.next_if(|l| l.starts_with('>')) {
                quote.push(l[1..].trim_start());
            }
            out.push(Block::Quote(quote.join("\n")));
        } else {
            // An empty line starts a new part, which gives it room on the screen. In a list it is left out:
            // in a new part the numbers would start again, and with it the toolkit draws each number on a
            // line of its own.
            if line.trim().is_empty() {
                while lines.next_if(|l| l.trim().is_empty()).is_some() {}
                // Four spaces more than the text of the item make it code, shown exactly as written.
                let code = text.lines().rev().find(|l| item(l)).map(|l| inside(l) + 4);
                let is_code = |l: &str| code.is_some_and(|n| spaces(l) >= n && !l.trim().is_empty());
                if let (Some(n), true) = (code, lines.peek().is_some_and(|l| is_code(l))) {
                    flush(&mut text, &mut out);
                    let mut code = Vec::new();
                    while let Some(l) = lines.next_if(|l| is_code(l) || l.trim().is_empty()) {
                        code.push(l.get(n..).unwrap_or_default());
                    }
                    let text = code.join("\n").trim_end().to_owned();
                    out.push(Block::Code { language: String::new(), text });
                    continue;
                }
                if !(text.lines().any(item) && lines.peek().is_some_and(|l| l.starts_with("  ") || item(l))) {
                    flush(&mut text, &mut out);
                }
            } else {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    flush(&mut text, &mut out);
    out
}

/// Does this line begin with a bullet or a number?
fn item(line: &str) -> bool {
    let t = line.trim_start();
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    ["- ", "* ", "+ "].iter().any(|m| t.starts_with(m))
        || (digits > 0 && [". ", ") "].iter().any(|m| t[digits..].starts_with(m)))
}

fn spaces(line: &str) -> usize {
    line.bytes().take_while(|b| *b == b' ').count()
}

/// Where the text of a list item begins.
fn inside(line: &str) -> usize {
    let marker = line.trim_start().bytes().take_while(|b| *b != b' ').count();
    spaces(line) + marker + 1
}

/// Lines up the columns of a table.
fn table(rows: &[&str]) -> String {
    let cells: Vec<Vec<&str>> = rows
        .iter()
        .map(|r| r.trim().trim_start_matches('|').trim_end_matches('|').split('|').map(str::trim).collect())
        .filter(|r: &Vec<&str>| !r.iter().all(|c| !c.is_empty() && c.trim_matches([':', '-']).is_empty()))
        .collect();
    let columns = cells.iter().map(Vec::len).max().unwrap_or(0);
    let wide = |c: &str| c.chars().count();
    let widths: Vec<_> = (0..columns)
        .map(|i| cells.iter().filter_map(|r| r.get(i)).map(|c| wide(c)).max().unwrap_or(0))
        .collect();
    let line = |r: &Vec<&str>| {
        let padded = r.iter().zip(&widths).map(|(c, w)| format!("{c}{}", " ".repeat(w - wide(c))));
        padded.collect::<Vec<_>>().join("   ").trim_end().to_owned()
    };
    cells.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Is this an address that may be opened in the browser when the person asks for it?
pub fn web(link: &str) -> bool {
    let l = link.to_ascii_lowercase();
    (l.starts_with("https://") || l.starts_with("http://"))
        && link.len() <= 2000
        && link
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'<' | b'>' | b'\\' | b'^' | b'`'))
}
