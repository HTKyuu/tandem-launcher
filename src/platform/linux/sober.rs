//! Sober, from https://sober.vinegarhq.org. It opens a link like Roblox itself does,
//! with the ticket of the account in it.
//!
//! By itself Sober only opens once, so every account gets a folder and a network of its
//! own.
//!
//! The launcher can also be built without keys and clicks in Sober: take
//! `sober-automations` out of `default` in `Cargo.toml`. All of it asks for
//! `ALLOWS_PRESSES`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant, UNIX_EPOCH};
use std::{env, fs, io};

use serde_json::{Map, Value};

use super::flatpak::{Sandbox, Scope, files_of, sandboxes, user_folder};
use super::network::{self, Way};
use super::runtimes::{Kind, Opened, UNKNOWN};
use super::{cores, folders, memory, private_folder, processes, tree};
use crate::IDENTIFIER;
use crate::light::{Light, POTATO};
use crate::platform::RuntimeState;
use crate::platform::starting::{Launch, StartError};

/// See above.
pub(super) const ALLOWS_PRESSES: bool = cfg!(feature = "sober-automations");

pub(super) const APP: &str = "org.vinegarhq.Sober";
/// Every Sober takes this one, so two need a network of their own.
const PORT: u16 = 54448;
/// What Sober has downloaded. It is the same for every account.
const COPIED: [&str; 4] = ["packages", "assets", "exe", "asset_overlay"];
/// How long the last Sober of an account has to be gone.
const GONE_WITHIN: Duration = Duration::from_secs(5);
const LOOK_EVERY: Duration = Duration::from_millis(100);

const OPEN_ONCE: &str = "Open Sober once by itself first, so it can download Roblox.";
const STILL_OPEN: &str = "Sober is still open for {name}. Close it first.";
const NO_COPY: &str = "Couldn't get Sober ready for {name}. Is the disk full?";

pub(super) fn is_there() -> bool {
    Scope::of(APP).is_some()
}

pub(super) fn state() -> RuntimeState {
    let only_one = network::missing();
    let hint = match ALLOWS_PRESSES {
        false => "Every account gets a Sober of its own. Automations don't work in it.",
        true => "Every account gets a Sober of its own.",
    };
    RuntimeState {
        name: Some("Sober"),
        hint: only_one.or(Some(hint)),
        only_one,
        installed: UNKNOWN,
    }
}

/// Each with a folder of its own, and a network too if another one is open.
pub(super) fn open(launch: &Launch) -> Result<Opened, StartError> {
    let scope = Scope::of(APP).ok_or(StartError::NotInstalled)?;
    let own = folders::own();
    if !data_in(&own).join(COPIED[0]).is_dir() {
        return Err(StartError::Because(OPEN_ONCE));
    }
    let home = home_of(launch.user_id);
    let is_open = || {
        let is_its = |one: &Sandbox| is_sober(one) && one.home.as_deref() == Some(&*home);
        sandboxes().iter().any(is_its)
    };
    let until = Instant::now() + GONE_WITHIN;
    while is_open() {
        if Instant::now() >= until {
            return Err(StartError::Because(STILL_OPEN));
        }
        sleep(LOOK_EVERY);
    }
    prepare(&own, &home, launch).map_err(|_| StartError::Because(NO_COPY))?;

    let is_alone = !processes::has(Kind::Sober) && !tree::is_taken(PORT);
    let way = match is_alone {
        true => None,
        false => Some(Way::find()?),
    };
    let mut command = scope.run();
    command.args(for_x11());
    let mut command = match way {
        None => {
            command.arg(APP);
            command
        }
        Some(way) => way.around(command, APP, "sober"),
    };
    command
        .arg(launch.link.expose())
        .env("HOME", &home)
        .env("FLATPAK_USER_DIR", user_folder())
        // They would lead back to the person's own.
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_CACHE_HOME");
    let keys = own.join(".Xauthority");
    if env::var_os("XAUTHORITY").is_none() && keys.is_file() {
        command.env("XAUTHORITY", keys);
    }
    let mut child = spawn(command, launch.one_core)?;
    let network = match way.map(|way| way.connect(child.id())).transpose() {
        Ok(network) => network,
        Err(error) => {
            // The whole sandbox goes with it.
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    Ok(Opened {
        child,
        kind: Kind::Sober,
        logs: logs_in(&home),
        first: None,
        network,
        login: None,
        leaves: Some(cookies_in(&home)),
    })
}

/// Without anything to read or write: it would end up in the launcher's.
pub(super) fn spawn(
    mut command: Command,
    one_core: bool,
) -> Result<std::process::Child, StartError> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    memory::with_less(&mut command);
    if one_core {
        cores::start_on_one(&mut command);
    }
    command.spawn().map_err(|_| StartError::NotInstalled)
}

fn is_sober(sandbox: &Sandbox) -> bool {
    sandbox.app == APP
}

/// Only windows of X11 can be hidden by others. On Wayland they are shown by XWayland.
pub(super) fn for_x11() -> &'static [&'static str] {
    match env::var_os("DISPLAY") {
        Some(_) => &[
            "--socket=x11",
            "--nosocket=wayland",
            "--env=SDL_VIDEODRIVER=x11",
        ],
        None => &[],
    }
}

