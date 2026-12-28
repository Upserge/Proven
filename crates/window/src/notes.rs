//! The page with the notes that the chats in a folder share. It shows one waiting note at a time, so that
//! a press can only mean the note on the screen.
use crate::model::SETTLE;
use proven_link::{Note, NoteStatus, Request};
use std::collections::HashMap;
use std::time::Instant;

/// Why something was asked, to know what its answer means.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    /// All notes of this folder.
    List(String),
    /// Approving or deleting one.
    Change,
    /// Keeping what the person wrote for this folder.
    Save(String),
}

/// What the person writes for a folder. It stays while they look at something else.
#[derive(Debug, Clone, PartialEq)]
pub struct Writing {
    pub text: String,
    /// The note that this is a better version of, as it was shown.
    pub changes: Option<Note>,
    /// On its way, so it cannot be changed.
    pub saving: bool,
}

#[derive(Debug)]
struct Page {
    folder: String,
    /// `None` until the first answer.
    all: Option<Vec<Note>>,
    /// The last list was refused, so what is here may be old.
    failed: bool,
    /// The answer to a press is not here yet.
    busy: bool,
    /// Waiting notes that the person will decide about later, in that order.
    later: Vec<u64>,
    /// The person may want to delete this one.
    removing: Option<Note>,
    /// Since when the page shows what it shows now, for `SETTLE`.
    since: Instant,
}

#[derive(Debug, Default)]
pub struct Notes {
    page: Option<Page>,
    writing: HashMap<String, Writing>,
    /// A list was asked for and is not here yet, and something changed after that. There is one request at
    /// a time, so that an old answer is never taken for a new one.
    asked: bool,
    again: bool,
    /// Goes up when what is written changes in another way than by typing.
    pub given_back: u64,
    pub out: Vec<(Request, Why)>,
}

impl Notes {
    pub fn folder(&self) -> Option<&str> {
        self.page.as_ref().map(|p| p.folder.as_str())
    }

    pub fn open(&mut self, folder: &str, now: Instant) {
        self.page = Some(Page {
            folder: folder.to_owned(),
            all: None,
            failed: false,
            busy: false,
            later: vec![],
            removing: None,
            since: now,
        });
        self.given_back += 1;
        self.ask();
    }

    pub fn close(&mut self) {
        self.page = None;
    }

    /// Something may have changed. After a refusal only the person or a new connection asks again.
    pub fn news(&mut self) {
        if !self.failing() {
            self.ask();
        }
    }

    /// The notes could not be read.
    pub fn failing(&self) -> bool {
        self.page.as_ref().is_some_and(|p| p.failed)
    }

    pub fn ask(&mut self) {
        let Some(p) = &mut self.page else { return };
        p.failed = false;
        if self.asked {
            self.again = true;
        } else {
            self.asked = true;
            self.out.push((Request::Notes { folder: p.folder.clone() }, Why::List(p.folder.clone())));
        }
    }

    /// The page was hidden until now.
    pub fn uncovered(&mut self, now: Instant) {
        if let Some(p) = &mut self.page {
            p.since = now;
        }
    }

    pub fn loaded(&self) -> bool {
        self.page.as_ref().is_some_and(|p| p.all.is_some())
    }

    fn notes(&self) -> impl DoubleEndedIterator<Item = &Note> {
        self.page.iter().flat_map(|p| p.all.iter().flatten()).filter(|n| n.text.is_some())
    }

    pub fn find(&self, note: u64) -> Option<&Note> {
        self.notes().find(|n| n.note == note)
    }

    /// Those that the chats have, newest first.
    pub fn in_use(&self) -> impl Iterator<Item = &Note> {
        self.notes().rev().filter(|n| n.status == NoteStatus::InUse)
    }

    /// The one that the person is asked about now, and how many there are.
    pub fn waiting(&self) -> Option<(&Note, usize)> {
        let later = self.page.as_ref().map_or(&[][..], |p| &p.later);
        let mut all: Vec<_> = self.notes().filter(|n| n.status == NoteStatus::Waiting).collect();
        all.sort_by_key(|n| later.iter().position(|l| *l == n.note).map_or(0, |i| i + 1));
        Some((*all.first()?, all.len()))
    }

    pub fn removing(&self) -> Option<&Note> {
        self.page.as_ref()?.removing.as_ref()
    }

    /// The person wrote something for any folder that is not saved yet.
    pub fn unsaved(&self) -> bool {
        self.writing.values().any(|w| !w.text.trim().is_empty())
    }

    pub fn writing(&self) -> Option<&Writing> {
        self.writing.get(self.folder()?)
    }

    /// May the person press something that changes a note? Not before they can have seen what is on the
    /// page, and not while it is about to change.
    pub fn may(&self, now: Instant) -> bool {
        let settled = |p: &Page| {
            p.all.is_some()
                && !self.asked
                && !p.failed
                && !p.busy
                && now.saturating_duration_since(p.since) >= SETTLE
        };
        self.page.as_ref().is_some_and(settled) && !self.writing().is_some_and(|w| w.saving)
    }

    /// Has the page only just come up, so that a press will be possible without other news?
    pub fn settling(&self, now: Instant) -> bool {
        self.page.as_ref().is_some_and(|p| now.saturating_duration_since(p.since) < SETTLE)
    }

    /// The person lets the chats have this note, which must be the one on the page.
    pub fn approve(&mut self, note: u64, now: Instant) {
        let Some((n, _)) = self.waiting().filter(|(n, _)| n.note == note && self.may(now)) else { return };
        if self.writing().is_some() || self.removing().is_some() {
            return;
        }
        let replaces = n.replaces;
        self.change(|folder| Request::ApproveNote { folder, note, replaces, text: None });
    }

