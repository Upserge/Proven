//! A terminal: the person's own shell in a folder, and what is on its screen. Claude has no part in it.
mod pty;
mod tame;
mod view;
pub use view::{Paint, Run};

use std::io::{self, Read, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tame::Tame;
use vt100::Screen;

/// How many lines can be scrolled back to.
const KEPT: usize = 5000;

type Parser = vt100::Parser<Answers>;

/// Answers what programs ask the terminal itself. Everything else they ask for beyond the screen, such as
/// the clipboard, is ignored.
struct Answers(Sender<Vec<u8>>);

impl vt100::Callbacks for Answers {
    fn unhandled_csi(&mut self, s: &mut Screen, i: Option<u8>, _: Option<u8>, p: &[&[u16]], c: char) {
        let answer = match (i, c, p.first().and_then(|p| p.first()).copied().unwrap_or(0)) {
            (None, 'n', 5) => "\x1b[0n".to_owned(),
            (None, 'n', 6) => {
                let (row, col) = s.cursor_position();
                format!("\x1b[{};{}R", row + 1, col + 1)
            }
            // What kind of terminal this is. Windows waits for this before it shows anything.
            (None, 'c', 0) => "\x1b[?62;22c".to_owned(),
            _ => return,
        };
        let _ = self.0.send(answer.into_bytes());
    }
}

/// What the program said, and what is shown of it.
struct Shown {
    parser: Parser,
    tame: Tame,
    typed: Sender<Vec<u8>>,
    /// The size it gets when what has begun is complete.
    later: Option<(u16, u16)>,
}

impl Shown {
    fn new(size: (u16, u16), typed: Sender<Vec<u8>>) -> Self {
        let parser = vt100::Parser::new_with_callbacks(size.0, size.1, KEPT, Answers(typed.clone()));
        Self { parser, tame: Tame::default(), typed, later: None }
    }

    /// Does something that a mistake in the library must not end the terminal for. It begins with an empty
    /// screen then.
    fn safely<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        let size = self.parser.screen().size();
        match catch_unwind(AssertUnwindSafe(|| f(self))) {
            Ok(r) => Some(r),
            Err(_) => {
                *self = Self::new(size, self.typed.clone());
                None
            }
        }
    }

    fn hear(&mut self, bytes: &[u8]) {
        self.safely(|s| {
            let (rows, cols) = s.parser.screen().size();
            let bytes = s.tame.pass(bytes, rows.max(cols));
            s.parser.process(&bytes);
        });
        if self.tame.whole() {
            if let Some(size) = self.later.take() {
                self.resize(size);
            }
        }
    }

    fn resize(&mut self, (rows, cols): (u16, u16)) {
        // Otherwise what is said here would end up within something else.
        if !self.tame.whole() {
            self.later = Some((rows, cols));
            return;
        }
        self.safely(|s| {
            let back = s.parser.screen().scrollback();
            // The rows that change, and not those that are looked at.
            s.parser.screen_mut().set_scrollback(0);
            let mut over = 0;
            if s.parser.screen().alternate_screen() {
                // The usual screen waits behind the one of a program, and changes too. This goes there and back,
                // and changes nothing else.
                s.parser.process(b"\x1b[?47l");
                if s.make_room(rows, cols, true) > 0 {
                    // The program goes back to where it noted, and that has moved.
                    s.parser.process(b"\x1b[m\x1b7");
                }
                s.parser.process(b"\x1b[?47h");
                s.make_room(rows, cols, false);
            } else {
                over = s.make_room(rows, cols, true);
            }
            let screen = s.parser.screen_mut();
            screen.set_size(rows, cols);
            if back > 0 {
                screen.set_scrollback(back + usize::from(over));
            }
        });
        if self.parser.screen().size() != (rows, cols) {
            *self = Self::new((rows, cols), self.typed.clone());
        }
    }

    /// Before the screen gets this size. Returns how many rows went up, out of the screen.
    fn make_room(&mut self, rows: u16, cols: u16, keep: bool) -> u16 {
        let screen = self.parser.screen();
        let ((old, _), (row, col)) = (screen.size(), screen.cursor_position());
        // The screen loses its last rows, so the ones above make way for the row with the cursor.
        let over = if keep && rows < old { (row + 1).saturating_sub(rows) } else { 0 };
        if over > 0 {
            self.parser.process(format!("\x1b[r\x1b[{over}S").as_bytes());
        }
        // Half a wide character is more than the screen can take.
        let cut: String = (0..old)
            .filter(|r| self.parser.screen().cell(*r, cols - 1).is_some_and(vt100::Cell::is_wide))
            .map(|r| format!("\x1b[{};{cols}H\x1b[X", r + 1))
            .collect();
        if over > 0 || !cut.is_empty() {
            self.parser.process(format!("{cut}\x1b[{};{}H", row - over + 1, col + 1).as_bytes());
        }
        over
    }
}

