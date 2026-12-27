//! The list of chats in the sidebar.
use crate::model::{short_folder, Chat};
use crate::prefs::Prefs;

#[derive(Debug)]
pub enum Line<'a> {
    Heading(&'a str),
    /// The heading of a part that the person made.
    Section(&'a str),
    Chat(&'a Chat),
}

/// Pinned chats, then the person's own sections, then the others, newest first. Archived chats come last, or
/// are left out. One that runs is never left out, because it can need the person. An empty new chat is not among them: "New chat" shows it.
pub fn lines<'a>(chats: &'a [Chat], prefs: &'a Prefs) -> Vec<Line<'a>> {
    let pinned = |c: &&Chat| c.saved.is_some_and(|s| prefs.pins.contains(&s));
    let away =
        |c: &&Chat| c.saved.is_some_and(|s| prefs.archived.contains(&s)) && c.thread.is_none() && !c.starting;
    let (archived, here): (Vec<_>, Vec<_>) = chats.iter().rev().filter(|c| !c.fresh()).partition(away);
    let (top, mut rest): (Vec<_>, Vec<_>) = here.into_iter().partition(pinned);
    let mut own = vec![];
    for s in &prefs.sections {
        let (its, others) = rest.into_iter().partition(|c| c.saved.is_some_and(|n| s.chats.contains(&n)));
        rest = others;
        own.push((s.name.as_str(), its));
    }
    let mut parts = vec![("Pinned", top)];
    if prefs.by_folder {
        let mut folders: Vec<(&str, Vec<&Chat>)> = vec![];
        for c in rest {
            match folders.iter_mut().find(|(f, _)| *f == c.folder) {
                Some((_, chats)) => chats.push(c),
                None => folders.push((&c.folder, vec![c])),
            }
        }
        parts.extend(folders.into_iter().map(|(f, chats)| (short_folder(f), chats)));
    } else {
        parts.push(("Recents", rest));
    }
    if prefs.show_archived {
        parts.push(("Archived", archived));
    }
    let filled = parts.into_iter().filter(|(_, chats)| !chats.is_empty());
    let mut parts: Vec<_> = filled.map(|(h, chats)| (Line::Heading(h), chats)).collect();
    // Shown even when nothing is in them, so that the person can see and remove them.
    let after_pins = usize::from(matches!(parts.first(), Some((Line::Heading("Pinned"), _))));
    let own = own.into_iter().map(|(name, chats)| (Line::Section(name), chats));
    parts.splice(after_pins..after_pins, own);
    // The menu that brings them back is on the first heading.
    if parts.is_empty() && chats.iter().any(|c| !c.fresh()) {
        parts.push((Line::Heading("Recents"), vec![]));
    }
    parts
        .into_iter()
        .flat_map(|(h, chats)| std::iter::once(h).chain(chats.into_iter().map(Line::Chat)))
        .collect()
}

/// The numbers of the chats in the order of the list.
pub fn order(chats: &[Chat], prefs: &Prefs) -> Vec<u64> {
    let ids = lines(chats, prefs).into_iter().filter_map(|l| match l {
        Line::Chat(c) => Some(c.id),
        Line::Heading(_) | Line::Section(_) => None,
    });
    ids.collect()
}
