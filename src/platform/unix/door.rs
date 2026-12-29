//! What makes sure that the app runs only once: a lock, and a door at which a second
//! start knocks.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::thread;
use std::time::Duration;

const OPEN: &[u8] = b"open";

/// Held as long as the app runs, so that it is the only one.
pub struct Only {
    /// None if there is no way to hear of a second start.
    door: Option<UnixListener>,
    /// The lock goes with the process, also after a crash.
    _lock: Option<File>,
}

/// None if the app runs already with this folder. Then that one opens its window.
pub fn only_once_in(folder: &Path) -> Option<Only> {
    let _ = fs::create_dir_all(folder);
    let door = folder.join("open");
    let lock = match locked(&folder.join("running")) {
        Ok(Some(lock)) => Some(lock),
        Ok(None) => {
            call_first(&door);
            return None;
        }
        // Without a lock the app runs all the same, only not so sure to be alone.
        Err(_) => None,
    };
    // One that crashed leaves it behind. Only who has the lock may take it away.
    if lock.is_some() {
        let _ = fs::remove_file(&door);
    }
    Some(Only {
        door: UnixListener::bind(&door).ok(),
        _lock: lock,
    })
}

/// None if another process has it.
fn locked(path: &Path) -> io::Result<Option<File>> {
    let file = File::options().create(true).append(true).open(path)?;
    // SAFETY: the file is open during the call.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(file));
    }
    match io::Error::last_os_error() {
        error if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
        error => Err(error),
    }
}

fn call_first(door: &Path) {
    // It may have started only just now.
    for _ in 0..40 {
        if let Ok(mut first) = UnixStream::connect(door) {
            let _ = first.write_all(OPEN);
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
}

impl Only {
    /// From now on `opened` hears of every second start, on another thread.
    pub fn answer(&self, opened: impl Fn() + Send + 'static) {
        if let Some(door) = self.door.as_ref().and_then(|door| door.try_clone().ok()) {
            let answer = move || {
                for second in door.incoming().flatten() {
                    if asks_to_open(second) {
                        opened();
                    }
                }
            };
            let _ = thread::Builder::new().name("desk".into()).spawn(answer);
        }
    }
}

/// Never waits long for one that says nothing.
fn asks_to_open(second: UnixStream) -> bool {
    let _ = second.set_read_timeout(Some(Duration::from_secs(1)));
    let mut said = Vec::new();
    let read = second.take(OPEN.len() as u64).read_to_end(&mut said);
    read.is_ok() && said == OPEN
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_second_start_does_nothing_but_tell_the_first() {
        let folder = tempfile::tempdir().unwrap();
        let first = only_once_in(folder.path()).unwrap();
        let (sender, calls) = mpsc::channel();
        first.answer(move || sender.send(()).unwrap());

        assert!(only_once_in(folder.path()).is_none());
        assert_eq!(calls.recv_timeout(Duration::from_secs(5)), Ok(()));

        // Whoever says something else is ignored.
        let mut other = UnixStream::connect(folder.path().join("open")).unwrap();
        other.write_all(b"quit").unwrap();
        drop(other);
        assert!(calls.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn after_a_crash_the_next_one_is_the_first_again() {
        let folder = tempfile::tempdir().unwrap();
        // The door is still there, but nobody has the lock.
        drop(UnixListener::bind(folder.path().join("open")).unwrap());
        let next = only_once_in(folder.path()).unwrap();
        assert!(next.door.is_some());
    }
}