fn home_of(user_id: u64) -> PathBuf {
    let all = folders::data().join(IDENTIFIER).join("sober");
    all.join(user_id.to_string())
}

fn data_in(home: &Path) -> PathBuf {
    files_of(APP, home).join("data/sober")
}

fn config_in(home: &Path) -> PathBuf {
    files_of(APP, home).join("config/sober/config.json")
}

fn cookies_in(home: &Path) -> PathBuf {
    data_in(home).join("cookies")
}

fn logs_in(home: &Path) -> Vec<PathBuf> {
    let data = data_in(home);
    vec![data.join("appData/logs"), data.join("sober_logs")]
}

/// Gives the account what Sober has downloaded, and the person's settings. Never a
/// login: each comes with the link.
fn prepare(own: &Path, home: &Path, launch: &Launch) -> io::Result<()> {
    private_folder(home)?;
    let (from, to) = (data_in(own), data_in(home));
    fs::create_dir_all(&to)?;
    for name in COPIED {
        copy_if_new(
            &from.join(name),
            &to.join(name),
            &home.join(format!("{name}.copied")),
        )?;
    }
    if !to.join("state").exists() && from.join("state").is_file() {
        fs::copy(from.join("state"), to.join("state"))?;
    }
    // One that crashed could have left it.
    let _ = fs::remove_file(cookies_in(home));

    let settings = fs::read_to_string(config_in(own)).unwrap_or_default();
    let config = config_in(home);
    fs::create_dir_all(config.parent().expect("it is in a folder"))?;
    fs::write(config, settings_for(&settings, launch.files.potato))?;
    let light = Light::new(to.join("appData"), home.join("roblox-files-changed"));
    light.for_one(launch.files);
    Ok(())
}

/// The person's settings of Sober for one account.
fn settings_for(own: &str, potato: bool) -> String {
    // Sober itself writes a warning above it.
    let lines = own
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"));
    let text: String = lines.flat_map(|line| [line, "\n"]).collect();
    let mut settings: Map<String, Value> = serde_json::from_str(&text).unwrap_or_default();
    // All would share one place in the keyring, and get each other's login.
    settings.insert("use_libsecret".into(), false.into());
    if potato {
        let mut flags = match settings.remove("fflags") {
            Some(Value::Object(flags)) => flags,
            _ => Map::new(),
        };
        flags.extend(POTATO.map(|(name, value)| (name.into(), value.into())));
        settings.insert("fflags".into(), flags.into());
    }
    serde_json::to_string_pretty(&settings).expect("it is only text")
}

