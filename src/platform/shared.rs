//! What means the same on every system.

use crate::model::Runtime;

/// What a system lets the launcher do. See `ABILITIES` in the folder of each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Abilities {
    /// Roblox reads its graphics flags from a file that may be written.
    pub graphics_flags: bool,
    /// Roblox can draw with Vulkan instead, and needs less memory with it.
    pub vulkan: bool,
    /// The RAM of a program can be limited.
    pub ram_limit: bool,
    /// A program can be kept on a single processor core.
    pub one_core: bool,
    /// A Roblox that starts can be told to need less RAM. Only where it can't be limited.
    pub save_ram: bool,
    /// Keys and clicks reach a hidden window without anybody seeing it. Otherwise it
    /// shows up for a moment.
    pub unseen_visits: bool,
}

/// What the person may have to allow first. See `permissions` of each system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// To press keys and click in Roblox.
    Input,
    /// To show a picture of a Roblox window.
    Pictures,
    /// To write the file with the flags, which is in Roblox's app. Nobody can ask
    /// whether that is allowed, so it counts as missing once it was refused.
    Flags,
}

/// The program that Roblox runs in, where there is no Roblox for the system itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeState {
    /// Of the one that is used. None if there is none.
    pub name: Option<&'static str>,
    /// What the person should know about it.
    pub hint: Option<&'static str>,
    /// Why no second account can be open. None if there can be several.
    pub only_one: Option<&'static str>,
    pub installed: Installed,
}

/// Which programs of `Runtime` are there, in its order.
pub type Installed = [bool; Runtime::ALL.len()];

/// Whether several Roblox windows can be open side by side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockState {
    Held,
    /// Someone else has the lock, usually a Roblox window that is already open.
    Busy,
}

/// The inside of a window, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSize {
    pub width: u32,
    pub height: u32,
}

/// What is behind the window's own drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behind {
    /// The window draws every spot itself.
    Solid,
    /// The desktop shows through, blurred.
    Glass,
    /// The desktop shows through as it is.
    Clear,
}

impl Behind {
    /// Blurred only between the ends: at 0 % the window is solid, at 100 % it has
    /// no background at all. `allowed` is `windows_transparency`.
    pub fn at(transparency: u8, allowed: bool) -> Behind {
        match transparency {
            0 => Behind::Solid,
            1..=99 if allowed => Behind::Glass,
            _ => Behind::Clear,
        }
    }
}

/// What an automation does in a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Key(crate::model::automation::Key),
    Click(crate::model::automation::Spot),
}

/// Only what is inside the window, without its frame.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Four bytes for each pixel: blue, green, red and 255.
    pub bgra: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// Those of the clients that are open, in the order of the question.
    pub clients: Vec<ClientUse>,
    /// How many bytes programs can still reserve on this computer.
    pub free: u64,
}

/// CPU and GPU in percent of the whole computer since the last reading, or for a
/// moment if there was none. The rest in bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientUse {
    pub pid: u32,
    pub cpu: f64,
    pub ram: u64,
    pub reserved: u64,
    /// Of the graphics card it uses most. None if the system doesn't know.
    pub gpu: Option<f64>,
    /// None if the system doesn't know.
    pub vram: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_between_the_ends_and_if_the_system_allows_it_is_the_glass_blurred() {
        for (transparency, allowed, behind) in [
            (0, true, Behind::Solid),
            (1, true, Behind::Glass),
            (99, true, Behind::Glass),
            (100, true, Behind::Clear),
            (0, false, Behind::Solid),
            (1, false, Behind::Clear),
            (100, false, Behind::Clear),
        ] {
            assert_eq!(Behind::at(transparency, allowed), behind, "{transparency}");
        }
    }
}
