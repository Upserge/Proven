//! What git is set up to run by itself, for example when it only shows what changed.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What decides which programs git runs by itself.
#[derive(Debug, Default, PartialEq)]
pub struct Settings {
    /// The files that the settings are in.
    pub files: Vec<PathBuf>,
    /// Programs, and folders with programs.
    pub programs: Vec<String>,
}

/// Git's settings in this folder. `None` if they cannot be read, or if they hold anything but plain names and
/// paths where git takes a program: a command can find what it runs in too many ways.
pub fn settings(git: &Path, folder: &Path) -> Option<Settings> {
    let mut c = Command::new(git);
    // This only reads, from every place where git looks for settings.
    c.args(["config", "--list", "--show-origin", "--null"]).current_dir(folder);
    c.stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    let said = c.output().ok().filter(|o| o.status.success())?;
    read(&String::from_utf8(said.stdout).ok()?)
}

fn read(said: &str) -> Option<Settings> {
    let mut all = Settings::default();
    let mut words = said.split('\0');
    while let (Some(from), Some(entry)) = (words.next(), words.next()) {
        match from.strip_prefix("file:").map(PathBuf::from) {
            Some(file) if !all.files.contains(&file) => all.files.push(file),
            Some(_) => {}
            // From the surroundings of this app, which `claude` cannot change.
            None if from == "command line:" => {}
            None => return None,
        }
        // Without a value, it is "true".
        let (key, value) = entry.split_once('\n').unwrap_or((entry, "true"));
        // Git writes the first and last part of a key in small letters.
        let last = key.rsplit('.').next().unwrap_or_default();
        let program = match key.split('.').next().unwrap_or_default() {
            "core" => last == "fsmonitor" || last == "hookspath",
            "diff" => ["command", "external", "textconv"].contains(&last),
            "filter" => ["clean", "process", "smudge"].contains(&last),
            "gpg" => last == "program",
            // Git then gets what is missing from elsewhere, with the help of more programs.
            "remote" if last == "promisor" => return None,
            _ => false,
        };
        // Most have this for large files.
        let large_files = value.strip_prefix("git-lfs ").is_some_and(|rest| {
            rest.split(' ').all(|w| ["clean", "smudge", "filter-process", "--skip", "--", "%f"].contains(&w))
        });
        if !program || ["", "true", "false"].contains(&value) || large_files {
            continue;
        }
        if !value.chars().all(|c| c.is_alphanumeric() || "-_./\\:~".contains(c)) {
            return None;
        }
        all.programs.push(value.to_owned());
    }
    Some(all)
}

/// Could there be a repository in this one? Git goes into it and follows its settings too. This looks for how
/// git's list of files marks one, which something else in it can look like by chance.
pub fn holds_another(top: &Path) -> bool {
    let at = top.join(".git");
    let at = match std::fs::read_to_string(&at) {
        Ok(text) => match text.strip_prefix("gitdir:") {
            Some(to) => top.join(to.trim()),
            None => return true,
        },
        Err(_) => at,
    };
    let Ok(files) = std::fs::read_dir(&at) else { return true };
    // A list in two parts.
    if files.flatten().any(|f| f.file_name().to_string_lossy().starts_with("sharedindex.")) {
        return true;
    }
    match std::fs::read(at.join("index")) {
        Ok(list) => list.windows(4).any(|w| w == [0, 0, 0xE0, 0]),
        // Nothing was added yet.
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_names_are_understood() {
        let value = |key: &str, v: &str| read(&format!("file:a\0{key}\n{v}\0")).map(|s| s.programs);
        for v in ["true", "", "git-lfs filter-process", "git-lfs smudge --skip -- %f"] {
            assert_eq!(value("filter.x.process", v), Some(vec![]), "{v}");
        }
        for v in ["astextplain", "C:/a/b.exe", "~/hooks", ".husky/_"] {
            assert_eq!(value("core.hookspath", v), Some(vec![v.to_owned()]), "{v}");
        }
        for v in ["python3 -m a", "'a b/c'", "$HOME/a", "sh a", "git-lfs clean -- %f; a", "a\nb"] {
            assert_eq!(value("diff.external", v), None, "{v}");
        }
        assert_eq!(value("user.name", "a b"), Some(vec![]));
        assert_eq!(value("remote.origin.promisor", "true"), None);
        assert_eq!(read("blob:a\0user.name\nb\0"), None);
    }
}
