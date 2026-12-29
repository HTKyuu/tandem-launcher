//! Hides the windows of Roblox clients.
//!
//! They aren't put in the background of macOS: that also slows down their network, and
//! several clients could lose their connection.

use std::fs;
use std::sync::{Mutex, PoisonError};

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSApplication, NSApplicationActivationOptions};

use super::plain::{Hidden, read_hidden, write_hidden};
use super::processes::{Process, ROBLOX, opened};
use super::{folders, permissions, windows};
use crate::IDENTIFIER;
use crate::platform::{Permission, WindowSize};

/// A client, safe against a process id that is used again.
pub struct Client(pub(super) Process);

impl Client {
    /// None if it is gone or isn't Roblox.
    pub fn open(pid: u32) -> Option<Client> {
        Process::open(pid, ROBLOX).map(Client)
    }

    /// Hides its windows, as Hide in its menu does.
    pub fn hide(&self) {
        autoreleasepool(|_| {
            // One that the person hid stays theirs.
            if !self.is_hidden() {
                self.hide_again();
            }
        });
    }

    /// Also if macOS still says that it is hidden: that can be a moment old.
    pub(super) fn hide_again(&self) {
        // First, so that it is known even if the launcher ends right now.
        self.forget();
        note(|hidden| hidden.push(self.0.into()));
        if !self.0.app().is_some_and(|app| app.hide()) {
            self.forget();
        }
    }

    /// Undoes all of it and brings the window to the front.
    pub fn show(&self) {
        self.put_back();
        let process = self.0;
        // Since macOS 14 only the app in front can give that to another one.
        DispatchQueue::main().exec_async(move || {
            if let (Some(main), Some(app)) = (MainThreadMarker::new(), process.app()) {
                NSApplication::sharedApplication(main).yieldActivationToApplication(&app);
                app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
            }
        });
        // This always works, but only if the person allowed it.
        if permissions::has(Permission::Input)
            && let Some(app) = windows::Told::app(process.pid)
        {
            app.bring_to_front();
        }
    }

    /// Undoes `hide`, but leaves the person in the window they are in.
    pub fn put_back(&self) {
        autoreleasepool(|_| {
            if let Some(app) = self.0.app().filter(|app| app.isHidden()) {
                app.unhide();
            }
        });
        self.forget();
    }

    fn forget(&self) {
        note(|hidden| hidden.retain(|one| *one != self.0.into()));
    }

    /// Never asked for: macOS has no such thing, see `ABILITIES`.
    pub fn trim(&self, _above: u64) {
        debug_assert!(false, "macOS can't do that");
    }

    /// Never asked for either.
    pub fn limit_ram(&self, _most: Option<u64>) {
        debug_assert!(false, "macOS can't do that");
    }

    /// Of the whole front window, in points, as macOS counts them for the person too.
    pub fn window_size(&self) -> Option<WindowSize> {
        let area = windows::front_of(self.0.pid)?.area;
        Some(WindowSize {
            width: area.width.round() as u32,
            height: area.height.round() as u32,
        })
    }

    pub(super) fn is_hidden(&self) -> bool {
        self.0.app().is_some_and(|app| app.isHidden())
    }
}

/// Those of the processes that have a window on the screen or minimized in the Dock.
/// Goes through the windows only once, however many processes it is asked about.
pub fn with_visible_window(pids: &[u32]) -> Vec<u32> {
    if pids.is_empty() {
        return Vec::new();
    }
    let windows = windows::all();
    let clients = opened(pids);
    let is_visible = |pid: &&u32| {
        let is_hidden = || clients.get(pid).is_none_or(|one| Client(*one).is_hidden());
        windows.iter().any(|window| window.pid == **pid) && !is_hidden()
    };
    autoreleasepool(|_| pids.iter().filter(is_visible).copied().collect())
}

/// Shows every Roblox window again that a launcher hid and couldn't show anymore, for
/// after a crash. Returns their clients. What the person hid stays hidden.
pub fn show_leftovers() -> Vec<u32> {
    let mut noted = Vec::new();
    note(|hidden| noted = hidden.clone());
    // One that has ended is only taken off the note.
    let is_noted = |process: &Process| noted.contains(&(*process).into());
    let clients = noted
        .iter()
        .filter_map(|one| Process::open(one.pid, ROBLOX));
    let leftovers: Vec<Client> = clients.filter(is_noted).map(Client).collect();
    leftovers.iter().for_each(Client::put_back);
    note(|hidden| hidden.retain(|one| !noted.contains(one)));
    leftovers.iter().map(|client| client.0.pid).collect()
}

/// Reads and changes the file with the clients that are hidden now. Without it they
/// would stay hidden after a crash. If it can't be written, they do.
fn note(change: impl FnOnce(&mut Vec<Hidden>)) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let file = folders::data().join(IDENTIFIER).join("roblox-is-hidden");
    let before = read_hidden(&fs::read_to_string(&file).unwrap_or_default());
    let mut now = before.clone();
    change(&mut now);
    if now != before {
        let _ = fs::write(&file, write_hidden(&now));
    }
}

impl From<Process> for Hidden {
    fn from(process: Process) -> Hidden {
        Hidden {
            pid: process.pid,
            started: process.started,
        }
    }
}
