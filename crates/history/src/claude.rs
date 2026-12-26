//! The files `claude` keeps about a session. Learned by watching it, and its layout may change, so
//! this looks for names that contain the session ID instead of expecting an exact place.
use crate::{at, files, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Where `claude` keeps its files.
#[derive(Debug, Clone)]
pub struct Claude {
    /// Usually `.claude` in the person's home folder.
    pub home: PathBuf,
    /// Its folder for temporary files, which can hold images from a chat.
    pub temp: Option<PathBuf>,
}

impl Claude {
    /// Works out both places from the environment that `claude` will be started with.
    pub fn usual(var: impl Fn(&str) -> Option<OsString>) -> Option<Self> {
        let get = |k: &str| var(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = get("CLAUDE_CONFIG_DIR")
            .or_else(|| Some(get(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?.join(".claude")))?;
        let moved = get("CLAUDE_CODE_TMPDIR");
        #[cfg(windows)]
        let temp = moved.or_else(|| get("TEMP")).map(|t| t.join("claude"));
        #[cfg(unix)]
        let temp = {
            use std::os::unix::fs::MetadataExt;
            let base = moved.or_else(|| get("TMPDIR")).unwrap_or_else(|| "/tmp".into());
            home.ancestors()
                .find_map(|p| std::fs::metadata(p).ok())
                .map(|m| base.join(format!("claude-{}", m.uid())))
        };
        Some(Self { home, temp })
    }

    /// The transcript `claude` itself keeps for this session, if it has not cleaned it up.
    pub(crate) fn transcript(&self, s: &Session) -> Result<Option<PathBuf>> {
        let name = format!("{}.jsonl", s.0);
        let mut found = files::list(&self.home.join("projects"))?;
        found.iter_mut().for_each(|p| p.push(&name));
        found.retain(|p| p.is_file());
        // The same session can be in two folders after a move. The newest one is the one in use.
        Ok(found.into_iter().max_by_key(|p| files::changed(p)))
    }

    /// Everything named after this session: transcripts, helper agents, saved edits, images.
    pub(crate) fn traces(&self, s: &Session) -> Result<Vec<PathBuf>> {
        let mut found = Vec::new();
        for root in [Some(&self.home), Some(&self.home.join("projects")), self.temp.as_ref()] {
            for folder in root.map_or(Ok(Vec::new()), |r| files::list(r))? {
                found.extend(files::list(&folder)?.into_iter().filter(|p| s.names(p)));
            }
        }
        Ok(found)
    }

    /// Removes what was typed in this session from the list of prompts that all terminal sessions
    /// share. Only chats that were also continued in a terminal are in it.
    pub(crate) fn forget_prompts(&self, s: &Session) -> Result<()> {
        let path = self.home.join("history.jsonl");
        let all = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(at(&path)(e)),
        };
        let ours = |line: &&[u8]| {
            serde_json::from_slice::<serde_json::Value>(line)
                .is_ok_and(|v| v["sessionId"].as_str().is_some_and(|id| id.eq_ignore_ascii_case(&s.0)))
        };
        let kept: Vec<&[u8]> = all.split_inclusive(|b| *b == b'\n').filter(|l| !ours(l)).collect();
        let kept = kept.concat();
        if kept.len() == all.len() {
            return Ok(());
        }
        files::replace(&path, &mut kept.as_slice()).map(drop)
    }
}

/// A session ID in the only form `claude` uses. It becomes part of file names that are read and
/// deleted, so nothing else is ever accepted.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Session(String);

impl Session {
    pub fn new(id: &str) -> Option<Self> {
        let dash = |i| matches!(i, 8 | 13 | 18 | 23);
        let ok = id.len() == 36
            && id.bytes().enumerate().all(|(i, b)| if dash(i) { b == b'-' } else { b.is_ascii_hexdigit() });
        ok.then(|| Self(id.to_owned()))
    }

    pub fn id(&self) -> &str {
        &self.0
    }

    /// Is this file or folder named after the session, such as `ID`, `ID.jsonl` or `ID.jsonl.old`?
    fn names(&self, p: &Path) -> bool {
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else { return false };
        name.get(..36).is_some_and(|n| n.eq_ignore_ascii_case(&self.0))
            && !name[36..].starts_with(|c: char| c.is_ascii_alphanumeric())
    }
}
