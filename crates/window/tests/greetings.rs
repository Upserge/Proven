//! What the page of a new chat says.
use proven_window::greetings::{next, ALL};
use std::collections::BTreeSet;

#[test]
fn the_greetings_are_all_different_and_short() {
    assert_eq!(ALL.iter().collect::<BTreeSet<_>>().len(), ALL.len());
    for g in ALL {
        assert!(g.is_ascii() && g.len() <= 40 && !g.contains("..."), "{g}");
    }
}

#[test]
fn a_greeting_never_comes_twice_in_a_row() {
    let mut last = "";
    let mut seen = BTreeSet::new();
    for _ in 0..2000 {
        let now = next(last);
        assert_ne!(now, last);
        seen.insert(now);
        last = now;
    }
    assert!(seen.len() > ALL.len() / 2, "only {} of them came", seen.len());
}
