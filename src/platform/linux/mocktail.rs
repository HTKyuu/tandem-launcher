//! Mocktail, from https://github.com/komaruworld/mocktail, and Nightcap, which was made
//! from it: https://github.com/CoderDayton/nightcap. Both are started in the same way
//! and call their program `mocktail`.
//!
//! Neither takes a ticket, so every account logs in once, in a folder of its own.
//!
//! One that is started again gives its link to the one that is open, which it knows by
//! the path of its program. So every account has a path of its own that leads to the
//! same program. That is also so in Flatpak, where all of an app share one folder for
//! what is open.

use std::ffi::{CString, OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};
use std::{env, fs, io, mem};

use super::cordial::{flags_for, link_to};
use super::flatpak::{Scope, files_of, find_program, sandboxes, user_folder};
use super::memory::in_own_group;
use super::runtimes::{Kind, Opened, UNKNOWN};
use super::sober::{copy_if_new, for_x11, remove_folder, spawn};
use super::{folders, private_folder, processes, tree};
use crate::IDENTIFIER;
use crate::light::Light;
use crate::platform::RuntimeState;
use crate::platform::starting::{Launch, StartError};

/// What differs between the two.
pub(super) struct Runtime {
    kind: Kind,
    /// How Flatpak and the files of a package call it.
    pub app: &'static str,
    /// The folder of the launcher with those of the accounts.
    folder: &'static str,
    /// Without a link it would open a window of its own instead of Roblox.
    opens_with: Option<&'static str>,
    state: RuntimeState,
    log_in: &'static str,
    is_open: &'static str,
    /// These two if its program can't have another path.
    one_at_a_time: &'static str,
    opens_once: &'static str,
    no_copy: &'static str,
    pub closed: &'static str,
}

pub(super) static NIGHTCAP: Runtime = Runtime {
    kind: Kind::Nightcap,
    app: "io.github.CoderDayton.nightcap",
    folder: "nightcap",
    opens_with: Some("--play"),
    state: RuntimeState {
        name: Some("Nightcap"),
        hint: Some("Every account logs in once in the Nightcap window."),
        only_one: None,
        installed: UNKNOWN,
    },
    log_in: "Log in as {name} in the Nightcap window. That's only needed once.",
    is_open: "Nightcap is still open for {name}. Close it first.",
    one_at_a_time: "This Nightcap only opens one account at a time.",
    opens_once: "This Nightcap only opens once. Close the one that is open, then start {name}.",
    no_copy: "Couldn't get Nightcap ready for {name}. Is the disk full?",
    closed: "Nightcap closed right away for {name}. Open it by itself to see why.",
};

pub(super) static MOCKTAIL: Runtime = Runtime {
    kind: Kind::Mocktail,
    app: "space.bigrat.mocktail",
    folder: "mocktail",
    opens_with: None,
    state: RuntimeState {
        name: Some("Mocktail"),
        hint: Some("Every account logs in once in the Mocktail window."),
        only_one: None,
        installed: UNKNOWN,
    },
    log_in: "Log in as {name} in the Mocktail window. That's only needed once.",
    is_open: "Mocktail is still open for {name}. Close it first.",
    one_at_a_time: "This Mocktail only opens one account at a time.",
    opens_once: "This Mocktail only opens once. Close the one that is open, then start {name}.",
    no_copy: "Couldn't get Mocktail ready for {name}. Is the disk full?",
    closed: "Mocktail closed right away for {name}. Open it by itself to see why.",
};

/// The program of both, and the folder each has its files in.
const PROGRAM: &str = "mocktail";
/// How the names of their other programs begin: the login page, questions, the updater.
const OTHER_PROGRAMS: &str = "mocktail_";
/// The real program where another one with its name only starts it, as on NixOS.
const WRAPPED: &str = ".mocktail-wrapped";
/// Linux cuts the names of processes.
const WRAPPED_IN_LIST: &str = ".mocktail-wrapp";
/// What Roblox needs from `current.json`, which only counts with all of them.
const DOWNLOADED: [&str; 4] = [
    "payloads",
    "compatibility_profiles",
    "host_abi_profiles",
    "approvals",
];
/// Would let an account use the login of the person's own, or their settings.
const NOT_TAKEN_ALONG: [&str; 8] = [
    "MOCKTAIL_CONFIG_ROOT",
    "MOCKTAIL_CONFIG_FILE",
    "MOCKTAIL_DATA_ROOT",
    "MOCKTAIL_CACHE_ROOT",
    "MOCKTAIL_STATE_ROOT",
    "MOCKTAIL_AUTH_ROOT",
    "MOCKTAIL_COOKIE_FILE",
    "MOCKTAIL_ROBLOX_COOKIES",
];
/// How long the last one has to be gone.
const GONE_WITHIN: Duration = Duration::from_secs(5);
const LOOK_EVERY: Duration = Duration::from_millis(100);

