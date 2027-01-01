//! Every way an update can go, with a stand-in for the web and the installer.
#![allow(clippy::unwrap_used)]
use proven_update::{installed, tidy, update, Outcome, System, Version};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const SETUP: &[u8] = b"an installer";

struct Fake {
    root: PathBuf,
    news: RefCell<String>,
    setup: RefCell<Vec<u8>>,
    /// The version that the installer leaves behind.
    leaves: Option<&'static str>,
    ran: Cell<u32>,
}

impl System for Fake {
    fn get(&self, url: &str, most: u64, to: &mut dyn Write) -> Result<(), String> {
        let news = self.news.borrow().clone().into_bytes();
        let answer = match url {
            "https://here/update.json" => news,
            "https://here/Proven-Setup.exe" => self.setup.borrow().clone(),
            _ => return Err(format!("not asked for: {url}")),
        };
        if answer.len() as u64 > most {
            return Err("the answer is too long".into());
        }
        to.write_all(&answer).map_err(|e| e.to_string())
    }
    fn run(&self, setup: &Path, programs: &Path) -> Result<(), String> {
        assert_eq!(std::fs::read(setup).unwrap(), SETUP, "only the announced installer runs");
        if cfg!(windows) {
            assert!(std::fs::write(setup, "another").is_err(), "it cannot be replaced any more");
        }
        self.ran.set(self.ran.get() + 1);
        if let Some(v) = self.leaves {
            std::fs::write(programs.join("installed-version.txt"), format!("{v}\r\n")).unwrap();
        }
        Ok(())
    }
}