    fn change(&mut self, request: impl FnOnce(String) -> Request) {
        if let Some(p) = &mut self.page {
            p.busy = true;
            self.out.push((request(p.folder.clone()), Why::Change));
        }
    }

    /// Shows the next waiting note.
    pub fn later(&mut self, note: u64, now: Instant) {
        if let Some(p) = &mut self.page {
            p.later.retain(|l| *l != note);
            p.later.push(note);
            p.since = now;
        }
    }

    pub fn ask_remove(&mut self, note: u64, now: Instant) {
        let found = self.find(note).cloned();
        if let Some(p) = &mut self.page {
            (p.removing, p.since) = (found, now);
        }
    }

    pub fn keep(&mut self, now: Instant) {
        if let Some(p) = &mut self.page {
            (p.removing, p.since) = (None, now);
        }
    }

    pub fn remove(&mut self, now: Instant) {
        if !self.may(now) {
            return;
        }
        if let Some(n) = self.page.as_mut().and_then(|p| p.removing.take()) {
            self.change(|folder| Request::RemoveNote { folder, note: n.note, status: n.status });
        }
    }

    /// The person writes a new note, or a better version of one.
    pub fn write(&mut self, changes: Option<u64>, now: Instant) {
        let changes = match changes {
            Some(note) => match self.find(note) {
                Some(n) => Some(n.clone()),
                None => return,
            },
            None => None,
        };
        if let Some(p) = &mut self.page {
            p.since = now;
            let text = changes.as_ref().and_then(|n| n.text.clone()).unwrap_or_default();
            self.writing.insert(p.folder.clone(), Writing { text, changes, saving: false });
            self.given_back += 1;
        }
    }

    pub fn typed(&mut self, text: &str) {
        let Some(p) = &self.page else { return };
        if let Some(w) = self.writing.get_mut(&p.folder).filter(|w| !w.saving) {
            text.clone_into(&mut w.text);
        }
    }

    pub fn cancel(&mut self, now: Instant) {
        let Some(p) = &mut self.page else { return };
        if self.writing.get(&p.folder).is_some_and(|w| !w.saving) {
            self.writing.remove(&p.folder);
            p.since = now;
        }
    }

    /// Keeps what the person wrote. Their own words need no approval.
    pub fn save(&mut self, now: Instant) {
        if !self.may(now) {
            return;
        }
        let Some(p) = &self.page else { return };
        let Some(w) = self.writing.get_mut(&p.folder).filter(|w| !w.text.trim().is_empty()) else { return };
        w.saving = true;
        let (folder, text) = (p.folder.clone(), w.text.trim().to_owned());
        let request = match &w.changes {
            Some(n) if n.status == NoteStatus::Waiting => {
                Request::ApproveNote { folder, note: n.note, replaces: n.replaces, text: Some(text) }
            }
            n => Request::SaveNote { folder, text, replaces: n.as_ref().map(|n| n.note) },
        };
        self.out.push((request, Why::Save(p.folder.clone())));
    }

    /// The background process did what was asked.
    pub fn done(&mut self, why: Why, now: Instant) {
        match why {
            Why::List(_) => {}
            Why::Change => self.settle(now),
            Why::Save(folder) => {
                self.writing.remove(&folder);
                self.settle(now);
            }
        }
    }

    fn settle(&mut self, now: Instant) {
        if let Some(p) = &mut self.page {
            (p.busy, p.since) = (false, now);
        }
        self.ask();
    }

    /// It was refused, or there will be no answer.
    pub fn failed(&mut self, why: Why, now: Instant) {
        match why {
            Why::List(_) => {
                self.asked = false;
                if std::mem::take(&mut self.again) {
                    self.ask();
                } else if let Some(p) = &mut self.page {
                    p.failed = true;
                }
            }
            Why::Change => self.settle(now),
            Why::Save(folder) => {
                if let Some(w) = self.writing.get_mut(&folder) {
                    w.saving = false;
                }
                self.settle(now);
            }
        }
    }

    /// Returns something that the person should know.
    pub fn listed(&mut self, folder: &str, all: Vec<Note>, now: Instant) -> Option<String> {
        self.asked = false;
        if std::mem::take(&mut self.again) {
            self.ask();
        }
        let before = self.waiting().map(|(n, _)| n.clone());
        self.page.as_mut().filter(|p| p.folder == folder)?.all = Some(all);
        if self.waiting().map(|(n, _)| n) != before.as_ref() {
            self.uncovered(now);
        }
        // A press must reach the note that was shown, so a note that is different now is not shown.
        let same =
            |n: &Note| self.find(n.note).is_some_and(|m| m.status == n.status && m.replaces == n.replaces);
        let lost = self.removing().is_some_and(|n| !same(n));
        let stale = self.writing().is_some_and(|w| !w.saving && w.changes.as_ref().is_some_and(|n| !same(n)));
        if lost {
            self.keep(now);
        }
        if stale {
            if let Some(w) = self.page.as_ref().and_then(|p| self.writing.get_mut(&p.folder)) {
                w.changes = None;
            }
            self.uncovered(now);
            return Some(
                "The note that you were changing has changed or is gone. Your words are still here, as a new note."
                    .into(),
            );
        }
        lost.then(|| "The note that you wanted to delete has changed or is gone. Look at it again.".into())
    }
}
