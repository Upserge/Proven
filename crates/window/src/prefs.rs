//! What the person chose about the window itself, kept between uses. Nothing here is about what Claude may do.
use proven_link::Mode;
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Saved chats that stay at the top.
    pub pins: Vec<u64>,
    /// The list of chats has a part for each folder.
    pub by_folder: bool,
    /// The sidebar is hidden.
    pub narrow: bool,
    #[serde(deserialize_with = "known")]
    pub look: Appearance,
    #[serde(deserialize_with = "known")]
    pub theme: Theme,
    /// The mode that the person chose last in each folder. Only which one a new chat there shows first: what
    /// Claude may do is decided when a chat starts.
    #[serde(deserialize_with = "known")]
    pub modes: BTreeMap<String, Mode>,
    /// Parts of the list that the person made, in the order they were made.
    #[serde(deserialize_with = "known")]
    pub sections: Vec<Section>,
    /// Saved chats that are only listed while they run, or when `show_archived` is on.
    pub archived: Vec<u64>,
    pub show_archived: bool,
    #[serde(deserialize_with = "known")]
    pub view: View,
    /// No notifications.
    pub quiet: bool,
    /// No picture of the day.
    pub no_picture: bool,
    /// Look for a newer version only when the person asks.
    pub manual_updates: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub name: String,
    /// Saved chats. Each is in one section at most.
    pub chats: Vec<u64>,
}

/// How much is shown of what Claude does on the way to an answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    /// One line for each tool. A press opens it.
    #[default]
    Normal,
    /// Every tool is open.
    Everything,
    /// Only tools that changed a file, and those that were refused.
    Answers,
}

impl View {
    pub const ALL: [Self; 3] = [Self::Normal, Self::Everything, Self::Answers];
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// As the rest of the computer.
    #[default]
    System,
    Light,
    Dark,
}

/// A name from another version stands for the usual one, and the rest of the file still counts.
fn known<'de, D: Deserializer<'de>, T: Default + DeserializeOwned>(from: D) -> Result<T, D::Error> {
    let name = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(name).unwrap_or_default())
}

/// In the order of the window's own list, which has their colours.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// The colours of the app's icon.
    Forest,
    Sand,
    Slate,
    Plum,
    HighContrast,
    NightPrint,
    Overprint,
    Loom,
    #[default]
    Afternoon,
}

impl Theme {
    pub const ALL: [Self; 9] = [
        Self::Forest,
        Self::Sand,
        Self::Slate,
        Self::Plum,
        Self::HighContrast,
        Self::NightPrint,
        Self::Overprint,
        Self::Loom,
        Self::Afternoon,
    ];
}

const FILE: &str = "window.json";

impl Prefs {
    /// A file that nobody understands is the same as none. Nothing that matters is lost with it.
    pub fn load(home: &Path) -> io::Result<Self> {
        match std::fs::read(home.join(FILE)) {
            Ok(file) => Ok(serde_json::from_slice(&file).unwrap_or_default()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Does the person let the app update itself? No, if what they chose cannot be read.
    pub fn may_update(home: &Path) -> bool {
        match std::fs::read(home.join(FILE)) {
            Ok(file) => serde_json::from_slice::<Self>(&file).is_ok_and(|p| !p.manual_updates),
            Err(e) => e.kind() == io::ErrorKind::NotFound,
        }
    }

    /// Makes one change to what is kept now, which another window may have changed too.
    pub fn change(home: &Path, f: impl FnOnce(&mut Self)) -> io::Result<Self> {
        let mut prefs = Self::load(home)?;
        f(&mut prefs);
        prefs.save(home)?;
        Ok(prefs)
    }

    /// Writes a new file and then puts it in place, so that a crash leaves the old or the new one.
    fn save(&self, home: &Path) -> io::Result<()> {
        let new = home.join(format!("{FILE}.{}", std::process::id()));
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&new, home.join(FILE))
    }

    pub fn pin(&mut self, chat: u64, on: bool) {
        self.pins.retain(|p| *p != chat);
        if on {
            self.pins.push(chat);
        }
    }

    pub fn archive(&mut self, chats: &[u64], on: bool) {
        self.archived.retain(|a| !chats.contains(a));
        if on {
            self.archived.extend(chats);
        }
    }

    /// Puts a chat into the section with this name, which is made if there is none, or into none.
    pub fn put(&mut self, chat: u64, section: Option<&str>) {
        for s in &mut self.sections {
            s.chats.retain(|c| *c != chat);
        }
        let Some(name) = section.map(str::trim).filter(|n| !n.is_empty()) else { return };
        match self.sections.iter_mut().find(|s| s.name == name) {
            Some(s) => s.chats.push(chat),
            None => self.sections.push(Section { name: name.to_owned(), chats: vec![chat] }),
        }
    }

    /// Does nothing if there is another one with that name.
    pub fn rename_section(&mut self, old: &str, new: &str) {
        let new = new.trim();
        if !new.is_empty() && !self.sections.iter().any(|s| s.name == new) {
            if let Some(s) = self.sections.iter_mut().find(|s| s.name == old) {
                new.clone_into(&mut s.name);
            }
        }
    }

    /// Its chats stay.
    pub fn remove_section(&mut self, name: &str) {
        self.sections.retain(|s| s.name != name);
    }
}
