pub mod lock;
pub mod model;
pub mod storage;
pub mod web;

use lock::{Lock, ROBLOX_LOCK};

pub fn run() {
    // Taken before the window opens, so Roblox can't get there first.
    let lock = Lock::spawn(ROBLOX_LOCK);

    tauri::Builder::default()
        .manage(lock)
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