pub struct Terminal {
    shown: Arc<Shared>,
    typed: Sender<Vec<u8>>,
    shell: Arc<pty::Shell>,
    ended: Arc<AtomicBool>,
}

struct Shared {
    shown: Mutex<Shown>,
    /// The window waits for it, and goes first.
    wanted: AtomicUsize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Shown> {
        self.shown.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn soon(&self) -> MutexGuard<'_, Shown> {
        self.wanted.fetch_add(1, Ordering::AcqRel);
        let shown = self.lock();
        self.wanted.fetch_sub(1, Ordering::AcqRel);
        shown
    }
}

impl Terminal {
    /// Starts the person's shell in this folder. `tell` is called, from another thread, whenever there is
    /// something new to show.
    pub fn open(
        folder: &Path,
        size: (u16, u16),
        tell: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let size = fit(size);
        let pty::Pty { mut output, mut input, shell } = pty::open(folder, size)?;
        let shell = Arc::new(shell);
        let tell = Arc::new(tell);
        let (typed, keys) = channel::<Vec<u8>>();
        let shown = Mutex::new(Shown::new(size, typed.clone()));
        let shown = Arc::new(Shared { shown, wanted: AtomicUsize::new(0) });
        let ended = Arc::new(AtomicBool::new(false));

        // A program that does not read what is typed must not stop the window.
        std::thread::spawn(move || {
            for k in keys {
                if input.write_all(&k).is_err() {
                    return;
                }
            }
        });
        let (s, t) = (Arc::clone(&shown), Arc::clone(&tell));
        std::thread::spawn(move || {
            let mut some = vec![0; 16 << 10];
            loop {
                match output.read(&mut some) {
                    Ok(0) => return,
                    // In small pieces, so that nobody waits for long.
                    Ok(n) => some[..n].chunks(1 << 10).for_each(|piece| {
                        while s.wanted.load(Ordering::Acquire) > 0 {
                            std::thread::yield_now();
                        }
                        s.lock().hear(piece);
                    }),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => return,
                }
                t();
            }
        });
        let (s, e) = (Arc::clone(&shell), Arc::clone(&ended));
        std::thread::spawn(move || {
            s.wait();
            e.store(true, Ordering::Release);
            tell();
        });
        Ok(Self { shown, typed, shell, ended })
    }

    /// The shell is gone. What it showed stays.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    pub fn write(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.with(|s| s.set_scrollback(0));
            let _ = self.typed.send(bytes);
        }
    }

    /// Puts in a text as if it was typed, but so that a program that knows how can tell the difference. Others
    /// would run every line of it at once. Then nothing is put in unless `sure`, and the number of lines is
    /// returned.
    pub fn paste(&self, text: &str, sure: bool) -> Option<usize> {
        // What is no text could end the marks around it, stop a program, or pass for something typed.
        let text: String = text
            .replace("\r\n", "\r")
            .chars()
            .map(|c| if c == '\n' { '\r' } else { c })
            .filter(|c| matches!(c, '\r' | '\t') || !c.is_control())
            .collect();
        if self.with(|s| s.bracketed_paste()) {
            self.write(format!("\x1b[200~{text}\x1b[201~").into_bytes());
            return None;
        }
        // The last line is run by the person.
        let text = text.trim_end_matches('\r');
        let lines = text.split('\r').count();
        if lines > 1 && !sure {
            return Some(lines);
        }
        self.write(text.as_bytes().to_vec());
        None
    }

    pub fn resize(&self, size: (u16, u16)) {
        let mut size = fit(size);
        let old = {
            let shown = self.shown.soon();
            // It can still be waiting to get it.
            shown.later.unwrap_or_else(|| shown.parser.screen().size())
        };
        if self.ended() {
            // Nobody writes the ends of the lines again.
            size.1 = size.1.max(old.1);
        }
        if old != size {
            self.shown.soon().resize(size);
            self.shell.resize(size);
        }
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut Screen) -> R) -> R {
        f(self.shown.soon().parser.screen_mut())
    }

    /// The text from a row and column to another, that one not included.
    pub fn between(&self, from: (u16, u16), to: (u16, u16)) -> String {
        self.with(|s| {
            let (rows, cols) = s.size();
            let within = |(row, col): (u16, u16)| (row.min(rows - 1), col.min(cols));
            let (from, to) = (within(from), within(to));
            s.contents_between(from.0, from.1, to.0, to.1)
        })
    }

    /// Goes back by this many lines, or forward if it is below zero.
    pub fn scroll(&self, by: i32) {
        self.with(|s| {
            let at = i64::try_from(s.scrollback()).unwrap_or(0) + i64::from(by);
            s.set_scrollback(usize::try_from(at).unwrap_or(0));
        });
    }

    pub fn rows(&self) -> Vec<Vec<Run>> {
        self.with(|s| view::rows(s))
    }

    /// Where the cursor is, by row and column, if it is shown.
    pub fn cursor(&self) -> Option<(u16, u16)> {
        self.with(|s| (!s.hide_cursor() && s.scrollback() == 0).then(|| s.cursor_position()))
            .filter(|_| !self.ended())
    }
}

