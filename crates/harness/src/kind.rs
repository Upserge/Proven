//! What a tool would do, as far as its name and input say. This decides nothing: the proven core decides
//! what follows from it. Whatever is not written plainly and known here is `Kind::Other`, which asks the
//! person, so a mistake in what is left out costs a question and never lets something through.
use crate::command::{parts, Part, Word};
use crate::{git, locate, trust};
use proven_core::tools::Kind;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

/// Tools that only keep `claude`'s own lists and timers, or whose every step is a use of a tool again.
/// Not `Skill`: the commands written inside a skill run without another word (seen with 2.1.358).
const INTERNAL: &[&str] = &[
    "Agent",
    "AskUserQuestion",
    "BashOutput",
    "CronCreate",
    "CronDelete",
    "CronList",
    "EnterPlanMode",
    "ExitPlanMode",
    "KillBash",
    "KillShell",
    "ListAgents",
    "ReportFindings",
    "ScheduleWakeup",
    "Task",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskOutput",
    "TaskStop",
    "TaskUpdate",
    "TodoWrite",
    "ToolSearch",
];

/// Names with a dot in front are mostly settings, and many of those can make another program run something.
/// These cannot. Small letters.
const HARMLESS: &[&str] = &[
    ".dockerignore",
    ".editorconfig",
    ".env.example",
    ".eslintignore",
    ".gitattributes",
    ".gitignore",
    ".gitkeep",
    ".npmignore",
    ".prettierignore",
];

/// Could changing something with this name in a project make another program run something?
fn guarded(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy().to_lowercase();
    (name.starts_with('.') && !HARMLESS.contains(&name.as_str())) || name.ends_with(".code-workspace")
}

/// Is one of these, which are the names in a path from the project folder on, a name of settings?
fn settings(mut names: Vec<&std::ffi::OsStr>) -> bool {
    // Where helper agents work on a copy of the project.
    let named = |at: usize, name: &str| names[at].eq_ignore_ascii_case(name);
    if names.len() > 3 && named(0, ".claude") && named(1, "worktrees") {
        names.drain(..3);
    }
    names.iter().any(|n| guarded(n))
}

/// Is there a link in this folder, however deep?
pub fn holds_links(folder: &Path) -> bool {
    any_in(folder, |_, link| link)
}

/// Is there something in this folder, however deep, that the person has to be asked about before it is
/// deleted, moved or copied with it? A link would lead somewhere else from its new place.
fn holds(folder: &Path, links: bool) -> bool {
    any_in(folder, |file, link| {
        guarded(file.file_name().unwrap_or_default()) || (links && (link || !one_name(file)))
    })
}

/// Is this so for anything in this folder, and whether it is a link? Also if it cannot be told.
fn any_in(folder: &Path, so: impl Fn(&Path, bool) -> bool) -> bool {
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(files) = std::fs::read_dir(folder) else { return true };
        for file in files {
            let Ok(file) = file else { return true };
            let Ok(kind) = file.file_type() else { return true };
            if so(&file.path(), kind.is_symlink()) {
                return true;
            }
            if kind.is_dir() {
                folders.push(file.path());
            }
        }
    }
    false
}

/// Shell programs that only look, whatever their options.
const LOOK: &[&str] =
    &["basename", "cat", "cmp", "cut", "diff", "dirname", "head", "ls", "pwd", "stat", "tail", "wc"];
const LOOK_POWERSHELL: &[&str] = &[
    "cat",
    "dir",
    "gc",
    "gci",
    "get-childitem",
    "get-content",
    "get-location",
    "ls",
    "pwd",
    "select-string",
    "sls",
    "test-path",
    "type",
];
/// These do nothing with files that they name.
const TALK: &[&str] = &["echo", "false", "true", "which", "whoami", "write-host", "write-output"];
const CHANGE: &[&str] = &["cp", "mkdir", "mv", "rm", "rmdir", "touch"];
const CHANGE_POWERSHELL: &[&str] = &["copy-item", "move-item", "remove-item"];
/// Options of programs that only look. Short ones are letters, and long ones never name a file.
const LONG: &[&str] = &["--all", "--brief", "--bytes", "--color", "--human-readable", "--lines"];
const LONG_GREP: &[&str] = &[
    "--color",
    "--context",
    "--count",
    "--exclude",
    "--exclude-dir",
    "--extended-regexp",
    "--files-with-matches",
    "--fixed-strings",
    "--glob",
    "--hidden",
    "--ignore-case",
    "--include",
    "--line-number",
    "--no-heading",
    "--no-ignore",
    "--only-matching",
    "--recursive",
    "--type",
    "--word-regexp",
];
/// Small letters.
const OPTIONS_POWERSHELL: &[&str] = &[
    "-casesensitive",
    "-context",
    "-depth",
    "-destination",
    "-directory",
    "-encoding",
    "-file",
    "-force",
    "-literalpath",
    "-name",
    "-path",
    "-pathtype",
    "-pattern",
    "-raw",
    "-recurse",
    "-simplematch",
    "-tail",
    "-totalcount",
];
const GIT: &[&str] = &["blame", "diff", "log", "ls-files", "merge-base", "rev-parse", "show", "status"];

/// What the search path of a chat leads to.
#[derive(Clone)]
pub struct Programs {
    /// Folders in the project, all in small letters.
    inside: Vec<PathBuf>,
    /// All of them, in order. `claude`'s shell has the same, whatever the person's shell adds when it starts
    /// (seen with 2.1.128 and 2.1.358).
    all: Vec<PathBuf>,
    git: Option<PathBuf>,
}

impl Programs {
    pub fn new(path: &std::ffi::OsStr, folder: &Path) -> Self {
        let inside = locate::inside(path, folder);
        // One that cannot be told could be any folder.
        let inside = inside.iter().map(|p| small(&real(p).unwrap_or_else(|| folder.to_path_buf()))).collect();
        let all = std::env::split_paths(path).filter(|d| d.is_absolute()).collect();
        Self { inside, all, git: locate::git(path, folder) }
    }
}

/// Some systems take `A` and `a` for the same name, and a folder that does not exist yet can be written as either.
fn small(path: &Path) -> PathBuf {
    path.to_string_lossy().to_lowercase().into()
}

/// A chat's folder, and where `claude` is now.
#[derive(Clone)]
pub struct Places {
    /// The project folder, with every link followed.
    folder: PathBuf,
    now: PathBuf,
    /// The folder in which `claude` keeps what belongs to this project.
    own: Option<PathBuf>,
    /// The project folder is itself one with settings, such as `~/.claude`.
    settings: bool,
    /// `claude`'s own folder, as it writes it.
    home: Option<PathBuf>,
    /// Folders in the project in which the shell looks for programs. A program made there, such as `git`, would
    /// run in place of the known one.
    programs: Programs,
    /// The name that this session has there.
    session: std::ffi::OsString,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    Project,
    /// In the project, where a change can make another program run something.
    Guarded,
    /// `claude`'s own notes and plans, which it may write.
    Notes,
    /// What else `claude` keeps for itself, which it may read.
    Kept,
    Elsewhere,
}

impl Places {
    /// `transcript` is the file in which `claude` keeps this session.
    pub fn new(folder: &Path, now: &str, transcript: &str, programs: &Programs) -> Option<Self> {
        let folder = folder.canonicalize().ok()?;
        let own = plain(transcript).filter(|t| t.is_absolute()).and_then(|t| Some(t.parent()?.to_path_buf()));
        let own = own.filter(|o| o.parent().and_then(Path::file_name).is_some_and(|n| n == "projects"));
        let home = own.as_ref().and_then(|o| Some(o.ancestors().nth(2)?.to_path_buf()));
        let own = own.and_then(|o| o.canonicalize().ok());
        let session = Path::new(transcript).file_stem().unwrap_or_default().to_owned();
        let programs = programs.clone();
        let names: Vec<_> = folder.iter().collect();
        let settings = names.last().is_some_and(|n| guarded(n))
            || names.iter().enumerate().any(|(i, n)| {
                let n = n.to_string_lossy().to_lowercase();
                let copy = n == ".claude" && names.len() > i + 2 && names[i + 1] == "worktrees";
                [".claude", ".git", ".husky", ".idea", ".vscode"].contains(&n.as_str()) && !copy
            });
        Some(Self { now: folder.join(plain(now)?), folder, settings, own, home, programs, session })
    }

