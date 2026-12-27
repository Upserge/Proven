//! The list of chats in the sidebar.
use crate::model::{short_folder, Chat};
use crate::prefs::Prefs;

#[derive(Debug)]
pub enum Line<'a> {
    Heading(&'a str),
    Chat(&'a Chat),
}

/// Pinned chats, then the others, newest first. An empty new chat is not among them: "New chat" shows it.
pub fn lines<'a>(chats: &'a [Chat], prefs: &Prefs) -> Vec<Line<'a>> {
    let pinned = |c: &&Chat| c.saved.is_some_and(|s| prefs.pins.contains(&s));
    let (top, rest): (Vec<_>, Vec<_>) = chats.iter().rev().filter(|c| !c.fresh()).partition(pinned);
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
    let parts = parts.into_iter().filter(|(_, chats)| !chats.is_empty());
    parts
        .flat_map(|(h, chats)| std::iter::once(Line::Heading(h)).chain(chats.into_iter().map(Line::Chat)))
        .collect()
}

/// The numbers of the chats in the order of the list.
pub fn order(chats: &[Chat], prefs: &Prefs) -> Vec<u64> {
    let ids = lines(chats, prefs).into_iter().filter_map(|l| match l {
        Line::Chat(c) => Some(c.id),
        Line::Heading(_) => None,
    });
    ids.collect()
}
