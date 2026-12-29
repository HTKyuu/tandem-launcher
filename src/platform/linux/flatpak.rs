//! Apps in a sandbox of Flatpak: whether one is installed, and which are open.

use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, mem};

use super::folders;

/// For whom an app is installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    User,
    System,
}

impl Scope {
    /// None if the app isn't installed, or Flatpak itself.
    pub fn of(app: &str) -> Option<Scope> {
        find_program("flatpak")?;
        let mut both = [Scope::User, Scope::System].into_iter();
        both.find(|scope| scope.active(app).exists())
    }

    /// What the app itself has as `/app`.
    pub fn files(self, app: &str) -> PathBuf {
        self.active(app).join("files")
    }

    fn active(self, app: &str) -> PathBuf {
        let folder = match self {
            Scope::User => user_folder(),
            Scope::System => env::var_os("FLATPAK_SYSTEM_DIR")
                .map_or_else(|| "/var/lib/flatpak".into(), PathBuf::from),
        };
        folder.join("app").join(app).join("current/active")
    }

    /// `flatpak run` for this one. The app and its arguments are still to come.
    pub fn run(self) -> Command {
        let mut command = Command::new("flatpak");
        command.arg("run").arg(match self {
            Scope::User => "--user",
            Scope::System => "--system",
        });
        command
    }
}

/// Where the apps are that a person installed only for themself.
pub(super) fn user_folder() -> PathBuf {
    let chosen = env::var_os("FLATPAK_USER_DIR").map(PathBuf::from);
    chosen.unwrap_or_else(|| folders::data().join("flatpak"))
}

/// What an app keeps in a person's folder.
pub(super) fn files_of(app: &str, home: &Path) -> PathBuf {
    home.join(".var/app").join(app)
}

/// Where a program of this name is.
pub(super) fn find_program(name: &str) -> Option<PathBuf> {
    let folders = env::var_os("PATH")?;
    env::split_paths(&folders)
        .map(|folder| folder.join(name))
        .find(|path| path.is_file())
}

/// An app that is open.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Sandbox {
    /// Of `flatpak run`, which stays as long as the app is open.
    pub pid: u32,
    pub app: String,
    /// The person's folder as the app was told.
    pub home: Option<PathBuf>,
    /// The first process inside.
    pub inside: Option<u32>,
}

pub(super) fn sandboxes() -> Vec<Sandbox> {
    let folder = folders::running().map(|running| running.join(".flatpak"));
    let folder = folder.and_then(|folder| fs::read_dir(folder).ok());
    let entries = folder.into_iter().flatten().flatten();
    let folders = entries.map(|entry| entry.path());
    folders
        .filter(|folder| is_open(folder))
        .filter_map(|folder| sandbox(&folder))
        .collect()
}

/// What Flatpak noted about an app stays after it has ended, until Flatpak runs again.
/// But only an open one holds the lock.
fn is_open(folder: &Path) -> bool {
    let Ok(file) = File::open(folder.join(".ref")) else {
        return false;
    };
    // SAFETY: it is made of nothing but numbers.
    let mut lock: libc::flock = unsafe { mem::zeroed() };
    lock.l_type = libc::F_WRLCK as _;
    lock.l_whence = libc::SEEK_SET as _;
    // SAFETY: the file and `lock` are there during the call. It only asks who has it.
    let asked = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut lock) };
    asked == 0 && i32::from(lock.l_type) != libc::F_UNLCK
}

fn sandbox(folder: &Path) -> Option<Sandbox> {
    let read = |name: &str| fs::read_to_string(folder.join(name)).ok();
    let pid = read("pid")?.trim().parse().ok()?;
    let info = read("info")?;
    let value = |key: &str| {
        let mut lines = info.lines().filter_map(|line| line.split_once('='));
        lines.find(|(known, _)| *known == key).map(|(_, it)| it)
    };
    // Its files are in `.var/app/<app>` of that folder.
    let home = value("instance-path").and_then(|path| Path::new(path).ancestors().nth(3));
    let inside = read("bwrapinfo.json")
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|info| info.get("child-pid")?.as_u64()?.try_into().ok());
    Some(Sandbox {
        pid,
        app: value("name")?.to_owned(),
        home: home.map(Path::to_path_buf),
        inside,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_flatpak_notes_about_an_open_app() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| fs::write(folder.path().join(name), text).unwrap();
        assert_eq!(sandbox(folder.path()), None);
        write("pid", "4711");
        write(
            "info",
            "[Application]\nname=org.vinegarhq.Sober\nruntime=runtime/org.freedesktop.Platform\n\n\
             [Instance]\ninstance-id=1\n\
             instance-path=/home/somebody/.var/app/org.vinegarhq.Sober\n",
        );
        let open = |inside| Sandbox {
            pid: 4711,
            app: "org.vinegarhq.Sober".into(),
            home: Some("/home/somebody".into()),
            inside,
        };
        assert_eq!(sandbox(folder.path()), Some(open(None)));
        write("bwrapinfo.json", "{\n    \"child-pid\": 4720\n}");
        assert_eq!(sandbox(folder.path()), Some(open(Some(4720))));
    }

    #[test]
    fn an_app_that_has_ended_is_not_open() {
        let folder = tempfile::tempdir().unwrap();
        assert!(!is_open(folder.path()));
        let file = File::create(folder.path().join(".ref")).unwrap();
        assert!(!is_open(folder.path()));

        // Of the kind that also counts for the process that has it.
        // SAFETY: it is made of nothing but numbers.
        let mut lock: libc::flock = unsafe { mem::zeroed() };
        lock.l_type = libc::F_WRLCK as _;
        // SAFETY: the file and `lock` are there during the call.
        let taken = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &lock) };
        assert_eq!(taken, 0);
        assert!(is_open(folder.path()));
        drop(file);
        assert!(!is_open(folder.path()));
    }

    #[test]
    fn finds_programs_only_by_their_name() {
        assert!(find_program("sh").is_some());
        assert_eq!(find_program("no-such-program-of-anybody"), None);
    }
}
