//! The data the launcher keeps. Everything but `Secret` is saved to disk as it is,
//! with names in camelCase, as all versions have done it.

pub mod automation;
pub mod preset;

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

use automation::{Automation, those_that_fit};
use preset::Preset;

/// A Roblox session cookie. It works like a password, so it can't be printed or
/// serialized and only `expose` gives the text.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Account {
    pub user_id: u64,
    pub name: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub needs_login: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Game {
    pub place_id: u64,
    pub universe_id: u64,
    pub name: String,
    pub icon_url: Option<String>,
    #[serde(deserialize_with = "those_that_fit")]
    pub servers: Vec<Server>,
}

/// A private server of a game.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Server {
    /// Only this game has no other one with it.
    pub id: u64,
    pub name: String,
    /// The game can have several places.
    pub place_id: u64,
    /// Whoever has it can join, so it isn't printed.
    pub link_code: String,
}

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut server = f.debug_struct("Server");
        server.field("id", &self.id).field("name", &self.name);
        server.field("place_id", &self.place_id);
        server.finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Style {
    Plain,
    /// Graphite in the dark theme, Silver in the light one.
    #[default]
    Tone,
}

/// Where the launcher goes when its window is closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Closing {
    #[default]
    Tray,
    Exit,
}

/// What Roblox runs in where it doesn't run by itself, so only on Linux.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Runtime {
    /// The first one that is installed.
    #[default]
    Auto,
    Sober,
    Cordial,
    Nightcap,
    Mocktail,
}

impl Runtime {
    /// In the order of the settings.
    pub const ALL: [Runtime; 5] = [
        Runtime::Auto,
        Runtime::Sober,
        Runtime::Cordial,
        Runtime::Nightcap,
        Runtime::Mocktail,
    ];

    fn is_auto(&self) -> bool {
        *self == Runtime::Auto
    }

    pub fn name(self) -> &'static str {
        match self {
            Runtime::Auto => "Automatic",
            Runtime::Sober => "Sober",
            Runtime::Cordial => "Cordial",
            Runtime::Nightcap => "Nightcap",
            Runtime::Mocktail => "Mocktail",
        }
    }
}

/// Which Roblox windows accounts get that are started from now on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Windows {
    #[default]
    HideAll,
    /// Only the main account's one, which is the first in `Saved::accounts`.
    OnlyMain,
    ShowAll,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub theme: Theme,
    pub style: Style,
    pub same_server: bool,
    pub players_open: bool,
    /// User ids of the accounts ticked for the next start.
    pub selected: Vec<u64>,
    pub last_place: Option<u64>,
    /// The private server in that place. None is any server.
    pub last_server: Option<u64>,
    pub windows: Windows,
    /// Whether accounts start without sound.
    pub muted: bool,
    /// Between the starts of two accounts.
    pub start_cooldown: StartCooldown,
    pub closing: Closing,
    /// Of the launcher's own window, in percent.
    #[serde(deserialize_with = "percent")]
    pub transparency: u8,
    /// Whether accounts start with the lowest graphics Roblox allows.
    pub potato_graphics: bool,
    /// Whether an account joins again after an idle kick or a lost connection.
    pub rejoin: bool,
    #[serde(deserialize_with = "those_that_fit")]
    pub automations: Vec<Automation>,
    /// For avatars.
    #[serde(deserialize_with = "those_that_fit")]
    pub presets: Vec<Preset>,
    /// Of accounts that start hidden.
    pub fps_cap: FpsCap,
    /// How many MB of RAM each hidden account may have. None is no limit.
    #[serde(deserialize_with = "ram_limit")]
    pub ram_limit: Option<u16>,
    /// Whether accounts that start hidden need less RAM, where nothing can limit it. They
    /// are less sharp then.
    pub save_ram: bool,
    /// Hidden accounts run on a single processor core.
    pub one_core: bool,
    /// How much memory Windows may reserve for an account before Home warns.
    pub memory_warning: MemoryWarning,
    /// Whether names are hidden, up to the first letter.
    pub streamer_mode: bool,
    /// Whether the logs can be seen.
    pub developer_mode: bool,
    /// Left out if nobody chose one, so nothing changes where there is no choice.
    #[serde(skip_serializing_if = "Runtime::is_auto")]
    pub runtime: Runtime,
}