enum Install {
    Program(PathBuf),
    AppImage(PathBuf),
    Flatpak(Scope),
}

/// Where one of them keeps its things, for the person or for an account.
struct Files {
    data: PathBuf,
    config: PathBuf,
}

impl Files {
    fn new(data: PathBuf, config: PathBuf) -> Files {
        Files {
            data: data.join(PROGRAM),
            config: config.join(PROGRAM),
        }
    }

    fn in_sandbox(app: &str, home: &Path) -> Files {
        let files = files_of(app, home);
        Files::new(files.join("data"), files.join("config"))
    }

    fn login(&self) -> PathBuf {
        self.data.join("auth")
    }

    /// Roblox's own.
    fn app_data(&self) -> PathBuf {
        self.data.join("android/data/files/appData")
    }
}

impl Runtime {
    pub fn is_there(&self) -> bool {
        self.find().is_some()
    }

    pub fn state(&self) -> RuntimeState {
        let opens_once = self.find().is_some_and(|install| self.opens_once(&install));
        RuntimeState {
            only_one: opens_once.then_some(self.one_at_a_time),
            ..self.state
        }
    }

    /// Whether all accounts would share one path to the program.
    fn opens_once(&self, install: &Install) -> bool {
        let is_bound = match install {
            Install::Program(program) => leads_elsewhere(program),
            Install::Flatpak(scope) => {
                leads_elsewhere(&scope.files(self.app).join("bin").join(PROGRAM))
            }
            Install::AppImage(_) => false,
        };
        is_bound || !may_run_in(&folders::data())
    }

    fn find(&self) -> Option<Install> {
        let is_it = |program: &PathBuf| self.is_program(program);
        let program = find_program(PROGRAM).filter(is_it);
        let program = program.map(Install::Program);
        program
            .or_else(|| self.app_image().map(Install::AppImage))
            .or_else(|| Scope::of(self.app).map(Install::Flatpak))
    }

    /// Both have the same name, but each brings an entry for the menu.
    fn is_program(&self, program: &Path) -> bool {
        let program = fs::canonicalize(program).unwrap_or_else(|_| program.to_path_buf());
        let Some(prefix) = program.parent().and_then(Path::parent) else {
            return false;
        };
        let entry = format!("share/applications/{}.desktop", self.app);
        prefix.join(entry).is_file()
    }

    /// An AppImage can be anywhere. Nightcap notes where it is when the person lets it
    /// into the menu.
    fn app_image(&self) -> Option<PathBuf> {
        let entry = format!("applications/{}.appimage.desktop", self.app);
        let entry = fs::read_to_string(folders::data().join(entry)).ok()?;
        let mut lines = entry.lines();
        let path = PathBuf::from(lines.find_map(|line| line.strip_prefix("TryExec="))?);
        (path.is_absolute() && path.is_file()).then_some(path)
    }

    fn home_of(&self, user_id: u64) -> PathBuf {
        let all = folders::data().join(IDENTIFIER).join(self.folder);
        all.join(user_id.to_string())
    }

