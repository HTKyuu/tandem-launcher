//! macOS only mutes another app for one that records what it plays. The launcher
//! doesn't, so hidden accounts keep their sound: see `ABILITIES`, which the settings
//! tell the person about.

use std::path::PathBuf;

pub struct Sound;

impl Sound {
    pub fn of_roblox(_: PathBuf) -> Sound {
        Sound
    }

    /// Mutes nobody, so no sound is ever owed.
    pub async fn mute_only(&self, _: Vec<u32>) -> bool {
        false
    }

    pub fn give_back(&self, _: Vec<u32>) {}

    pub fn end(&self) {}
}
