//! Opens, lists and closes Roblox clients. A client is the program that was started
//! for it, with everything below that one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

use tokio::sync::oneshot;
use tokio::task::spawn_blocking;
use tokio::time::{Instant, sleep, timeout};

use super::flatpak::sandboxes;
use super::mocktail::{MOCKTAIL, NIGHTCAP};
use super::runtimes::{self, Kind, Opened};
pub(super) use super::tree::Process;
use super::tree::Stat;
use super::{cordial, mocktail, sober, tree, x11};
use crate::platform::starting::Launch;
pub use crate::platform::starting::{Client, StartError};

/// There is only one kind, see `runtimes`.
pub(crate) const ROBLOX: &str = "";

/// One that doesn't work ends within this time.
const STAYS: Duration = Duration::from_secs(2);
/// How long a client has to close by itself before it is ended.
const CLOSE_WITHIN: Duration = Duration::from_secs(5);
const END_WITHIN: Duration = Duration::from_secs(1);
const CHECK_EVERY: Duration = Duration::from_millis(100);
/// So often it looks whether a client is still there.
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// These only look after the sandbox. If they end, all in it does, without a chance to
/// save anything.
pub(super) const HELPERS: [&str; 4] = ["bwrap", "xdg-dbus-proxy", "flatpak", "sh"];

const CLOSED: &str = "Sober closed right away for {name}. Open it by itself to see why.";

/// Those that this launcher has started, oldest first.
static STARTED: Mutex<Vec<(Process, Kind)>> = Mutex::new(Vec::new());

fn started() -> MutexGuard<'static, Vec<(Process, Kind)>> {
    STARTED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The process ids of all Roblox clients, oldest first. None if Linux can't tell.
pub async fn clients() -> Option<Vec<u32>> {
    spawn_blocking(|| list(ROBLOX)).await.ok().flatten()
}

/// No client waits in the tray for the next start.
pub fn waiting() -> Vec<u32> {
    Vec::new()
}

pub fn end_waiting() -> Vec<u32> {
    Vec::new()
}

/// All of them update Roblox before it opens, in the same process.
pub async fn installer_runs() -> Option<bool> {
    Some(false)
}

pub(crate) fn list(_: &str) -> Option<Vec<u32>> {
    let mut found: Vec<Process> = open_ones()
        .into_iter()
        .map(|(process, _)| process)
        .collect();
    found.sort_by_key(|process| process.started);
    Some(found.into_iter().map(|process| process.pid).collect())
}

/// Whether one of this kind is open, whoever has started it.
pub(super) fn has(kind: Kind) -> bool {
    open_ones().iter().any(|(_, known)| *known == kind)
}

/// Also those that a person or an earlier launcher has started.
fn open_ones() -> Vec<(Process, Kind)> {
    let mut found = started().clone();
    found.retain(|(process, _)| process.is_running());
    let sandboxed = sandboxes().into_iter().filter_map(|sandbox| {
        let kind = match &*sandbox.app {
            sober::APP => Kind::Sober,
            cordial::APP => Kind::Cordial,
            app if app == NIGHTCAP.app => Kind::Nightcap,
            app if app == MOCKTAIL.app => Kind::Mocktail,
            _ => return None,
        };
        Some((Process::at(sandbox.pid)?, kind))
    });
    for one in sandboxed {
        if found.iter().all(|(known, _)| *known != one.0) {
            found.push(one);
        }
    }
    // Those that aren't in a sandbox. What belongs to one from above is no other client,
    // and neither is what one of these has started.
    let all = tree::all();
    let mut others: Vec<(Process, Kind)> = all
        .iter()
        .filter_map(|(&pid, stat)| {
            let started = stat.started;
            Some((Process { pid, started }, kind_of(pid, &stat.name)?))
        })
        .collect();
    let mut clients: Vec<u32> = found.iter().map(|(one, _)| one.pid).collect();
    clients.extend(others.iter().map(|(one, _)| one.pid));
    others.retain(|(one, _)| {
        let is_it = |pid: &u32| *pid == one.pid;
        !found.iter().any(|(known, _)| is_it(&known.pid))
            && !tree::above(one.pid, &all).any(|pid| clients.contains(&pid))
    });
    found.extend(others);
    found
}

