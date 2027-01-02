//! How much was finished on each day, for the picture of that day. Nothing about what it was.
use crate::files::{load, save};
use proven_link::{Day, Picture, LAYERS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::path::Path;

#[derive(Serialize, Deserialize)]
pub struct Days {
    /// Another one for each person, so that their pictures differ.
    seed: u32,
    /// The number of each day, and how many layers its picture has.
    layers: BTreeMap<i32, u8>,
}

const FILE: &str = "pictures.json";

impl Days {
    pub fn load(home: &Path) -> Result<Self, String> {
        // The standard library makes these keys at random.
        let new = || Self { seed: RandomState::new().hash_one(0) as u32, layers: BTreeMap::new() };
        Ok(load::<Option<Self>>(&home.join(FILE))?.unwrap_or_else(new))
    }

    pub fn picture(&self, day: i32) -> Picture {
        Picture { seed: self.seed, day: self.day(day) }
    }

    fn day(&self, day: i32) -> Day {
        Day { day, layers: self.layers.get(&day).copied().unwrap_or(0) }
    }

    /// Every day that has a picture, the newest first.
    pub fn all(&self) -> Vec<Day> {
        self.layers.iter().rev().map(|(day, layers)| Day { day: *day, layers: *layers }).collect()
    }

    /// Something was finished on this day. A full picture stays as it is.
    pub fn add(&mut self, day: i32, home: &Path) -> io::Result<()> {
        let layers = self.day(day).layers;
        if layers >= LAYERS {
            return Ok(());
        }
        self.layers.insert(day, layers + 1);
        let saved = save(self, &home.join(FILE));
        if saved.is_err() {
            // What is shown is what will still be there tomorrow.
            match layers {
                0 => self.layers.remove(&day),
                n => self.layers.insert(day, n),
            };
        }
        saved
    }
}