    pub fn open(&self, launch: &Launch) -> Result<Opened, StartError> {
        let install = self.find().ok_or(StartError::NotInstalled)?;
        let home = self.home_of(launch.user_id);
        let is_shared = self.opens_once(&install);
        // One that is open already would take the link, with whoever is logged in there.
        let until = Instant::now() + GONE_WITHIN;
        while match is_shared {
            true => processes::has(self.kind),
            false => self.is_open_in(&home),
        } {
            if Instant::now() >= until {
                return Err(StartError::Because(match is_shared {
                    true => self.opens_once,
                    false => self.is_open,
                }));
            }
            sleep(LOOK_EVERY);
        }
        let is_flatpak = matches!(install, Install::Flatpak(_));
        let own = match is_flatpak {
            false => Files::new(folders::data(), folders::config()),
            true => Files::in_sandbox(self.app, &folders::own()),
        };
        let its = Files::in_sandbox(self.app, &home);
        let no_copy = |_| StartError::Because(self.no_copy);
        prepare(&own, &its, &home, launch).map_err(no_copy)?;
        let own_path = match &install {
            _ if is_shared => None,
            Install::Program(program) => {
                let program = fs::canonicalize(program).map_err(no_copy)?;
                let prefix = program.ancestors().nth(2).map(Path::to_path_buf);
                let prefix = prefix.unwrap_or_default();
                Some(own_path_of_program(&prefix, &prefix, &home))
            }
            Install::AppImage(image) => Some(own_path_of_image(image, &home)),
            Install::Flatpak(scope) => {
                // An app only sees this folder of the person's.
                let its = files_of(self.app, &home);
                Some(own_path_of_program(
                    &scope.files(self.app),
                    Path::new("/app"),
                    &its,
                ))
            }
        };
        let own_path = own_path.transpose().map_err(no_copy)?;
        if !is_flatpak {
            // It would ask every account whether it may go into the menu.
            let state = files_of(self.app, &home).join(".local/state/mocktail");
            let _ = fs::create_dir_all(&state);
            let _ = fs::write(state.join("appimage-menu-declined"), "declined\n");
        }
        let login = its.login().join("roblox.cookie");
        let is_known = login.is_file();

        let mut command = self.command(&install, own_path, &home, launch.files.fps.is_some());
        match link_to(&launch.target) {
            Some(link) => command.arg(link),
            None => command.args(self.opens_with),
        };
        // Flatpak does that by itself.
        if !is_flatpak {
            command = in_own_group(command);
        }
        Ok(Opened {
            child: spawn(command, launch.one_core)?,
            kind: self.kind,
            logs: vec![its.app_data().join("logs")],
            first: (!is_known).then_some(self.log_in),
            network: None,
            login: Some(login),
            leaves: None,
        })
    }

    /// Whether one is open that has this folder.
    fn is_open_in(&self, home: &Path) -> bool {
        let data = files_of(self.app, home).join("data");
        let is_its = |pid| variable(pid, "XDG_DATA_HOME").is_some_and(|its| data == its);
        sandboxes()
            .iter()
            .any(|one| one.app == self.app && one.home.as_deref() == Some(home))
            || tree::all()
                .iter()
                .any(|(&pid, stat)| kind_of(pid, &stat.name) == Some(self.kind) && is_its(pid))
    }

    /// `own_path` is that of the account to the program, if it has one.
    fn command(
        &self,
        install: &Install,
        own_path: Option<PathBuf>,
        home: &Path,
        has_cap: bool,
    ) -> Command {
        // All would share one place in the keyring, and get each other's login.
        let mut settings = vec![("MOCKTAIL_USE_LIBSECRET", "0")];
        // Closing an account closes it.
        settings.push(("NIGHTCAP_REOPEN_AFTER_GAME", "0"));
        if has_cap {
            // Leaves it to what Roblox itself has saved, see `light`.
            settings.push(("MOCKTAIL_FRAME_RATE_LIMIT", "-1"));
        }
        let mut command = match install {
            Install::Program(program) | Install::AppImage(program) => {
                let files = files_of(self.app, home);
                let mut command = Command::new(own_path.as_ref().unwrap_or(program));
                command
                    .envs(settings)
                    .env("XDG_DATA_HOME", files.join("data"))
                    .env("XDG_CONFIG_HOME", files.join("config"))
                    .env("XDG_CACHE_HOME", files.join("cache"))
                    .env("XDG_STATE_HOME", files.join(".local/state"));
                if env::var_os("DISPLAY").is_some() {
                    command.env("SDL_VIDEODRIVER", "x11");
                }
                command
            }
            Install::Flatpak(scope) => {
                let mut command = scope.run();
                command.args(for_x11());
                let settings = settings.iter();
                command.args(settings.map(|(name, value)| format!("--env={name}={value}")));
                if let Some(program) = own_path {
                    command.arg(format!("--command={}", program.display()));
                }
                command
                    .arg(self.app)
                    .env("HOME", home)
                    .env("FLATPAK_USER_DIR", user_folder())
                    // They would lead back to the person's own.
                    .env_remove("XDG_DATA_HOME")
                    .env_remove("XDG_CONFIG_HOME")
                    .env_remove("XDG_CACHE_HOME")
                    .env_remove("XDG_STATE_HOME");
                let keys = folders::own().join(".Xauthority");
                if env::var_os("XAUTHORITY").is_none() && keys.is_file() {
                    command.env("XAUTHORITY", keys);
                }
                command
            }
        };
        for name in NOT_TAKEN_ALONG {
            command.env_remove(name);
        }
        command
    }