    fn place(&self, path: &str) -> Place {
        let Some(path) = plain(path) else { return Place::Elsewhere };
        let written = self.now.join(&path);
        let Some(real) = real(&written) else { return Place::Elsewhere };
        let place = self.place_of(&real);
        // Settings can be a link to an ordinary file, and are still settings.
        let up = written.ancestors().take_while(|a| a.canonicalize().ok().as_ref() != Some(&self.folder));
        let mut names: Vec<_> = up.filter_map(Path::file_name).collect();
        names.reverse();
        if place == Place::Project && settings(names) {
            Place::Guarded
        } else {
            place
        }
    }

    /// `real` has every link followed.
    fn place_of(&self, real: &Path) -> Place {
        if let Some(own) = &self.own {
            let plans = self.home.as_ref().and_then(|home| self::real(&home.join("plans")));
            if real.starts_with(own.join("memory")) || plans.is_some_and(|p| real.starts_with(p)) {
                return Place::Notes;
            }
            if real.starts_with(own) {
                return Place::Kept;
            }
            if let Some(place) = scratch(real, own, &self.session) {
                return place;
            }
        }
        let Ok(inside) = real.strip_prefix(&self.folder) else { return Place::Elsewhere };
        // Putting another folder around one of these changes what is in it too.
        let real = small(real);
        let program = |p: &PathBuf| real.starts_with(p) || p.starts_with(&real);
        if self.settings || settings(inside.iter().collect()) || self.programs.inside.iter().any(program) {
            Place::Guarded
        } else {
            Place::Project
        }
    }

    fn can_read(&self, path: &str) -> bool {
        self.place(path) != Place::Elsewhere
    }

    /// Can this be changed or deleted? Never the whole folder.
    fn can_change(&self, path: &str) -> bool {
        let whole = || plain(path).and_then(|p| real(&self.now.join(p))).is_none_or(|p| p == self.folder);
        self.place(path) == Place::Project && !whole()
    }

    /// Can something be written to this? A file can have more names, and those can be anywhere.
    fn can_write(&self, path: &str) -> bool {
        self.can_change(path) && one_name(&self.now.join(path))
    }

    /// Can this be deleted, moved or copied with everything in it? `links` tells whether links in it matter.
    fn can_take(&self, path: &str, links: bool) -> bool {
        let at = self.now.join(path);
        self.can_change(path) && (!at.is_dir() || !holds(&at, links))
    }

    /// The repository that git will find. Not one above the project, which can hold files from elsewhere, and
    /// not one that changing ordinary files can have made: git also takes a folder with a `HEAD` and a few
    /// more files for one, and runs programs that are named in it.
    fn repository(&self) -> Option<PathBuf> {
        let has = |folder: &Path, name: &str| folder.join(name).symlink_metadata().is_ok();
        let now = real(&self.now)?;
        let mut inside = now.ancestors().take_while(|f| f.starts_with(&self.folder));
        let found = inside.find(|f| has(f, ".git") || has(f, "HEAD"));
        found.filter(|f| has(f, ".git")).map(Path::to_path_buf)
    }

    /// Do `claude`'s settings give its commands other surroundings, in which a known name can lead to another
    /// program?
    fn steered(&self) -> bool {
        let Some(home) = &self.home else { return true };
        // These load a file, and can come from where this app was started.
        let loaded = ["BASH_ENV", "CLAUDE_ENV_FILE", "ENV", "RIPGREP_CONFIG_PATH"];
        let mut loaded = loaded.iter().filter_map(std::env::var_os).filter(|v| !v.is_empty());
        if loaded.any(|f| real(&self.now.join(f)).is_none_or(|f| self.place_of(&f) == Place::Project)) {
            return true;
        }
        // A linked git worktree uses some of those of the main one.
        let Ok(mut folders) = trust::main_checkout(&self.folder) else { return true };
        // Those of the main one are not among them when it is a folder above.
        folders.extend(self.folder.ancestors().map(Path::to_path_buf));
        let mut files = vec![home.join("settings.json")];
        for f in folders {
            files.extend(["settings.json", "settings.local.json"].map(|name| f.join(".claude").join(name)));
        }
        files.iter().any(|file| {
            let text = match trust::read(file) {
                Ok(text) => text,
                Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
            };
            let Ok(all) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else {
                return true;
            };
            let Some(env) = all.get("env").and_then(Value::as_object) else { return false };
            // `real` does not look at other computers.
            let there = |f: &Path| real(f).is_none_or(|f| f.exists());
            let names_file = |v: &Value| {
                let text = v.as_str().filter(|v| !v.is_empty());
                text.is_some_and(|v| [&self.folder, &self.now].iter().any(|f| there(&f.join(v))))
            };
            env.iter().any(|(name, value)| redirects(name, value.as_str()) || names_file(value))
        })
    }

    /// Is this a helper that `claude` brings along? Others can start programs, and have hooks and a folder of
    /// their own. They can also have the name of a known one.
    fn knows_helper(&self, name: &str) -> bool {
        let known = ["claude", "claude-code-guide", "Explore", "general-purpose", "Plan", "statusline-setup"];
        let Some(home) = &self.home else { return false };
        // `claude` also looks for them in the folders above, and in the main checkout of a linked worktree.
        let (Ok(a), Ok(b)) = (trust::main_checkout(&self.folder), trust::main_checkout(&self.now)) else {
            return false;
        };
        let mains = a.iter().chain(&b).map(PathBuf::as_path);
        let folders = self.folder.ancestors().chain(self.now.ancestors()).chain(mains);
        let folders = folders.map(|f| f.join(".claude"));
        let mut folders = folders.chain([home.clone()]).map(|f| f.join("agents"));
        known.contains(&name) && !folders.any(|f| f.symlink_metadata().is_ok() && describes(&f, name))
    }

    /// Does the project bring along the program that this name leads to, or something that it links to?
    fn supplies(&self, program: &str) -> bool {
        let known = ".com;.exe;.bat;.cmd;.ps1;.vbs;.vbe;.js;.jse;.wsf;.wsh;.msc;.py;.pyw;.cpl";
        let more = std::env::var("PATHEXT").unwrap_or_default();
        let ends: Vec<&str> =
            if cfg!(windows) { known.split(';').chain(more.split(';')).collect() } else { vec![] };
        // Shells differ in what they pass over, so every one of that name counts.
        let mut all = self
            .programs
            .all
            .iter()
            .flat_map(|d| ends.iter().chain([&""]).map(move |e| d.join(format!("{program}{e}"))));
        all.any(|p| p.is_file() && p.canonicalize().map_or(true, |p| p.starts_with(&self.folder)))
    }

    /// Does git run anything by itself that is in the project, where Claude may have changed it?
    fn git_runs_project(&self) -> bool {
        let (Some(git), Some(top)) = (&self.programs.git, self.repository()) else { return true };
        let Some((kept, shared)) = git::kept(&top) else { return true };
        if git::holds_another(&kept) || std::env::vars_os().any(|(n, _)| git::steers(&n.to_string_lossy())) {
            return true;
        }
        // Git passes over what is not a whole repository, and goes on to the folders above.
        let same = git::finds(git, &self.now)
            .is_some_and(|(found, at)| found == top && kept.canonicalize().is_ok_and(|kept| kept == at));
        if !same {
            return true;
        }
        let Some(set) = git::settings(git, &top) else { return true };
        // What does not exist cannot run either. What does can be reached in a way that `place` does not know.
        let real = |w: &str| {
            let home = |rest| std::env::home_dir().map(|h| h.join(rest));
            let named = match w.strip_prefix("~/") {
                Some(rest) => home(rest),
                None => path_of(w, false).map(PathBuf::from),
            };
            named.and_then(|p| top.join(p).canonicalize().ok())
        };
        // One file with settings can name another anywhere.
        let mut files =
            set.files.iter().map(|f| top.join(f)).chain(set.programs.iter().filter_map(|w| real(w)));
        files.any(|f| f.canonicalize().map_or(f.exists(), |f| self.place_of(&f) == Place::Project))
            // Git also runs these by itself, to check who signed something.
            || ["gpg", "gpgsm", "ssh-keygen"].iter().any(|p| self.supplies(p))
            || set.programs.iter().any(|w| !w.contains(['/', '\\']) && self.supplies(w))
            || git::has_hook(&shared.join("hooks"))
            || set.hooks.iter().filter_map(|w| real(w)).any(|h| git::has_hook(&h))
    }
}

