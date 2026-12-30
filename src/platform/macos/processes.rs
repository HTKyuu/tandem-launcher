//! Opens, lists and closes Roblox clients.
//!
//! macOS itself would only bring the open client to the front instead of opening a
//! second one: Roblox's app asks for that. So its program is started directly, as
//! macOS does too, and not changed in any way.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};
use std::{env, mem, ptr, thread};

use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_foundation::{NSString, NSURL};
use tokio::task::spawn_blocking;
use tokio::time::{Instant, sleep};

use super::plain::is_program;
use crate::model::Secret;
pub use crate::platform::starting::{Client, StartError};
use crate::platform::starting::{Launch, new_after};

pub(crate) const ROBLOX: &str = "RobloxPlayer";
/// Runs while Roblox updates itself.
const INSTALLER: &str = "RobloxPlayerInstaller";
const APPS: [&str; 2] = ["Roblox.app", "RobloxPlayer.app"];
/// How long a client has to close by itself before it is ended.
const CLOSE_WITHIN: Duration = Duration::from_secs(5);
/// How long macOS may take to end a client.
const END_WITHIN: Duration = Duration::from_secs(1);
const CHECK_EVERY: Duration = Duration::from_millis(100);
/// So often it looks whether a client is still there.
const LOOK_EVERY: Duration = Duration::from_millis(250);
const LONGEST_PATH: usize = 4096;
/// What macOS calls a process that has ended and is only still listed.
const ZOMBIE: u32 = 5;

/// The process ids of all Roblox clients, oldest first. None if macOS can't tell.
pub async fn clients() -> Option<Vec<u32>> {
    spawn_blocking(|| list(ROBLOX)).await.ok().flatten()
}

/// On macOS Roblox waits in the menu bar with another program, which takes over no
/// start. So no client ever waits.
pub fn waiting() -> Vec<u32> {
    Vec::new()
}

pub fn end_waiting() -> Vec<u32> {
    Vec::new()
}

/// Whether Roblox is updating itself. None if macOS can't tell.
pub async fn installer_runs() -> Option<bool> {
    let running = spawn_blocking(|| list(INSTALLER)).await.ok().flatten()?;
    Some(!running.is_empty())
}

/// The process ids of all programs of Roblox with this file name, oldest first. None
/// if the list isn't complete.
pub(crate) fn list(name: &str) -> Option<Vec<u32>> {
    let mut found: Vec<Process> = all_pids()?
        .into_iter()
        .filter_map(|pid| Process::open(pid, name))
        .collect();
    found.sort_by_key(|process| process.started);
    Some(found.into_iter().map(|process| process.pid).collect())
}

fn all_pids() -> Option<Vec<u32>> {
    // SAFETY: without a buffer it only counts.
    let count = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };
    // Some may start meanwhile.
    let mut pids: Vec<libc::pid_t> = vec![0; usize::try_from(count).ok()? + 256];
    let size = i32::try_from(mem::size_of_val(pids.as_slice())).ok()?;
    // SAFETY: the buffer is as large as it says.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    let count = usize::try_from(count).ok().filter(|&count| count > 0)?;
    if count >= pids.len() {
        return None;
    }
    pids.truncate(count);
    Some(
        pids.into_iter()
            .filter_map(|pid| pid.try_into().ok())
            .collect(),
    )
}

/// Opens the link and returns the new Roblox client once it stays.
///
/// Start one at a time: if Roblox updates itself, another process takes its place.
pub async fn start(launch: &Launch) -> Result<Client, StartError> {
    let (pid, started) = new_after(|| list(ROBLOX), spawn(launch)).await?;
    Ok(Client {
        pid,
        is_direct: pid == started,
        own_logs: Vec::new(),
        first: None,
    })
}

/// Opens the link and takes the program that was started for the client. Several at
/// once are no problem. Only right if the last one from `start` was direct.
pub async fn start_directly(launch: &Launch) -> Result<Client, StartError> {
    let pid = spawn(launch).await.ok_or(StartError::NotInstalled)?;
    Ok(Client {
        pid,
        is_direct: true,
        own_logs: Vec::new(),
        first: None,
    })
}

