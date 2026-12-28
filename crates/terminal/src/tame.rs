//! Limits what a program can ask the screen to do at once. The screen does a thing as often as it is told to,
//! even if that is 65,535 times for eight bytes, so a file made for it could keep it busy for minutes.

/// Longer orders than this are left out, and longer texts for the title and the like are cut off.
const LONG: usize = 256;
const TEXT: usize = 4 << 10;

#[derive(Default)]
enum At {
    #[default]
    Ground,
    /// After ESC, maybe with more that belongs to it.
    Escape,
    /// In an order that began with ESC [.
    Order,
    /// In a text that is not shown, which ends with ESC \, and maybe with a bell.
    Text { long: usize, bell: bool },
}

#[derive(Default)]
pub struct Tame {
    at: At,
    /// What was given of an order so far. The screen only gets it whole.
    order: Vec<u8>,
    /// So many bytes of a character are still to come.
    rest: u8,
}

impl Tame {
    /// The screen has not been given a part of something, so that something else can be put in between.
    pub fn whole(&self) -> bool {
        self.rest == 0 && !matches!(self.at, At::Text { .. })
    }

    /// Gives what the screen is to be told. `most` is how often it can be of use to do a thing.
    pub fn pass(&mut self, bytes: &[u8], most: u16) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        for &b in bytes {
            if self.rest > 0 {
                self.rest = if matches!(b, 0x80..=0xbf) { self.rest - 1 } else { 0 };
            }
            // These end whatever has begun, everywhere.
            if matches!(b, 0x18 | 0x1a) {
                self.at = At::Ground;
                out.push(b);
                continue;
            }
            if b == 0x1b {
                self.at = At::Escape;
                self.order.clear();
                continue;
            }
            match &mut self.at {
                At::Ground => {
                    match b {
                        0xc2..=0xdf => self.rest = 1,
                        0xe0..=0xef => self.rest = 2,
                        0xf0..=0xf4 => self.rest = 3,
                        _ => {}
                    }
                    out.push(b);
                }
                // Done at once, and what comes after still belongs to the order.
                At::Escape | At::Order if b < 0x20 => out.push(b),
                // Means nothing there.
                At::Escape | At::Order if b >= 0x7f => {}
                At::Escape => match b {
                    b'[' if self.order.is_empty() => self.at = At::Order,
                    // More is to come.
                    0x20..=0x2f if self.order.len() < LONG => self.order.push(b),
                    0x20..=0x2f => {}
                    _ => {
                        out.push(0x1b);
                        out.extend(&self.order);
                        out.push(b);
                        self.at = match b {
                            b']' | b'P' | b'X' | b'^' | b'_' if self.order.is_empty() => {
                                At::Text { long: 0, bell: b == b']' }
                            }
                            _ => At::Ground,
                        };
                    }
                },
                At::Order => match b {
                    0x40.. => {
                        if self.order.len() <= LONG {
                            out.extend(b"\x1b[");
                            limit(&self.order, b, most, &mut out);
                            out.push(b);
                        }
                        self.at = At::Ground;
                    }
                    // One more than fits, so that it shows.
                    _ if self.order.len() <= LONG => self.order.push(b),
                    _ => {}
                },
                At::Text { long, bell } => {
                    if *bell && b == 7 {
                        out.push(b);
                        self.at = At::Ground;
                    } else if *long < TEXT {
                        *long += 1;
                        out.push(b);
                    }
                }
            }
        }
        out
    }
}

/// Every number of an order that does something so many times is made smaller, whatever is around it.
fn limit(order: &[u8], what: u8, most: u16, out: &mut Vec<u8>) {
    if !b"@ILMPSTXZ".contains(&what) {
        return out.extend(order);
    }
    for part in order.chunk_by(|a, b| a.is_ascii_digit() == b.is_ascii_digit()) {
        match std::str::from_utf8(part) {
            Ok(n) if part[0].is_ascii_digit() => {
                // It can have more digits than fit.
                let n = n.parse::<u16>().unwrap_or(most).min(most);
                out.extend(n.to_string().bytes());
            }
            _ => out.extend(part),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(s: &str) -> String {
        String::from_utf8(Tame::default().pass(s.as_bytes(), 90)).unwrap_or_default()
    }

    #[test]
    fn what_is_repeated_is_limited_and_all_else_stays() {
        for (given, passed) in [
            ("a\x1b[65535@b", "a\x1b[90@b"),
            ("\x1b[99999999999999999999999L\x1b[M\x1b[3T", "\x1b[90L\x1b[M\x1b[3T"),
            ("\x1b[38;2;200;201;202mé日", "\x1b[38;2;200;201;202mé日"),
            ("\x1b[?2004h\x1b[10;200H\x1b7\x1b(B", "\x1b[?2004h\x1b[10;200H\x1b7\x1b(B"),
            ("\x1b]0;title\x07x\x1b]2;t\x1b\\y", "\x1b]0;title\x07x\x1b]2;t\x1b\\y"),
            ("\x1b[65535:1@\x1b[1;65535:7L", "\x1b[90:1@\x1b[1;90:7L"),
            ("\x1b[655\x7f35@\x1b\x7f[65535@\x1b(\x7fB", "\x1b[90@\x1b[90@\x1b(B"),
            ("\x1b[65\u{e9}535@", "\x1b[90@"),
            ("\x1b[3\n1mx", "\n\x1b[31mx"),
            ("\x1b[3\x1b[4mx\x1b[5\x18y", "\x1b[4mx\x18y"),
        ] {
            assert_eq!(whole(given), passed, "{given:?}");
            // It can arrive in any pieces.
            let mut t = Tame::default();
            let pieces: Vec<u8> = given.bytes().flat_map(|b| t.pass(&[b], 90)).collect();
            assert_eq!(pieces, passed.as_bytes(), "{given:?}");
            assert!(t.whole());
        }
    }

    #[test]
    fn nothing_is_put_into_the_middle_of_something() {
        let mut t = Tame::default();
        for (given, whole) in [
            (&b"\xe6"[..], false),
            (b"\x97", false),
            (b"\xa5", true),
            (b"\x1b", true),
            (b"(", true),
            (b"B", true),
        ] {
            t.pass(given, 90);
            assert_eq!(t.whole(), whole, "{given:?}");
        }
        t.pass(b"\x1b]0;a", 90);
        assert!(!t.whole());
        t.pass(b"\x07\x1b[3", 90);
        assert!(t.whole());
    }

    #[test]
    fn what_never_ends_does_not_pile_up() {
        let mut t = Tame::default();
        assert_eq!(t.pass(format!("\x1b[{}mx", "1;".repeat(9999)).as_bytes(), 90), b"x");
        assert!(t.pass(format!("\x1b]0;{}", "a".repeat(99_999)).as_bytes(), 90).len() < 5000);
        assert!(t.pass(&[b'a'; 99_999], 90).is_empty() && !t.whole());
    }
}