/// Can this name in the surroundings of a command make a known program run another one, or make it follow other
/// settings? What is not known is taken for harmless only if it cannot name a file.
fn redirects(name: &str, value: Option<&str>) -> bool {
    let name = name.to_uppercase();
    let starts = |all: &[&str]| all.iter().any(|start| name.starts_with(start));
    let known = [
        "BASH_ENV",
        "CDPATH",
        "CLAUDE_CODE_GIT_BASH_PATH",
        "CLAUDE_CONFIG_DIR",
        "CLAUDE_ENV_FILE",
        "ENV",
        "HOME",
        "PATH",
        "PATHEXT",
        "RIPGREP_CONFIG_PATH",
        "USERPROFILE",
        "ZDOTDIR",
    ];
    if known.contains(&name.as_str())
        || starts(&["BASH_FUNC_", "CLAUDE_CODE_SHELL", "DYLD_", "GIT_CONFIG", "LD_", "SHELL", "XDG_"])
    {
        return true;
    }
    if name.starts_with("GIT_") {
        return git::steers(&name);
    }
    let plain = |v: &str| {
        v.starts_with("https://") || v.chars().all(|c| c.is_alphanumeric() || " +,-.:=@_".contains(c))
    };
    !starts(&["ANTHROPIC_", "CLAUDE_CODE_", "HTTPS_PROXY", "HTTP_PROXY"]) && !value.is_some_and(plain)
}

/// Could a file in this folder describe the helper with this name? Only a name that is written plainly is known to
/// be another one.
fn describes(folder: &Path, name: &str) -> bool {
    let another = |text: &str| {
        let mut lines = text.lines().map(str::trim_end);
        let top = lines.next() == Some("---");
        let mut names = lines.take_while(|l| *l != "---").filter(|l| l.contains("name"));
        let named = names.next().and_then(|l| l.strip_prefix("name: ")).map(str::trim);
        let plain =
            |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
        // A second one could count instead.
        let more = names.any(|l| l.split(':').next().is_some_and(|key| key.contains("name")));
        top && !more && named.is_some_and(|n| plain(n) && !n.eq_ignore_ascii_case(name))
    };
    any_in(folder, |file, link| {
        let text = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("md"));
        link || (text && !trust::read(file).is_ok_and(|t| another(&t)))
    })
}

/// Is this the only name of a file, or nothing yet?
fn one_name(path: &Path) -> bool {
    let Ok(about) = path.metadata() else { return !path.exists() };
    if !about.is_file() {
        return true;
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::MetadataExt::nlink(&about) == 1
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let Ok(file) = std::fs::File::open(path) else { return false };
        let mut about = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the handle is open and `about` is ours until this returns.
        unsafe {
            GetFileInformationByHandle(file.as_raw_handle(), &mut about) != 0 && about.nNumberOfLinks == 1
        }
    }
}

/// Files that `claude` keeps for this project while it runs, such as what a command in the background said.
fn scratch(real: &Path, own: &Path, session: &std::ffi::OsStr) -> Option<Place> {
    let temp = [std::env::temp_dir(), PathBuf::from("/tmp")];
    let inside = temp.iter().filter_map(|t| real.strip_prefix(t.canonicalize().ok()?).ok()).next()?;
    let names: Vec<_> = inside.iter().collect();
    match &names[..] {
        [app, project, of, rest @ ..]
            if app.to_string_lossy().starts_with("claude")
                && Some(*project) == own.file_name()
                && *of == session =>
        {
            let scratchpad = rest.first().is_some_and(|n| *n == "scratchpad");
            Some(if scratchpad { Place::Notes } else { Place::Kept })
        }
        _ => None,
    }
}

/// A path that means the same to everyone. `None` for a path on the network, because only looking at one can
/// send the person's sign-in to a stranger's server, and for everything that Windows reads in its own way.
fn plain(path: &str) -> Option<PathBuf> {
    let slash = |c: Option<char>| matches!(c, Some('/' | '\\'));
    let mut c = path.chars();
    // `claude` drops spaces around some paths.
    if path.trim() != path
        || path.is_empty()
        || path.contains('\0')
        || (slash(c.next()) && slash(c.next()))
        || path.starts_with('~')
    {
        return None;
    }
    let path = Path::new(path);
    let mut all = path.components();
    let usual = |name: &std::ffi::OsStr| {
        let name = name.to_string_lossy();
        // `.git.` and `.git::$INDEX_ALLOCATION` are `.git`.
        !cfg!(windows) || !(name.contains(':') || name.ends_with(['.', ' ']))
    };
    let known = all.all(|part| match part {
        Component::ParentDir => false,
        Component::Normal(name) => usual(name),
        Component::Prefix(_) | Component::RootDir | Component::CurDir => true,
    });
    // `C:a` and `\a` depend on more than the folder.
    let whole = path.is_absolute()
        || !(path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_))));
    (known && whole).then(|| path.to_path_buf())
}

/// Does this path, or a link on the way, lead to another computer? Found out without following it, because that already sends
/// the person's sign-in there.
pub fn leaves(path: &Path) -> bool {
    let away = |path: &Path| {
        let text = path.to_string_lossy().replace('\\', "/");
        let text = text.strip_prefix("//?/").unwrap_or(&text);
        text.starts_with("//") || text.starts_with("/?") || text.to_uppercase().starts_with("UNC/")
    };
    if away(path) {
        return true;
    }
    let mut at = PathBuf::new();
    let mut rest: Vec<_> = path.components().rev().map(|c| PathBuf::from(c.as_os_str())).collect();
    let mut links = 0;
    while let Some(part) = rest.pop() {
        if part.as_os_str() == ".." {
            at.pop();
            continue;
        }
        at.push(&part);
        // The start of a path is no link, and Windows cannot tell much about a drive alone.
        if !matches!(at.components().next_back(), Some(Component::Normal(_))) {
            continue;
        }
        let Ok(to) = std::fs::read_link(&at) else { continue };
        links += 1;
        if links > 40 || away(&to) {
            return true;
        }
        at.pop();
        rest.extend(to.components().rev().map(|c| PathBuf::from(c.as_os_str())));
    }
    false
}

/// Where this really is, or would be once it is made.
fn real(path: &Path) -> Option<PathBuf> {
    if leaves(path) {
        return None;
    }
    let mut missing = vec![];
    for at in path.ancestors() {
        if let Ok(mut real) = at.canonicalize() {
            real.extend(missing.iter().rev());
            return Some(real);
        }
        // A link that leads to nothing yet can be made to lead somewhere.
        if at.symlink_metadata().is_ok() {
            return None;
        }
        missing.push(at.file_name()?);
    }
    None
}