/// None if it is no client. The window of Cordial itself is none either.
fn kind_of(pid: u32, name: &str) -> Option<Kind> {
    let is_cordial = cordial::PROGRAMS.contains(&name)
        && tree::program(pid).is_some_and(|name| cordial::PROGRAMS.contains(&&*name))
        && tree::arguments(pid).iter().any(|one| one == "--play");
    match is_cordial {
        true => Some(Kind::Cordial),
        false => mocktail::kind_of(pid, name),
    }
}

/// Opens the client. Start one at a time, see `start_directly`.
pub async fn start(launch: &Launch) -> Result<Client, StartError> {
    start_directly(launch).await
}

/// Opens the client and returns once it stays. Never opens two at once: the second one
/// has to see that the first one is there.
pub async fn start_directly(launch: &Launch) -> Result<Client, StartError> {
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE_AT_A_TIME.lock().await;
    let launch = launch.clone();
    let opening = spawn_blocking(move || {
        let opened = runtimes::open(&launch)?;
        let kind = opened.kind;
        let (logs, first) = (opened.logs.clone(), opened.first);
        // It can't be gone from the list before somebody has waited for it.
        let process = Process::at(opened.child.id());
        if let Some(process) = process {
            let mut started = started();
            started.retain(|(process, _)| process.is_running());
            started.push((process, kind));
            if let Some(file) = opened.login.clone().filter(|file| !file.is_file()) {
                let mut login = LOGIN.lock().unwrap_or_else(PoisonError::into_inner);
                login.push((process, file));
            }
        }
        Ok((process, kind, logs, first, wait_for(opened)))
    });
    let (process, kind, own_logs, first, ended) =
        opening.await.map_err(|_| StartError::NotInstalled)??;
    let ended = timeout(STAYS, ended).await;
    let (Some(process), Err(_)) = (process, &ended) else {
        let code = ended.ok().and_then(Result::ok).flatten();
        return Err(StartError::Because(match kind {
            Kind::Sober => CLOSED,
            Kind::Cordial => cordial::reason(code),
            Kind::Nightcap => NIGHTCAP.closed,
            Kind::Mocktail => MOCKTAIL.closed,
        }));
    };
    Ok(Client {
        pid: process.pid,
        is_direct: true,
        own_logs,
        first,
    })
}

/// Tells the exit code once it has ended. Otherwise it would stay in the list of Linux.
/// A thread that only waits costs next to nothing.
fn wait_for(mut opened: Opened) -> oneshot::Receiver<Option<i32>> {
    let (sender, ended) = oneshot::channel();
    let wait = move || {
        let code = opened.child.wait().ok().and_then(|status| status.code());
        drop(opened.network.take());
        if let Some(file) = opened.leaves.take() {
            let _ = std::fs::remove_file(file);
        }
        // Fails if it stayed, because then nobody asks.
        let _ = sender.send(code);
    };
    let _ = thread::Builder::new()
        .name("client".into())
        .stack_size(256 * 1024)
        .spawn(wait);
    ended
}

/// They take care of their updates themselves.
pub fn newer_version(_: &Path, _: SystemTime) -> bool {
    false
}

/// Every client has its own files, see `OWN_FILES`.
pub fn current_version() -> Option<PathBuf> {
    None
}

/// Closes a Roblox client: first as the button of its window does, and if that takes
/// too long by ending it. Does nothing if the process isn't a Roblox client.
pub async fn close(pid: u32) {
    let Some((client, _)) = find(pid) else {
        return;
    };
    let _ = spawn_blocking(move || {
        let all = tree::all();
        let members = tree::below(client, &all);
        let pids: Vec<u32> = members.iter().map(|one| one.pid).collect();
        if x11::with(|x| x.close(&pids)) == Some(true) {
            return;
        }
        for member in members {
            let name = all.get(&member.pid).map(|stat| &*stat.name);
            if name.is_some_and(|name| !HELPERS.contains(&name)) {
                member.signal(libc::SIGTERM);
            }
        }
    })
    .await;
    if !ended_within(client, CLOSE_WITHIN).await {
        let _ = spawn_blocking(move || {
            // All of it, or a part could stay without the rest.
            for member in tree::below(client, &tree::all()) {
                member.signal(libc::SIGKILL);
            }
        })
        .await;
        ended_within(client, END_WITHIN).await;
    }
}

/// Returns when this Roblox client is gone, at once if there is none.
pub async fn ended(pid: u32) {
    if let Some((client, _)) = find(pid) {
        while client.is_running() {
            sleep(LOOK_EVERY).await;
        }
    }
}

