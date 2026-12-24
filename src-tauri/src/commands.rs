//! What the page can call, and the state and notices it gets. `src/state.ts` is
//! the other side of it.
//!
//! A new command also goes into build.rs and capabilities/default.json. All are
//! async: in others the store and Windows would block the window.

mod closing;
mod friending;
mod launcher;
mod notices;
mod snapshot;
mod tray;
mod usage;
mod window;

use std::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use tauri::async_runtime::{spawn, spawn_blocking};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow, Window, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tokio::sync::{Notify, mpsc, watch};
use windows::Win32::Foundation::RECT;

use crate::friends::Friending;
use crate::lock::{Lock, LockState};
use crate::log_view::{LogPart, Progress};
use crate::login;
use crate::meter::Meter;
use crate::model::Settings;
use crate::quiet::{Client, WindowArea};
use crate::requests::Requests;
use crate::sessions::roblox::RobloxStarter;
use crate::storage::Store;
use crate::web::Web;
use launcher::{Computer, Launcher};
use snapshot::{SavedSettings, Snapshot};
pub use tray::open;
use usage::{Details, Load, WindowSize};

/// The window with the page.
const MAIN: &str = "main";

struct App {
    launcher: Arc<Launcher<RobloxStarter, ThisComputer>>,
    /// The one the launcher uses. Knows the process ids.
    starter: RobloxStarter,
    meter: Meter,
    /// The page asked for the state, so it listens to the notices by now.
    page_listens: Arc<Notify>,
    /// The page has drawn itself, so the window can be shown.
    page_ready: Arc<Notify>,
    /// What the page knows about the window.
    maximized: AtomicBool,
    /// Whether the window can be seen, neither in the tray nor minimized.
    seen: AtomicBool,
    /// Quitting waits for them.
    requests: Requests,
}

impl App {
    /// The running accounts whose Roblox is open, with its process id.
    fn clients(&self) -> Vec<(u64, u32)> {
        let users = self.launcher.running_users().into_iter();
        users
            .filter_map(|user_id| Some((user_id, self.starter.pid(user_id)?)))
            .collect()
    }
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

    fn windows_transparency(&self) -> bool {
        window::windows_transparency()
    }
}

/// Loads what is saved, starts what runs in the background and opens the window.
pub fn start(app: &AppHandle, lock: Lock) -> Result<(), Box<dyn Error>> {
    let folder = app.path().app_data_dir()?;
    let store = Arc::new(Store::open(&folder));
    let requests = Requests::default();
    let web = Arc::new(Web::new(requests.clone()));
    let settings = store.saved().settings;
    let starter = RobloxStarter::new(
        store.clone(),
        web.clone(),
        requests.clone(),
        folder.join("roblox-is-muted"),
        folder.join("roblox-files-changed"),
    );
    let computer = ThisComputer {
        app: app.clone(),
        lock,
    };
    let (sender, mut notices) = mpsc::unbounded_channel();
    let launcher = Launcher::new(
        store,
        web,
        starter.clone(),
        computer,
        requests.clone(),
        sender,
    );
    let page_listens = Arc::new(Notify::new());
    let page_ready = Arc::new(Notify::new());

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
    spawn(launcher.watch_windows());
    let refreshed = launcher.clone();
    spawn(async move { refreshed.refresh().await });

    app.manage(App {
        launcher,
        starter,
        meter: Meter::start(),
        page_listens,
        page_ready: page_ready.clone(),
        maximized: AtomicBool::new(false),
        seen: AtomicBool::new(true),
        requests: requests.clone(),
    });
    tray::create(app)?;
    // Only now, because its page needs the state above.
    let window = window::create(app, &settings)?;
    spawn(async move { window::show(window, &page_ready, &requests).await });
    Ok(())
}

/// The app ends, maybe because Windows shuts down. Then nobody has asked before.
pub fn on_exit(app: &AppHandle) {
    if let Some(app) = app.try_state::<App>() {
        app.starter.end();
    }
}

/// Gives the window the look of the saved settings.
async fn dress_again(app: AppHandle) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let dress = move || {
        // Otherwise older settings could come last.
        let _in_order = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(window) = app.get_webview_window(MAIN) {
            let settings = app.state::<App>().launcher.store.saved().settings;
            // Fails only if the window is gone.
            let _ = window::dress(&window, &settings);
        }
    };
    let _ = spawn_blocking(dress).await;
}

pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if window.label() != MAIN {
        return;
    }
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            closing::close(window.app_handle());
        }
        // The person may just have changed something in the settings of Windows.
        WindowEvent::Focused(true) => {
            window.state::<App>().launcher.check_again();
            spawn(dress_again(window.app_handle().clone()));
            tell_seen(window);
        }
        // Not only through `toggle_maximize`: also with Win+Up, for example.
        // Minimizing is one too.
        WindowEvent::Resized(_) => {
            tell_maximized(window);
            tell_seen(window);
        }
        // Windows has another theme now, so another color belongs behind the page.
        WindowEvent::ThemeChanged(_) => {
            spawn(dress_again(window.app_handle().clone()));
        }
        _ => {}
    }
}

/// Tells the page if the window was maximized or is no longer.
fn tell_maximized(window: &Window) {
    let Ok(maximized) = window.is_maximized() else {
        return;
    };
    let known = &window.state::<App>().maximized;
    if known.swap(maximized, Ordering::SeqCst) != maximized {
        let _ = window.emit_to(MAIN, "maximized", maximized);
    }
}

/// Tells the page if its window can be seen or no longer. The page itself doesn't
/// notice, and would go on measuring for nobody.
fn tell_seen(window: &Window) {
    let (Ok(visible), Ok(minimized)) = (window.is_visible(), window.is_minimized()) else {
        return;
    };
    let seen = visible && !minimized;
    if window.state::<App>().seen.swap(seen, Ordering::SeqCst) != seen {
        let _ = window.emit_to(MAIN, "seen", seen);
    }
}

