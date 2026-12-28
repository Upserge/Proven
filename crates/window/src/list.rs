//! The list of chats in the sidebar.
use crate::model::{short_folder, Chat};
use crate::prefs::Prefs;
use proven_link::Team;

#[derive(Debug)]
pub enum Line<'a> {
    Heading(&'a str),
    /// The heading of a part that the person made.
    Section(&'a str),
    Chat(&'a Chat),
    /// A chat that Claude started from the main chat above it.
    Nested(&'a Chat),
}

/// Pinned chats, then projects, then the person's own sections, then the others, newest first. Chats that a
/// main chat started are below it, unless the person put them somewhere. Archived chats come last, or
/// are left out. One that runs is never left out, because it can need the person. An empty new chat is not among them: "New chat" shows it.
pub fn lines<'a>(chats: &'a [Chat], prefs: &'a Prefs) -> Vec<Line<'a>> {
    let pinned = |c: &Chat| c.saved.is_some_and(|s| prefs.pins.contains(&s));
    let placed =
        |c: &Chat| pinned(c) || c.saved.is_some_and(|n| prefs.sections.iter().any(|s| s.chats.contains(&n)));
    let away =
        |c: &&Chat| c.saved.is_some_and(|s| prefs.archived.contains(&s)) && c.thread.is_none() && !c.starting;
    let (archived, here): (Vec<_>, Vec<_>) = chats.iter().rev().filter(|c| !c.fresh()).partition(away);
    // Takes out the chats that go below another one in the same list.
    let nest = |all: Vec<&'a Chat>| {
        let mains: Vec<_> = all
            .iter()
            .filter(|c| c.team == Team::Main)
            .filter_map(|c| c.saved.map(Team::StartedBy))
            .collect();
        all.into_iter().partition::<Vec<_>, _>(|c| !placed(c) && mains.contains(&c.team))
    };
    let (mut below, here) = nest(here);
    let (top, rest): (Vec<_>, Vec<_>) = here.into_iter().partition(|c| pinned(c));
    let (projects, mut rest): (Vec<_>, Vec<_>) =
        rest.into_iter().partition(|c| c.team == Team::Main && !placed(c));
    let mut parts = vec![(Line::Heading("Pinned"), top), (Line::Heading("Projects"), projects)];
    parts.retain(|(_, chats)| !chats.is_empty());
    // Shown even when nothing is in them, so that the person can see and remove them.
    for s in &prefs.sections {
        let (its, others) = rest.into_iter().partition(|c| c.saved.is_some_and(|n| s.chats.contains(&n)));
        rest = others;
        parts.push((Line::Section(&s.name), its));
    }
    if prefs.by_folder {
        let mut folders: Vec<(&str, Vec<&Chat>)> = vec![];
        for c in rest {
            match folders.iter_mut().find(|(f, _)| *f == c.folder) {
                Some((_, chats)) => chats.push(c),
                None => folders.push((&c.folder, vec![c])),
            }
        }
        parts.extend(folders.into_iter().map(|(f, chats)| (Line::Heading(short_folder(f)), chats)));
    } else if !rest.is_empty() {
        parts.push((Line::Heading("Recents"), rest));
    }
    if prefs.show_archived && !archived.is_empty() {
        let (more, archived) = nest(archived);
        below.extend(more);
        parts.push((Line::Heading("Archived"), archived));
    }
    // The menu that brings them back is on the first heading.
    if parts.is_empty() && chats.iter().any(|c| !c.fresh()) {
        parts.push((Line::Heading("Recents"), vec![]));
    }
    let mut all = vec![];
    for (heading, chats) in parts {
        all.push(heading);
        for c in chats {
            all.push(Line::Chat(c));
            let its = |b: &&&Chat| c.saved.map(Team::StartedBy) == Some(b.team);
            all.extend(below.iter().filter(its).map(|b| Line::Nested(b)));
        }
    }
    all
}

/// The numbers of the chats in the order of the list.
pub fn order(chats: &[Chat], prefs: &Prefs) -> Vec<u64> {
    let ids = lines(chats, prefs).into_iter().filter_map(|l| match l {
        Line::Chat(c) | Line::Nested(c) => Some(c.id),
        Line::Heading(_) | Line::Section(_) => None,
    });
    ids.collect()
}
