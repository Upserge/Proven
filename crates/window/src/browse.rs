//! The panel with the files of a chat's folder: which ones there are, and one of them to read and edit.
//! Only the person uses it. Claude hears nothing from here.
use crate::files::{fitting, names};
use crate::model::short_folder;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::FileType;
use std::io::{ErrorKind, Read, Seek, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Longer files are not shown, and the box becomes slow with one longer than `EDIT`.
const SHOW: u64 = 1 << 20;
const EDIT: usize = 256 << 10;
/// The most that a picture takes, on the disk and in memory.
const PICTURE: u64 = 20 << 20;
const PIXELS: usize = 100 << 20;
/// More than this in one folder is not listed.
const MOST: usize = 10_000;
const FOUND: usize = 200;
/// What the person did not put there and does not look for.
const HIDDEN: [&str; 4] = [".git", ".hg", ".svn", ".DS_Store"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Folder,
    File,
    /// It leads somewhere else, perhaps to another computer, and is not followed.
    Link,
}

pub type Entries = Vec<(Kind, String)>;
/// When a file was changed, and how long it is.
pub type Stamp = (SystemTime, u64);

/// A line in the list. The path is from the folder, with "/" between the parts.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub kind: Kind,
    pub open: bool,
    pub unsaved: bool,
}

/// What is in a file.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Bytes(Vec<u8>),
    /// Width, height, and four bytes for each point.
    Picture(u32, u32, Vec<u8>),
    /// It is not there.
    Gone,
    /// Why it cannot be shown.
    Not(String),
}

