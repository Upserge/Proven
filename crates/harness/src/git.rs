//! What git is set up to run by itself, for example when it only shows what changed.
use std::path::Path;
use std::process::{Command, Stdio};

/// The words in git's settings that can name a program or a folder with programs. `None` if that cannot be told.
pub fn runs(git: &Path, folder: &Path) -> Option<Vec<String>> {
    let mut c = Command::new(git);
    // This only reads the settings, from every place where git looks for them.
    c.args(["config", "--list", "--null"]).current_dir(folder).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    let said = c.output().ok().filter(|o| o.status.success())?;
    let all = String::from_utf8(said.stdout).ok()?;
    let mut found = vec![];
    for (key, value) in all.split('\0').filter_map(|s| s.split_once('\n')) {
        if starts_programs(key) {
            // What the shell would put in place of these is not known.
            if value.contains(['$', '`']) {
                return None;
            }
            let apart = |c: char| c.is_whitespace() || ";&|()<>=\"'".contains(c);
            found.extend(value.split(apart).chain([value]).filter(|w| !w.is_empty()).map(str::to_owned));
        }
    }
    Some(found)
}

/// Git writes the first and last part of a key in small letters.
fn starts_programs(key: &str) -> bool {
    let last = key.rsplit('.').next().unwrap_or_default();
    match key.split('.').next().unwrap_or_default() {
        "core" => ["askpass", "fsmonitor", "gitproxy", "hookspath", "pager", "sshcommand"].contains(&last),
        "diff" => ["command", "external", "textconv"].contains(&last),
        "filter" => ["clean", "process", "smudge"].contains(&last),
        "pager" => true,
        _ => ["helper", "program", "uploadpack"].contains(&last),
    }
}
