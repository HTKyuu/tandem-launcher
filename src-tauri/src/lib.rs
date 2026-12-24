pub mod commands;
pub mod drawing;
pub mod friends;
pub mod light;
pub mod link;
pub mod lock;
pub mod log_reader;
pub mod log_view;
pub mod login;
pub mod meter;
pub mod model;
pub mod processes;
pub mod quiet;
pub mod requests;
pub mod sessions;
pub mod sound;
pub mod storage;
pub mod web;

use std::error::Error;

use tauri::{App, AppHandle, Builder, RunEvent, Runtime};

use lock::{Lock, ROBLOX_LOCK};

pub fn run() {
    only_once(tauri::Builder::default(), commands::open, |app| {
        login::delete_leftovers();
        // Taken before the window opens, so Roblox can't get there first.
        let lock = Lock::spawn(ROBLOX_LOCK);
        commands::start(app.handle(), lock)
    })
    .plugin(tauri_plugin_autostart::Builder::new().build())
    .on_window_event(commands::on_window_event)
    .invoke_handler(tauri::generate_handler![
        commands::get_state,
        commands::window_ready,
        commands::add_account,
        commands::remove_account,
        commands::order_accounts,
        commands::add_game,
        commands::remove_game,
        commands::save_settings,
        commands::set_autostart,
        commands::play,
        commands::close_running,
        commands::rejoin,
        commands::set_hidden,
        commands::make_friends,
        commands::stop_friends,
        commands::friending,
        commands::load,
        commands::details,
        commands::logs,
        commands::minimize,
        commands::toggle_maximize,
        commands::close_window,
        commands::start_dragging,
        commands::open_transparency_settings,
    ])
    .build(tauri::generate_context!())
    .expect("error while running tauri application")
    .run(|app, event| {
        if let RunEvent::Exit = event {
            commands::on_exit(app);
        }
    });
}

/// Lets only the first start get to `start`. A second one makes the first one
/// call `again` and ends. So nothing may have an effect before `start`: it would
/// disturb the first one.
fn only_once<R: Runtime>(
    builder: Builder<R>,
    again: impl Fn(&AppHandle<R>) + Send + Sync + 'static,
    start: impl FnOnce(&mut App<R>) -> Result<(), Box<dyn Error>> + Send + 'static,
) -> Builder<R> {
    // The first plugin, because they are set up in the order they are added in,
    // and `setup` comes after all of them.
    let single = tauri_plugin_single_instance::init(move |app, _, _| again(app));
    builder.plugin(single).setup(start)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    use std::{env, fs, process, thread};

    use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
    use tempfile::tempdir;
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};

    use super::*;

    /// Tells the second start in the test below where the first one's folder is.
    const FOLDER: &str = "TANDEM_TEST_FOLDER";

    /// An app without a window that can't meet the real one. Its `start` leaves
    /// a file.
    fn app(folder: &Path, again: Arc<AtomicUsize>) -> App<MockRuntime> {
        let started = folder.join(process::id().to_string());
        let mut context = mock_context(noop_assets());
        let name = folder.file_name().unwrap().to_string_lossy();
        context.config_mut().identifier = format!("tandem-test-{name}");
        let count = move |_: &AppHandle<MockRuntime>| {
            again.fetch_add(1, Ordering::SeqCst);
        };
        only_once(mock_builder(), count, move |_| Ok(fs::write(started, "")?))
            .build(context)
            .unwrap()
    }

    #[test]
    fn a_second_start_does_nothing_but_tell_the_first() {
        if let Some(folder) = env::var_os(FOLDER) {
            // This is the second start. It ends while the app is being built.
            app(&PathBuf::from(folder), Arc::default()).run(|_, event| {
                if let RunEvent::Ready = event {
                    process::exit(1);
                }
            });
            return;
        }
        let folder = tempdir().unwrap();
        let again = Arc::new(AtomicUsize::new(0));
        let _first = app(folder.path(), again.clone());

        let mut second = Command::new(env::current_exe().unwrap())
            .arg("tests::a_second_start_does_nothing_but_tell_the_first")
            .arg("--exact")
            .env(FOLDER, folder.path())
            .spawn()
            .unwrap();
        let began = Instant::now();
        let ended = loop {
            if let Some(ended) = second.try_wait().unwrap() {
                break ended;
            }
            assert!(began.elapsed() < Duration::from_secs(30), "it never ended");
            // The second start sends the first one a message.
            let mut message = MSG::default();
            // SAFETY: `message` outlives the calls.
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            thread::sleep(Duration::from_millis(5));
        };

        assert!(ended.success());
        assert_eq!(again.load(Ordering::SeqCst), 1);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
