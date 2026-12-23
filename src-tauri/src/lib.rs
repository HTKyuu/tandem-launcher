pub mod link;
pub mod lock;
pub mod log_reader;
pub mod login;
pub mod model;
pub mod processes;
#[cfg(feature = "proof")]
mod proof;
pub mod sessions;
pub mod storage;
pub mod web;

use lock::{Lock, ROBLOX_LOCK};

pub fn run() {
    // Taken before the window opens, so Roblox can't get there first.
    let lock = Lock::spawn(ROBLOX_LOCK);
    login::delete_leftovers();

    let builder = tauri::Builder::default().manage(lock);
    #[cfg(feature = "proof")]
    let builder = proof::add_to(builder);
    builder
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
