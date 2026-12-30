//! Cordial, from https://github.com/luohoa97/cordial. It opens several accounts by
//! itself, each in a profile of its own. A profile keeps its login, and a ticket isn't
//! taken: so every account logs in there once.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

use serde_json::{Map, Value};

use super::flatpak::{Scope, files_of, find_program};
use super::memory::in_own_group;
use super::runtimes::{Kind, Opened};
use super::sober::{remove_folder, spawn};
use super::{folders, private_folder};
use crate::IDENTIFIER;
use crate::light::{Light, POTATO};
use crate::link::{Target, encode, is_game_id};
use crate::platform::starting::{Launch, StartError};

pub(super) const APP: &str = "io.github.luohoa97.Cordial";
/// The names its programs have. The first one is what a person starts.
pub(super) const PROGRAMS: [&str; 2] = ["cordial-shell", "cordial-run"];

const LOG_IN: &str = "Log in as {name} in the Cordial window. That's only needed once.";
const LOG_IN_ON_WAYLAND: &str =
    "Cordial can only log in on Wayland. Log in there once as {name}, then X11 works too.";

enum Install {
    Program(PathBuf),
    Flatpak(Scope),
}

impl Install {
    fn find() -> Option<Install> {
        let program = find_program(PROGRAMS[0]).map(Install::Program);
        program.or_else(|| Scope::of(APP).map(Install::Flatpak))
    }

    /// Where it keeps its profiles.
    fn profiles(&self) -> PathBuf {
        match self {
            Install::Program(_) => profiles_of_program(),
            Install::Flatpak(_) => profiles_of_flatpak(),
        }
    }

    fn command(&self, on_x11: bool) -> Command {
        match self {
            Install::Program(program) => {
                let mut command = Command::new(program);
                if on_x11 {
                    command.env("CORDIAL_X11", "1");
                }
                command
            }
            Install::Flatpak(scope) => {
                let mut command = scope.run();
                if on_x11 {
                    command.args(["--socket=x11", "--env=CORDIAL_X11=1"]);
                }
                command.arg(APP);
                command
            }
        }
    }
}

fn profiles_of_program() -> PathBuf {
    let chosen = env::var_os("CORDIAL_PROFILE_ROOT").map(PathBuf::from);
    chosen.unwrap_or_else(|| folders::data().join("cordial/profiles"))
}

fn profiles_of_flatpak() -> PathBuf {
    files_of(APP, &folders::own()).join("data/cordial/profiles")
}

pub(super) fn is_there() -> bool {
    Install::find().is_some()
}

pub(super) fn open(launch: &Launch) -> Result<Opened, StartError> {
    let cordial = Install::find().ok_or(StartError::NotInstalled)?;
    let is_known = signed_in_note(launch.user_id).is_file();
    let has_wayland = env::var_os("WAYLAND_DISPLAY").is_some();
    if !is_known && !has_wayland {
        return Err(StartError::Because(LOG_IN_ON_WAYLAND));
    }
    // Its login page only opens on Wayland, and only windows of X11 can be hidden.
    let on_x11 = is_known && env::var_os("DISPLAY").is_some();
    let name = profile_of(launch.user_id);
    let profile = cordial.profiles().join(&name);
    // What doesn't work out is left as it is: the client then only needs more.
    let _ = prepare(&profile, launch);

    let mut command = cordial.command(on_x11);
    command.args(["--profile", &name, "--play"]);
    if let Some(link) = link_to(&launch.target) {
        command.arg(link);
    }
    // Flatpak does that by itself.
    if let Install::Program(_) = cordial {
        command = in_own_group(command);
    }
    Ok(Opened {
        child: spawn(command, launch.one_core)?,
        kind: Kind::Cordial,
        logs: vec![app_data(&profile).join("logs")],
        first: (!is_known).then_some(LOG_IN),
        network: None,
        // It logs in on Wayland, where nobody can hide a window.
        login: None,
        leaves: None,
    })
}

/// Why it ended right after it was started.
pub(super) fn reason(code: Option<i32>) -> &'static str {
    match code {
        Some(3) => "{name} is already open in Cordial. Close it there first.",
        Some(4) => "Open Cordial once by itself first, so it can download Roblox.",
        _ => "Cordial closed right away for {name}. Open it by itself to see why.",
    }
}

/// Only the launcher makes profiles with these names.
fn profile_of(user_id: u64) -> String {
    format!("tandem-{user_id}")
}

