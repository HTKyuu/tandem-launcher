//! The state as the window gets it.

use std::collections::HashMap;

use super::launcher::names_to_hide;
use super::notices;
use crate::log_reader::{LONGEST_REASON, shortened};
use crate::log_view::Hide;
use crate::model::{Account, Game, Saved, Settings};
use crate::platform::{LockState, Permission, RuntimeState};
use crate::sessions::automations::Progress;
use crate::sessions::{Phase, Running};

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub accounts: Vec<Account>,
    pub games: Vec<Game>,
    pub settings: Settings,
    /// Which `settings` are newer. Only the window looks at it.
    pub revision: u64,
    pub autostart: bool,
    pub windows_transparency: bool,
    /// What the person still has to allow, see `Permission`.
    pub missing: Vec<Permission>,
    /// None where Roblox runs by itself.
    pub runtime: Option<RuntimeState>,
    pub lock: LockState,
    pub running: Vec<RunningAccount>,
    /// Those that are on.
    pub automations: Vec<Progress>,
}

/// What `save_settings` returns.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedSettings {
    pub settings: Settings,
    /// Counts the same as that of the snapshot.
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunningAccount {
    pub user_id: u64,
    pub place_id: Option<u64>,
    pub game_id: Option<String>,
    pub game_name: Option<String>,
    pub phase: Phase,
    /// Why it is in no game, if it is `Failed` or Roblox gave a reason.
    pub message: Option<String>,
    pub since_ms: u64,
    pub hidden: bool,
}

/// The names of games that run but aren't saved, by place id. None while a name
/// isn't known.
pub type Names = HashMap<u64, Option<String>>;

impl RunningAccount {
    pub fn new(running: Running, saved: &Saved, names: &Names) -> RunningAccount {
        let game_name = running.place_id.and_then(|place_id| {
            let game = saved.games.iter().find(|game| game.place_id == place_id);
            match game {
                Some(game) => Some(game.name.clone()),
                None => names.get(&place_id)?.clone(),
            }
        });
        let name = notices::name_of(saved, running.user_id);
        let message = match (running.phase, &running.game_id) {
            (Phase::Failed, Some(_)) => Some(notices::could_not_join(&name)),
            (Phase::Failed, None) => Some(notices::not_joined_yet(&name, running.hidden)),
            // Games can write names into it.
            _ => running.reason.map(|reason| {
                let hide = Hide::new(None, names_to_hide(saved));
                shortened(hide.clean(&reason), LONGEST_REASON)
            }),
        };
        RunningAccount {
            user_id: running.user_id,
            place_id: running.place_id,
            game_id: running.game_id,
            game_name,
            phase: running.phase,
            message,
            since_ms: running.since_ms,
            hidden: running.hidden,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(user_id: u64, display_name: &str) -> Account {
        Account {
            user_id,
            name: display_name.to_lowercase(),
            display_name: display_name.into(),
            avatar_url: None,
            needs_login: false,
        }
    }

    fn running(user_id: u64, place_id: Option<u64>, game: Option<u64>, phase: Phase) -> Running {
        Running {
            user_id,
            place_id,
            game_id: game.map(|number| format!("0a1b2c3d-4e5f-6789-abcd-{number:012}")),
            phase,
            since_ms: 1_766_500_000_000 + user_id - 1,
            hidden: user_id != 1,
            reason: None,
        }
    }

    #[test]
    fn in_streamer_mode_no_name_is_in_the_reason() {
        let mut saved = Saved {
            accounts: vec![account(1, "NovaBuilds")],
            ..Saved::default()
        };
        let message = |saved: &Saved, reason: &str| {
            let running = Running {
                reason: Some(reason.into()),
                ..running(1, Some(1818), Some(1), Phase::Disconnected)
            };
            let account = RunningAccount::new(running, saved, &Names::new());
            account.message.unwrap()
        };
        let reason = "NovaBuilds was kicked by @novabuilds";
        assert_eq!(message(&saved, reason), reason);
        saved.settings.streamer_mode = true;
        assert_eq!(message(&saved, reason), "N... was kicked by @N...");
        let long = format!("{} NovaBuilds", "x".repeat(110));
        assert!(!message(&saved, &long).contains("No"));
        assert_eq!(message(&saved, &"x ".repeat(200)).chars().count(), 120);
    }
}
