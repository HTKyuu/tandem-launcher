//! Hidden accounts keep their sound. macOS mutes another app only for one that takes
//! part in recording the sound of the system, and the launcher shouldn't do that. See
//! `ABILITIES`, which the settings tell the person about.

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