/// Frames per second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "f64", into = "u32")]
pub enum FpsCap {
    #[default]
    Fps15,
    Fps30,
    Fps60,
}

impl From<FpsCap> for u32 {
    fn from(cap: FpsCap) -> u32 {
        match cap {
            FpsCap::Fps15 => 15,
            FpsCap::Fps30 => 30,
            FpsCap::Fps60 => 60,
        }
    }
}

/// Takes the nearest one: an error would discard the whole file.
impl From<f64> for FpsCap {
    fn from(fps: f64) -> FpsCap {
        match fps {
            ..22.5 => FpsCap::Fps15,
            22.5..45.0 => FpsCap::Fps30,
            _ => FpsCap::Fps60,
        }
    }
}

/// In seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "f64", into = "u32")]
pub enum StartCooldown {
    #[default]
    One,
    Five,
    Ten,
}

impl From<StartCooldown> for u32 {
    fn from(cooldown: StartCooldown) -> u32 {
        match cooldown {
            StartCooldown::One => 1,
            StartCooldown::Five => 5,
            StartCooldown::Ten => 10,
        }
    }
}

/// The nearest one, like the others.
impl From<f64> for StartCooldown {
    fn from(seconds: f64) -> StartCooldown {
        match seconds {
            ..3.0 => StartCooldown::One,
            3.0..7.5 => StartCooldown::Five,
            _ => StartCooldown::Ten,
        }
    }
}

/// In MB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "f64", into = "u32")]
pub enum MemoryWarning {
    Mb1536,
    #[default]
    Mb2048,
    Mb3072,
}

impl From<MemoryWarning> for u32 {
    fn from(warning: MemoryWarning) -> u32 {
        match warning {
            MemoryWarning::Mb1536 => 1536,
            MemoryWarning::Mb2048 => 2048,
            MemoryWarning::Mb3072 => 3072,
        }
    }
}

/// The nearest one, like the others.
impl From<f64> for MemoryWarning {
    fn from(mb: f64) -> MemoryWarning {
        match mb {
            ..1792.0 => MemoryWarning::Mb1536,
            1792.0..2560.0 => MemoryWarning::Mb2048,
            _ => MemoryWarning::Mb3072,
        }
    }
}

/// The nearest possible one, for the same reason.
fn ram_limit<'de, D: Deserializer<'de>>(from: D) -> Result<Option<u16>, D::Error> {
    let limit = Option::<f64>::deserialize(from)?;
    Ok(limit.map(|mb| mb.clamp(100.0, 500.0).round() as u16))
}

/// Takes the nearest percentage: an error would discard the whole file.
fn percent<'de, D: Deserializer<'de>>(from: D) -> Result<u8, D::Error> {
    let number = f64::deserialize(from)?;
    Ok(number.clamp(0.0, 100.0).round() as u8)
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            theme: Theme::default(),
            style: Style::default(),
            same_server: false,
            players_open: true,
            selected: Vec::new(),
            last_place: None,
            last_server: None,
            windows: Windows::default(),
            muted: true,
            start_cooldown: StartCooldown::default(),
            transparency: 0,
            potato_graphics: false,
            rejoin: false,
            automations: Vec::new(),
            presets: Vec::new(),
            closing: Closing::default(),
            fps_cap: FpsCap::default(),
            ram_limit: Some(150),
            save_ram: true,
            one_core: false,
            memory_warning: MemoryWarning::default(),
            streamer_mode: false,
            developer_mode: false,
            runtime: Runtime::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Saved {
    /// In the person's order. The first one is the main account.
    pub accounts: Vec<Account>,
    pub games: Vec<Game>,
    pub settings: Settings,
}