    /// Whether the log named the right account.
    pub fn signed_in(&self, user_id: u64, is_right: bool) {
        let note = wrong_login(&self.home_of(user_id));
        let _ = match is_right {
            true => fs::remove_file(note),
            false => fs::write(note, ""),
        };
    }

    pub fn forget(&self, user_id: u64) {
        let _ = remove_folder(&self.home_of(user_id));
    }
}

/// In Nightcap's AppImage every program is started by this one, which then has its name.
const LOADER: &str = "ld-linux";

/// Which one it is, if the process is their program and not in a sandbox. `name` is the
/// one that Linux lists.
pub(super) fn kind_of(pid: u32, name: &str) -> Option<Kind> {
    let may_be = [PROGRAM, WRAPPED_IN_LIST].contains(&name) || name.starts_with(LOADER);
    if !may_be || ![PROGRAM, WRAPPED].contains(&&*program_of(pid)?) {
        return None;
    }
    let is_nightcap = fs::read_link(format!("/proc/{pid}/exe"))
        .is_ok_and(|program| NIGHTCAP.is_program(&program))
        // Where its AppImage is unpacked.
        || variable(pid, "APPDIR").is_some_and(|folder| {
            let entry = format!("{}.desktop", NIGHTCAP.app);
            Path::new(&folder).join(entry).is_file()
        });
    // One that somebody built may have no entry for the menu.
    Some(match is_nightcap {
        true => Kind::Nightcap,
        false => Kind::Mocktail,
    })
}

/// The file name of the program that really runs.
fn program_of(pid: u32) -> Option<String> {
    let program = tree::program(pid)?;
    if !program.starts_with(LOADER) {
        return Some(program);
    }
    let line = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let mut parts = line.split(|&byte| byte == 0);
    while let Some(part) = parts.next() {
        // A folder can have the same name.
        if part == b"--library-path" {
            parts.next();
            continue;
        }
        let name = Path::new(OsStr::from_bytes(part)).file_name();
        let name = name.and_then(OsStr::to_str).unwrap_or_default();
        if name == PROGRAM || name.starts_with(OTHER_PROGRAMS) {
            return Some(name.to_owned());
        }
    }
    None
}

/// What a process was given when it was started.
fn variable(pid: u32, name: &str) -> Option<OsString> {
    let all = fs::read(format!("/proc/{pid}/environ")).ok()?;
    let mut all = all.split(|&byte| byte == 0);
    let of_it = |one: &[u8]| {
        let value = one.strip_prefix(name.as_bytes())?.strip_prefix(b"=")?;
        Some(OsStr::from_bytes(value).to_owned())
    };
    all.find_map(of_it)
}

/// A script starts a program somewhere else, which then has the same path for all. NixOS
/// also has programs that do nothing but that.
fn leads_elsewhere(program: &Path) -> bool {
    let program = fs::canonicalize(program).unwrap_or_else(|_| program.to_path_buf());
    let mut start = [0; 4];
    let read = fs::File::open(&program).and_then(|mut file| file.read_exact(&mut start));
    read.is_err() || start != *b"\x7fELF" || program.with_file_name(WRAPPED).exists()
}

