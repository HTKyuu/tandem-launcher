//! The icon in the menu bar, and what makes sure that the app runs only once.
//!
//! macOS already takes care of the second one for an app that is opened as usual. This
//! also works for one that isn't.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};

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
use crate::platform::unix::door;

/// Black on nothing. macOS gives it the color that fits.
const ICON: &[u8] = include_bytes!("../../../../assets/mac/menu-bar.png");
const ICON_SIZE: f64 = 18.;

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

pub struct Only(door::Only);

/// None if the app runs already. Then that one opens its window.
pub fn only_once(identifier: &str) -> Option<Only> {
    door::only_once_in(&folders::data().join(identifier)).map(Only)
}

/// The icon goes with the process.
pub struct Tray(());

impl Only {
    /// From now on `calls` hears of everything, also on other threads.
    pub fn listen(&self, with_tray: bool, calls: impl Fn(Call) + Send + 'static) -> Option<Tray> {
        let calls: Calls = Arc::new(Mutex::new(calls));
        let opened = calls.clone();
        self.0.answer(move || tell(&opened, Call::Open));
        // Only possible once the app runs, and that is when the main thread does this.
        with_tray.then(|| {
            DispatchQueue::main().exec_async(move || add_icon(calls));
            Tray(())
        })
    }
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
