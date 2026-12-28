//! Limits what a program can ask the screen to do at once. The screen does a thing as often as it is told to,
//! even if that is 65,535 times for eight bytes, so a file made for it could keep it busy for minutes.

/// Longer orders than this are left out, and longer texts for the title and the like are cut off.
const LONG: usize = 256;
const TEXT: usize = 4 << 10;

#[derive(Default)]
enum At {
    #[default]
    Ground,
    /// After ESC.
    Escape,
    /// In an order that began with ESC [.
    Order,
    /// In a text that is not shown, which ends with ESC \, and maybe with a bell.
    Text { long: usize, bell: bool },
}

#[derive(Default)]
pub struct Tame {
    at: At,
    order: Vec<u8>,
}

impl Tame {
    /// Nothing has begun that is not complete yet.
    pub fn ground(&self) -> bool {
        matches!(self.at, At::Ground)
    }

    /// Gives what the screen is to be told. `most` is how often it can be of use to do a thing.
    pub fn pass(&mut self, bytes: &[u8], most: u16) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        for &b in bytes {
            // These end whatever has begun, everywhere.
            if matches!(b, 0x18 | 0x1a) {
                self.at = At::Ground;
                out.push(b);
                continue;
            }
            if b == 0x1b {
                self.at = At::Escape;
                continue;
            }
            match &mut self.at {
                At::Ground => out.push(b),
                At::Escape => match b {
                    b'[' => {
                        self.order.clear();
                        self.at = At::Order;
                    }
                    // Done at once, and what comes after still belongs to it.
                    0..=0x1f => out.push(b),
                    _ => {
                        out.extend([0x1b, b]);
                        self.at = match b {
                            b']' | b'P' | b'X' | b'^' | b'_' => At::Text { long: 0, bell: b == b']' },
                            _ => At::Ground,
                        };
                    }
                },
                At::Order => match b {
                    0..=0x1f => out.push(b),
                    0x40..=0x7e => {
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

/// The numbers of an order. Those of the ones that do something so many times are made smaller.
fn limit(order: &[u8], what: u8, most: u16, out: &mut Vec<u8>) {
    if !b"@ILMPSTXZ".contains(&what) || !order.iter().all(|b| b.is_ascii_digit() || *b == b';') {
        return out.extend(order);
    }
    for (i, n) in order.split(|b| *b == b';').enumerate() {
        if i > 0 {
            out.push(b';');
        }
        let n = std::str::from_utf8(n).unwrap_or_default();
        match n.parse::<u64>() {
            Ok(n) => out.extend(n.min(most.into()).to_string().bytes()),
            // More digits than fit, or none.
            Err(_) if !n.is_empty() => out.extend(most.to_string().bytes()),
            Err(_) => {}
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
            ("\x1b[3\n1mx", "\n\x1b[31mx"),
            ("\x1b[3\x1b[4mx\x1b[5\x18y", "\x1b[4mx\x18y"),
        ] {
            assert_eq!(whole(given), passed, "{given:?}");
            // It can arrive in any pieces.
            let mut t = Tame::default();
            let pieces: Vec<u8> = given.bytes().flat_map(|b| t.pass(&[b], 90)).collect();
            assert_eq!(pieces, passed.as_bytes(), "{given:?}");
            assert!(t.ground());
        }
    }

    #[test]
    fn what_never_ends_does_not_pile_up() {
        let mut t = Tame::default();
        assert_eq!(t.pass(format!("\x1b[{}mx", "1;".repeat(9999)).as_bytes(), 90), b"x");
        assert!(t.pass(format!("\x1b]0;{}", "a".repeat(99_999)).as_bytes(), 90).len() < 5000);
        assert!(t.pass(&[b'a'; 99_999], 90).is_empty() && !t.ground());
    }
}