/// A person can forbid that programs run from the disk with their files.
fn may_run_in(folder: &Path) -> bool {
    let Ok(folder) = CString::new(folder.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: it is made of nothing but numbers, and both are there during the call.
    unsafe {
        let mut about: libc::statvfs = mem::zeroed();
        libc::statvfs(folder.as_ptr(), &mut about) != 0 || about.f_flag & libc::ST_NOEXEC == 0
    }
}

/// Gives the account a path of its own to the program in `prefix`. It finds everything
/// else from there, so that has to be in the same places. `seen_as` is what the program
/// itself sees `prefix` as.
fn own_path_of_program(prefix: &Path, seen_as: &Path, folder: &Path) -> io::Result<PathBuf> {
    let own = folder.join("program");
    let bin = own.join("bin");
    fs::create_dir_all(&bin)?;
    for entry in fs::read_dir(prefix)? {
        let name = entry?.file_name();
        if name != "bin" {
            link(&seen_as.join(&name), &own.join(&name))?;
        }
    }
    for entry in fs::read_dir(prefix.join("bin"))? {
        let name = entry?.file_name();
        if name.as_bytes().starts_with(OTHER_PROGRAMS.as_bytes()) {
            link(&seen_as.join("bin").join(&name), &bin.join(&name))?;
        }
    }
    let to = bin.join(PROGRAM);
    // Linux tells the path of the program itself, not that of a link to it.
    take(&prefix.join("bin").join(PROGRAM), &to, has_same)?;
    Ok(to)
}

/// The same for an AppImage. Nightcap may have updated that of the account since.
fn own_path_of_image(image: &Path, home: &Path) -> io::Result<PathBuf> {
    let to = home.join("program.AppImage");
    let is_new_enough = |from: &Path, to: &Path| {
        let changed = |file: &Path| fs::metadata(file)?.modified();
        Ok(changed(to)? >= changed(from)?)
    };
    take(image, &to, is_new_enough)?;
    Ok(to)
}

/// Makes a link unless it leads there already.
fn link(from: &Path, to: &Path) -> io::Result<()> {
    if fs::read_link(to).is_ok_and(|known| known == from) {
        return Ok(());
    }
    if fs::symlink_metadata(to).is_ok() {
        fs::remove_file(to)?;
    }
    symlink(from, to)
}

/// Whether both have the same in them. Flatpak and NixOS give all files the same time.
fn has_same(one: &Path, other: &Path) -> io::Result<bool> {
    let (first, second) = (fs::metadata(one)?, fs::metadata(other)?);
    if (first.dev(), first.ino()) == (second.dev(), second.ino()) {
        return Ok(true);
    }
    Ok(first.len() == second.len() && fs::read(one)? == fs::read(other)?)
}

/// The same file at another place, unless `is_there` says that it is there already. It is
/// only copied where it can't have two places.
fn take(
    from: &Path,
    to: &Path,
    is_there: impl Fn(&Path, &Path) -> io::Result<bool>,
) -> io::Result<()> {
    if is_there(from, to).unwrap_or(false) {
        return Ok(());
    }
    // Never writes into a file that has a second place.
    let new = to.with_extension("new");
    let _ = fs::remove_file(&new);
    if fs::hard_link(from, &new).is_err() {
        fs::copy(from, &new)?;
        // It may be one that nobody may write into.
        fs::File::open(&new)?.set_modified(fs::metadata(from)?.modified()?)?;
    }
    fs::rename(&new, to)?;
    // Does nothing if both were the same file already.
    let _ = fs::remove_file(new);
    Ok(())
}

/// Whether a process shows something that the person has to see, even if Roblox is
/// hidden: a page to log in, or a question. `name` as above.
pub(super) fn needs_person(pid: u32, name: &str) -> bool {
    let is_one = |name: &str| name.starts_with(OTHER_PROGRAMS);
    is_one(name) || name.starts_with(LOADER) && program_of(pid).is_some_and(|name| is_one(&name))
}

/// Is there if the last login was that of another account.
fn wrong_login(home: &Path) -> PathBuf {
    home.join("wrong-login")
}

/// Gives the account what the person's own one has downloaded, and their settings.
/// Never a login. Without a download it gets Roblox by itself.
fn prepare(own: &Files, its: &Files, home: &Path, launch: &Launch) -> io::Result<()> {
    private_folder(home)?;
    for folder in [&its.data, &its.config] {
        fs::create_dir_all(folder)?;
    }
    if wrong_login(home).exists() {
        remove_folder(&its.login())?;
        remove_folder(&its.data.join("webview"))?;
        fs::remove_file(wrong_login(home))?;
    }
    take_download(own, its, home)?;
    for (from, to) in [(&own.data, &its.data), (&own.config, &its.config)] {
        for name in ["asset_overlay", "textures"] {
            let note = home.join(format!("{name}.copied"));
            copy_if_new(&from.join(name), &to.join(name), &note)?;
        }
    }
    if own.config.join("config.yaml").is_file() {
        fs::copy(
            own.config.join("config.yaml"),
            its.config.join("config.yaml"),
        )?;
    }
    let flags = fs::read_to_string(own.config.join("fflags.json")).unwrap_or_default();
    let flags = match launch.files.potato {
        true => flags_for(&flags, true).unwrap_or(flags),
        false => flags,
    };
    let to = its.config.join("fflags.json");
    match flags.trim() {
        "" if to.exists() => fs::remove_file(to)?,
        "" => {}
        _ => fs::write(to, flags)?,
    }
    let note = home.join("roblox-files-changed");
    Light::new(its.app_data(), note).for_one(launch.files);
    Ok(())
}

/// Copies Roblox, unless it is the same as the last time.
fn take_download(own: &Files, its: &Files, home: &Path) -> io::Result<()> {
    const WHICH: &str = "current.json";
    let Ok(which) = fs::read_to_string(own.data.join(WHICH)) else {
        return Ok(());
    };
    let note = home.join("roblox.copied");
    let has_it = its.data.join(WHICH).is_file();
    if has_it && fs::read_to_string(&note).is_ok_and(|known| known == which) {
        return Ok(());
    }
    // It counts only once all of it is there.
    let _ = fs::remove_file(its.data.join(WHICH));
    for name in DOWNLOADED {
        let note = home.join(format!("{name}.copied"));
        copy_if_new(&own.data.join(name), &its.data.join(name), &note)?;
    }
    fs::write(its.data.join(WHICH), &which)?;
    fs::write(note, which)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::light::Start;
    use crate::model::Secret;
    use std::time::UNIX_EPOCH;

    fn launch(files: Start) -> Launch {
        Launch {
            user_id: 1,
            target: Default::default(),
            link: Secret::new("roblox-player:1"),
            files,
            one_core: false,
        }
    }

    fn write(file: &Path, text: &str) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn read(file: PathBuf) -> String {
        fs::read_to_string(file).unwrap()
    }

    #[test]
    fn the_two_are_told_apart_by_their_entry_for_the_menu() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("bin/mocktail");
        write(&program, "");
        assert!(!NIGHTCAP.is_program(&program) && !MOCKTAIL.is_program(&program));
        let entry = |app: &str| {
            let name = format!("share/applications/{app}.desktop");
            folder.path().join(name)
        };
        write(&entry(NIGHTCAP.app), "");
        assert!(NIGHTCAP.is_program(&program) && !MOCKTAIL.is_program(&program));

        // Also if it is only a link that leads there.
        let link = folder.path().join("link");
        std::os::unix::fs::symlink(&program, &link).unwrap();
        assert!(NIGHTCAP.is_program(&link));
        fs::remove_file(entry(NIGHTCAP.app)).unwrap();
        write(&entry(MOCKTAIL.app), "");
        assert!(MOCKTAIL.is_program(&program) && !NIGHTCAP.is_program(&program));
    }

    #[test]
    fn an_account_gets_roblox_and_settings_but_never_a_login() {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("home");
        let own = Files::in_sandbox(NIGHTCAP.app, &folder.path().join("own"));
        let its = Files::in_sandbox(NIGHTCAP.app, &home);
        let prepare = |files| prepare(&own, &its, &home, &launch(files)).unwrap();
        // The person never had one open.
        prepare(Start::default());
        assert!(!its.data.join("current.json").exists());

        write(&own.data.join("payloads/one/roblox"), "large");
        write(&own.data.join("approvals/one.json"), "yes");
        write(&own.data.join("current.json"), "one");
        write(&own.data.join("auth/roblox.cookie"), "secret");
        write(&own.data.join("webview/cookies"), "secret");
        write(&own.config.join("config.yaml"), "mine: true");
        write(&own.config.join("fflags.json"), r#"{"FIntMine": 1}"#);
        prepare(Start::default());
        assert_eq!(read(its.data.join("payloads/one/roblox")), "large");
        assert_eq!(read(its.data.join("approvals/one.json")), "yes");
        assert_eq!(read(its.data.join("current.json")), "one");
        assert_eq!(read(its.config.join("config.yaml")), "mine: true");
        assert_eq!(read(its.config.join("fflags.json")), r#"{"FIntMine": 1}"#);
        assert!(!its.login().exists() && !its.data.join("webview").exists());

        // It has updated by itself since, which stays until the person's own does.
        write(&its.data.join("current.json"), "two");
        write(&its.data.join("payloads/two/roblox"), "larger");
        let potato = Start {
            potato: true,
            ..Start::default()
        };
        prepare(potato);
        assert_eq!(read(its.data.join("current.json")), "two");
        assert!(its.data.join("payloads/two/roblox").exists());
        let flags = read(its.config.join("fflags.json"));
        assert!(flags.contains("FIntMine") && flags.contains("FFlagDebugSkyGray"));

        write(&own.data.join("payloads/three/roblox"), "largest");
        write(&own.data.join("current.json"), "three");
        fs::remove_file(own.config.join("fflags.json")).unwrap();
        prepare(Start::default());
        assert_eq!(read(its.data.join("current.json")), "three");
        assert!(its.data.join("payloads/three/roblox").exists());
        assert!(!its.config.join("fflags.json").exists());
    }

    #[test]
    fn only_a_wrong_login_goes_at_the_next_start() {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("home");
        let own = Files::in_sandbox(MOCKTAIL.app, &folder.path().join("own"));
        let its = Files::in_sandbox(MOCKTAIL.app, &home);
        let prepare = || prepare(&own, &its, &home, &launch(Start::default())).unwrap();
        let login = its.login().join("roblox.cookie");
        write(&login, "of the account");
        prepare();
        assert!(login.exists());
        write(&wrong_login(&home), "");
        prepare();
        assert!(!login.exists() && !wrong_login(&home).exists());
    }

    #[test]
    fn every_account_has_a_path_of_its_own_to_the_same_program() {
        let folder = tempfile::tempdir().unwrap();
        let prefix = folder.path().join("usr");
        let program = prefix.join("bin/mocktail");
        write(&program, "\x7fELF one");
        write(&prefix.join("bin/mocktail_updater"), "updater");
        write(&prefix.join("bin/another"), "");
        write(&prefix.join("lib/mocktail/mocktail_settings"), "settings");
        write(
            &prefix.join(format!("share/applications/{}.desktop", NIGHTCAP.app)),
            "",
        );
        assert!(!leads_elsewhere(&program) && leads_elsewhere(&prefix.join("bin/another")));
        let wrapped = program.with_file_name(WRAPPED);
        write(&wrapped, "\x7fELF");
        assert!(leads_elsewhere(&program));
        fs::remove_file(wrapped).unwrap();
        assert!(may_run_in(folder.path()));

        let homes = ["1", "2"].map(|name| folder.path().join(name));
        let take = || {
            homes
                .each_ref()
                .map(|home| own_path_of_program(&prefix, &prefix, home).unwrap())
        };
        let [one, two] = take();
        assert_ne!(one, two);
        for own in [&one, &two] {
            assert_eq!(fs::canonicalize(own).unwrap(), *own);
            assert!(NIGHTCAP.is_program(own));
            let near = |name: &str| own.with_file_name(name);
            assert_eq!(read(near("mocktail_updater")), "updater");
            assert!(!near("another").exists());
            assert_eq!(read(near("../lib/mocktail/mocktail_settings")), "settings");
        }
        // An update brings a new file. What the person has never changes.
        fs::remove_file(&program).unwrap();
        write(&program, "\x7fELF two");
        take();
        assert_eq!(read(one), "\x7fELF two");
        assert_eq!(read(program.clone()), "\x7fELF two");

        // Flatpak gives the new one the same time as the old one, and the same length
        // happens.
        let at = |file: &Path| {
            let file = fs::File::open(file).unwrap();
            file.set_modified(UNIX_EPOCH).unwrap();
        };
        at(&program);
        let old = own_path_of_program(&prefix, &prefix, &homes[0]).unwrap();
        fs::remove_file(&program).unwrap();
        write(&program, "\x7fELF six");
        at(&program);
        own_path_of_program(&prefix, &prefix, &homes[0]).unwrap();
        assert_eq!(read(old), "\x7fELF six");

        // In Flatpak it sees the same files somewhere else.
        let home = folder.path().join("3");
        let own = own_path_of_program(&prefix, Path::new("/app"), &home).unwrap();
        let leads_to = |name: &str| fs::read_link(own.with_file_name(name)).unwrap();
        assert_eq!(leads_to("../lib"), Path::new("/app/lib"));
        let updater = Path::new("/app/bin/mocktail_updater");
        assert_eq!(leads_to("mocktail_updater"), updater);
    }

    #[test]
    fn an_account_keeps_a_newer_app_image() {
        let folder = tempfile::tempdir().unwrap();
        let image = folder.path().join("Nightcap.AppImage");
        let home = folder.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let at = |file: &Path, seconds| {
            let time = UNIX_EPOCH + Duration::from_secs(seconds);
            let file = fs::File::options().write(true).open(file).unwrap();
            file.set_modified(time).unwrap();
        };
        write(&image, "one");
        at(&image, 100);
        let own = own_path_of_image(&image, &home).unwrap();
        assert_eq!(read(own.clone()), "one");
        // It has updated itself.
        fs::remove_file(&own).unwrap();
        write(&own, "two");
        at(&own, 200);
        own_path_of_image(&image, &home).unwrap();
        assert_eq!(
            (read(own.clone()), read(image.clone())),
            ("two".into(), "one".into())
        );
        // And now the person's own did.
        fs::remove_file(&image).unwrap();
        write(&image, "three");
        at(&image, 300);
        own_path_of_image(&image, &home).unwrap();
        assert_eq!(read(own), "three");
    }

    #[test]
    fn what_a_person_has_to_see_is_told_apart_from_roblox() {
        // Linux cuts the names of processes.
        assert!(needs_person(1, "mocktail_webvie") && needs_person(1, "mocktail_failur"));
        assert!(!needs_person(1, "mocktail") && !needs_person(1, "cordial-shell"));
    }

    #[test]
    fn those_of_an_app_image_are_known_although_the_loader_runs() {
        let folder = tempfile::tempdir().unwrap();
        let lib = folder.path().join("lib/mocktail");
        fs::create_dir_all(&lib).unwrap();
        let start = |name: &str| {
            let program = folder.path().join(name);
            fs::copy("/bin/sleep", &program).unwrap();
            let mut child = Command::new("/lib64/ld-linux-x86-64.so.2")
                .arg("--library-path")
                .arg(format!("/lib/x86_64-linux-gnu:{}", lib.display()))
                .args([program.as_os_str(), "60".as_ref()])
                .env("APPDIR", folder.path())
                .spawn()
                .unwrap();
            let name = loop {
                // It is this test itself until then.
                if tree::program(child.id()).is_some_and(|name| name.starts_with(LOADER)) {
                    break tree::all()[&child.id()].name.clone();
                }
                sleep(Duration::from_millis(10));
            };
            let found = || (kind_of(child.id(), &name), needs_person(child.id(), &name));
            let before = found();
            let entry = folder.path().join(format!("{}.desktop", NIGHTCAP.app));
            write(&entry, "");
            let after = found();
            fs::remove_file(entry).unwrap();
            child.kill().unwrap();
            child.wait().unwrap();
            [before, after]
        };
        let [mocktail, nightcap] = [Some(Kind::Mocktail), Some(Kind::Nightcap)];
        assert_eq!(start("mocktail"), [(mocktail, false), (nightcap, false)]);
        assert_eq!(start("mocktail_settings"), [(None, true); 2]);
        assert_eq!(start("another"), [(None, false); 2]);
    }
}
