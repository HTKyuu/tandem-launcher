//! The data the launcher keeps. Everything but `Secret` is saved to disk and
//! later sent to the TypeScript side, so names are camelCase there.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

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
    pub use_fishstrap: bool,
    pub players_open: bool,
    /// User ids of the accounts ticked for the next start.
    pub selected: Vec<u64>,
    pub last_place: Option<u64>,
    pub windows: Windows,
    /// Of the launcher's own window, in percent.
    #[serde(deserialize_with = "percent")]
    pub transparency: u8,
    /// Whether an account joins again after Roblox kicked it for idling.
    pub rejoin: bool,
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
            same_server: true,
            use_fishstrap: true,
            players_open: true,
            selected: Vec::new(),
            last_place: None,
            windows: Windows::default(),
            transparency: 0,
            rejoin: false,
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
    /// The person knows that the app goes on in the tray.
    pub told_of_tray: bool,
}
