//! Linux tells an app with a signal that it has to end: when the person logs out, shuts
//! down, or with `kill`.

use std::io::Read;
use std::os::fd::IntoRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;

const SIGNALS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

/// Where a signal is written to.
static KNOCKS: AtomicI32 = AtomicI32::new(-1);

/// Calls `end` once at the first signal, on another thread, and ends the app when that
/// has returned. A second one doesn't cut it short.
pub fn on_signal(end: impl FnOnce() + Send + 'static) {
    let Ok((mut hears, knocks)) = UnixStream::pair() else {
        return;
    };
    // A signal that comes again and again must not wait for anybody.
    let _ = knocks.set_nonblocking(true);
    KNOCKS.store(knocks.into_raw_fd(), Ordering::SeqCst);
    let waits = move || {
        if hears.read_exact(&mut [0]).is_ok() {
            end();
            // SAFETY: it only ends the process. What else runs then, as the graphics
            // driver does, isn't asked: it could still be in the middle of something.
            unsafe { libc::_exit(0) };
        }
    };
    let waits = thread::Builder::new().name("ending".into()).spawn(waits);
    if waits.is_err() {
        return;
    }
    for signal in SIGNALS {
        // SAFETY: an empty one is valid, and `knock` only does what is allowed there.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = knock as *const () as usize;
            action.sa_flags = libc::SA_RESTART;
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

extern "C" fn knock(_: libc::c_int) {
    // SAFETY: `write` may be called at any time, and keeps to the one byte. What was
    // running must not see that it failed.
    unsafe {
        let error = libc::__errno_location();
        let before = *error;
        libc::write(KNOCKS.load(Ordering::SeqCst), [1_u8].as_ptr().cast(), 1);
        *error = before;
    }
}
