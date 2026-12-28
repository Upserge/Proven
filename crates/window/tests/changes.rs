//! What the page with changes shows.
#![allow(clippy::unwrap_used)]
use proven_window::changes::{files, lines, place, Change, Line, Sign};
use proven_window::model::Item;

fn item(change: &str) -> Item {
    let (call, tool, details) = (String::new(), "Edit".to_owned(), String::new());
    Item::Tool { call, tool, details, allowed: None, done: None, change: Change::read(change), open: false }
}

#[test]
fn every_line_has_its_numbers() {
    let c =
        Change::read("+2 -1 /a b/c.rs\n@@ -9,3 +8,4 @@\n x\n-y\n+-z\n+\n w\n\\ No newline at end of file")
            .unwrap();
    assert_eq!((c.file.as_str(), c.added, c.removed), ("/a b/c.rs", 2, 1));
    let line = |sign, old, new, text: &str| Line { sign, old, new, text: text.into() };
    let all = [
        line(Sign::About, 0, 0, "Line 8"),
        line(Sign::Same, 9, 8, "x"),
        line(Sign::Removed, 10, 0, "y"),
        line(Sign::Added, 0, 9, "-z"),
        line(Sign::Added, 0, 10, ""),
        line(Sign::Same, 11, 11, "w"),
        line(Sign::About, 0, 0, "No newline at end of file"),
    ];
    assert_eq!(c.lines(), all);
    let unknown = Change::read("+1 -1 /a\n@@ -0,0 +0,0 @@\n\\ Somewhere\n-x\n+y").unwrap();
    let all =
        [line(Sign::About, 0, 0, "Somewhere"), line(Sign::Removed, 0, 0, "x"), line(Sign::Added, 0, 0, "y")];
    assert_eq!(unknown.lines(), all);
    for odd in ["", "+x -1 /a", "+1 /a", "3 -1 /a", "+1 -1"] {
        assert_eq!(Change::read(odd), None);
    }
}

#[test]
fn the_changes_of_a_file_are_together() {
    let items = [
        item("+1 -0 /w/a\n@@ -0,0 +1,1 @@\n+one"),
        Item::Said("hello".into()),
        item("+2 -3 /w/b"),
        item("+4 -1 /w/a\n@@ -1,1 +1,1 @@\n-one"),
    ];
    let all = files(&items);
    assert_eq!(all.iter().map(|f| f.file.as_str()).collect::<Vec<_>>(), ["/w/a", "/w/b"]);
    assert_eq!((all[0].added, all[0].removed, all[0].changes), (5, 1, 2));
    let text: Vec<_> = lines(&items, "/w/a").into_iter().map(|l| l.text).collect();
    assert_eq!(
        text,
        ["Change 1 of 2", "Start of the file", "one", "Change 2 of 2", "Start of the file", "one"]
    );
}

#[test]
fn a_file_is_shown_from_the_folder_of_the_chat() {
    let at = |file: &str, folder: &str| {
        let (name, place) = place(file, folder);
        format!("{name}|{place}")
    };
    assert_eq!(at("/w/app/src/a.rs", "/w/app"), "a.rs|src");
    assert_eq!(at("/w/app/a.rs", "/w/app/"), "a.rs|");
    assert_eq!(at("/w/apple/a.rs", "/w/app"), "a.rs|/w/apple");
    assert_eq!(at(r"C:\w\src\x\a.rs", r"C:\w"), r"a.rs|src\x");
    assert_eq!(at("/w/a.rs", ""), "a.rs|/w", "without a folder it stays whole");
}
