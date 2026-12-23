//! Closing the window and quitting. While Roblox runs, the launcher goes on in
//! the tray: without its lock a new Roblox window closes the others.

use std::mem;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use tauri::async_runtime::{spawn, spawn_blocking};
use tauri::{AppHandle, Manager};
use windows::Win32::UI::WindowsAndMessaging::{
    IDOK, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_OKCANCEL, MB_SETFOREGROUND,
    MB_TOPMOST, MESSAGEBOX_STYLE, MessageBoxW,
};
use windows::core::{PCWSTR, w};

use super::{App, MAIN};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseAction {
    /// The app goes on in the tray.
    Hide,
    Quit,
}

/// What closing the window does. `running` also counts the accounts that are
/// just being started.
fn on_close(running: usize) -> CloseAction {
    if running > 0 {
        CloseAction::Hide
    } else {
        CloseAction::Quit
    }
}

/// The person closed the window.
pub fn close(app: &AppHandle) {
    match on_close(app.state::<App>().launcher.running()) {
        CloseAction::Hide => {
            if let Some(window) = app.get_webview_window(MAIN) {
                // Fails only if the window is gone.
                let _ = window.hide();
                super::tell_seen(&window.as_ref().window());
            }
            let app = app.clone();
            spawn_blocking(move || tell_once(&app));
        }
        CloseAction::Quit => quit(app),
    }
}

/// Says where the app has gone, the first time ever that it hides. A message of
/// the tray icon wouldn't do: many people have those switched off in Windows.
fn tell_once(app: &AppHandle) {
    let store = &app.state::<App>().launcher.store;
    if store.saved().told_of_tray {
        return;
    }
    let mut first = false;
    // If this fails, the person is told once more next time.
    let _ = store.update(|saved| first = !mem::replace(&mut saved.told_of_tray, true));
    if first {
        ask(
            w!("Tandem Launcher is still running"),
            w!(
                "It goes on in the tray, so your Roblox windows can stay open side by side.\n\n\
                 Its icon is next to the clock, maybe behind the small arrow. Click it to open the \
                 window again, or right-click it and choose Quit."
            ),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

/// Quits, but asks first if Roblox is open. Doesn't wait for the answer.
pub fn ask_and_quit(app: &AppHandle) {
    static ASKING: AtomicBool = AtomicBool::new(false);
    if app.state::<App>().launcher.running() == 0 {
        return quit(app);
    }
    if ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    // The box blocks its thread until it is answered.
    thread::spawn(move || {
        let quits = ask(
            w!("Quit Tandem Launcher?"),
            w!("Roblox windows are open. New ones may close them after you quit."),
            MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONWARNING,
        );
        ASKING.store(false, Ordering::SeqCst);
        if quits {
            quit(&app);
        }
    });
}

/// Shows a message on top of everything, because it comes only once. Blocks until
/// it is answered, and is true for OK.
fn ask(title: PCWSTR, text: PCWSTR, style: MESSAGEBOX_STYLE) -> bool {
    let style = style | MB_SETFOREGROUND | MB_TOPMOST;
    // SAFETY: both texts are static, and the box needs no window.
    unsafe { MessageBoxW(None, text, title, style) == IDOK }
}

/// Hides everything at once and ends the app as soon as no renewed login can get
/// lost and hidden Roblox windows are back on the taskbar. Nobody else could
/// bring those back. Roblox stays open.
fn quit(app: &AppHandle) {
    if !app.state::<App>().launcher.begin_to_quit() {
        return;
    }
    let requests = app.state::<App>().requests.clone();
    // Also the one for logging in.
    for window in app.webview_windows().values() {
        let _ = window.hide();
    }
    let app = app.clone();
    spawn(async move {
        let launcher = app.state::<App>().launcher.clone();
        tokio::join!(requests.finished(), launcher.put_back_hidden());
        app.exit(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_hides_only_while_roblox_runs() {
        assert_eq!(on_close(0), CloseAction::Quit);
        assert_eq!(on_close(1), CloseAction::Hide);
        assert_eq!(on_close(9), CloseAction::Hide);
    }
}