fn news(version: &str, setup: &[u8]) -> String {
    let hash: String = Sha256::digest(setup).iter().map(|b| format!("{b:02X}")).collect();
    format!(r#"{{"version":"{version}","size":{},"sha256":"{hash}","later":"addition"}}"#, setup.len())
}

impl Fake {
    fn new(newest: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("proven-update-{}-{n}", std::process::id()));
        std::fs::create_dir_all(root.join("programs")).unwrap();
        std::fs::write(root.join("programs/installed-version.txt"), "1.9.0").unwrap();
        let news = RefCell::new(news(newest, SETUP));
        Self { root, news, setup: RefCell::new(SETUP.into()), leaves: Some("1.10.0"), ran: Cell::new(0) }
    }
    fn programs(&self) -> PathBuf {
        self.root.join("programs")
    }
    fn update(&self) -> Result<Outcome, String> {
        let r = update(self, "https://here/", &self.programs(), &self.root.join("own"), &|_| {}, &|| true);
        let kept = self.root.join("own/Proven-Setup.exe").exists();
        assert_eq!(
            kept,
            r.is_err() && self.ran.get() > 0,
            "only an installer that was cut off is needed again"
        );
        assert!(!self.root.join("own/download").exists());
        r
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn versions_are_three_numbers_in_order() {
    let v = |s| Version::read(s);
    assert!(v("1.10.0") > v("1.9.12") && v("2.0.0") > v("1.99.99"));
    for wrong in
        ["", "1", "1.2", "1.2.3.4", "1.2.x", "v1.2.3", "1.2.3-beta", "+1.2.3", "1..3", "1.2.99999999999"]
    {
        assert_eq!(v(wrong), None, "{wrong}");
    }
    assert_eq!(Version::running().to_string(), proven_link::APP);
}

#[test]
fn a_newer_version_is_installed_once() {
    let f = Fake::new("1.10.0");
    assert_eq!(f.update(), Ok(Outcome::Installed(Version::read("1.10.0").unwrap())));
    assert_eq!(f.update(), Ok(Outcome::Newest));
    assert_eq!((f.ran.get(), installed(&f.programs())), (1, Version::read("1.10.0")));
}

#[test]
fn the_same_or_an_older_version_is_left_alone() {
    for newest in ["1.9.0", "1.8.99", "0.10.0"] {
        let f = Fake::new(newest);
        assert_eq!((f.update(), f.ran.get()), (Ok(Outcome::Newest), 0), "{newest}");
    }
}

#[test]
fn a_copy_that_was_not_installed_is_left_alone() {
    let f = Fake::new("1.10.0");
    std::fs::remove_file(f.programs().join("installed-version.txt")).unwrap();
    assert_eq!((f.update(), f.ran.get()), (Ok(Outcome::Newest), 0));
}

#[test]
fn only_the_announced_installer_runs() {
    // Another one of the same length, a part of it, and a longer one.
    for other in [&b"AN INSTALLER"[..], &SETUP[..5], &b"an installer and more"[..]] {
        let f = Fake::new("1.10.0");
        *f.setup.borrow_mut() = other.into();
        assert!(f.update().is_err());
        assert_eq!(f.ran.get(), 0);
    }
}

#[test]
fn an_answer_that_makes_no_sense_changes_nothing() {
    let huge = r#"{"version":"1.10.0","size":999999999999,"sha256":""}"#.to_owned();
    for wrong in
        [String::new(), "<html>".into(), "{}".into(), news("newest", SETUP), huge, " ".repeat(1 << 17)]
    {
        let f = Fake::new("1.10.0");
        f.news.replace(wrong);
        assert!(f.update().is_err());
        assert_eq!(f.ran.get(), 0);
    }
}

#[test]
fn an_installer_that_did_nothing_is_a_failure() {
    let mut f = Fake::new("1.10.0");
    f.leaves = None;
    assert!(f.update().is_err());
    assert_eq!(f.ran.get(), 1);
}

#[test]
fn nothing_is_installed_once_the_person_says_no() {
    let f = Fake::new("1.10.0");
    let r = update(&f, "https://here/", &f.programs(), &f.root.join("own"), &|_| {}, &|| false);
    assert_eq!((r, f.ran.get()), (Ok(Outcome::Refused), 0));
    assert!(!f.root.join("own/Proven-Setup.exe").exists());
}

#[test]
fn a_failed_download_leaves_the_installer_that_was_cut_off() {
    let f = Fake::new("1.10.0");
    std::fs::create_dir_all(f.root.join("own")).unwrap();
    std::fs::write(f.root.join("own/Proven-Setup.exe"), SETUP).unwrap();
    *f.setup.borrow_mut() = b"AN INSTALLER".into();
    let r = update(&f, "https://here/", &f.programs(), &f.root.join("own"), &|_| {}, &|| true);
    assert!(r.is_err());
    assert_eq!(std::fs::read(f.root.join("own/Proven-Setup.exe")).unwrap(), SETUP);
}

#[test]
fn one_update_at_a_time() {
    let f = Fake::new("1.10.0");
    std::fs::create_dir_all(f.root.join("own")).unwrap();
    let lock = std::fs::File::create(f.root.join("own/lock")).unwrap();
    lock.lock().unwrap();
    assert_eq!((f.update(), f.ran.get()), (Ok(Outcome::Busy), 0));
    drop(lock);
    assert_eq!(f.update(), Ok(Outcome::Installed(Version::read("1.10.0").unwrap())));
}

#[test]
fn only_renamed_programs_are_tidied_away() {
    let f = Fake::new("1.10.0");
    let there = |name: &str| f.programs().join(name).exists();
    for name in ["proven-window.exe", "proven-window.exe.1.old", "notes.txt"] {
        std::fs::write(f.programs().join(name), "").unwrap();
    }
    std::fs::write(f.programs().join("proven-window.exe.new"), "").unwrap();
    tidy(&f.programs());
    assert!(there("proven-window.exe.1.old"), "an installer may still need it");
    std::fs::remove_file(f.programs().join("proven-window.exe.new")).unwrap();
    tidy(&f.programs());
    assert!(there("proven-window.exe") && there("notes.txt") && !there("proven-window.exe.1.old"));
}

#[cfg(windows)]
#[test]
fn an_installer_that_still_runs_is_waited_for() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fake::new("1.10.0");
    let setup = f.root.join("own/Proven-Setup.exe");
    std::fs::create_dir_all(f.root.join("own")).unwrap();
    std::fs::write(&setup, SETUP).unwrap();
    let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&setup).unwrap();
    let r = update(&f, "https://here/", &f.programs(), &f.root.join("own"), &|_| {}, &|| true);
    assert_eq!((r, f.ran.get()), (Ok(Outcome::Busy), 0));
    drop(held);
    assert_eq!(f.update(), Ok(Outcome::Installed(Version::read("1.10.0").unwrap())));
}

/// The real way to the web, with a small server on this computer.
#[cfg(windows)]
#[test]
fn windows_downloads_what_is_there() {
    use std::io::Read;
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}/", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut asked = [0; 1024];
            let n = s.read(&mut asked).unwrap();
            let status = if asked[..n].starts_with(b"GET /there ") { "200 OK" } else { "404 Not Found" };
            let _ = write!(s, "HTTP/1.1 {status}\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello");
        }
    });
    let get = |path: &str, most| {
        let mut to = vec![];
        proven_update::This.get(&format!("{at}{path}"), most, &mut to).map(|()| to)
    };
    assert_eq!(get("there", 5).unwrap(), b"hello");
    assert!(get("there", 4).is_err(), "too long");
    assert!(get("gone", 5).unwrap_err().contains("404"));
}
