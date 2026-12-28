//! What is on the screen, in pieces that can be drawn at once.
use vt100::{Color, Screen};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Paint {
    /// The usual colour of text, of text that matters less, and of what is behind it.
    Ink,
    Faint,
    Page,
    /// One of the 256 that every terminal has.
    Number(u8),
    Exactly(u8, u8, u8),
}

/// Characters next to each other that look the same.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub col: u16,
    pub cols: u16,
    pub text: String,
    pub ink: Paint,
    pub page: Paint,
    pub bold: bool,
    pub underline: bool,
}

fn paint(c: Color, usual: Paint) -> Paint {
    match c {
        Color::Default => usual,
        Color::Idx(n) => Paint::Number(n),
        Color::Rgb(r, g, b) => Paint::Exactly(r, g, b),
    }
}

pub fn rows(s: &Screen) -> Vec<Vec<Run>> {
    let (rows, cols) = s.size();
    (0..rows)
        .map(|row| {
            let mut runs: Vec<Run> = vec![];
            // A character that may not be as wide as the others does not move those after it.
            let mut alone = false;
            for col in 0..cols {
                let Some(c) = s.cell(row, col).filter(|c| !c.is_wide_continuation()) else { continue };
                let ink = if c.dim() { Paint::Faint } else { paint(c.fgcolor(), Paint::Ink) };
                let (mut ink, mut page) = (ink, paint(c.bgcolor(), Paint::Page));
                if c.inverse() {
                    (ink, page) = (page, ink);
                }
                let text = if c.has_contents() { c.contents() } else { " " };
                let odd = c.is_wide() || !text.is_ascii();
                let (bold, underline) = (c.bold(), c.underline());
                let new = Run {
                    col,
                    cols: 1 + u16::from(c.is_wide()),
                    text: text.to_owned(),
                    ink,
                    page,
                    bold,
                    underline,
                };
                match runs.last_mut().filter(|_| !alone && !odd) {
                    Some(r)
                        if (r.ink, r.page, r.bold, r.underline)
                            == (new.ink, new.page, new.bold, new.underline) =>
                    {
                        r.text.push_str(text);
                        r.cols += 1;
                    }
                    _ => runs.push(new),
                }
                alone = odd;
            }
            // Nothing is drawn for the empty end.
            if let Some(r) = runs.last_mut().filter(|r| r.page == Paint::Page && !r.underline) {
                let long = r.text.trim_end_matches(' ').len();
                r.cols = r.cols.saturating_sub((r.text.len() - long) as u16);
                r.text.truncate(long);
                if r.text.is_empty() {
                    runs.pop();
                }
            }
            runs
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(s: &str) -> Vec<Vec<Run>> {
        let mut p = vt100::Parser::new(2, 12, 0);
        p.process(s.as_bytes());
        rows(p.screen())
    }

    #[test]
    fn what_looks_the_same_is_one_piece() {
        let r = &shown("ab \x1b[1;32mcd\x1b[0m")[0];
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].text.as_str(), r[0].ink), ("ab ", Paint::Ink));
        assert_eq!((r[1].text.as_str(), r[1].col, r[1].ink, r[1].bold), ("cd", 3, Paint::Number(2), true));
        assert!(shown("")[1].is_empty());
    }

    #[test]
    fn wide_characters_do_not_move_the_others() {
        let r = &shown("a日b")[0];
        let at: Vec<_> = r.iter().map(|r| (r.col, r.cols, r.text.as_str())).collect();
        assert_eq!(at, [(0, 1, "a"), (1, 2, "日"), (3, 1, "b")]);
    }

    #[test]
    fn colours_change_places() {
        let r = &shown("\x1b[7mx\x1b[0m")[0];
        assert_eq!((r[0].ink, r[0].page), (Paint::Page, Paint::Ink));
    }
}