fn app_data(profile: &Path) -> PathBuf {
    profile.join("data/files/appData")
}

fn prepare(profile: &Path, launch: &Launch) -> io::Result<()> {
    private_folder(profile)?;
    let file = profile.join("flags.json");
    let before = fs::read_to_string(&file).unwrap_or_default();
    if let Some(flags) = flags_for(&before, launch.files.potato) {
        fs::write(file, flags)?;
    }
    let note = own_folder().join(format!("{}-files-changed", launch.user_id));
    private_folder(&own_folder())?;
    Light::new(app_data(profile), note).for_one(launch.files);
    Ok(())
}

/// The flags of a profile with potato graphics or without. None if nothing changes, or
/// if nobody can tell what is in there.
pub(super) fn flags_for(before: &str, potato: bool) -> Option<String> {
    let known: Map<String, Value> = match before.trim() {
        "" => Map::new(),
        text => serde_json::from_str(text).ok()?,
    };
    let mut flags = known.clone();
    for (name, value) in POTATO {
        match potato {
            true => flags.insert(name.into(), value.into()),
            false if flags.get(name).is_some_and(|now| now == value) => flags.remove(name),
            false => None,
        };
    }
    (flags != known).then(|| serde_json::to_string_pretty(&flags).expect("it is only text"))
}

/// Where to go, without a ticket. None if it should only open.
pub(super) fn link_to(target: &Target) -> Option<String> {
    let mut link = format!("roblox://experiences/start?placeId={}", target.place_id?);
    if let Some(code) = &target.link_code {
        link += &format!("&linkCode={}", encode(code.expose()));
    } else if let Some(id) = target.game_id.as_ref().filter(|id| is_game_id(id)) {
        link += &format!("&gameInstanceId={id}");
    }
    Some(link)
}

fn own_folder() -> PathBuf {
    folders::data().join(IDENTIFIER).join("cordial")
}

/// Is there once the log of the profile has named the account.
fn signed_in_note(user_id: u64) -> PathBuf {
    own_folder().join(format!("{user_id}-is-logged-in"))
}

pub(super) fn signed_in(user_id: u64, is_right: bool) {
    let note = signed_in_note(user_id);
    let _ = match is_right {
        true => private_folder(&own_folder()).and_then(|()| fs::write(note, "")),
        // The next start opens where a person can log in.
        false => fs::remove_file(note),
    };
}

pub(super) fn forget(user_id: u64) {
    let _ = fs::remove_file(signed_in_note(user_id));
    let _ = fs::remove_file(own_folder().join(format!("{user_id}-files-changed")));
    // Also of a Cordial that isn't installed anymore: the login is still in there.
    for profiles in [profiles_of_program(), profiles_of_flatpak()] {
        let _ = remove_folder(&profiles.join(profile_of(user_id)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Secret;

    #[test]
    fn the_link_has_no_ticket() {
        let target = |place_id| Target {
            place_id,
            ..Target::default()
        };
        assert_eq!(link_to(&target(None)), None);
        let start = "roblox://experiences/start?placeId=1818";
        assert_eq!(link_to(&target(Some(1818))).unwrap(), start);

        let id = "c3f1a7e2-91d4-4c1b-9a55-0123456789ab";
        let mut to = target(Some(1818));
        to.game_id = Some(id.into());
        assert_eq!(
            link_to(&to).unwrap(),
            format!("{start}&gameInstanceId={id}")
        );
        to.game_id = Some("x&placeId=1".into());
        assert_eq!(link_to(&to).unwrap(), start);
        to.link_code = Some(Secret::new("12 3&"));
        assert_eq!(link_to(&to).unwrap(), format!("{start}&linkCode=12%203%26"));
    }

    #[test]
    fn only_the_flags_of_the_launcher_come_and_go() {
        let own = r#"{"FIntMine": "1"}"#;
        assert_eq!(flags_for("", false), None);
        assert_eq!(flags_for(own, false), None);
        assert_eq!(flags_for("nonsense", true), None);

        let potato = flags_for(own, true).unwrap();
        assert!(potato.contains("FFlagDebugSkyGray") && potato.contains("FIntMine"));
        assert_eq!(flags_for(&potato, true), None);
        let without: Value = serde_json::from_str(&flags_for(&potato, false).unwrap()).unwrap();
        assert_eq!(without, serde_json::from_str::<Value>(own).unwrap());
    }
}