/// Something to do with the disk, which can be slow. They are done one after the other.
#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    /// Lists these folders, and reads the file unless it still has this stamp.
    Look { folder: String, list: Vec<String>, file: Option<(String, Option<Stamp>)> },
    /// Every file, to search in.
    Names { folder: String },
    /// Writes a file that still has these contents, or is still not there.
    Write { folder: String, path: String, bytes: Vec<u8>, over: Option<Vec<u8>> },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Done {
    Looked {
        folder: String,
        lists: Vec<(String, Result<Entries, String>)>,
        file: Option<(String, Option<Stamp>, Content)>,
    },
    Names {
        folder: String,
        names: Vec<String>,
    },
    Wrote {
        folder: String,
        path: String,
        result: Wrote,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Wrote {
    Yes,
    /// Something else is in it now, so nothing was written.
    Changed(Option<Vec<u8>>),
    Failed(String),
}

impl Done {
    pub fn folder(&self) -> &str {
        match self {
            Self::Looked { folder, .. } | Self::Names { folder, .. } | Self::Wrote { folder, .. } => folder,
        }
    }
}

/// How a text is written in its file.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Form {
    mark: bool,
    returns: bool,
}

/// The text without what only the file needs. Nothing if it is not text. The last part is false if the
/// file would not come out the same again.
fn decode(bytes: &[u8]) -> Option<(String, Form, bool)> {
    let all = std::str::from_utf8(bytes).ok().filter(|t| !t.contains('\0'))?;
    let text = all.strip_prefix('\u{FEFF}').unwrap_or(all);
    let form = Form { mark: text.len() < all.len(), returns: text.contains("\r\n") };
    let text = text.replace("\r\n", "\n");
    let same = encode(&text, form) == bytes;
    Some((text, form, same))
}

fn encode(text: &str, form: Form) -> Vec<u8> {
    let text = if form.returns { text.replace('\n', "\r\n") } else { text.to_owned() };
    if form.mark { format!("\u{FEFF}{text}") } else { text }.into_bytes()
}

/// These decide what `claude` starts by itself, so they are not changed by a slip in a panel. The same goes
/// for what git keeps.
fn only_to_read(folder: &str, path: &str) -> bool {
    let is = |p: &str, k: &str| p.eq_ignore_ascii_case(k);
    let within: Vec<_> = folder.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    // `claude` puts whole copies of a project in ".claude/worktrees", and those are there to be changed.
    let around = within.iter().enumerate().any(|(at, p)| {
        is(p, ".git") || is(p, ".claude") && !within.get(at + 1).is_some_and(|next| is(next, "worktrees"))
    });
    around
        || path.split('/').any(|p| [".claude", ".claude.json", ".mcp.json", ".git"].iter().any(|k| is(p, k)))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    Loading,
    Text,
    Picture(u32, u32, Vec<u8>),
    Not(String),
}

/// A file that is shown, or one with edits that could not be saved.
#[derive(Debug, Clone)]
pub struct File {
    pub path: String,
    /// It decides what is started, wherever it says so.
    fixed: bool,
    pub shown: Shown,
    pub text: String,
    pub may_edit: bool,
    form: Form,
    stamp: Option<Stamp>,
    /// What it held when it was last read or written here. `None` if it was not there.
    was: Option<Vec<u8>>,
    /// The person's text is not in the file.
    edited: bool,
    writing: Option<Vec<u8>>,
    /// Someone else changed it meanwhile, to this.
    clash: Option<Option<Vec<u8>>>,
    /// Why it could not be saved.
    trouble: Option<String>,
}

impl File {
    fn new(folder: &str, path: &str) -> Self {
        Self {
            path: path.to_owned(),
            fixed: only_to_read(folder, path),
            shown: Shown::Loading,
            text: String::new(),
            may_edit: false,
            form: Form::default(),
            stamp: None,
            was: None,
            edited: false,
            writing: None,
            clash: None,
            trouble: None,
        }
    }

    pub fn name(&self) -> &str {
        short_folder(&self.path)
    }

    /// What the person has to decide about before it can be saved.
    pub fn warning(&self) -> Option<String> {
        match (&self.clash, &self.trouble) {
            (Some(Some(_)), _) => Some("This file was changed by something else while you edited it.".into()),
            (Some(None), _) => Some("This file was deleted while you edited it.".into()),
            (None, Some(why)) => Some(format!("Your edits could not be saved: {why}")),
            _ => None,
        }
    }

    fn unsaved(&self) -> bool {
        self.edited || self.writing.is_some()
    }

    fn save(&mut self, folder: &str) -> Option<Job> {
        if !self.edited || self.clash.is_some() || self.writing.is_some() {
            return None;
        }
        let bytes = encode(&self.text, self.form);
        if bytes.len() as u64 > SHOW {
            // It could not be opened here again.
            self.trouble = Some("this is too long for a file that is edited here.".into());
            return None;
        }
        self.writing = Some(bytes.clone());
        let (folder, path) = (folder.to_owned(), self.path.clone());
        Some(Job::Write { folder, path, bytes, over: self.was.clone() })
    }

    /// Shows what is in the file now, and forgets edits.
    fn load(&mut self, content: Content) {
        (self.edited, self.may_edit, self.was) = (false, false, None);
        (self.clash, self.trouble) = (None, None);
        self.text.clear();
        self.shown = match content {
            Content::Picture(w, h, p) => Shown::Picture(w, h, p),
            Content::Gone => Shown::Not("This file no longer exists.".into()),
            Content::Not(why) => Shown::Not(why),
            Content::Bytes(b) => match decode(&b) {
                None => Shown::Not("This file has no text that can be shown.".into()),
                Some((text, form, same)) => {
                    self.may_edit = same && b.len() <= EDIT && !self.fixed;
                    (self.text, self.form, self.was) = (text, form, Some(b));
                    Shown::Text
                }
            },
        };
    }

    /// This is in the file now. Returns true if other text is shown than before.
    fn found(&mut self, content: Content) -> bool {
        let now = match &content {
            Content::Bytes(b) => Some(b),
            _ => None,
        };
        if self.shown == Shown::Text && now == self.was.as_ref() && now.is_some() {
            // Whoever changed it put it back.
            self.clash = None;
            return false;
        }
        if !self.edited {
            self.load(content);
            return true;
        }
        if now.is_some_and(|b| *b == encode(&self.text, self.form)) {
            (self.was, self.edited, self.clash, self.trouble) = (now.cloned(), false, None, None);
            return false;
        }
        match content {
            // It cannot be read for now, which says nothing about what is in it.
            Content::Not(_) => {}
            Content::Picture(..) | Content::Gone => self.clash = Some(None),
            Content::Bytes(b) => self.clash = Some(Some(b)),
        }
        false
    }
}

/// The files of one folder, as the panel shows them.
#[derive(Debug, Clone, Default)]
pub struct Browse {
    folder: String,
    listed: BTreeMap<String, Result<Entries, String>>,
    open: BTreeSet<String>,
    /// What the person looks for.
    pub words: String,
    names: Option<Vec<String>>,
    named: Option<Instant>,
    pub file: Option<File>,
    /// Files with edits that are not saved, which the person went away from.
    held: Vec<File>,
    looking: bool,
    /// Goes up when the text changes in another way than by typing, so that the box takes it over.
    pub given: u64,
    /// To be done now.
    pub out: Vec<Job>,
}

impl Browse {
    pub fn new(folder: &str) -> Self {
        Self { folder: folder.to_owned(), ..Self::default() }
    }

    /// Looks at the disk again, unless that is still going on.
    pub fn look(&mut self) {
        if !std::mem::replace(&mut self.looking, true) {
            let list = std::iter::once(String::new()).chain(self.open.iter().cloned()).collect();
            self.ask(list);
        }
    }

    fn ask(&mut self, list: Vec<String>) {
        let file = self.file.as_ref().map(|f| (f.path.clone(), f.stamp));
        self.out.push(Job::Look { folder: self.folder.clone(), list, file });
    }

    /// Why the folder cannot be listed, or `None` while nobody knows.
    pub fn state(&self) -> Option<Result<(), &str>> {
        self.listed.get("").map(|l| l.as_ref().map(|_| ()).map_err(String::as_str))
    }

    /// The names of all files are still being gathered.
    pub fn searching(&self) -> bool {
        !self.words.trim().is_empty() && self.names.is_none()
    }

    pub fn lines(&self) -> Vec<Line> {
        let words = self.words.trim();
        if !words.is_empty() {
            let found = fitting(self.names.as_deref().unwrap_or_default(), words, FOUND);
            return found.into_iter().map(|p| self.line(p, 0, Kind::File)).collect();
        }
        let mut all = vec![];
        self.add("", 0, &mut all);
        all
    }

    fn line(&self, path: &str, depth: usize, kind: Kind) -> Line {
        let mut files = self.file.iter().chain(&self.held);
        Line {
            path: path.to_owned(),
            name: short_folder(path).to_owned(),
            depth,
            kind,
            open: kind == Kind::Folder && self.open.contains(path),
            unsaved: files.any(|f| f.path == path && f.warning().is_some()),
        }
    }

    fn add(&self, at: &str, depth: usize, all: &mut Vec<Line>) {
        for (kind, name) in self.listed.get(at).and_then(|l| l.as_ref().ok()).into_iter().flatten() {
            let path = if at.is_empty() { name.clone() } else { format!("{at}/{name}") };
            let line = self.line(&path, depth, *kind);
            let open = line.open;
            all.push(line);
            if open {
                self.add(&path, depth + 1, all);
            }
        }
    }

    pub fn search(&mut self, words: &str) {
        words.clone_into(&mut self.words);
        let old = self.named.is_none_or(|t| t.elapsed() > Duration::from_secs(10));
        if old && !words.trim().is_empty() {
            self.named = Some(Instant::now());
            self.out.push(Job::Names { folder: self.folder.clone() });
        }
    }

    /// Opens or closes a folder.
    pub fn toggle(&mut self, path: &str) {
        if !self.open.remove(path) {
            self.open.insert(path.to_owned());
            self.ask(vec![path.to_owned()]);
        }
    }

    pub fn show(&mut self, path: &str) {
        if self.file.as_ref().is_some_and(|f| f.path == path) {
            return;
        }
        self.leave();
        let held = self.held.iter().position(|f| f.path == path).map(|at| self.held.remove(at));
        self.file = Some(held.unwrap_or_else(|| File::new(&self.folder, path)));
        self.given += 1;
        self.ask(vec![]);
    }

    /// Back to the list. Edits are saved.
    pub fn leave(&mut self) {
        self.save();
        self.held.extend(self.file.take().filter(File::unsaved));
    }

    pub fn typed(&mut self, text: &str) {
        // What is copied from other programs on Windows has these.
        let text = text.replace("\r\n", "\n");
        if let Some(f) = self.file.as_mut().filter(|f| f.may_edit && f.text != text) {
            f.text = text;
            f.edited = f.was.as_ref() != Some(&encode(&f.text, f.form));
            f.trouble = None;
        }
    }

    /// Saves what was typed, unless the person has to decide something first.
    pub fn save(&mut self) {
        self.out.extend(self.file.as_mut().and_then(|f| f.save(&self.folder)));
    }

    /// Saves the person's text over what something else wrote.
    pub fn save_over(&mut self) {
        if let Some(f) = &mut self.file {
            if let Some(now) = f.clash.take() {
                // The person's version can be what the file held before the other change.
                (f.was, f.edited) = (now, true);
            }
            f.trouble = None;
        }
        self.save();
    }

    /// Shows what is in the file, without the person's edits.
    pub fn discard(&mut self) {
        let Some(f) = self.file.as_mut().filter(|f| f.writing.is_none()) else { return };
        let now = f.clash.take().unwrap_or_else(|| f.was.clone());
        f.load(now.map_or(Content::Gone, Content::Bytes));
        self.given += 1;
    }

    /// Takes over edits that are not saved from a window that closes. Returns the files that have other edits
    /// here, which stay as they are.
    pub fn adopt(&mut self, other: Self) -> Vec<String> {
        let mut lost = vec![];
        for mut f in other.file.into_iter().chain(other.held).filter(File::unsaved) {
            // Nobody hears any more how that went.
            f.edited |= f.writing.take().is_some();
            if self.unsaved().any(|path| path == f.path) {
                lost.push(f.path);
            } else if self.file.as_ref().is_some_and(|shown| shown.path == f.path) {
                self.file = Some(f);
                self.given += 1;
            } else {
                self.held.push(f);
            }
        }
        lost
    }

    /// Something is being written.
    pub fn busy(&self) -> bool {
        self.file.iter().chain(&self.held).any(|f| f.writing.is_some())
    }

    /// The files with edits that are not saved.
    pub fn unsaved(&self) -> impl Iterator<Item = &str> {
        self.file.iter().chain(&self.held).filter(|f| f.unsaved()).map(|f| f.path.as_str())
    }

    pub fn done(&mut self, done: Done) {
        match done {
            Done::Names { names, .. } => self.names = Some(names),
            Done::Looked { lists, file, .. } => {
                // The one that began here, and not one that a press asked for.
                if lists.iter().any(|(path, _)| path.is_empty()) {
                    self.looking = false;
                }
                for (path, list) in lists {
                    if list.is_err() && !path.is_empty() {
                        self.open.remove(&path);
                    }
                    self.listed.insert(path, list);
                }
                if let Some((path, stamp, content)) = file {
                    if let Some(f) = self.file.as_mut().filter(|f| f.path == path) {
                        f.stamp = stamp;
                        if f.found(content) {
                            self.given += 1;
                        }
                    }
                }
            }
            Done::Wrote { path, result, .. } => {
                let Some(f) = self.file.iter_mut().chain(&mut self.held).find(|f| f.path == path) else {
                    return;
                };
                let bytes = f.writing.take();
                match result {
                    Wrote::Yes => {
                        f.edited = bytes.as_ref() != Some(&encode(&f.text, f.form));
                        (f.was, f.trouble) = (bytes, None);
                    }
                    Wrote::Changed(now) => f.clash = Some(now),
                    Wrote::Failed(why) => f.trouble = Some(why),
                }
                // Something more was typed meanwhile.
                if f.trouble.is_none() {
                    self.out.extend(f.save(&self.folder));
                }
                self.held.retain(File::unsaved);
            }
        }
    }
}

/// Where this is on the disk. Nothing on the way may be a link, because that can lead anywhere.
fn place(folder: &Path, path: &str) -> std::io::Result<PathBuf> {
    let mut at = folder.to_owned();
    if path.is_empty() {
        return Ok(at);
    }
    for part in path.split('/') {
        let mut parts = Path::new(part).components();
        if !matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None)) {
            return Err(std::io::Error::other("it is not in this folder"));
        }
        at.push(part);
        if std::fs::symlink_metadata(&at)?.is_symlink() {
            return Err(std::io::Error::other("it is a link to another place"));
        }
    }
    Ok(at)
}