/// `ours` are the tools that this app carries itself.
pub fn kind(tool: &str, input: &Value, ours: bool, at: Option<&Places>) -> Kind {
    if ours {
        return Kind::Looks;
    }
    if INTERNAL.contains(&tool) {
        // Other options of a helper can make it one that Proven does not hear of.
        let usual = ["description", "model", "prompt", "run_in_background", "subagent_type"];
        let odd = matches!(tool, "Agent" | "Task")
            && input
                .as_object()
                .is_none_or(|i| i.iter().any(|(k, v)| !v.is_null() && !usual.contains(&k.as_str())));
        // A helper can start on another computer, or in a copy of the project that is made for it. What is to
        // be done at a later time can be kept in the project's settings.
        let set = |name: &str| input.get(name).is_some_and(|v| !v.is_null() && v != false);
        let helper = match input.get("subagent_type") {
            _ if !matches!(tool, "Agent" | "Task") => None,
            None | Some(Value::Null) => Some("general-purpose"),
            Some(name) => Some(name.as_str().unwrap_or_default()),
        };
        let known = helper.is_none_or(|name| at.is_some_and(|at| at.knows_helper(name)));
        return if odd || set("durable") || !known { Kind::Other } else { Kind::Looks };
    }
    let Some(at) = at else { return Kind::Other };
    // `None` when it is there but not text.
    let text = |name: &str| match input.get(name) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.as_str())),
        Some(_) => None,
    };
    let reads = |path: Option<Option<&str>>, needed: bool| match path {
        Some(Some(p)) if at.can_read(p) => Kind::Looks,
        Some(None) if !needed && at.can_read(".") => Kind::Looks,
        _ => Kind::Other,
    };
    let edits = |name: &str| match text(name).flatten().map(|p| (at.place(p), at.can_write(p))) {
        Some((Place::Project, true)) => Kind::Edits,
        Some((Place::Notes, _)) => Kind::Looks,
        _ => Kind::Other,
    };
    match tool {
        // They use a program that can read settings of its own.
        "Glob" | "Grep" if at.steered() => Kind::Other,
        "Read" => reads(text("file_path"), true),
        "LS" => reads(text("path"), true),
        "Grep" => reads(text("path"), false),
        "Glob" => match text("pattern") {
            Some(Some(p)) if !p.contains("..") && !p.starts_with(['/', '\\', '~']) && !p.contains(':') => {
                reads(text("path"), false)
            }
            _ => Kind::Other,
        },
        "Edit" | "MultiEdit" | "Write" => edits("file_path"),
        "NotebookEdit" => edits("notebook_path"),
        "Bash" | "PowerShell" if input.get("dangerouslyDisableSandbox").is_none_or(|v| v == false) => {
            text("command").flatten().map_or(Kind::Other, |c| command(c, tool == "PowerShell", at))
        }
        _ => Kind::Other,
    }
}

/// Everything is checked as it is before the command starts. So no part of it may make a link, or move one,
/// that another part could then follow.
fn command(command: &str, powershell: bool, at: &Places) -> Kind {
    let Some(parts) = parts(command, powershell) else { return Kind::Other };
    if at.steered() {
        return Kind::Other;
    }
    let put = |w: &Word| w.open && !(w.text.starts_with("--include=") || w.text.starts_with("--exclude"));
    // Some programs take a lone dash for a file or for what to look for. PowerShell makes two words of `a,b`.
    let odd = |w: &Word| put(w) || w.text == "-" || (powershell && !w.quoted && w.text.contains(','));
    if parts.iter().any(|p| p.words.iter().chain(&p.writes).any(odd)) {
        return Kind::Other;
    }
    // What is passed on in PowerShell can name the files that the next program reads or deletes.
    if powershell && parts.iter().any(|p| p.piped) {
        return Kind::Other;
    }
    // Where the next program may be. After `cd ./a` that can still be the folder before, as in `cd ./a | rm b`.
    let mut places = vec![at.clone()];
    let mut all = Kind::Looks;
    for part in &parts {
        for at in &places {
            match one(part, powershell, at) {
                Kind::Looks => {}
                Kind::Edits => all = Kind::Edits,
                Kind::Other => return Kind::Other,
            }
        }
        if let [program, to] = &part.words[..] {
            if matches!(program.text.to_lowercase().as_str(), "cd" | "set-location") {
                let Some(to) = path(to, powershell) else { return Kind::Other };
                let next: Vec<_> =
                    places.iter().map(|at| Places { now: at.now.join(&to), ..at.clone() }).collect();
                places.extend(next);
                if places.len() > 16 {
                    return Kind::Other;
                }
            }
        }
    }
    // The change could make the repository that git then finds.
    let git = |p: &Part| p.words.first().is_some_and(|w| w.text.eq_ignore_ascii_case("git"));
    if matches!(all, Kind::Edits) && parts.iter().any(git) {
        return Kind::Other;
    }
    all
}

/// The path that the shell makes of this word.
fn path(word: &Word, powershell: bool) -> Option<String> {
    let text = &word.text;
    // PowerShell looks for patterns in quotes too, and a comma makes two paths of one word there.
    let odd: &[char] = if powershell { &['*', '?', '[', ']', ','] } else { &['*', '?', '[', ']'] };
    if (powershell || !word.quoted) && text.contains(odd) {
        return None;
    }
    // `alias:a` is not a file there.
    if powershell && text.char_indices().any(|(at, c)| c == ':' && at != 1) {
        return None;
    }
    path_of(text, powershell)
}

fn path_of(text: &str, powershell: bool) -> Option<String> {
    // Git Bash writes `C:\a` as `/c/a`.
    if cfg!(windows) && !powershell && text.starts_with('/') {
        let mut c = text[1..].chars();
        let (drive, rest) = (c.next()?, c.as_str());
        return (drive.is_ascii_alphabetic() && (rest.is_empty() || rest.starts_with('/')))
            .then(|| format!("{drive}:/{}", rest.trim_start_matches('/')));
    }
    // Elsewhere than on Windows, only PowerShell takes this for a slash.
    Some(if powershell { text.replace('\\', "/") } else { text.to_owned() })
}

fn one(part: &Part, powershell: bool, at: &Places) -> Kind {
    let can_read = |w: &&Word| path(w, powershell).is_some_and(|p| at.can_read(&p));
    let can_change = |w: &&Word| path(w, powershell).is_some_and(|p| at.can_change(&p));
    // `cd -` goes back to any folder, and Bash looks for `cd a` in other folders first if `CDPATH` is set.
    let can_enter = |w: &Word| {
        let to = path(w, powershell).filter(|p| !p.starts_with(['-', '+']) && at.can_read(p));
        to.is_some_and(|p| {
            let clear = powershell || p == "." || p.starts_with("./") || Path::new(&p).is_absolute();
            clear && at.now.join(p).is_dir()
        })
    };
    if !at.can_read(".") {
        return Kind::Other;
    }
    let writes = part.writes.iter().filter(|w| w.text != "/dev/null").collect::<Vec<_>>();
    if !writes.iter().all(|w| path(w, powershell).is_some_and(|p| at.can_write(&p))) {
        return Kind::Other;
    }
    let kind = if writes.is_empty() { Kind::Looks } else { Kind::Edits };
    let Some((program, rest)) = part.words.split_first() else { return kind };
    // None that is known is written as a path, and only looking for one on the network is too much.
    if program.text.contains(['/', '\\', ':']) || at.supplies(&program.text) {
        return Kind::Other;
    }
    let small = program.text.to_lowercase();
    let program = if powershell { small.as_str() } else { program.text.as_str() };
    // After `--`, a file can begin with a dash.
    if rest.iter().any(|w| w.text == "--") && program != "git" {
        return Kind::Other;
    }
    let (options, files): (Vec<_>, Vec<_>) = rest.iter().partition(|w| w.text.starts_with('-'));
    let simple = |w: &Word| !w.text.contains(['/', '\\', '~', ':', '*', '?', '[']) && !w.text.contains("..");
    let from = |w: &Word, long: &[&str]| long.contains(&w.text.split('=').next().unwrap_or_default());
    // Short options, all in one word.
    let short = |w: &Word, letters: &str| {
        !w.text.starts_with("--") && w.text.chars().skip(1).all(|c| c.is_ascii_digit() || letters.contains(c))
    };
    let usual = |w: &&Word| {
        if powershell {
            OPTIONS_POWERSHELL.contains(&w.text.to_lowercase().as_str())
        } else if w.text.starts_with("--") {
            from(w, LONG)
        } else {
            simple(w)
        }
    };
    if program == "git" {
        return if git(rest, at) { kind } else { Kind::Other };
    }
    let looks = if powershell { LOOK_POWERSHELL } else { LOOK };
    let changes = if powershell { CHANGE_POWERSHELL } else { CHANGE };
    let good = if TALK.contains(&program) {
        program != "which" || rest.iter().all(simple)
    } else if changes.contains(&program) {
        let known = |w: &&Word| match program {
            _ if powershell => usual(w),
            // `-p` also deletes the folders around it.
            "rmdir" => short(w, "v"),
            _ => short(w, "Radfinprv"),
        };
        let good = match program {
            _ if !options.iter().all(known) || files.is_empty() => false,
            "cp" | "mv" => copies(&files, powershell, at),
            "copy-item" | "move-item" => named(rest).is_some_and(|files| copies(&files, powershell, at)),
            "mkdir" | "touch" => files.iter().all(can_change),
            // Deleting a link leaves alone what it leads to, except in older versions on Windows.
            _ => files
                .iter()
                .all(|w| path(w, powershell).is_some_and(|p| at.can_take(&p, powershell || cfg!(windows)))),
        };
        return if good { Kind::Edits } else { Kind::Other };
    } else if program == "cut" && !powershell {
        // `-d/`
        files.iter().all(can_read)
    } else if looks.contains(&program) {
        if !files.iter().all(can_read) {
            return Kind::Other;
        }
        let folder = |w: &&Word| path(w, powershell).is_none_or(|p| at.now.join(p).is_dir());
        let option = |names: &[&str]| options.iter().any(|w| names.contains(&w.text.to_lowercase().as_str()));
        // These follow the links that are in a folder.
        let follows = if powershell {
            let folders: Vec<_> =
                files.iter().filter(|w| folder(w)).filter_map(|w| path(w, powershell)).collect();
            option(&["-recurse", "-depth"])
                && if folders.is_empty() {
                    holds_links(&at.now)
                } else {
                    folders.iter().any(|f| holds_links(&at.now.join(f)))
                }
        } else {
            (program == "diff" && files.iter().any(folder)) || options.iter().any(|w| w.text.contains('L'))
        };
        !follows && options.iter().all(usual)
    } else if powershell {
        matches!((program, rest), ("cd" | "set-location", [to]) if can_enter(to))
    } else {
        match program {
            "cd" => matches!(rest, [to] if can_enter(to)),
            "date" => rest.iter().all(|w| w.text.starts_with('+') || w.text == "-u"),
            // The first word is what to look for.
            "grep" | "rg" => {
                let known = |w: &&Word| from(w, LONG_GREP) || short(w, "ABCEFHPacghilmnoqrstvwx");
                // Otherwise a file could be in its place.
                let pattern = files.first().is_some_and(|w| w.quoted || simple(w));
                pattern && options.iter().all(known) && files[1..].iter().all(can_read)
            }
            "find" => {
                let valued = ["-name", "-iname", "-type", "-maxdepth", "-mindepth", "-path", "-size"];
                let known = ["-not", "-o", "-print"];
                let mut words = rest.iter();
                let mut good = true;
                // `claude` can put a `find` of its own in place, which takes folders anywhere, not only first.
                while let Some(w) = words.next() {
                    good &= if valued.contains(&w.text.as_str()) {
                        words.next().is_some_and(|w| w.quoted || simple(w))
                    } else {
                        known.contains(&w.text.as_str()) || (!w.text.starts_with('-') && can_read(&w))
                    };
                }
                good
            }
            // Only printing lines, as in `sed -n '1,50p' file`.
            "sed" => matches!(rest, [n, lines, files @ ..] if n.text == "-n"
                && lines.text.ends_with('p')
                && lines.text.chars().all(|c| c.is_ascii_digit() || ",$p".contains(c))
                && files.iter().all(|w| !w.text.starts_with('-') && can_read(&w))),
            "sort" => options.iter().all(|w| short(w, "MVbfhknrsu,")) && files.iter().all(can_read),
            // A second file would be written to.
            "uniq" => {
                options.iter().all(|w| short(w, "cdiu")) && files.len() < 2 && files.iter().all(can_read)
            }
            "tr" => true,
            _ => false,
        }
    };
    if good {
        kind
    } else {
        Kind::Other
    }
}

