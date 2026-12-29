pub mod app;
pub mod avatars;
#[cfg(feature = "demo")]
pub mod demo;
pub mod friends;
pub mod light;
pub mod link;
pub mod log_reader;
pub mod log_view;
pub mod login;
pub mod model;
pub mod pace;
pub mod platform;
pub mod requests;
pub mod sessions;
pub mod storage;
pub mod ui;
pub mod web;
mod window;

use std::path::PathBuf;

use tokio::sync::mpsc;

use app::{App, Backend, Event};
use platform::lock::{Lock, ROBLOX_LOCK};
use platform::shell::desk::{Call, only_once};
use platform::shell::message;
use platform::{folders, login_window, processes};

/// The name of the folder with what is saved, and what makes a second start find
/// the first one.
///
/// A build only for measuring can have another one. That never meets the real app
/// or the Roblox windows it has hidden.
const IDENTIFIER: &str = match option_env!("TANDEM_IDENTIFIER") {
    Some(other) => other,
    None => "com.tandemlauncher.app",
};

const IS_REAL: bool = option_env!("TANDEM_IDENTIFIER").is_none();

pub fn run() {
    if login_window::ran_alone() {
        return;
    }
    let Some(only) = only_once(IDENTIFIER) else {
        return;
    };
    login::delete_leftovers();
    // Taken before the window opens, so Roblox can't get there first.
    let lock = match IS_REAL {
        // Roblox may only wait in the tray, where nobody sees that it has the lock.
        true => Lock::spawn(ROBLOX_LOCK, || drop(processes::end_waiting())),
        false => Lock::spawn(IDENTIFIER, || {}),
    };
    let (sender, events) = mpsc::unbounded_channel();
    let app = App::start(&folder(), lock, sender.clone());

    let ending = app.clone();
    let _tray = only.listen(true, move |call| {
        let event = match call {
            Call::Open => Event::Open,
            Call::Quit => Event::Quit,
            // Windows ends the app as soon as this returns.
            Call::End => return ending.end(),
        };
        // Fails only if the window is gone.
        let _ = sender.send(event);
    });
    if !window::run(app.clone(), events) {
        message::could_not_start();
    }
    app.end();
}

/// Where the app has always saved its things.
fn folder() -> PathBuf {
    folders::data().join(IDENTIFIER)
}