fn kind(of: FileType) -> Kind {
    if of.is_symlink() {
        Kind::Link
    } else if of.is_dir() {
        Kind::Folder
    } else {
        Kind::File
    }
}

fn list(folder: &Path, path: &str) -> std::io::Result<Entries> {
    let mut all = vec![];
    for e in std::fs::read_dir(place(folder, path)?)?.take(MOST).flatten() {
        // A name that is not text cannot be asked for again.
        if let (Ok(name), Ok(of)) = (e.file_name().into_string(), e.file_type()) {
            if !HIDDEN.contains(&name.as_str()) {
                all.push((kind(of), name));
            }
        }
    }
    all.sort_by_cached_key(|(k, name)| (*k != Kind::Folder, name.to_lowercase(), name.clone()));
    Ok(all)
}

/// Reads an ordinary file of at most this size.
fn bytes(at: &Path, most: u64) -> std::io::Result<Option<Vec<u8>>> {
    let mut b = vec![];
    std::fs::File::open(at)?.take(most + 1).read_to_end(&mut b)?;
    Ok((b.len() as u64 <= most).then_some(b))
}

/// What is in the file, or `None` if it still has this stamp.
fn read(folder: &Path, path: &str, old: Option<Stamp>) -> std::io::Result<Option<(Stamp, Content)>> {
    let at = place(folder, path)?;
    let about = std::fs::metadata(&at)?;
    if !about.is_file() {
        return Err(std::io::Error::other("it is not a file"));
    }
    let stamp = (about.modified().unwrap_or(SystemTime::UNIX_EPOCH), about.len());
    if old == Some(stamp) {
        return Ok(None);
    }
    let png = path.to_ascii_lowercase().ends_with(".png");
    let content = match bytes(&at, if png { PICTURE } else { SHOW })? {
        None => Content::Not("This file is too large to show here.".into()),
        Some(b) if png => picture(&b).unwrap_or_else(|| Content::Not("This picture cannot be shown.".into())),
        Some(b) => Content::Bytes(b),
    };
    Ok(Some((stamp, content)))
}

