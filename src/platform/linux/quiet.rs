//! Hides the windows of Roblox clients, where they are on X11 or shown by XWayland.
//! `runtimes` opens them there whenever that is possible.

pub use super::memory::{merging_hint, ram_limit_hint};
use super::processes::{Process, find, pids_of};
use super::runtimes::Kind;
use super::x11::{self, Window};
use super::{cores, folders, memory, tree};
use crate::IDENTIFIER;
use crate::platform::WindowSize;
use crate::platform::unix::hidden::{self, Hidden};

/// A client, safe against a process id that is used again.
pub struct Client {
    pub(super) process: Process,
    pub(super) kind: Kind,
}

impl Client {
    /// None if it is gone or isn't Roblox.
    pub fn open(pid: u32) -> Option<Client> {
        find(pid).map(|(process, kind)| Client { process, kind })
    }

    pub fn hide(&self) {
        let windows = self.windows();
        if !windows.iter().any(is_there) {
            return;
        }
        // First, so that it is known even if the launcher ends right now.
        self.forget();
        note(|hidden| hidden.push(self.process.into()));
        x11::with(|x| x.hide(&windows));
    }

    /// Undoes all of it and brings the window to the front.
    pub fn show(&self) {
        memory::limit(self.process, None);
        cores::give_all(self.process);
        let windows = self.windows();
        self.put_on_screen(&windows);
        if let Some(main) = windows.first() {
            x11::with(|x| x.activate(main.number));
        }
    }

    /// Undoes `hide`, but leaves the person in the window they are in.
    pub fn put_back(&self) {
        memory::limit(self.process, None);
        cores::give_all(self.process);
        let windows = self.windows();
        if self.put_on_screen(&windows)
            && let Some(main) = windows.first()
        {
            x11::with(|x| x.minimize(main.number));
        }
    }

    /// False if it was there already.
    fn put_on_screen(&self, windows: &[Window]) -> bool {
        let is_hidden = !windows.iter().any(is_there);
        if is_hidden && let Some(main) = windows.first() {
            x11::with(|x| x.show(&[*main]));
        }
        self.forget();
        is_hidden
    }

    fn forget(&self) {
        note(|hidden| hidden.retain(|one| *one != self.process.into()));
    }

    /// Moves what it has above so many bytes out of the RAM.
    pub fn trim(&self, above: u64) {
        memory::trim(self.process, above);
    }

    /// It has about so many bytes in RAM from now on, see `memory`. None ends that.
    /// Showing it does too.
    pub fn limit_ram(&self, most: Option<u64>) {
        memory::limit(self.process, most);
    }

    /// Runs on a single processor core, or on all again. Showing it gives it all too.
    pub fn one_core(&self, on: bool) {
        match on {
            true => cores::keep_on_one(self.process),
            false => cores::give_all(self.process),
        }
    }

    pub fn window_size(&self) -> Option<WindowSize> {
        let area = self.windows().first()?.area;
        Some(WindowSize {
            width: area.width.into(),
            height: area.height.into(),
        })
    }

    /// Those of all its processes. The one that a person knows comes first.
    pub(super) fn windows(&self) -> Vec<Window> {
        let pids = pids_of(self.process, &tree::all());
        x11::with(|x| x.windows(&pids)).unwrap_or_default()
    }
}

/// On the screen or in the taskbar.
pub(super) fn is_there(window: &Window) -> bool {
    window.is_shown || window.is_minimized
}

/// Those of the processes that have a window on the screen or in the taskbar. Goes
/// through all of them only once, however many clients it is asked about.
pub fn with_visible_window(pids: &[u32]) -> Vec<u32> {
    let clients: Vec<Process> = pids
        .iter()
        .filter_map(|&pid| find(pid).map(|(process, _)| process))
        .collect();
    if clients.is_empty() {
        return Vec::new();
    }
    let all = tree::all();
    let members: Vec<(u32, Vec<u32>)> = clients
        .into_iter()
        .map(|client| (client.pid, pids_of(client, &all)))
        .collect();
    let everyone: Vec<u32> = members.iter().flat_map(|(_, its)| its).copied().collect();
    let windows = x11::with(|x| x.windows(&everyone)).unwrap_or_default();
    let has_one = |its: &[u32]| {
        let mut there = windows.iter().filter(|window| is_there(window));
        there.any(|window| its.contains(&window.pid))
    };
    let visible = members.into_iter().filter(|(_, its)| has_one(its));
    visible.map(|(pid, _)| pid).collect()
}

/// Shows every Roblox window again that a launcher hid and couldn't show anymore, for
/// after a crash. Returns their clients.
pub fn show_leftovers() -> Vec<u32> {
    let mut noted = Vec::new();
    note(|hidden| noted = hidden.clone());
    let leftovers: Vec<Client> = noted
        .iter()
        .filter_map(|one| Client::open(one.pid))
        // Another process could have its number now.
        .filter(|client| noted.contains(&client.process.into()))
        .collect();
    leftovers.iter().for_each(Client::put_back);
    note(|hidden| hidden.retain(|one| !noted.contains(one)));
    leftovers.iter().map(|client| client.process.pid).collect()
}

fn note(change: impl FnOnce(&mut Vec<Hidden>)) {
    let file = folders::data().join(IDENTIFIER).join("roblox-is-hidden");
    hidden::note(&file, change);
}

impl From<Process> for Hidden {
    fn from(process: Process) -> Hidden {
        Hidden {
            pid: process.pid,
            started: (process.started, 0),
        }
    }
}
