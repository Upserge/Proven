//! What keys send to a terminal.
use proven_window::keys::{self, colour, sends, Held};
use slint::platform::Key;

const NONE: Held = Held { shift: false, control: false, alt: false };
const CONTROL: Held = Held { control: true, ..NONE };
const ALT: Held = Held { alt: true, ..NONE };
const BOTH: Held = Held { control: true, ..ALT };

fn text(key: &str, held: Held) -> String {
    String::from_utf8_lossy(&sends(key, held, false)).into_owned()
}

#[test]
fn letters_and_control_letters() {
    assert_eq!(text("é", NONE), "é");
    assert_eq!(text("c", CONTROL), "\x03");
    assert_eq!(text("C", Held { shift: true, ..CONTROL }), "\x03");
    assert_eq!(text("b", ALT), "\x1bb");
    assert_eq!(text("\n", NONE), "\r");
    assert_eq!(text("\u{8}", NONE), "\x7f");
    // The right Alt key.
    for c in ["@", "\\", "[", "€", "{"] {
        assert_eq!(text(c, BOTH), c);
    }
    // Not yet a key.
    assert_eq!(text(&char::from(Key::Control).to_string(), CONTROL), "");
}

#[test]
fn keys_without_a_character() {
    let of = |k: Key, held| text(&char::from(k).to_string(), held);
    assert_eq!(of(Key::UpArrow, NONE), "\x1b[A");
    assert_eq!(sends("\u{F700}", NONE, true), b"\x1bOA");
    assert_eq!(of(Key::LeftArrow, CONTROL), "\x1b[1;5D");
    assert_eq!(of(Key::Home, NONE), "\x1b[H");
    assert_eq!(of(Key::Delete, NONE), "\x1b[3~");
    assert_eq!(of(Key::PageDown, NONE), "\x1b[6~");
    assert_eq!(of(Key::F1, NONE), "\x1bOP");
    assert_eq!(of(Key::F5, NONE), "\x1b[15~");
    assert_eq!(of(Key::F12, NONE), "\x1b[24~");
    assert_eq!(of(Key::Backtab, Held { shift: true, ..NONE }), "\x1b[Z");
    assert_eq!(char::from(Key::Insert), keys::INSERT);
    assert_eq!(char::from(Key::End), keys::END);
    assert_eq!(char::from(Key::PageUp), keys::PAGE_UP);
    assert_eq!(char::from(Key::Backspace), keys::BACK);
}

#[test]
fn colours_by_number() {
    assert_eq!(colour(16, true), (0, 0, 0));
    assert_eq!(colour(231, false), (255, 255, 255));
    assert_eq!(colour(255, false), (238, 238, 238));
    assert_ne!(colour(15, false), colour(15, true));
}

#[test]
fn option_on_a_mac_writes_and_moves_by_words() {
    let of = |key: &str, held| String::from_utf8_lossy(&keys::sends_on_mac(key, held, false)).into_owned();
    let (left, right) = (char::from(Key::LeftArrow).to_string(), char::from(Key::RightArrow).to_string());
    assert_eq!(of("@", ALT), "@");
    assert_eq!(of("å", Held { shift: true, ..ALT }), "å");
    assert_eq!(of(&left, ALT), "\x1bb");
    assert_eq!(of(&right, ALT), "\x1bf");
    assert_eq!(of("\u{8}", ALT), "\x1b\x7f", "deletes a word");
    // Everything else is as elsewhere.
    assert_eq!(of("c", CONTROL), "\x03");
    assert_eq!(of(&left, CONTROL), "\x1b[1;5D");
    assert_eq!(of("\n", NONE), "\r");
    assert_eq!(of("é", NONE), "é");
}
