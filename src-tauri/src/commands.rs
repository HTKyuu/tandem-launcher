//! What the page can call, and the state and notices it gets. `src/state.ts` is
//! the other side of it.
//!
//! A new command also goes into build.rs and capabilities/default.json. All are
//! async: in others the store and Windows would block the window.

mod launcher;
mod notices;
mod snapshot;

use std::env;
use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use tauri::async_runtime::spawn;
use tauri::{AppHandle, Emitter, Manager, Window, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tokio::sync::{Notify, mpsc, watch};

use crate::lock::{Lock, LockState};
use crate::login;
use crate::model::Settings;
use crate::sessions::roblox::RobloxStarter;
use crate::storage::Store;
use crate::web::Web;
use launcher::{Computer, Launcher};
use snapshot::Snapshot;

/// The window with the page.
const MAIN: &str = "main";

struct App {
    launcher: Arc<Launcher<RobloxStarter, ThisComputer>>,
    /// The page asked for the state, so it listens to the notices by now.
    page_listens: Arc<Notify>,
}

/// The payload of the event `notice`.
#[derive(Clone, Serialize)]
struct NoticeText {
    text: String,
}

struct ThisComputer {
    app: AppHandle,
    lock: Lock,
}

impl Computer for ThisComputer {
    fn lock(&self) -> watch::Receiver<LockState> {
        self.lock.changes()
    }

    fn fishstrap_installed(&self) -> bool {
        env::var_os("LOCALAPPDATA").is_some_and(|local| {
            // The same place as in `processes::start`.
            Path::new(&local).join("Fishstrap/Fishstrap.exe").is_file()
        })
    }

    fn autostart(&self) -> bool {
        self.app.autolaunch().is_enabled().unwrap_or(false)
    }

    fn set_autostart(&self, on: bool) -> bool {
        let autostart = self.app.autolaunch();
        let result = if on {
            autostart.enable()
        } else {
            autostart.disable()
        };
        result.is_ok()
    }
}

/// Loads what is saved and starts what runs in the background.
pub fn start(app: &AppHandle, lock: Lock) -> Result<(), Box<dyn Error>> {
    let store = Arc::new(Store::open(&app.path().app_data_dir()?));
    let web = Arc::new(Web::new());
    let starter = RobloxStarter::new(store.clone(), web.clone());
    let computer = ThisComputer {
        app: app.clone(),
        lock,
    };
    let (sender, mut notices) = mpsc::unbounded_channel();
    let launcher = Launcher::new(store, web, starter, computer, sender);
    let page_listens = Arc::new(Notify::new());

    let page = app.clone();
    spawn(launcher.send_states(move |state| {
        // Fails only if the window is gone.
        let _ = page.emit_to(MAIN, "state", state);
    }));
    let (page, listens) = (app.clone(), page_listens.clone());
    spawn(async move {
        listens.notified().await;
        while let Some(text) = notices.recv().await {
            let _ = page.emit_to(MAIN, "notice", NoticeText { text });
        }
    });
    let refreshed = launcher.clone();
    spawn(async move { refreshed.refresh().await });

    app.manage(App {
        launcher,
        page_listens,
    });
    Ok(())
}

pub fn on_window_event(window: &Window, event: &WindowEvent) {
    // The person may just have installed Fishstrap or changed the autostart.
    if window.label() == MAIN
        && let WindowEvent::Focused(true) = event
        && let Some(app) = window.try_state::<App>()
    {
        app.launcher.check_again();
    }
}

fn launcher(app: &AppHandle) -> Arc<Launcher<RobloxStarter, ThisComputer>> {
    app.state::<App>().launcher.clone()
}

#[tauri::command]
pub async fn get_state(app: AppHandle) -> Result<Snapshot, &'static str> {
    app.state::<App>().page_listens.notify_one();
    let state = launcher(&app).snapshot().await;
    state.ok_or("the state could not be read")
}

#[tauri::command]
pub async fn add_account(app: AppHandle) {
    let launcher = launcher(&app);
    let result = login::add_account(&app, &launcher.store, &launcher.web).await;
    launcher.login_ended(result).await;
}

#[tauri::command]
pub async fn remove_account(app: AppHandle, user_id: u64) {
    launcher(&app).remove_account(user_id).await;
}

#[tauri::command]
pub async fn add_game(app: AppHandle, text: String) -> bool {
    launcher(&app).add_game(&text).await
}

#[tauri::command]
pub async fn remove_game(app: AppHandle, place_id: u64) {
    launcher(&app).remove_game(place_id).await;
}

#[tauri::command]
pub async fn save_settings(app: AppHandle, settings: Settings) {
    launcher(&app).save_settings(settings).await;
}

#[tauri::command]
pub async fn set_autostart(app: AppHandle, on: bool) {
    launcher(&app).set_autostart(on).await;
}

#[tauri::command]
pub async fn play(app: AppHandle, user_ids: Vec<u64>, place_text: String) {
    launcher(&app).play(&user_ids, &place_text).await;
}

#[tauri::command]
pub async fn close_running(app: AppHandle, user_id: u64) {
    launcher(&app).close_running(user_id).await;
}