fn launcher(app: &AppHandle) -> Arc<Launcher<RobloxStarter, ThisComputer>> {
    app.state::<App>().launcher.clone()
}

/// The size of the screen the middle of this area is on, without the taskbar.
/// Blocks until the main thread has answered.
fn screen_with(app: &AppHandle, area: RECT) -> Option<WindowSize> {
    let x = f64::from(area.left).midpoint(f64::from(area.right));
    let y = f64::from(area.top).midpoint(f64::from(area.bottom));
    let size = app.monitor_from_point(x, y).ok()??.work_area().size;
    Some(WindowSize {
        width: size.width,
        height: size.height,
    })
}

#[tauri::command]
pub async fn get_state(app: AppHandle) -> Result<Snapshot, &'static str> {
    app.state::<App>().page_listens.notify_one();
    let state = launcher(&app).snapshot().await;
    state.ok_or("the state could not be read")
}

#[tauri::command]
pub async fn window_ready(window: WebviewWindow) {
    window.state::<App>().page_ready.notify_one();
    // After a reload the page doesn't know it any more. On the main thread,
    // because there a newer value can't come in between.
    let page = window.clone();
    let _ = window.run_on_main_thread(move || {
        let maximized = page.state::<App>().maximized.load(Ordering::SeqCst);
        let _ = page.emit_to(MAIN, "maximized", maximized);
        let seen = page.state::<App>().seen.load(Ordering::SeqCst);
        let _ = page.emit_to(MAIN, "seen", seen);
    });
}

#[tauri::command]
pub async fn add_account(app: AppHandle) {
    let launcher = launcher(&app);
    let result = login::add_account(&app, &launcher.store, &launcher.web, &launcher.requests).await;
    launcher.login_ended(result).await;
}

#[tauri::command]
pub async fn remove_account(app: AppHandle, user_id: u64) {
    launcher(&app).remove_account(user_id).await;
}

#[tauri::command]
pub async fn order_accounts(app: AppHandle, user_ids: Vec<u64>) {
    launcher(&app).order_accounts(user_ids).await;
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
pub async fn save_settings(app: AppHandle, settings: Settings) -> SavedSettings {
    let saved = launcher(&app).save_settings(settings).await;
    dress_again(app).await;
    saved
}

#[tauri::command]
pub async fn set_autostart(app: AppHandle, on: bool) {
    launcher(&app).set_autostart(on).await;
}

#[tauri::command]
pub async fn play(app: AppHandle, user_ids: Vec<u64>, place_text: String) -> bool {
    launcher(&app).play(&user_ids, &place_text).await
}

#[tauri::command]
pub async fn close_running(app: AppHandle, user_id: u64) {
    launcher(&app).close_running(user_id).await;
}

#[tauri::command]
pub async fn rejoin(app: AppHandle, user_ids: Vec<u64>, same_server: bool) {
    launcher(&app).rejoin(&user_ids, same_server);
}

#[tauri::command]
pub async fn set_hidden(app: AppHandle, user_ids: Vec<u64>, hidden: bool) {
    launcher(&app).set_hidden(&user_ids, hidden);
}

#[tauri::command]
pub async fn make_friends(app: AppHandle, user_ids: Vec<u64>) -> bool {
    launcher(&app).make_friends(&user_ids).await
}

#[tauri::command]
pub async fn stop_friends(app: AppHandle) {
    launcher(&app).friends.stop();
}

#[tauri::command]
pub async fn friending(app: AppHandle) -> Friending {
    launcher(&app).friends.progress()
}

#[tauri::command]
pub async fn load(app: AppHandle) -> Result<Load, &'static str> {
    let app = app.state::<App>();
    let clients = app.clients();
    let pids = clients.iter().map(|&(_, pid)| pid).collect();
    let reading = app.meter.read(pids).await;
    let reading = reading.ok_or("Windows didn't say what is used")?;
    Ok(Load::new(&clients, &reading))
}

#[tauri::command]
pub async fn details(app: AppHandle, user_id: u64) -> Option<Details> {
    let clients = app.state::<App>().clients();
    let (_, pid) = clients.into_iter().find(|&(user, _)| user == user_id)?;
    let look = move || {
        let window = match Client::open(pid)?.window_area() {
            Some(WindowArea::Exact(area)) => WindowSize::of(area),
            Some(WindowArea::Maximized(before)) => screen_with(&app, before),
            None => None,
        };
        Some(Details { pid, window })
    };
    spawn_blocking(look).await.ok()?
}

/// What is new in the account's log since `from`, or all of it.
#[tauri::command]
pub async fn logs(
    app: AppHandle,
    user_id: u64,
    from: Option<Progress>,
    everything: bool,
) -> Option<LogPart> {
    let path = app.state::<App>().starter.log(user_id)?;
    launcher(&app).read_log(path, from, everything).await
}

// These fail only if the window is gone.

#[tauri::command]
pub async fn minimize(window: WebviewWindow) {
    let _ = window.minimize();
}

#[tauri::command]
pub async fn toggle_maximize(window: WebviewWindow) {
    let _ = match window.is_maximized() {
        Ok(true) => window.unmaximize(),
        _ => window.maximize(),
    };
}

/// Gives the same `CloseRequested` as when Windows closes the window.
#[tauri::command]
pub async fn close_window(window: WebviewWindow) {
    let _ = window.close();
}

#[tauri::command]
pub async fn start_dragging(window: WebviewWindow) {
    let _ = window.start_dragging();
}

#[tauri::command]
pub async fn open_transparency_settings() {
    window::open_transparency_settings();
}