fn picture(b: &[u8]) -> Option<Content> {
    let mut d = png::Decoder::new_with_limits(std::io::Cursor::new(b), png::Limits { bytes: PIXELS });
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = d.read_info().ok()?;
    let mut all = vec![0; r.output_buffer_size().filter(|n| *n <= PIXELS)?];
    let about = r.next_frame(&mut all).ok()?;
    all.truncate(about.buffer_size());
    let all = match about.color_type {
        png::ColorType::Rgba => all,
        png::ColorType::GrayscaleAlpha => {
            all.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], p[1]]).collect()
        }
        _ => return None,
    };
    (all.len() == about.width as usize * about.height as usize * 4).then_some(Content::Picture(
        about.width,
        about.height,
        all,
    ))
}

fn write(folder: &Path, path: &str, new: &[u8], over: Option<&[u8]>) -> std::io::Result<Wrote> {
    let at = match place(folder, path) {
        Ok(at) => at,
        Err(e) if e.kind() == ErrorKind::NotFound && over.is_none() => folder.join(path),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Wrote::Changed(None)),
        Err(e) => return Err(e),
    };
    let now = match bytes(&at, SHOW) {
        Ok(Some(b)) => Some(b),
        Ok(None) => return Err(std::io::Error::other("it is too large now")),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if now.as_deref() != over && now.as_deref() != Some(new) {
        return Ok(Wrote::Changed(now));
    }
    // In its place and not with a new file, which would lose who may read it. If there is no room for the new
    // text, the old one is put back, for which there is.
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&at)?;
    if let Err(e) = put(&mut f, new) {
        match now {
            Some(old) => put(&mut f, &old)?,
            None => std::fs::remove_file(&at)?,
        }
        return Err(e);
    }
    Ok(Wrote::Yes)
}

