//! The files `claude` keeps about a session. Learned by watching it, and its layout may change, so
//! this looks for names that contain the session ID instead of expecting an exact place.
use crate::files::Partial;
use crate::{at, files, Error, Result};
use serde_json::Value;
use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

/// Where `claude` keeps its files.
#[derive(Debug, Clone)]
pub struct Claude {
    /// Usually `.claude` in the person's home folder.
    pub home: PathBuf,
    /// Its folder for temporary files, which can hold images from a chat. On Linux and macOS its name
    /// has the person's user number in it. `usual` takes that from the owner of the home folder.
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
            // On a Mac, `claude` does not go by `TMPDIR`.
            let told = || get("TMPDIR").filter(|_| !cfg!(target_os = "macos"));
            let base = moved.or_else(told).unwrap_or_else(|| "/tmp".into());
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
        // An empty one is what a full disk leaves behind.
        found.retain(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0));
        // The same session can be in two folders after a move. The newest one is the one in use.
        Ok(found.into_iter().max_by_key(|p| files::changed(p)))
    }

    /// Everything named after this session: transcripts, helper agents, saved edits, images. Also what
    /// kept some folder from being searched.
    pub(crate) fn traces(&self, s: &Session) -> (Vec<PathBuf>, Vec<Error>) {
        let mut unreadable = Vec::new();
        let mut list = |folder: &Path| {
            files::list(folder).unwrap_or_else(|e| {
                unreadable.push(e);
                Vec::new()
            })
        };
        let mut found = Vec::new();
        let projects = self.home.join("projects");
        for root in [Some(&self.home), Some(&projects), self.temp.as_ref()].into_iter().flatten() {
            for p in list(root) {
                if p == projects {
                    continue;
                }
                if p.is_dir() {
                    // Folders at this level are shared. One can still have the ID in its name, because
                    // it is named after a project's path, and that path can lead through a session's
                    // own temporary folder. So only what is inside counts.
                    found.extend(list(&p).into_iter().filter(|p| s.names(p)));
                } else if s.names(&p) {
                    found.push(p);
                }
            }
        }
        (found, unreadable)
    }

    /// Removes what was typed in this session from the list of prompts that all terminal sessions
    /// share. Only chats that were also continued in a terminal are in it.
    pub(crate) fn forget_prompts(&self, s: &Session) -> Result<()> {
        let missing = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
        let path = self.home.join("history.jsonl");
        // The list itself can be a link to somewhere else.
        let path = match path.canonicalize() {
            Ok(p) => p,
            Err(e) if missing(&e) => return Ok(()),
            Err(e) => return Err(at(&path)(e)),
        };
        // A terminal can add a line at any moment, and that line must not be lost.
        for _ in 0..5 {
            let all = std::fs::read(&path).map_err(at(&path))?;
            let ours = |line: &&[u8]| {
                serde_json::from_slice::<serde_json::Value>(line)
                    .is_ok_and(|v| v["sessionId"].as_str().is_some_and(|id| id.eq_ignore_ascii_case(&s.0)))
            };
            let (gone, kept): (Vec<_>, Vec<_>) = all.split_inclusive(|b| *b == b'\n').partition(ours);
            if gone.is_empty() {
                return Ok(());
            }
            let kept = kept.concat();
            self.forget_pastes(&gone, &kept)?;
            let new = Partial::write(&path, &mut kept.as_slice(), None)?;
            if std::fs::metadata(&path).is_ok_and(|m| m.len() == all.len() as u64) {
                return new.finish();
            }
        }
        Err(Error(format!("{}: another program keeps changing it", path.display())))
    }

    /// Long pastes are kept in files of their own, named after their content, which prompts can share.
    fn forget_pastes(&self, gone: &[&[u8]], kept: &[u8]) -> Result<()> {
        for line in gone {
            let v: serde_json::Value = serde_json::from_slice(line).unwrap_or_default();
            for paste in v["pastedContents"].as_object().into_iter().flatten() {
                let Some(hash) = paste.1["contentHash"].as_str() else { continue };
                let plain = !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_alphanumeric());
                if plain && !kept.windows(hash.len()).any(|w| w == hash.as_bytes()) {
                    files::remove(&self.home.join("paste-cache").join(format!("{hash}.txt")))?;
                }
            }
        }
        Ok(())
    }
}

/// See `History::only_known`. Only looks at what was typed or sent to `claude`, not at what it writes there
/// itself: results of tools, summaries, and notes about commands, background commands and interruptions.
pub(crate) fn only_known(transcript: &Path, known: &dyn Fn(&str, &str) -> bool) -> Result<bool> {
    let mut file = BufReader::new(std::fs::File::open(transcript).map_err(at(transcript))?);
    let mut line = Vec::new();
    loop {
        line.clear();
        if file.read_until(b'\n', &mut line).map_err(at(transcript))? == 0 {
            return Ok(true);
        }
        // `claude` cannot read a broken line either.
        let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
        if v["type"] != "user" || v["isMeta"] == true || v["isCompactSummary"] == true {
            continue;
        }
        if v["origin"]["kind"] == "task-notification" {
            continue;
        }
        let content = &v["message"]["content"];
        let parts = content.as_array().map(Vec::as_slice).unwrap_or_default();
        if parts.iter().any(|p| p["type"] == "tool_result") {
            continue;
        }
        let texts = parts.iter().filter_map(|p| p["text"].as_str());
        let text = content.as_str().map_or_else(|| texts.collect::<Vec<_>>().join("\n"), str::to_owned);
        let own = text.starts_with("<local-command-stdout>")
            || text == "[Request interrupted by user]"
            || text == "[Request interrupted by user for tool use]";
        if !own && !known(v["uuid"].as_str().unwrap_or_default(), &text) {
            return Ok(false);
        }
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

    /// Is this file or folder named after the session, such as `ID`, `ID.jsonl` or `state-ID.json`?
    fn names(&self, p: &Path) -> bool {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let id = self.0.to_ascii_lowercase();
        let part = |c: char| c.is_ascii_alphanumeric();
        name.match_indices(&id)
            .any(|(i, _)| !name[..i].ends_with(part) && !name[i + id.len()..].starts_with(part))
    }
}