/// Gives the process id of Roblox's program.
async fn spawn(launch: &Launch) -> Option<u32> {
    let link = launch.link.clone();
    let save_ram = launch.files.save_ram;
    let spawning = spawn_blocking(move || {
        let mut client = command(&program()?, &link, save_ram).spawn().ok()?;
        let pid = client.id();
        // Otherwise it stays in the list after it has ended. A thread that only waits
        // costs next to nothing.
        let _ = thread::Builder::new()
            .name("client".into())
            .stack_size(64 * 1024)
            .spawn(move || client.wait());
        Some(pid)
    });
    spawning.await.ok().flatten()
}

/// It contains the link, so never print it. With `save_ram` macOS lets the program draw
/// one pixel where a sharp screen has four, and its memory goes back to the system as soon
/// as it is free. Both are switches of macOS, Roblox stays as it is.
fn command(program: &Path, link: &Secret, save_ram: bool) -> Command {
    let mut command = Command::new(program);
    command
        .arg("-protocolString")
        .arg(link.expose())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if save_ram {
        command.args(["-AppleMagnifiedMode", "YES"]);
        command.env("MallocSpaceEfficient", "1");
        // The same for the allocator that Roblox may bring along (mimalloc).
        command.env("MIMALLOC_PURGE_DELAY", "0");
    }
    if let Some(folder) = program.parent() {
        command.current_dir(folder);
    }
    command
}

/// Roblox's program: where its installer puts it, or in the app that macOS opens its
/// links with.
fn program() -> Option<PathBuf> {
    let home = env::home_dir().map(|home| home.join("Applications"));
    let folders = [Some(PathBuf::from("/Applications")), home];
    folders
        .into_iter()
        .flatten()
        .flat_map(|folder| APPS.map(|app| folder.join(app)))
        .chain(app_for_links())
        .map(|app| app.join("Contents/MacOS").join(ROBLOX))
        .find(|program| program.is_file() && is_program(program, ROBLOX))
}

fn app_for_links() -> Option<PathBuf> {
    autoreleasepool(|_| {
        let link = NSURL::URLWithString(&NSString::from_str("roblox-player:1"))?;
        let app = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&link)?;
        Some(PathBuf::from(app.path()?.to_string()))
    })
}

/// Whether Roblox was replaced by a newer version since then.
pub fn newer_version(_: &Path, since: SystemTime) -> bool {
    let since = since.duration_since(SystemTime::UNIX_EPOCH);
    let (Some(program), Ok(since)) = (program(), since) else {
        return false;
    };
    // Not when it was made or changed, which can be the time of Roblox's own computer.
    let there_since = program.metadata().map(|program| program.ctime());
    there_since.is_ok_and(|at| u64::try_from(at).is_ok_and(|at| at >= since.as_secs()))
}

/// The folder of the Roblox that `start` opens. It looks for its flags there, in its own
/// app, and nowhere else. An update removes them with the rest.
pub fn current_version() -> Option<PathBuf> {
    Some(program()?.parent()?.to_path_buf())
}

/// Closes a Roblox client: first as Quit in its menu does, and if that takes too long
/// by ending it. Does nothing if the process isn't a Roblox client.
pub async fn close(pid: u32) {
    let Some(process) = Process::open(pid, ROBLOX) else {
        return;
    };
    if !autoreleasepool(|_| process.app().is_some_and(|app| app.terminate())) {
        process.signal(libc::SIGTERM);
    }
    if !process.ended_within(CLOSE_WITHIN).await {
        process.signal(libc::SIGKILL);
        process.ended_within(END_WITHIN).await;
    }
}

/// Returns when this Roblox client is gone, at once if there is none.
pub async fn ended(pid: u32) {
    if let Some(process) = Process::open(pid, ROBLOX) {
        while process.is_running() {
            sleep(LOOK_EVERY).await;
        }
    }
}

/// A process that is known by its start too, because macOS uses its number again once
/// it has ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Process {
    pub(crate) pid: u32,
    /// Seconds and microseconds.
    pub(crate) started: (u64, u64),
}

impl Process {
    /// None if it is gone, or if it isn't the program of Roblox with this file name.
    pub(crate) fn open(pid: u32, name: &str) -> Option<Process> {
        let started = start_of(pid)?;
        is_program(&path_of(pid)?, name).then_some(Process { pid, started })
    }

    pub(crate) fn is_running(&self) -> bool {
        start_of(self.pid) == Some(self.started)
    }

    /// None if macOS doesn't know it as an app, for example while it starts.
    pub(crate) fn app(&self) -> Option<objc2::rc::Retained<NSRunningApplication>> {
        let pid = self.pid.try_into().ok()?;
        NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            .filter(|_| self.is_running())
    }