fn put(f: &mut std::fs::File, all: &[u8]) -> std::io::Result<()> {
    f.rewind()?;
    f.write_all(all)?;
    f.set_len(all.len() as u64)
}

/// Does what was asked. This can take a while.
pub fn work(job: Job) -> Done {
    match job {
        Job::Names { folder } => Done::Names { names: names(Path::new(&folder)), folder },
        Job::Look { folder, list: paths, file } => {
            let at = Path::new(&folder);
            let lists =
                paths.into_iter().map(|p| (list(at, &p).map_err(|e| e.to_string()), p)).map(|(l, p)| (p, l));
            let lists = lists.collect();
            let file = file.and_then(|(path, old)| match read(at, &path, old) {
                Ok(None) => None,
                Ok(Some((stamp, content))) => Some((path, Some(stamp), content)),
                Err(e) if e.kind() == ErrorKind::NotFound => Some((path, None, Content::Gone)),
                Err(e) => {
                    Some((path, None, Content::Not(format!("This file cannot be shown, because {e}."))))
                }
            });
            Done::Looked { folder, lists, file }
        }
        Job::Write { folder, path, bytes, over } => {
            let result = write(Path::new(&folder), &path, &bytes, over.as_deref())
                .unwrap_or_else(|e| Wrote::Failed(e.to_string()));
            Done::Wrote { folder, path, result }
        }
    }
}