async fn ended_within(client: Process, time: Duration) -> bool {
    let until = Instant::now() + time;
    while client.is_running() {
        if Instant::now() >= until {
            return false;
        }
        sleep(CHECK_EVERY).await;
    }
    true
}

/// None if it is gone or isn't Roblox.
pub(super) fn find(pid: u32) -> Option<(Process, Kind)> {
    let is_it = |(process, _): &(Process, Kind)| process.pid == pid && process.is_running();
    let known = started().iter().copied().find(is_it);
    known.or_else(|| open_ones().into_iter().find(is_it))
}

/// Those in which the person has to log in first, with what is there once they have.
static LOGIN: Mutex<Vec<(Process, PathBuf)>> = Mutex::new(Vec::new());

fn is_logging_in(client: Process) -> bool {
    let mut login = LOGIN.lock().unwrap_or_else(PoisonError::into_inner);
    login.retain(|(process, file)| process.is_running() && !file.is_file());
    login.iter().any(|(process, _)| *process == client)
}

/// Everything of a client that can have a window which may be hidden.
pub(super) fn pids_of(client: Process, all: &HashMap<u32, Stat>) -> Vec<u32> {
    if is_logging_in(client) {
        return Vec::new();
    }
    let needs_person = |pid: u32| {
        let stat = all.get(&pid);
        stat.is_some_and(|stat| mocktail::needs_person(pid, &stat.name))
    };
    let members = tree::below(client, all).into_iter().map(|one| one.pid);
    members.filter(|&pid| !needs_person(pid)).collect()
}

#[cfg(test)]
pub(super) fn add_for_test(pid: u32, kind: Kind) -> Process {
    let process = Process::at(pid).unwrap();
    started().push((process, kind));
    process
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[tokio::test]
    async fn another_program_is_never_closed_and_counts_as_ended() {
        let mut child = Command::new("sleep").arg("60").spawn().unwrap();
        close(child.id()).await;
        ended(child.id()).await;
        assert!(child.try_wait().unwrap().is_none());
        assert_eq!(find(child.id()), None);
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[tokio::test]
    async fn a_client_goes_with_all_it_has_started_and_nothing_else() {
        let mut other = Command::new("sleep").arg("60").spawn().unwrap();
        // It doesn't listen to a friendly word, and has started one more.
        let script = "trap '' TERM; sleep 60 & while :; do sleep 0.1; done";
        let mut client = Command::new("bash").args(["-c", script]).spawn().unwrap();
        sleep(Duration::from_millis(300)).await;
        let process = add_for_test(client.id(), Kind::Cordial);
        let members = tree::below(process, &tree::all());
        assert!(members.len() >= 2, "{members:?}");
        assert!(list(ROBLOX).unwrap().contains(&process.pid));

        close(process.pid).await;
        ended(process.pid).await;
        client.wait().unwrap();
        let lasting = members.iter().filter(|one| one.is_running()).count();
        assert_eq!(lasting, 0);
        assert!(!list(ROBLOX).unwrap().contains(&process.pid));
        assert!(other.try_wait().unwrap().is_none());
        other.kill().unwrap();
        other.wait().unwrap();
    }

    #[test]
    fn a_mocktail_of_the_person_counts_once_with_all_it_has_started() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("bin/mocktail");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::copy("/bin/bash", &program).unwrap();
        let script = format!("'{}' -c 'sleep 60; :' & wait", program.display());
        let mut client = Command::new(&program)
            .args(["-c", &script])
            .spawn()
            .unwrap();
        let found = || {
            let process = Process::at(client.id()).unwrap();
            let members: Vec<u32> = tree::below(process, &tree::all())
                .into_iter()
                .map(|one| one.pid)
                .collect();
            let open = open_ones().into_iter();
            let its: Vec<_> = open.filter(|(one, _)| members.contains(&one.pid)).collect();
            (members.len(), process, its)
        };
        while found().0 < 3 {
            thread::sleep(CHECK_EVERY);
        }
        let (_, process, its) = found();
        assert_eq!(its, [(process, Kind::Mocktail)]);
        let entries = folder.path().join("share/applications");
        std::fs::create_dir_all(&entries).unwrap();
        std::fs::write(entries.join(format!("{}.desktop", NIGHTCAP.app)), "").unwrap();
        assert_eq!(found().2, [(process, Kind::Nightcap)]);
        for one in tree::below(process, &tree::all()) {
            one.signal(libc::SIGKILL);
        }
        client.wait().unwrap();
    }
}