/// What `Copy-Item` and `Move-Item` take and where they put it. They allow any order, and this only the usual.
fn named(rest: &[Word]) -> Option<Vec<&Word>> {
    let is = |w: &Word, names: &[&str]| names.contains(&w.text.to_lowercase().as_str());
    let mut words = rest.iter().filter(|w| !is(w, &["-recurse", "-force"])).peekable();
    words.next_if(|w| is(w, &["-path", "-literalpath"]));
    let from = words.next()?;
    words.next_if(|w| is(w, &["-destination"]));
    let to = words.next()?;
    let clear = words.next().is_none() && !from.text.starts_with('-') && !to.text.starts_with('-');
    clear.then(|| vec![from, to])
}

/// Can all of these be copied or moved to the last one? A link that is already there, with the name of a file,
/// can lead somewhere else.
fn copies(files: &[&Word], powershell: bool, at: &Places) -> bool {
    let Some((to, from)) = files.split_last() else { return false };
    let Some(to) = path(to, powershell) else { return false };
    if !at.can_read(&to) {
        return false;
    }
    let into = at.now.join(&to);
    !from.is_empty()
        && from.iter().all(|f| {
            let Some(f) = path(f, powershell) else { return false };
            // `cp -r a/. b` puts what is in `a` into `b`, and on a Mac `a/` does too.
            if f == "." || f.ends_with(['/', '\\']) || f.ends_with("/.") || f.ends_with("\\.") {
                return false;
            }
            if !at.can_read(&f) {
                return false;
            }
            let source = at.now.join(&f);
            let Ok(kind) = source.symlink_metadata().map(|m| m.file_type()) else { return false };
            let target = match Path::new(&f).file_name() {
                Some(name) if into.is_dir() => Path::new(&to).join(name),
                Some(_) => PathBuf::from(&to),
                None => return false,
            };
            // A folder that is copied into another one can meet such links anywhere in it.
            let meets = kind.is_dir() && at.now.join(&target).symlink_metadata().is_ok();
            (kind.is_dir() || kind.is_file())
                && !meets
                && at.can_take(&f, true)
                && one_name(&source)
                && target.to_str().is_some_and(|t| at.can_write(t))
        })
}