/// Copies a folder if it isn't the same as the last time, which `note` tells.
pub(super) fn copy_if_new(from: &Path, to: &Path, note: &Path) -> io::Result<()> {
    if !from.is_dir() {
        return Ok(());
    }
    let looks = looks_of(from)?;
    if to.is_dir() && fs::read_to_string(note).is_ok_and(|known| known == looks) {
        return Ok(());
    }
    let new = to.with_extension("new");
    let _ = fs::remove_file(note);
    remove_folder(&new)?;
    // Takes no room where the disk can share what is the same.
    let copied = Command::new("cp")
        .args(["-a", "--reflink=auto", "-T", "--"])
        .args([from, &new])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !copied.success() {
        let _ = remove_folder(&new);
        return Err(io::Error::other("it couldn't be copied"));
    }
    remove_folder(to)?;
    fs::rename(&new, to)?;
    fs::write(note, looks)
}

/// How many files there are, how large they are, and when the last one was changed.
fn looks_of(folder: &Path) -> io::Result<String> {
    let (mut files, mut bytes, mut newest) = (0_u64, 0_u64, 0_u128);
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            // Not that of what it points to.
            let about = entry.metadata()?;
            if about.is_dir() {
                folders.push(entry.path());
                continue;
            }
            files += 1;
            bytes += about.len();
            let changed = about.modified()?.duration_since(UNIX_EPOCH);
            newest = newest.max(changed.unwrap_or_default().as_nanos());
        }
    }
    Ok(format!("{files} {bytes} {newest}"))
}

pub(super) fn remove_folder(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub(super) fn forget(user_id: u64) {
    let _ = remove_folder(&home_of(user_id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_of_the_person_stay() {
        let own = "// !!! STOP !!!\n{\"use_opengl\": true, \"use_libsecret\": true,\n\
                   \"fflags\": {\"FIntMine\": 1}}";
        let read = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        let plain = read(&settings_for(own, false));
        let expected = r#"{"use_opengl":true,"use_libsecret":false,"fflags":{"FIntMine":1}}"#;
        assert_eq!(plain, read(expected));

        let potato = read(&settings_for(own, true));
        assert_eq!(potato["use_opengl"], true);
        assert_eq!(potato["fflags"]["FIntMine"], 1);
        assert_eq!(potato["fflags"]["FIntDebugForceMSAASamples"], "1");

        // Broken ones are those of Sober.
        assert_eq!(
            read(&settings_for("{", false)),
            read(r#"{"use_libsecret":false}"#)
        );
    }

    #[test]
    fn a_folder_is_only_copied_again_if_it_has_changed() {
        let dir = tempfile::tempdir().unwrap();
        let [from, to, note] = ["from", "to", "note"].map(|name| dir.path().join(name));
        copy_if_new(&from, &to, &note).unwrap();
        assert!(!to.exists());

        fs::create_dir_all(from.join("deep")).unwrap();
        fs::write(from.join("deep/a"), "one").unwrap();
        copy_if_new(&from, &to, &note).unwrap();
        assert_eq!(fs::read_to_string(to.join("deep/a")).unwrap(), "one");

        fs::write(to.join("own"), "stays").unwrap();
        copy_if_new(&from, &to, &note).unwrap();
        assert!(to.join("own").exists());

        fs::write(from.join("b"), "two").unwrap();
        copy_if_new(&from, &to, &note).unwrap();
        assert!(to.join("b").exists() && !to.join("own").exists());
        assert!(!dir.path().join("to.new").exists());
    }

    #[test]
    fn a_login_is_never_taken_along() {
        let dir = tempfile::tempdir().unwrap();
        let [own, home] = ["own", "home"].map(|name| dir.path().join(name));
        fs::create_dir_all(data_in(&own).join("packages")).unwrap();
        fs::write(cookies_in(&own), "secret").unwrap();
        fs::create_dir_all(data_in(&home)).unwrap();
        fs::write(cookies_in(&home), "old").unwrap();
        prepare(&own, &home, &launch()).unwrap();
        assert!(data_in(&home).join("packages").is_dir());
        assert!(!cookies_in(&home).exists());
        assert_eq!(fs::read_to_string(cookies_in(&own)).unwrap(), "secret");
        assert!(config_in(&home).is_file());

        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&home).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    fn launch() -> Launch {
        Launch {
            user_id: 1,
            target: Default::default(),
            link: crate::model::Secret::new("roblox-player:1"),
            files: Default::default(),
            one_core: false,
        }
    }
}
