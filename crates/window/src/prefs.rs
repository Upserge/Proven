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
    #[default]
    Sand,
    Slate,
    Forest,
    Plum,
    HighContrast,
}

impl Theme {
    pub const ALL: [Self; 5] = [Self::Sand, Self::Slate, Self::Forest, Self::Plum, Self::HighContrast];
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
}
