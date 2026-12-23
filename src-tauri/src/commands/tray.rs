//! The icon in the tray. It is there as long as the app runs.

use tauri::menu::MenuBuilder;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use super::{App, MAIN, closing};

const OPEN: &str = "open";
const QUIT: &str = "quit";

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let menu = MenuBuilder::new(app)
        .text(OPEN, "Open")
        .text(QUIT, "Quit")
        .build()?;
    let mut tray = TrayIconBuilder::new()
        .tooltip("Tandem Launcher")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN => open(app),
            QUIT => closing::ask_and_quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Brings the window to the front, also out of the tray.
pub fn open(app: &AppHandle) {
    // A second start can come before the window is there. It then shows itself.
    let (Some(state), Some(window)) = (app.try_state::<App>(), app.get_webview_window(MAIN)) else {
        return;
    };
    if state.requests.is_closed() {
        return;
    }
    // They fail only if the window is gone.
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    super::tell_seen(&window.as_ref().window());
}
