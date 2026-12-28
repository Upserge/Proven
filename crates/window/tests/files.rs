//! Files that go with a message.
#![allow(clippy::unwrap_used)]
use proven_window::files::{asked, fitting, join, label, may_attach, names, put, split};

#[test]
fn what_is_joined_can_be_taken_apart() {
    let some = [r"C:\my files\a b.txt".to_owned(), "/x/ü.png".to_owned()];
    for words in ["", "look", "two\n\nparts", "@\"typed\" by hand"] {
        for n in 0..=2 {
            let text = join(words, &some[..n]);
            let (w, f) = split(&text);
            assert_eq!((w, f), (words, some[..n].iter().map(String::as_str).collect()), "{text:?}");
        }
    }
    assert_eq!(join("look", &some[..1]), "look\n\n@\"C:\\my files\\a b.txt\"");
    assert!(!may_attach("a\"b") && !may_attach("a\nb") && !may_attach("") && !may_attach(r"C:\C#\a.cs"));
}

#[test]
fn a_pasted_picture_is_not_shown_by_its_number() {
    assert_eq!(label("/h/pictures/1798403465594313504.png"), "Pasted picture");
    assert_eq!(label(r"C:\x\2026.png"), "2026.png");
}

#[test]
fn files_are_found_by_what_follows_the_sign() {
    assert_eq!(asked("see @ma", 7), Some((4, "ma")));
    assert_eq!(asked("see @ma", 5), None, "in the middle of a word that is there already");
    assert_eq!(asked("see @ now", 5), Some((4, "")));
    assert_eq!(asked("me@home", 7), None, "an address");
    assert_eq!(asked("@a b", 4), None);
    assert_eq!(asked("é@", 1), None, "not between two letters");
    let all = ["src/main.rs", "docs/domain.md", "main/x.rs", "README.md"].map(String::from);
    assert_eq!(fitting(&all, "MAIN", 9), ["src/main.rs", "docs/domain.md", "main/x.rs"]);
    assert_eq!(fitting(&all, "src\\m", 9), ["src/main.rs"]);
    assert_eq!(fitting(&all, "", 2), ["README.md", "main/x.rs"]);
    assert_eq!(put("see @ma now", 7, "src/main.rs"), Some(("see @src/main.rs now".into(), 17)));
    assert_eq!(put("@", 1, "a(1).txt"), Some(("@\"a(1).txt\" ".into(), 12)));
    assert_eq!(put("@", 1, "a b.txt"), Some(("@\"a b.txt\" ".into(), 11)));
}

#[test]
fn the_folder_is_looked_through_without_what_nobody_wrote() {
    let root = std::env::temp_dir().join(format!("proven-names-{}", std::process::id()));
    for f in ["C#/x.cs", "a.txt", "src/deep/b.rs", "node_modules/c.js", ".git/d", ".github/e.yml"] {
        let f = root.join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, "").unwrap();
    }
    let mut all = names(&root);
    all.sort();
    assert_eq!(all, [".github/e.yml", "C#/x.cs", "a.txt", "src/deep/b.rs"]);
    std::fs::remove_dir_all(root).unwrap();
}
