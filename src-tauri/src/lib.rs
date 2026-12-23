pub mod commands;
pub mod link;
pub mod lock;
pub mod log_reader;
pub mod login;
pub mod model;
pub mod processes;
pub mod sessions;
pub mod storage;
pub mod web;

use lock::{Lock, ROBLOX_LOCK};

pub fn run() {
    // Taken before the window opens, so Roblox can't get there first.
    let lock = Lock::spawn(ROBLOX_LOCK);
    login::delete_leftovers();

    tauri::Builder::default()
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .setup(|app| commands::start(app.handle(), lock))
        .on_window_event(commands::on_window_event)
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::window_ready,
            commands::add_account,
            commands::remove_account,
            commands::add_game,
            commands::remove_game,
            commands::save_settings,
            commands::set_autostart,
            commands::play,
            commands::close_running,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