    fn signal(&self, signal: i32) {
        if let Ok(pid) = i32::try_from(self.pid)
            && pid > 1
            && self.is_running()
        {
            // SAFETY: this only sends a signal to a client that was just looked up.
            unsafe { libc::kill(pid, signal) };
        }
    }

    async fn ended_within(&self, time: Duration) -> bool {
        let until = Instant::now() + time;
        while self.is_running() {
            if Instant::now() >= until {
                return false;
            }
            sleep(CHECK_EVERY).await;
        }
        true
    }
}

/// None if there is no such process anymore.
fn start_of(pid: u32) -> Option<(u64, u64)> {
    // SAFETY: a plain struct of numbers, and the size is its own.
    unsafe {
        let mut info: libc::proc_bsdinfo = mem::zeroed();
        let size = mem::size_of::<libc::proc_bsdinfo>() as i32;
        let filled = libc::proc_pidinfo(
            pid.try_into().ok()?,
            libc::PROC_PIDTBSDINFO,
            0,
            (&raw mut info).cast(),
            size,
        );
        let runs = filled == size && info.pbi_status != ZOMBIE;
        runs.then_some((info.pbi_start_tvsec, info.pbi_start_tvusec))
    }
}

fn path_of(pid: u32) -> Option<PathBuf> {
    let mut path = vec![0_u8; LONGEST_PATH];
    // SAFETY: the buffer is as large as it says.
    let length = unsafe {
        libc::proc_pidpath(
            pid.try_into().ok()?,
            path.as_mut_ptr().cast(),
            LONGEST_PATH as u32,
        )
    };
    path.truncate(usize::try_from(length).ok().filter(|&length| length > 0)?);
    Some(PathBuf::from(String::from_utf8(path).ok()?))
}

/// The clients by their number, for what macOS says about the windows of all.
pub(super) fn opened(pids: &[u32]) -> HashMap<u32, Process> {
    let open = |&pid: &u32| Some((pid, Process::open(pid, ROBLOX)?));
    pids.iter().filter_map(open).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_itself_and_that_it_is_not_roblox() {
        let own = std::process::id();
        assert!(all_pids().unwrap().contains(&own));
        assert_eq!(path_of(own), env::current_exe().ok());
        assert!(start_of(own).is_some());
        assert_eq!(Process::open(own, ROBLOX), None);
        assert_eq!(Process::open(own, "tandem_launcher"), None);
    }

    #[test]
    fn a_process_that_ended_is_gone() {
        let mut child = Command::new("/bin/sleep").arg("60").spawn().unwrap();
        let pid = child.id();
        let process = Process {
            pid,
            started: start_of(pid).unwrap(),
        };
        assert!(process.is_running());
        child.kill().unwrap();
        // Before anybody has waited for it, it is still listed.
        thread::sleep(Duration::from_millis(300));
        assert!(!process.is_running());
        child.wait().unwrap();
        assert!(!process.is_running());
    }

    #[tokio::test]
    async fn another_program_is_never_closed_and_counts_as_ended() {
        let mut child = Command::new("/bin/sleep").arg("60").spawn().unwrap();
        close(child.id()).await;
        ended(child.id()).await;
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn the_link_is_an_argument_of_its_own() {
        let program = Path::new("/Applications/Roblox.app/Contents/MacOS/RobloxPlayer");
        let command = command(program, &Secret::new("roblox-player:1+a b"), false);
        let arguments: Vec<_> = command.get_args().collect();
        assert_eq!(arguments, ["-protocolString", "roblox-player:1+a b"]);
        assert_eq!(command.get_current_dir(), program.parent());
        assert_eq!(command.get_envs().count(), 0);
    }

    #[test]
    fn one_that_saves_ram_gets_the_switches_of_macos() {
        let program = Path::new("/Applications/Roblox.app/Contents/MacOS/RobloxPlayer");
        let command = command(program, &Secret::new("the-link"), true);
        let arguments: Vec<_> = command.get_args().collect();
        let expected = ["-protocolString", "the-link", "-AppleMagnifiedMode", "YES"];
        assert_eq!(arguments, expected);
        let around: Vec<_> = command.get_envs().collect();
        let switches = [("MIMALLOC_PURGE_DELAY", "0"), ("MallocSpaceEfficient", "1")];
        assert_eq!(
            around,
            switches.map(|(name, value)| (name.as_ref(), Some(value.as_ref())))
        );
    }
}
