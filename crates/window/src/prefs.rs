//! What the person chose about the window itself, kept between uses. Nothing here is about what Claude may do.
use serde::{Deserialize, Serialize};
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
    pub look: Appearance,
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

const FILE: &str = "window.json";

impl Prefs {
    /// A file that cannot be read is the same as none. Nothing that matters is lost with it.
    pub fn load(home: &Path) -> Self {
        let file = std::fs::read(home.join(FILE)).unwrap_or_default();
        serde_json::from_slice(&file).unwrap_or_default()
    }

    /// Writes a new file and then puts it in place, so that a crash leaves the old or the new one.
    pub fn save(&self, home: &Path) -> io::Result<()> {
        let new = home.join(format!("{FILE}.{}", std::process::id()));
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&new, home.join(FILE))
    }

    pub fn pin(&mut self, chat: u64) {
        let before = self.pins.len();
        self.pins.retain(|p| *p != chat);
        if self.pins.len() == before {
            self.pins.push(chat);
        }
    }
}