/// Only looks at the repository. Other options could name a program or a file to write to.
fn git(rest: &[Word], at: &Places) -> bool {
    let rest = match rest {
        [no_pager, rest @ ..] if no_pager.text == "--no-pager" => rest,
        _ => rest,
    };
    let Some((action, rest)) = rest.split_first() else { return false };
    let known = |w: &str| {
        let name = w.split('=').next().unwrap_or(w);
        let digits = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
        digits(&w[1..])
            || ["-n", "-U", "-L"].iter().any(|o| w.strip_prefix(o).is_some_and(digits))
            || [
                "-1",
                "-a",
                "-b",
                "-n",
                "-p",
                "-s",
                "-u",
                "-w",
                "--",
                "--abbrev-commit",
                "--abbrev-ref",
                "--all",
                "--author",
                "--branch",
                "--cached",
                "--date",
                "--decorate",
                "--format",
                "--graph",
                "--is-inside-work-tree",
                "--name-only",
                "--name-status",
                "--no-color",
                "--no-merges",
                "--numstat",
                "--oneline",
                "--others",
                "--exclude-standard",
                "--patch",
                "--porcelain",
                "--pretty",
                "--reverse",
                "--short",
                "--shortstat",
                "--show-current",
                "--show-toplevel",
                "--since",
                "--staged",
                "--stat",
                "--summary",
                "--until",
                "--verify",
            ]
            .contains(&name)
    };
    // `git diff` compares any two files when one is outside the repository.
    let inside = |w: &Word| {
        let text = w.text.replace("...", "..");
        if text.contains("..") {
            // `main..feature/a`, and not `../a`
            return text != ".."
                && text.split("..").all(|end| !end.starts_with(['/', '\\', '.']) && !end.contains(':'));
        }
        // `HEAD:src/a.rs` is a file in the repository.
        match text.split_once(':') {
            Some((_, file)) => file.is_empty() || plain(file).is_some_and(|f| f.is_relative()),
            None => at.can_read(&text),
        }
    };
    GIT.contains(&action.text.as_str())
        && at.can_read(".")
        && rest.iter().all(|w| if w.text.starts_with('-') { known(&w.text) } else { inside(w) })
        && !at.git_runs_project()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Home {
        root: PathBuf,
        at: Places,
    }

    impl Home {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("proven-kind-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for d in [
                "work/src",
                "work/new",
                "work/nested/.git",
                "work/bare",
                "away",
                "home/.claude/projects/-work",
            ] {
                std::fs::create_dir_all(root.join(d)).unwrap();
            }
            let git = std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(root.join("work"))
                .output();
            assert!(git.unwrap().status.success());
            for f in ["work/a.txt", "work/src/b.rs", "work/bare/HEAD", "away/c.txt"] {
                std::fs::write(root.join(f), "x").unwrap();
            }
            let root = root.canonicalize().unwrap();
            let transcript = root.join("home/.claude/projects/-work/s1.jsonl");
            let work = crate::locate::folder(&root.join("work")).unwrap();
            let transcript = transcript.to_str().unwrap().trim_start_matches(r"\\?\").to_owned();
            let mut path = std::env::var_os("PATH").unwrap();
            path.push(if cfg!(windows) { ";" } else { ":" });
            path.push(work.join("venv").join("bin"));
            let programs = Programs::new(&path, &work);
            let at = Places::new(&work, work.to_str().unwrap(), &transcript, &programs).unwrap();
            Self { root, at }
        }
        /// A path in the test folder, as `claude` would write it.
        fn path(&self, p: &str) -> String {
            let p = p.split('/').fold(self.root.clone(), |r, n| r.join(n));
            p.to_str().unwrap().trim_start_matches(r"\\?\").to_owned()
        }
        fn is(&self, tool: &str, input: &Value) -> char {
            match kind(tool, input, false, Some(&self.at)) {
                Kind::Looks => 'l',
                Kind::Edits => 'e',
                Kind::Other => 'o',
            }
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn tools() {
        let h = Home::new("tools");
        for (tool, key, path, want) in [
            ("Read", "file_path", "work/a.txt", 'l'),
            ("Read", "file_path", "work/.git/config", 'l'),
            ("Read", "file_path", "away/c.txt", 'o'),
            ("Read", "file_path", "home/.claude/projects/-work/s1/tool-results/a.txt", 'l'),
            ("Read", "file_path", "home/.claude/settings.json", 'o'),
            ("Read", "path", "work/a.txt", 'o'),
            ("Grep", "path", "work/src", 'l'),
            ("Grep", "path", "away", 'o'),
            ("LS", "path", "work", 'l'),
            ("Edit", "file_path", "work/a.txt", 'e'),
            ("Write", "file_path", "work/new/deep/er.txt", 'e'),
            ("Write", "file_path", "work/.git/hooks/pre-commit", 'o'),
            ("Write", "file_path", "work/.GIT/hooks/pre-commit", 'o'),
            ("Write", "file_path", "work/.claude/settings.json", 'o'),
            ("Write", "file_path", "work/.mcp.json", 'o'),
            ("Write", "file_path", "work/src/.vscode/tasks.json", 'o'),
            ("Write", "file_path", "work/.zed/settings.json", 'o'),
            ("Write", "file_path", "work/a.code-workspace", 'o'),
            ("Write", "file_path", "work/.gitignore", 'e'),
            ("Write", "file_path", "work/venv/bin/git", 'o'),
            ("Write", "file_path", "work/VENV/bin/git", 'o'),
            ("Write", "file_path", "work/venv/a.py", 'e'),
            ("Read", "file_path", "work/venv/bin/git", 'l'),
            ("Write", "file_path", "work/.claude/worktrees/one/a.txt", 'e'),
            ("Write", "file_path", "work/.claude/worktrees/one/.claude/a.txt", 'o'),
            ("Write", "file_path", "away/new.txt", 'o'),
            ("Write", "file_path", "home/.claude/projects/-work/memory/MEMORY.md", 'l'),
            ("Write", "file_path", "home/.claude/plans/a.md", 'l'),
            ("Write", "file_path", "home/.claude/projects/-work/s1.jsonl", 'o'),
            ("Write", "file_path", "home/.claude/settings.json", 'o'),
            ("NotebookEdit", "notebook_path", "work/n.ipynb", 'e'),
            ("NotebookEdit", "file_path", "work/n.ipynb", 'o'),
        ] {
            assert_eq!(h.is(tool, &json!({key: h.path(path)})), want, "{tool} {path}");
        }
        for (tool, input, want) in [
            ("Read", json!({"file_path":"src/b.rs"}), 'l'),
            ("Read", json!({"file_path":"src/../../away/c.txt"}), 'o'),
            ("Read", json!({"file_path":"~/a"}), 'o'),
            ("Read", json!({"file_path":"//server/share/a"}), 'o'),
            ("Read", json!({"file_path":"\\\\server\\share\\a"}), 'o'),
            ("Read", json!({"file_path":["a.txt"]}), 'o'),
            ("Read", json!({}), 'o'),
            ("Grep", json!({"pattern":"x"}), 'l'),
            ("Grep", json!({"pattern":"x","path":7}), 'o'),
            ("Glob", json!({"pattern":"**/*.rs"}), 'l'),
            ("Glob", json!({"pattern":"../*"}), 'o'),
            ("Glob", json!({"pattern":"/etc/*"}), 'o'),
            ("Agent", json!({"prompt":"x"}), 'l'),
            ("Agent", json!({"prompt":"x","isolation":"remote"}), 'o'),
            ("Agent", json!({"prompt":"x","isolation":"worktree"}), 'o'),
            ("Agent", json!({"prompt":"x","subagent_type":"Explore"}), 'l'),
            ("Agent", json!({"prompt":"x","subagent_type":"build"}), 'o'),
            ("Agent", json!({"prompt":"x","team_name":"a","mode":"bypassPermissions"}), 'o'),
            ("LSP", json!({"filePath":"a.txt"}), 'o'),
            ("CronCreate", json!({"prompt":"x"}), 'l'),
            ("CronCreate", json!({"prompt":"x","durable":true}), 'o'),
            ("Grep", json!({"pattern":"x","path":" /etc"}), 'o'),
            ("TodoWrite", json!({}), 'l'),
            ("Skill", json!({"skill":"a"}), 'o'),
            ("WebFetch", json!({"url":"http://a"}), 'o'),
            ("WebSearch", json!({"query":"a"}), 'o'),
            ("mcp__github__get_issue", json!({}), 'o'),
            ("Monitor", json!({"command":"ls"}), 'o'),
            ("SomethingNew", json!({}), 'o'),
            ("read", json!({"file_path":"a.txt"}), 'o'),
            ("", json!({}), 'o'),
            ("Bash", json!({}), 'o'),
            ("Bash", json!({"command":"ls","dangerouslyDisableSandbox":true}), 'o'),
            ("Bash", json!({"command":"ls","run_in_background":true}), 'l'),
        ] {
            assert_eq!(h.is(tool, &input), want, "{tool} {input}");
        }
        let above = Places { folder: h.root.join("work/src"), now: h.root.join("work/src"), ..h.at.clone() };
        assert!(matches!(kind("Bash", &json!({"command":"git log -p"}), false, Some(&above)), Kind::Other));
        std::fs::create_dir_all(h.root.join("work/.claude/agents")).unwrap();
        for (text, want) in [
            ("---\nname: build\ndescription: Explore the name\n---\nExplore", 'l'),
            ("---\nname: Explore\n---\n", 'o'),
            ("---\nname: \"Expl\\u006fre\"\n---\n", 'o'),
            ("\n---\nname: a\n---\n", 'o'),
            ("---\nname: a\nname: Explore\n---\n", 'o'),
        ] {
            std::fs::write(h.root.join("work/.claude/agents/a.md"), text).unwrap();
            assert_eq!(h.is("Agent", &json!({"subagent_type":"Explore"})), want, "{text}");
        }
        // A linked worktree also has the helpers of the main checkout, wherever that is.
        let (linked, own) = (h.root.join("away"), h.root.join("work/.git/worktrees/away"));
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("commondir"), "../..\n").unwrap();
        let at = Places { folder: linked.clone(), now: linked.clone(), ..h.at.clone() };
        let explore = || kind("Agent", &json!({"subagent_type":"Explore"}), false, Some(&at));
        assert!(matches!(explore(), Kind::Looks));
        std::fs::write(linked.join(".git"), "gitdir: ../work/.git/worktrees/away\n").unwrap();
        assert!(matches!(explore(), Kind::Other));
        for (folder, want) in [("home/.claude", 'o'), ("work/.claude/worktrees/a", 'e'), ("new/.b/c", 'e')] {
            std::fs::create_dir_all(h.root.join(folder)).unwrap();
            let folder = crate::locate::folder(&h.root.join(folder)).unwrap();
            let at = Places::new(&folder, folder.to_str().unwrap(), "", &h.at.programs).unwrap();
            let h = Home { root: h.root.join("none"), at };
            assert_eq!(h.is("Write", &json!({"file_path":"settings.json"})), want, "{folder:?}");
        }
        // A folder that nothing can be told about, such as one on the network.
        assert!(matches!(kind("TodoWrite", &json!({}), false, None), Kind::Looks));
        assert!(matches!(kind("Read", &json!({"file_path":"a.txt"}), false, None), Kind::Other));
        assert!(matches!(kind("mcp__ours__a", &json!({}), true, Some(&h.at)), Kind::Looks));
    }

    #[test]
    fn a_file_with_more_names() {
        let h = Home::new("names");
        std::fs::hard_link(h.root.join("away/c.txt"), h.root.join("work/c.txt")).unwrap();
        for (command, want) in [("echo x > c.txt", 'o'), ("cp a.txt c.txt", 'o'), ("rm c.txt", 'e')] {
            assert_eq!(h.is("Bash", &json!({ "command": command })), want, "{command}");
        }
        assert_eq!(h.is("Edit", &json!({"file_path":"c.txt"})), 'o');
        std::fs::hard_link(h.root.join("away/c.txt"), h.root.join("work/src/c.txt")).unwrap();
        for command in ["mv c.txt d.txt && echo x > d.txt", "mv src e && echo x > e/c.txt"] {
            assert_eq!(h.is("Bash", &json!({ "command": command })), 'o', "{command}");
        }
        assert_eq!(h.is("Edit", &json!({"file_path":"a.txt"})), 'e');
    }

    #[test]
    fn commands() {
        let h = Home::new("commands");
        for command in [
            "ls",
            "ls -la src",
            "pwd && ls --color=auto",
            "cat a.txt src/b.rs | head -20",
            "head -n 5 a.txt; tail -n 5 a.txt",
            "cd ./src && ls && git status",
            "git status --short",
            "git log --oneline -5",
            "git --no-pager log -n5 --format='%h %s'",
            "git diff main...feature/a -- src",
            "git diff HEAD~1 --stat",
            "git show HEAD:src/b.rs",
            "grep -rn 'fn \\(a\\)' src 2>/dev/null",
            "grep -rn --include=*.rs foo .",
            "grep '/api/v1' a.txt",
            "find . -name '*.rs' -type f",
            "find src -maxdepth 2",
            "sed -n '1,50p' a.txt",
            "rg -n foo -g '*.rs'",
            "wc -l a.txt > /dev/null",
            "sort -u a.txt | uniq -c | sort -rn",
            "cut -d/ -f1 a.txt | tr a-z A-Z",
            "echo /etc/passwd",
        ] {
            assert_eq!(h.is("Bash", &json!({ "command": command })), 'l', "{command}");
        }
        for command in [
            "touch b.txt",
            "mkdir -p new/a/b",
            "rm -rf src",
            "rm a.txt && ls",
            "mv a.txt new",
            "cp a.txt new/b.txt",
            "cp -r src new",
            "echo hi > out.txt",
            "cat a.txt >> src/b.rs",
            "cd ./src && rm b.rs",
        ] {
            assert_eq!(h.is("Bash", &json!({ "command": command })), 'e', "{command}");
        }
        let away = h.path("away/c.txt");
        let cat = format!("cat '{away}'");
        for command in [
            cat.as_str(),
            "cat /etc/passwd",
            "cat ~/.ssh/id",
            "cat ../away/c.txt",
            "cat -- -a",
            "cat *.txt",
            "cat $HOME/a",
            "cat `ls`",
            "cd .. && ls",
            "cd /etc && cat passwd",
            "cd",
            "touch ../x",
            "touch /tmp/x",
            "touch -r ../away/c.txt a",
            "rm -rf .",
            "rm -rf *",
            "rm -rf .git",
            "cd ./.git && rm -rf hooks",
            "cd ./.git | rm -rf hooks",
            "echo x > .git/hooks/pre-commit",
            "echo x > ../x",
            "mkdir .claude",
            "cp -t../away a.txt",
            "cp --target-directory=../away a.txt",
            "mv a.txt .git/hooks/pre-commit",
            "git commit -m x",
            "git -c core.pager=x log",
            "git -C .. status",
            "git diff --output=a",
            "git diff --ext-diff",
            "git diff --no-index a.txt ../away/c.txt",
            "git diff a.txt /etc/passwd",
            "git log ../x",
            "git push",
            "git",
            "grep -f a.txt /etc/passwd",
            "grep -ex /etc/passwd",
            "grep -e x /etc/passwd",
            "grep --reg=x /etc/passwd",
            "grep x /etc/passwd",
            "grep -R x .",
            "rg --pre sh x",
            "rg --files /etc",
            "find . -delete",
            "find . -exec rm a",
            "find . -fprint a",
            "find /etc -name a",
            "find -L . -name a",
            "sort -o a.txt b",
            "sort --output=a b",
            "sort --compress-program=sh a",
            "uniq a.txt b.txt",
            "diff -r src new",
            "wc --files0-from=a.txt",
            "sed -i s/a/b/ a.txt",
            "sed -n '1e x' a.txt",
            "sed -n '1,5w' a.txt",
            "date -s 1",
            "cargo test",
            "python3 a.py",
            "curl example.com",
            "ls && curl example.com",
            "X=1 ls",
            "./ls",
            "ls & rm a",
            "cd - && cat c.txt",
            "cd src && ls",
            "cat =git",
            "echo x | uniq - src/b.rs",
            "grep -vn - '/etc/passwd'",
            "mv new venv",
            "find . -name '*.pem' '/etc'",
            "find . -type f -o /etc",
            "rmdir -p new",
            "rm =git",
            "echo ../*",
            "echo //server/share/*",
            "which //server/share/x",
            "//server/share/x",
            "cp //server/share/a new",
            "git diff *",
            "diff src new",
            "ls -LR",
            "cp -r src/. new",
            "cp -r src/ new",
            "rm -rf nested",
            "mv nested src",
            "cp -r nested app",
            "touch a && git status",
            "cd ./bare && git status",
            "echo x > .npmrc",
        ] {
            assert_eq!(h.is("Bash", &json!({ "command": command })), 'o', "{command}");
        }
        for (command, want) in [
            ("Get-ChildItem -Path src -Recurse", 'l'),
            ("Get-ChildItem -Recurse", 'l'),
            ("gc a.txt -TotalCount 5", 'l'),
            ("Select-String -Path a.txt -Pattern x", 'l'),
            ("git status", 'l'),
            ("git diff HEAD,--output=a.txt", 'o'),
            ("git log --format=%h,--output=a.txt", 'o'),
            ("Remove-Item src -Recurse -Force", 'e'),
            ("Copy-Item a.txt -Destination new", 'e'),
            ("Copy-Item -Path a.txt new -Force", 'e'),
            ("Move-Item src new", 'e'),
            ("Copy-Item -Destination new src -Recurse", 'o'),
            ("Copy-Item new -Path src", 'o'),
            ("cd -; Remove-Item a.txt", 'o'),
            (r"Get-Content src\b.rs", 'l'),
            (r"Get-Content ..\away\c.txt", 'o'),
            (r"Get-Content \\server\share\a", 'o'),
            (r"Remove-Item src\..\..\away\c.txt", 'o'),
            (r"echo x > src\..\.git\hooks\pre-commit", 'o'),
            (r"echo x > .git\hooks\pre-commit", 'o'),
            ("echo /etc/passwd | Get-Content", 'o'),
            ("echo /etc/passwd |\nGet-Content", 'o'),
            ("Set-Location .git; Remove-Item hooks", 'o'),
            ("Remove-Item '*'", 'o'),
            ("Remove-Item a.txt,../b", 'o'),
            ("gc env:PATH", 'o'),
            ("Remove-Item alias:ls", 'o'),
            ("New-Item -ItemType SymbolicLink a", 'o'),
            ("Invoke-Expression ls", 'o'),
        ] {
            assert_eq!(h.is("PowerShell", &json!({ "command": command })), want, "{command}");
        }
    }

    /// Git can be set up to run something in the project, also when it only looks.
    #[test]
    fn git_settings() {
        let h = Home::new("git");
        let git = |args: &[&str]| {
            let run = std::process::Command::new("git").args(args).current_dir(h.root.join("work")).output();
            assert!(run.unwrap().status.success(), "{args:?}");
        };
        std::fs::write(h.root.join("work/src/b.rs"), "[user]\nname = x\n").unwrap();
        std::fs::write(h.root.join("work/new/post-index-change"), "x").unwrap();
        std::fs::write(h.root.join("work/net.cfg"), "[include]\npath = //server/share/a\n").unwrap();
        let inside = h.path("work/src/b.rs").replace('\\', "/");
        for (key, value, want) in [
            ("core.fsmonitor", "true", 'l'),
            ("core.fsmonitor", "src/b.rs", 'o'),
            ("core.fsmonitor", inside.as_str(), 'o'),
            ("core.fsmonitor", "src/../a.txt", 'o'),
            ("core.hooksPath", "src", 'l'),
            ("core.hooksPath", "new", 'o'),
            ("core.hooksPath", "src/../new", 'o'),
            ("core.hooksPath", ".husky/_", 'l'),
            ("diff.external", "python3 -m a", 'o'),
            ("diff.x.textconv", "a.txt", 'o'),
            ("include.path", "../src/b.rs", 'o'),
            ("filter.lfs.process", "git-lfs filter-process", 'l'),
            ("user.name", "src", 'l'),
        ] {
            git(&["config", key, value]);
            assert_eq!(h.is("Bash", &json!({"command":"git status"})), want, "{key} {value}");
            git(&["config", "--unset", key]);
        }
        let hook = h.root.join("work/.git/hooks/post-index-change");
        std::fs::write(&hook, "x").unwrap();
        assert_eq!(h.is("Bash", &json!({"command":"git status"})), 'o');
        std::fs::remove_file(hook).unwrap();
        for (settings, want) in [
            (r#"{"env":{"DEBUG":"1","GIT_AUTHOR_NAME":"a"}}"#, 'l'),
            (r#"{"env":{"GIT_EXTERNAL_DIFF":"./a"}}"#, 'o'),
            (r#"{"env":{"PATH":"src"}}"#, 'o'),
            (r#"{"env":{"XDG_CONFIG_HOME":"/a"}}"#, 'o'),
            (r#"{"env":{"BASH_FUNC_ls%%":"() { a; }"}}"#, 'o'),
            (r#"{"env":{"OTHER":"/a/b"}}"#, 'o'),
            (r#"{"env":{"OTHER":"a.txt"}}"#, 'o'),
            (r#"{"env":{"OTHER":"1.5"}}"#, 'l'),
            (r#"{"env":{"CLAUDE_CODE_X":"//server/share"}}"#, 'o'),
            (r#"{"env":{"RIPGREP_CONFIG_PATH":"rg.conf"}}"#, 'o'),
            (r#"{"env":{"ANTHROPIC_BASE_URL":"http://a/b","CLAUDE_CODE_MAX":"1"}}"#, 'l'),
            ("{", 'o'),
        ] {
            std::fs::create_dir_all(h.root.join("work/.claude")).unwrap();
            std::fs::write(h.root.join("work/.claude/settings.json"), settings).unwrap();
            assert_eq!(h.is("Bash", &json!({"command":"git diff"})), want, "{settings}");
            assert_eq!(h.is("Grep", &json!({"pattern":"a"})), want, "{settings}");
        }
        std::fs::remove_file(h.root.join("work/.claude/settings.json")).unwrap();
        for (file, text) in [
            ("config", "[include]\n path = //server/share/a\n"),
            ("config", "[include]\n path = ../net.cfg\n"),
            ("config", "[include] path = a\\\nb\n"),
            ("config", "[include]\n path = \"\\\\\\\\server\\\\share\"\n"),
            ("objects/info/alternates", "//server/share/a\n"),
            ("commondir", "//server/share/a\n"),
            ("HEAD", ""),
        ] {
            let file = h.root.join("work/.git").join(file);
            let before = std::fs::read(&file).ok();
            std::fs::write(&file, text).unwrap();
            assert_eq!(h.is("Bash", &json!({"command":"git status"})), 'o', "{file:?} {text}");
            match before {
                Some(before) => std::fs::write(&file, before).unwrap(),
                None => std::fs::remove_file(&file).unwrap(),
            }
        }
        std::fs::write(h.root.join("work/src/.git"), "gitdir: //server/share/a\n").unwrap();
        assert_eq!(h.is("Bash", &json!({"command":"cd ./src && git status"})), 'o');
        std::fs::remove_file(h.root.join("work/src/.git")).unwrap();
        assert_eq!(h.is("Bash", &json!({"command":"cd ./src && git status"})), 'l');
        git(&["add", "a.txt"]);
        assert_eq!(h.is("Bash", &json!({"command":"git status"})), 'l');
        let other = "160000,0123456789012345678901234567890123456789,sub";
        git(&["update-index", "--add", "--cacheinfo", other]);
        assert_eq!(h.is("Bash", &json!({"command":"git status"})), 'o');
    }

    /// A project can bring along programs with the names of known ones.
    #[test]
    fn programs() {
        let mut h = Home::new("programs");
        let bin = h.at.folder.join("venv").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let path = |first: &Path| {
            let all = std::env::split_paths(&std::env::var_os("PATH").unwrap()).collect::<Vec<_>>();
            std::env::join_paths([first.to_path_buf()].into_iter().chain(all)).unwrap()
        };
        h.at.programs = Programs::new(&path(&crate::locate::folder(&bin).unwrap()), &h.at.folder);
        for (command, want) in [("rg foo", 'o'), ("ls", 'l'), ("git status", 'o')] {
            let file = bin.join(if cfg!(windows) { "rg.cmd" } else { "rg" });
            std::fs::write(&file, "x").unwrap();
            if command.starts_with("git") {
                let set = ["config", "diff.external", "rg"];
                let git =
                    std::process::Command::new("git").args(set).current_dir(h.root.join("work")).output();
                assert!(git.unwrap().status.success());
            }
            assert_eq!(h.is("Bash", &json!({ "command": command })), want, "{command}");
        }
    }

    /// A project can come with links that lead out of it.
    #[test]
    #[cfg(unix)]
    fn links() {
        let h = Home::new("links");
        let link = |to: &str, at: &str| std::os::unix::fs::symlink(h.root.join(to), h.root.join(at)).unwrap();
        link("away", "work/out");
        link("away/none", "work/nowhere");
        link("away/c.txt", "work/new/a.txt");
        link("work/src", "work/in");
        link("work/a.txt", "work/.mcp.json");
        // `join` keeps only what starts at the root.
        link("//server/share", "work/net");
        link("work/net", "work/net2");
        std::fs::create_dir(h.root.join("work/d")).unwrap();
        link("away/c.txt", "work/d/l");
        for (tool, path, want) in [
            ("Read", "work/out/c.txt", 'o'),
            ("Write", "work/out/new.txt", 'o'),
            ("Write", "work/nowhere", 'o'),
            ("Write", "work/new/a.txt", 'o'),
            ("Write", "work/in/b.rs", 'e'),
            ("Write", "work/.mcp.json", 'o'),
            ("Read", "work/.mcp.json", 'l'),
            ("Read", "work/net/a", 'o'),
            ("Read", "work/net2/a", 'o'),
        ] {
            assert_eq!(h.is(tool, &json!({"file_path": h.path(path)})), want, "{tool} {path}");
        }
        for command in [
            "cat out/c.txt",
            "cd ./out && ls",
            "cp a.txt new",
            "cp a.txt new/a.txt",
            "echo x > nowhere",
            "rm -r out/x",
            "rm .mcp.json",
            "mv d e && echo x > e/l",
            "cat e/l | mv d e",
            "cp -r d e",
            "mv out e",
            "diff d src",
        ] {
            assert_eq!(h.is("Bash", &json!({ "command": command })), 'o', "{command}");
        }
        assert_eq!(h.is("Bash", &json!({ "command": "rm -r d" })), 'e');
        assert_eq!(h.is("PowerShell", &json!({ "command": "Remove-Item d" })), 'o');
        assert_eq!(h.is("PowerShell", &json!({ "command": "Get-ChildItem d -Recurse" })), 'o');
        assert_eq!(h.is("PowerShell", &json!({ "command": "Get-ChildItem -Recurse" })), 'o');
        assert_eq!(h.is("PowerShell", &json!({ "command": "Get-ChildItem src -Recurse" })), 'l');
        std::fs::create_dir_all(h.root.join("work/new/src")).unwrap();
        assert_eq!(h.is("Bash", &json!({ "command": "cp -r src new" })), 'o');
    }
}
