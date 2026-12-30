//! Roblox allows one window by taking a named mutex. The launcher takes it
//! first and keeps it, so several clients can run side by side.

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use tokio::sync::watch;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::HSTRING;

use crate::platform::LockState;

/// The name of the mutex the Roblox client uses.
pub const ROBLOX_LOCK: &str = "ROBLOX_singletonMutex";

const RETRY_EVERY: Duration = Duration::from_secs(2);

pub struct Lock {
    state: watch::Receiver<LockState>,
}

impl Lock {
    /// Starts the thread that takes the lock and returns after its first try.
    /// `make_room` is called whenever someone else has it, and may make them give it
    /// back.
    ///
    /// A mutex is owned by a thread, so that thread lives as long as the process.
    pub fn spawn(name: &str, make_room: impl Fn() + Send + 'static) -> Lock {
        let name = HSTRING::from(name);
        let (sender, state) = watch::channel(LockState::Busy);
        let (tried_tx, tried_rx) = mpsc::channel();

        thread::spawn(move || {
            let take = || {
                try_take(&name) || {
                    make_room();
                    try_take(&name)
                }
            };
            let mut held = take();
            if held {
                sender.send_replace(LockState::Held);
            }
            let _ = tried_tx.send(());

            while !held {
                thread::sleep(RETRY_EVERY);
                held = take();
                if held {
                    sender.send_replace(LockState::Held);
                }
            }
            // The handle is never closed: Windows frees it when the process ends.
            loop {
                thread::park();
            }
        });

        // Fails only if the thread died, and then the state stays Busy.
        let _ = tried_rx.recv();
        Lock { state }
    }

    pub fn changes(&self) -> watch::Receiver<LockState> {
        self.state.clone()
    }
}

/// Keeps all clients away from the file with the login that they share. From the sixth
/// account on, one that joins another game would take the login from there, and that is
/// the one of the account that started last. Without it each stays with its own.
#[derive(Default)]
pub struct LoginFile(Option<File>);

impl LoginFile {
    /// Has to be called again and again while clients run: the file may not be there
    /// yet, or a client may just have it open. Never reads what is in it.
    pub fn hold(&mut self, roblox: &Path) {
        if self.0.is_none() {
            let file = roblox.join("LocalStorage/RobloxCookies.dat");
            // Nobody else can open it as long as this is open.
            self.0 = OpenOptions::new().read(true).share_mode(0).open(file).ok();
        }
    }

    pub fn let_go(&mut self) {
        self.0 = None;
    }
}

/// Creates the mutex with this thread as owner. False if it already exists.
fn try_take(name: &HSTRING) -> bool {
    // SAFETY: `name` outlives the call, and GetLastError is read right after it.
    unsafe {
        let Ok(handle) = CreateMutexW(None, true, name) else {
            return false;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Keeping this handle would keep the other owner's mutex alive.
            let _ = CloseHandle(handle);
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, WAIT_TIMEOUT,
    };
    use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
    use windows::core::HSTRING;

    /// A name nobody else uses, so tests never touch the real Roblox lock.
    fn random_name(test: &str) -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("tandem-test-{test}-{}-{nanos}", std::process::id())
    }

    /// Owns the named mutex on its own thread until the returned sender is used.
    fn own_elsewhere(name: &str) -> (mpsc::Sender<()>, thread::JoinHandle<()>) {
        let name = HSTRING::from(name);
        let (owned_tx, owned_rx) = mpsc::channel();
        let (close_tx, close_rx) = mpsc::channel();
        let owner = thread::spawn(move || {
            let handle = unsafe { CreateMutexW(None, true, &name) }.unwrap();
            owned_tx.send(()).unwrap();
            let _ = close_rx.recv();
            unsafe { CloseHandle(handle) }.unwrap();
        });
        owned_rx.recv().unwrap();
        (close_tx, owner)
    }

    fn wait_for(lock: &Lock, wanted: LockState, limit: Duration) -> bool {
        let start = Instant::now();
        while *lock.state.borrow() != wanted {
            if start.elapsed() > limit {
                return false;
            }
            thread::sleep(Duration::from_millis(20));
        }
        true
    }

    #[test]
    fn holds_a_free_lock() {
        let name = random_name("free");
        let lock = Lock::spawn(&name, || {});
        assert!(wait_for(&lock, LockState::Held, Duration::from_secs(1)));

        // Someone else sees the mutex, and it stays owned.
        let other = unsafe { CreateMutexW(None, false, &HSTRING::from(&name)) }.unwrap();
        assert_eq!(unsafe { GetLastError() }, ERROR_ALREADY_EXISTS);
        assert_eq!(unsafe { WaitForSingleObject(other, 0) }, WAIT_TIMEOUT);
        unsafe { CloseHandle(other) }.unwrap();
    }

    #[test]
    fn reports_busy_when_someone_has_it() {
        let name = random_name("busy");
        let (close, owner) = own_elsewhere(&name);

        let lock = Lock::spawn(&name, || {});
        assert_eq!(*lock.state.borrow(), LockState::Busy);

        close.send(()).unwrap();
        owner.join().unwrap();
    }

    #[test]
    fn has_it_at_once_if_there_can_be_made_room() {
        let name = random_name("room");
        let (close, owner) = own_elsewhere(&name);
        let owner = std::sync::Mutex::new(Some(owner));

        let lock = Lock::spawn(&name, move || {
            let _ = close.send(());
            if let Some(owner) = owner.lock().unwrap().take() {
                owner.join().unwrap();
            }
        });

        assert_eq!(*lock.state.borrow(), LockState::Held);
    }

    #[test]
    fn nobody_gets_at_the_login_while_it_is_held() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("LocalStorage/RobloxCookies.dat");
        let mut login = LoginFile::default();
        // Not there yet.
        login.hold(folder.path());
        fs::create_dir(file.parent().unwrap()).unwrap();
        fs::write(&file, "of the first one").unwrap();

        // A client has it open just now.
        let other = File::open(&file).unwrap();
        login.hold(folder.path());
        drop(other);
        fs::write(&file, "still possible").unwrap();

        login.hold(folder.path());
        assert!(fs::read(&file).is_err());
        assert!(fs::write(&file, "of the last one").is_err());
        assert!(fs::remove_file(&file).is_err());

        login.let_go();
        assert_eq!(fs::read_to_string(&file).unwrap(), "still possible");
    }

    #[test]
    fn takes_over_when_it_gets_free() {
        let name = random_name("takeover");
        let (close, owner) = own_elsewhere(&name);
        let lock = Lock::spawn(&name, || {});
        let changes = lock.changes();
        assert_eq!(*lock.state.borrow(), LockState::Busy);

        close.send(()).unwrap();
        owner.join().unwrap();

        assert!(wait_for(&lock, LockState::Held, Duration::from_secs(5)));
        assert!(changes.has_changed().unwrap());
        assert_eq!(*changes.borrow(), LockState::Held);
    }
}
