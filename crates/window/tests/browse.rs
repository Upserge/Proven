//! The panel with files: what it lists, shows and saves.
#![allow(clippy::unwrap_used, clippy::panic)]
use proven_window::browse::{work, Browse, Kind, Shown};
use std::path::PathBuf;

struct Test {
    root: PathBuf,
    b: Browse,
}

impl Test {
    fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
        let root = std::env::temp_dir().join(format!("proven-browse-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let t = Self { b: Browse::new(root.to_str().unwrap()), root };
        files.iter().for_each(|(f, b)| t.put(f, b));
        t
    }
    /// Something else than the panel writes a file.
    fn put(&self, file: &str, b: &[u8]) {
        let f = self.root.join(file);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, b).unwrap();
    }
    fn has(&self, file: &str) -> Vec<u8> {
        std::fs::read(self.root.join(file)).unwrap()
    }
    /// Does all that was asked.
    fn work(&mut self) {
        while !self.b.out.is_empty() {
            let done = work(self.b.out.remove(0));
            self.b.done(done);
        }
    }
    fn look(&mut self) {
        self.b.look();
        self.work();
    }
    fn show(&mut self, file: &str) {
        self.b.show(file);
        self.work();
    }
    fn text(&self) -> &str {
        &self.b.file.as_ref().unwrap().text
    }
    fn warning(&self) -> bool {
        self.b.file.as_ref().unwrap().warning().is_some()
    }
    fn not(&self) -> bool {
        matches!(self.b.file.as_ref().unwrap().shown, Shown::Not(_))
    }
    fn names(&self) -> Vec<String> {
        self.b.lines().into_iter().map(|l| format!("{}{}", " ".repeat(l.depth), l.name)).collect()
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn folders_come_first_and_open_in_place() {
    let mut t = Test::new("list", &[("b.txt", b""), ("A.txt", b""), ("src/x/y.rs", b""), (".git/c", b"")]);
    assert_eq!(t.b.state(), None, "nobody knows yet");
    t.look();
    assert_eq!(t.names(), ["src", "A.txt", "b.txt"]);
    t.b.toggle("src");
    t.b.toggle("src/x");
    t.work();
    assert_eq!(t.names(), ["src", " x", "  y.rs", "A.txt", "b.txt"]);
    t.put("src/new.rs", b"");
    std::fs::remove_file(t.root.join("b.txt")).unwrap();
    t.look();
    assert_eq!(t.names(), ["src", " x", "  y.rs", " new.rs", "A.txt"]);
    t.b.toggle("src");
    assert_eq!(t.names(), ["src", "A.txt"]);
    // A folder that is gone is closed.
    t.b.toggle("src");
    std::fs::remove_dir_all(t.root.join("src")).unwrap();
    t.look();
    assert_eq!(t.names(), ["A.txt"]);
    std::fs::remove_dir_all(&t.root).unwrap();
    t.look();
    assert!(matches!(t.b.state(), Some(Err(_))));
}

#[test]
fn a_file_is_found_by_a_part_of_its_name() {
    let mut t = Test::new("find", &[("src/main.rs", b""), ("b.txt", b"")]);
    t.b.search("MAI");
    assert!(t.b.searching());
    t.work();
    assert!(!t.b.searching());
    assert_eq!(t.b.lines().iter().map(|l| l.path.as_str()).collect::<Vec<_>>(), ["src/main.rs"]);
}

#[test]
fn edits_are_saved_the_way_the_file_was_written() {
    let mut t = Test::new("form", &[("a", "\u{FEFF}one\r\ntwo\r\n".as_bytes()), ("mixed", b"a\r\nb\nc")]);
    t.show("a");
    assert_eq!(t.text(), "one\ntwo\n");
    t.b.typed("one\n2\n");
    t.b.save();
    t.work();
    assert_eq!(t.has("a"), "\u{FEFF}one\r\n2\r\n".as_bytes());
    assert_eq!(t.b.unsaved().count(), 0);
    // It would not come out the same again.
    t.show("mixed");
    assert_eq!(t.b.file.as_ref().unwrap().shown, Shown::Text);
    assert!(!t.b.file.as_ref().unwrap().may_edit);
}

#[test]
fn what_is_typed_during_a_save_is_saved_after_it() {
    let mut t = Test::new("fast", &[("a", b"1")]);
    t.show("a");
    t.b.typed("12");
    t.b.save();
    t.b.typed("123");
    t.b.save();
    assert_eq!(t.b.out.len(), 1, "one at a time");
    t.work();
    assert_eq!(t.has("a"), b"123");
    // Going to another file saves too.
    t.b.typed("123x");
    t.b.save();
    t.b.typed("1234");
    t.b.show("b");
    t.work();
    assert_eq!(t.has("a"), b"1234");
    assert_eq!(t.b.unsaved().count(), 0);
}

#[test]
fn a_change_by_someone_else_is_shown_and_never_lost() {
    let mut t = Test::new("clash", &[("a", b"old"), ("b", b"")]);
    t.show("a");
    t.put("a", b"by Claude");
    t.look();
    assert_eq!(t.text(), "by Claude");
    // It comes between the typing and the saving.
    t.b.typed("by me");
    t.put("a", b"by Claude again");
    t.b.save();
    t.work();
    assert!(t.warning());
    assert_eq!(t.has("a"), b"by Claude again");
    // Nothing is written until the person decides, also not when they go elsewhere and come back.
    t.b.typed("by me too");
    t.b.show("b");
    t.work();
    assert_eq!(t.has("a"), b"by Claude again");
    assert_eq!(t.b.unsaved().collect::<Vec<_>>(), ["a"]);
    t.show("a");
    assert!(t.warning() && t.text() == "by me too");
    t.b.save_over();
    t.work();
    assert_eq!(t.has("a"), b"by me too");
    assert!(!t.warning());
    // Or they take the other version.
    t.b.typed("mine");
    t.put("a", b"theirs, longer");
    t.look();
    assert!(t.warning());
    t.b.discard();
    assert_eq!((t.text(), t.warning()), ("theirs, longer", false));
    t.b.save();
    assert!(t.b.out.is_empty());
}

#[test]
fn what_the_file_held_before_can_be_saved_over_a_change() {
    let mut t = Test::new("back", &[("a", b"old")]);
    t.show("a");
    t.b.typed("mine");
    t.put("a", b"theirs");
    t.look();
    t.b.typed("old");
    assert!(t.warning());
    t.b.save_over();
    t.work();
    assert_eq!(t.has("a"), b"old");
}

#[test]
fn copied_line_ends_become_those_of_the_file() {
    let mut t = Test::new("paste", &[("dos", b"1\r\n"), ("unix", b"1\n")]);
    for (file, then) in [("dos", &b"1\r\n2\r\n"[..]), ("unix", b"1\n2\n")] {
        t.show(file);
        t.b.typed("1\n2\r\n");
        t.b.save();
        t.work();
        assert_eq!(t.has(file), then);
    }
}

#[test]
fn a_text_that_becomes_too_long_is_not_saved_and_can_be_taken_back() {
    let mut t = Test::new("long", &[("a", b"1")]);
    t.show("a");
    t.b.typed(&"x".repeat((1 << 20) + 1));
    t.b.save();
    t.work();
    assert!(t.warning());
    assert_eq!(t.has("a"), b"1");
    t.b.typed("12");
    t.b.save();
    t.work();
    assert!(!t.warning());
    assert_eq!(t.has("a"), b"12");
}

/// Where a shorter text cannot be written either, this would have to be tried on a full disk.
#[test]
fn a_file_that_cannot_be_written_keeps_what_it_had() {
    let mut t = Test::new("fixed", &[("a", b"old")]);
    t.show("a");
    let at = t.root.join("a");
    let mut may = std::fs::metadata(&at).unwrap().permissions();
    let before = may.clone();
    may.set_readonly(true);
    std::fs::set_permissions(&at, may).unwrap();
    t.b.typed("new");
    t.b.save();
    t.work();
    // The account that may do everything writes it all the same.
    assert_eq!(t.warning(), t.has("a") == b"old");
    std::fs::set_permissions(&at, before).unwrap();
    t.b.save();
    t.work();
    assert!(!t.warning());
    assert_eq!(t.has("a"), b"new");
}

#[test]
fn edits_that_are_not_saved_go_to_another_window() {
    let mut t = Test::new("adopt", &[("a", b"old"), ("b", b"")]);
    t.show("a");
    t.b.typed("mine");
    t.put("a", b"theirs");
    t.look();
    let old = std::mem::replace(&mut t.b, Browse::new(t.root.to_str().unwrap()));
    let shown = old.clone();
    assert!(t.b.adopt(old).is_empty());
    t.show("a");
    assert!(t.warning() && t.text() == "mine");

    // The other window has the same file in view.
    t.b = Browse::new(t.root.to_str().unwrap());
    t.show("a");
    assert_eq!(t.text(), "theirs");
    let given = t.b.given;
    assert!(t.b.adopt(shown.clone()).is_empty());
    assert!(t.warning() && t.text() == "mine" && t.b.given > given);

    // It has edits of its own.
    t.b = Browse::new(t.root.to_str().unwrap());
    t.show("a");
    t.b.typed("here");
    assert_eq!(t.b.adopt(shown), ["a"]);
    assert_eq!(t.text(), "here");
}

#[test]
fn what_is_still_being_written_can_be_saved_by_the_other_window() {
    let mut t = Test::new("halfway", &[("a", b"old")]);
    t.show("a");
    t.b.typed("mine");
    t.b.save();
    let mut old = std::mem::replace(&mut t.b, Browse::new(t.root.to_str().unwrap()));
    old.out.clear();
    t.b.adopt(old);
    t.show("a");
    assert!(!t.b.busy());
    t.b.save();
    t.work();
    assert_eq!(t.has("a"), b"mine");
}

#[test]
fn a_deleted_file_comes_back_only_if_the_person_wants_it() {
    let mut t = Test::new("gone", &[("a", b"old")]);
    t.show("a");
    t.b.typed("new");
    std::fs::remove_file(t.root.join("a")).unwrap();
    t.b.save();
    t.work();
    assert!(t.warning() && !t.root.join("a").exists());
    t.b.save_over();
    t.work();
    assert_eq!(t.has("a"), b"new");
    std::fs::remove_file(t.root.join("a")).unwrap();
    t.look();
    assert!(t.not());
}

#[test]
fn what_is_no_text_or_decides_what_starts_cannot_be_edited() {
    let big = vec![b'x'; (1 << 20) + 1];
    let files: [(&str, &[u8]); 5] = [
        ("p.exe", b"MZ\0\x01"),
        ("big", &big),
        (".claude/settings.json", b"{}"),
        (".mcp.json", b"{}"),
        ("x.png", b"no"),
    ];
    let mut t = Test::new("not", &files);
    for f in ["p.exe", "big", "x.png", "missing", "../out", "."] {
        t.show(f);
        assert!(t.not(), "{f}");
    }
    for f in [".claude/settings.json", ".mcp.json"] {
        t.show(f);
        assert_eq!(t.text(), "{}");
        t.b.typed("{\"hooks\":1}");
        t.b.save();
        t.work();
        assert_eq!(t.has(f), b"{}", "{f}");
    }
    // The same when the folder of the chat is the one with the settings.
    let folder = t.root.join(".claude");
    let mut b = Browse::new(folder.to_str().unwrap());
    b.show("settings.json");
    let done = work(b.out.remove(0));
    b.done(done);
    assert!(!b.file.unwrap().may_edit);
}

#[test]
fn a_picture_is_shown() {
    let mut png = vec![];
    let mut e = png::Encoder::new(&mut png, 2, 1);
    e.set_color(png::ColorType::Rgb);
    e.write_header().unwrap().write_image_data(&[1, 2, 3, 4, 5, 6]).unwrap();
    let mut t = Test::new("picture", &[("a.PNG", &png)]);
    t.show("a.PNG");
    let shown = Shown::Picture(2, 1, vec![1, 2, 3, 255, 4, 5, 6, 255]);
    assert_eq!(t.b.file.as_ref().unwrap().shown, shown);
}

/// On Windows only some accounts may make a link, so there it is a junction, which everybody may make.
fn link(to: &std::path::Path, at: &std::path::Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, at).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([at, to])
        .status()
        .unwrap()
        .success());
}

#[test]
fn a_link_is_not_followed() {
    let other = Test::new("other", &[("secret", b"x")]);
    let mut t = Test::new("link", &[("a", b"")]);
    link(&other.root, &t.root.join("away"));
    t.look();
    assert_eq!(t.b.lines().iter().find(|l| l.name == "away").unwrap().kind, Kind::Link);
    t.show("away/secret");
    assert!(t.not());
}

#[test]
fn a_chat_within_claudes_own_folder_cannot_change_it_but_a_copy_of_a_project_can_be_changed() {
    let t = Test::new("within", &[(".claude/hooks/a", b"1"), (".claude/worktrees/x/a", b"1")]);
    for (folder, may) in [("hooks", false), ("worktrees/x", true)] {
        let mut b = Browse::new(t.root.join(".claude").join(folder).to_str().unwrap());
        b.show("a");
        let done = work(b.out.remove(0));
        b.done(done);
        assert_eq!(b.file.unwrap().may_edit, may, "{folder}");
    }
}
