//! The state as the page gets it. The types in `src/state.ts` are the same.

use std::collections::HashMap;

use serde::Serialize;

use super::launcher::names_to_hide;
use super::notices;
use crate::lock::LockState;
use crate::log_reader::{LONGEST_REASON, shortened};
use crate::log_view::Hide;
use crate::model::{Account, Game, Saved, Settings};
use crate::sessions::{Phase, Running};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub accounts: Vec<Account>,
    pub games: Vec<Game>,
    pub settings: Settings,
    /// Which `settings` are newer. Only state.ts looks at it.
    pub revision: u64,
    pub autostart: bool,
    pub windows_transparency: bool,
    pub lock: LockState,
    pub running: Vec<RunningAccount>,
}

/// What `save_settings` returns.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SavedSettings {
    pub settings: Settings,
    /// Counts the same as that of the snapshot.
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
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
    use crate::model::{Style, Theme, Windows};
    use serde_json::{Value, json};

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

    /// With a value in every field, and every phase.
    fn full() -> Snapshot {
        let saved = Saved {
            accounts: vec![
                Account {
                    avatar_url: Some("https://tr.rbxcdn.com/avatar".into()),
                    ..account(1, "NovaBuilds")
                },
                Account {
                    needs_login: true,
                    ..account(2, "Tester")
                },
            ],
            games: vec![
                Game {
                    place_id: 1818,
                    universe_id: 13058,
                    name: "Crossroads".into(),
                    icon_url: Some("https://tr.rbxcdn.com/icon".into()),
                },
                Game {
                    place_id: 1819,
                    universe_id: 13059,
                    name: "No picture".into(),
                    icon_url: None,
                },
            ],
            settings: Settings {
                theme: Theme::Dark,
                players_open: false,
                selected: vec![1, 2],
                last_place: Some(1818),
                same_server: true,
                windows: Windows::OnlyMain,
                transparency: 40,
                rejoin: true,
                ..Settings::default()
            },
            told_of_tray: true,
        };
        let names = Names::from([(4242, Some("Not saved".into())), (4343, None)]);
        let running = [
            running(1, Some(1818), Some(1), Phase::InGame),
            running(2, Some(1818), Some(1), Phase::Failed),
            running(3, Some(4242), Some(3), Phase::Joining),
            running(4, Some(4343), None, Phase::Starting),
            running(5, None, None, Phase::InApp),
            running(6, Some(1818), None, Phase::Failed),
            running(7, Some(1818), Some(1), Phase::Kicked),
            Running {
                reason: Some("The server has shut down".into()),
                ..running(8, Some(1818), Some(1), Phase::Disconnected)
            },
        ]
        .map(|running| RunningAccount::new(running, &saved, &names));
        Snapshot {
            accounts: saved.accounts,
            games: saved.games,
            settings: saved.settings,
            revision: 7,
            autostart: true,
            windows_transparency: true,
            lock: LockState::Held,
            running: running.into(),
        }
    }

    fn empty(settings: Settings) -> Snapshot {
        Snapshot {
            accounts: vec![],
            games: vec![],
            settings,
            revision: 0,
            autostart: false,
            windows_transparency: false,
            lock: LockState::Busy,
            running: vec![],
        }
    }

    /// TypeScript checks the same examples against the page's types.
    #[test]
    fn the_json_is_what_the_page_expects() {
        let file = include_str!("../../../src/state.example.ts");
        let (_, examples) = file.split_once("Snapshot[] = ").unwrap();
        let examples = examples.trim_end().trim_end_matches(';');
        let examples: Value = serde_json::from_str(examples).unwrap();

        let light = Settings {
            theme: Theme::Light,
            style: Style::Plain,
            same_server: true,
            windows: Windows::ShowAll,
            ..Settings::default()
        };
        let ours = [full(), empty(Settings::default()), empty(light)].map(|state| {
            let mut json = serde_json::to_value(&state).unwrap();
            // Not in the examples, because the parts of the page don't get it.
            let revision = json.as_object_mut().unwrap().remove("revision");
            assert_eq!(revision, Some(state.revision.into()));
            json
        });
        assert_eq!(Value::from(ours.to_vec()), examples);

        let settings = Settings::default();
        let answer = SavedSettings {
            settings: settings.clone(),
            revision: 7,
        };
        let expected = json!({ "settings": settings, "revision": 7 });
        assert_eq!(serde_json::to_value(answer).unwrap(), expected);
    }
}