/// A terminal of no size makes programs fail.
fn fit((rows, cols): (u16, u16)) -> (u16, u16) {
    (rows.clamp(2, 1000), cols.clamp(10, 1000))
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.shell.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(size: (u16, u16)) -> Shown {
        Shown::new(size, channel().0)
    }

    #[test]
    fn a_wide_character_that_is_cut_off_does_no_harm() {
        let mut s = shown((4, 20));
        s.hear("123456789日本\r\nmore".as_bytes());
        s.resize((4, 10));
        assert_eq!(s.parser.screen().contents(), "123456789\nmore");
        assert_eq!(s.parser.screen().cursor_position(), (1, 4));
        s.hear("\x1b[1;10H\x1b[K\x1b[1;10Hx".as_bytes());
        assert_eq!(s.parser.screen().contents(), "123456789x\nmore");
    }

    #[test]
    fn a_lower_screen_keeps_the_newest_lines() {
        let mut s = shown((6, 20));
        s.hear(b"1\r\n2\r\n3\r\n4\r\n5\r\nprompt");
        s.resize((3, 20));
        assert_eq!(s.parser.screen().contents(), "4\n5\nprompt");
        assert_eq!(s.parser.screen().cursor_position(), (2, 6));
        s.parser.screen_mut().set_scrollback(3);
        assert_eq!(s.parser.screen().contents(), "1\n2\n3");
    }

    #[test]
    fn a_program_with_the_whole_screen_gives_back_the_lines_before_it() {
        for go in ["1049", "47"] {
            let mut s = shown((6, 20));
            s.hear("1\r\n2\r\n3\r\n12345678日\r\n5\r\nprompt".as_bytes());
            s.hear(format!("\x1b[?{go}h\x1b[H12345678日").as_bytes());
            s.resize((3, 9));
            assert!(s.parser.screen().alternate_screen());
            assert_eq!(s.parser.screen().contents().trim_end(), "12345678");
            s.hear(format!("\x1b[?{go}l").as_bytes());
            assert_eq!(s.parser.screen().contents(), "12345678\n5\nprompt");
            assert_eq!(s.parser.screen().cursor_position(), (2, 6));
            s.hear(b"\x1b[1;9H\x1b[K");
            s.parser.screen_mut().set_scrollback(3);
            assert_eq!(s.parser.screen().contents(), "1\n2\n3");
        }
    }

    #[test]
    fn it_can_get_another_size_while_older_lines_are_looked_at() {
        let mut s = shown((3, 20));
        s.hear("日本\r\n2\r\n3\r\n12345678日\r\n5\r\nprompt".as_bytes());
        s.parser.screen_mut().set_scrollback(3);
        s.resize((3, 9));
        assert_eq!(s.parser.screen().contents(), "日本\n2\n3");
        s.hear(b"\x1b[1;9H\x1b[K");
        s.parser.screen_mut().set_scrollback(0);
        assert_eq!(s.parser.screen().contents(), "12345678\n5\nprompt");
    }

    #[test]
    fn another_size_waits_for_what_has_begun() {
        let mut s = shown((3, 20));
        let word = "日".as_bytes();
        s.hear(&word[..2]);
        s.resize((2, 10));
        s.hear(&word[2..]);
        assert_eq!((s.parser.screen().contents(), s.parser.screen().size()), ("日".into(), (2, 10)));
    }

    #[test]
    fn a_mistake_in_the_library_leaves_an_empty_screen_that_works() {
        let mut s = shown((4, 20));
        s.hear(b"before");
        s.safely(|_| std::panic::resume_unwind(Box::new(())));
        s.hear(b"after");
        assert_eq!(s.parser.screen().contents(), "after");
    }

    #[test]
    fn output_made_to_keep_the_screen_busy_does_not() {
        let mut s = shown((40, 100));
        let begun = std::time::Instant::now();
        for c in ['@', 'L', 'M', 'P', 'S', 'T', 'X', 'I', 'Z'] {
            for form in ["\x1b[65535", "\x1b[65535:1", "\x1b[65535\x7f", "\x1b\x7f[65535"] {
                s.hear(format!("{form}{c}").repeat(100).as_bytes());
            }
        }
        assert!(begun.elapsed().as_secs() < 5, "{:?}", begun.elapsed());
    }
}
