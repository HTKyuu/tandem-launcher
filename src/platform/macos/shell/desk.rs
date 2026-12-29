//! The icon in the menu bar, and what makes sure that the app runs only once.
//!
//! macOS already takes care of the second one for an app that is opened as usual. This
//! also works for one that isn't.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, Sel};
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSImage, NSMenu, NSMenuItem, NSSquareStatusItemLength, NSStatusBar, NSStatusItem,
};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSActivityOptions, NSData, NSProcessInfo, NSString};

use crate::platform::folders;
use crate::platform::macos::windows::title_bar;

/// Black on nothing. macOS gives it the color that fits.
const ICON: &[u8] = include_bytes!("../../../../assets/mac/menu-bar.png");
const ICON_SIZE: f64 = 18.;
const OPEN: &[u8] = b"open";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Show the window: Open in the menu bar or a second start.
    Open,
    Quit,
    /// The app has to end in order at once. macOS doesn't tell it this way, see
    /// `ENDS_AT_ONCE`.
    #[allow(dead_code)]
    End,
}

type Calls = Arc<Mutex<dyn Fn(Call) + Send>>;

/// Held as long as the app runs, so that it is the only one.
pub struct Only {
    /// None if there is no way to hear of a second start.
    door: Option<UnixListener>,
    /// The lock goes with the process, also after a crash.
    _lock: Option<File>,
}

/// None if the app runs already. Then that one opens its window.
pub fn only_once(identifier: &str) -> Option<Only> {
    only_once_in(&folders::data().join(identifier))
}

fn only_once_in(folder: &Path) -> Option<Only> {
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

/// The icon goes with the process.
pub struct Tray(());

impl Only {
    /// From now on `calls` hears of everything, also on other threads.
    pub fn listen(&self, with_tray: bool, calls: impl Fn(Call) + Send + 'static) -> Option<Tray> {
        let calls: Calls = Arc::new(Mutex::new(calls));
        if let Some(door) = self.door.as_ref().and_then(|door| door.try_clone().ok()) {
            let calls = calls.clone();
            let answer = move || {
                for second in door.incoming().flatten() {
                    if asks_to_open(second) {
                        tell(&calls, Call::Open);
                    }
                }
            };
            let _ = thread::Builder::new().name("desk".into()).spawn(answer);
        }
        // Only possible once the app runs, and that is when the main thread does this.
        with_tray.then(|| {
            DispatchQueue::main().exec_async(move || add_icon(calls));
            Tray(())
        })
    }
}

/// Never waits long for one that says nothing.
fn asks_to_open(second: UnixStream) -> bool {
    let _ = second.set_read_timeout(Some(Duration::from_secs(1)));
    let mut said = Vec::new();
    let read = second.take(OPEN.len() as u64).read_to_end(&mut said);
    read.is_ok() && said == OPEN
}

fn tell(calls: &Calls, call: Call) {
    calls.lock().unwrap_or_else(PoisonError::into_inner)(call);
}

thread_local! {
    /// Only on the main thread. The menu only points to its target.
    static ICON_IN_BAR: RefCell<Option<(Retained<NSStatusItem>, Retained<Target>)>> =
        const { RefCell::new(None) };
}

fn add_icon(calls: Calls) {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    // Now, while nobody waits for the main thread.
    title_bar();
    // Otherwise macOS slows the app down while its window is hidden, and automations
    // and rejoining come late. The Mac may still go to sleep.
    let awake = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
        NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
        &NSString::from_str("Looks after the open Roblox windows"),
    );
    // As long as the app runs.
    std::mem::forget(awake);
    let target = Target::new(main, calls);
    let menu = NSMenu::new(main);
    for (title, action) in [("Open", sel!(open:)), ("Quit", sel!(quit:))] {
        menu.addItem(&item(title, action, &target, main));
    }
    let icon = NSStatusBar::systemStatusBar().statusItemWithLength(NSSquareStatusItemLength);
    if let Some(button) = icon.button(main) {
        let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(ICON));
        if let Some(image) = image {
            image.setSize(CGSize::new(ICON_SIZE, ICON_SIZE));
            image.setTemplate(true);
            button.setImage(Some(&image));
        }
        button.setToolTip(Some(&NSString::from_str("Tandem Launcher")));
    }
    icon.setMenu(Some(&menu));
    ICON_IN_BAR.set(Some((icon, target)));
}

fn item(title: &str, action: Sel, target: &Target, main: MainThreadMarker) -> Retained<NSMenuItem> {
    // SAFETY: the target has both actions, and `ICON_IN_BAR` keeps it.
    unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(main),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(""),
        );
        item.setTarget(Some(target));
        item
    }
}

define_class!(
    // SAFETY: NSObject has no conditions for those that are made of it, and this one
    // has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TandemMenuBarTarget"]
    #[ivars = Calls]
    struct Target;

    impl Target {
        #[unsafe(method(open:))]
        fn open(&self, _: Option<&AnyObject>) {
            tell(self.ivars(), Call::Open);
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _: Option<&AnyObject>) {
            tell(self.ivars(), Call::Quit);
        }
    }
);

impl Target {
    fn new(main: MainThreadMarker, calls: Calls) -> Retained<Target> {
        let target = Target::alloc(main).set_ivars(calls);
        // SAFETY: that is how every object of its class starts.
        unsafe { msg_send![super(target), init] }
    }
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
        assert!(
            first
                .listen(false, move |call| sender.send(call).unwrap())
                .is_none()
        );

        assert!(only_once_in(folder.path()).is_none());
        let call = calls.recv_timeout(Duration::from_secs(5));
        assert_eq!(call, Ok(Call::Open));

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
