//! What a key sends to a terminal, and the colours that programs there ask for by number.

/// The keys that write nothing, by the character that Slint has for each.
pub const UP: char = '\u{F700}';
pub const DOWN: char = '\u{F701}';
pub const LEFT: char = '\u{F702}';
pub const RIGHT: char = '\u{F703}';
pub const F1: char = '\u{F704}';
pub const INSERT: char = '\u{F727}';
pub const HOME: char = '\u{F729}';
pub const END: char = '\u{F72B}';
pub const PAGE_UP: char = '\u{F72C}';
pub const PAGE_DOWN: char = '\u{F72D}';
pub const DELETE: char = '\u{7F}';
pub const BACK: char = '\u{8}';
pub const BACK_TAB: char = '\u{19}';

#[derive(Debug, Clone, Copy, Default)]
pub struct Held {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

/// What every terminal sends for this key. `keypad` is on when the program asked for the other arrows.
pub fn sends(text: &str, held: Held, keypad: bool) -> Vec<u8> {
    let Held { shift, control, alt } = held;
    let mut all = text.chars();
    let (Some(c), None) = (all.next(), all.next()) else { return text.as_bytes().to_vec() };
    let held = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(control);
    let letter = |l: char| match held {
        1 if keypad => format!("\x1bO{l}"),
        1 => format!("\x1b[{l}"),
        _ => format!("\x1b[1;{held}{l}"),
    };
    let number = |n: u8| if held == 1 { format!("\x1b[{n}~") } else { format!("\x1b[{n};{held}~") };
    let before = |s: &str| if alt { format!("\x1b{s}") } else { s.to_owned() };
    match c {
        UP => letter('A'),
        DOWN => letter('B'),
        RIGHT => letter('C'),
        LEFT => letter('D'),
        HOME => letter('H'),
        END => letter('F'),
        INSERT => number(2),
        DELETE => number(3),
        PAGE_UP => number(5),
        PAGE_DOWN => number(6),
        F1..='\u{F70F}' => {
            let n = u32::from(c) - u32::from(F1);
            match (n, held) {
                (0..=3, 1) => format!("\x1bO{}", ['P', 'Q', 'R', 'S'][n as usize]),
                (0..=3, _) => format!("\x1b[1;{held}{}", ['P', 'Q', 'R', 'S'][n as usize]),
                _ => number([15, 17, 18, 19, 20, 21, 23, 24][n as usize - 4]),
            }
        }
        BACK if control => before("\x08"),
        BACK => before("\x7f"),
        BACK_TAB => "\x1b[Z".to_owned(),
        '\n' | '\r' => before("\r"),
        '\t' | '\x1b' => before(&c.to_string()),
        // Keys that are only held, and others that no program knows.
        '\0'..='\x1f' | '\u{F700}'..='\u{F7FF}' => String::new(),
        _ if control => {
            let of = match c.to_ascii_lowercase() {
                l @ 'a'..='z' => Some(l as u8 & 0x1f),
                ' ' | '@' | '2' => Some(0),
                '[' | '3' => Some(0x1b),
                '\\' | '4' => Some(0x1c),
                ']' | '5' => Some(0x1d),
                '^' | '6' => Some(0x1e),
                '_' | '/' | '-' | '7' => Some(0x1f),
                _ => None,
            };
            match of {
                // The right Alt key on many keyboards counts as both, and writes characters such as "@".
                Some(_) | None if alt && !c.is_ascii_alphanumeric() => c.to_string(),
                Some(b) => before(&char::from(b).to_string()),
                None => c.to_string(),
            }
        }
        _ => before(&c.to_string()),
    }
    .into_bytes()
}

/// The same on a Mac. Option writes other characters there, and moves by words.
pub fn sends_on_mac(text: &str, held: Held, keypad: bool) -> Vec<u8> {
    match text.chars().next() {
        Some(LEFT) if held.alt && !held.control && !held.shift => b"\x1bb".to_vec(),
        Some(RIGHT) if held.alt && !held.control && !held.shift => b"\x1bf".to_vec(),
        Some(c)
            if held.alt && !held.control && !c.is_control() && !('\u{F700}'..='\u{F7FF}').contains(&c) =>
        {
            text.as_bytes().to_vec()
        }
        _ => sends(text, held, keypad),
    }
}

/// The first 16, which programs use for text. On a light page the usual ones could not be read.
const LIGHT: [u32; 16] = [
    0x1f1e1d, 0xa8261c, 0x2c7044, 0x8a5a00, 0x2459a8, 0x8a3f93, 0x0f6f7c, 0x69665d, 0x57544c, 0xb93a26,
    0x237a3b, 0x7d5600, 0x1f5fc4, 0x9a3aa6, 0x0b7285, 0x3a3835,
];
const DARK: [u32; 16] = [
    0x5c5a55, 0xf08a7c, 0x7cc98f, 0xe0b65c, 0x86b4f2, 0xd99ae0, 0x6fc7d1, 0xd6d3ca, 0x9a978d, 0xffa598,
    0x97dea8, 0xf2cd7d, 0xa3c8fa, 0xe8b4ee, 0x8fdce5, 0xffffff,
];

pub fn colour(n: u8, dark: bool) -> (u8, u8, u8) {
    match n {
        0..=15 => {
            let [_, r, g, b] = if dark { DARK } else { LIGHT }[usize::from(n)].to_be_bytes();
            (r, g, b)
        }
        // A cube with 6 steps for each colour, and then greys.
        16..=231 => {
            let step = |i: u8| if i == 0 { 0 } else { 55 + 40 * i };
            let n = n - 16;
            (step(n / 36), step(n / 6 % 6), step(n % 6))
        }
        _ => {
            let g = 8 + 10 * (n - 232);
            (g, g, g)
        }
    }
}
