//! Showing and hiding the app's own window.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;

use block2::RcBlock;
use gpui::Window;
use image::RgbaImage;
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{
    NSApplication, NSView, NSWindow, NSWindowDidExitFullScreenNotification, NSWindowStyleMask,
};
use objc2_foundation::{NSNotification, NSNotificationCenter};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

thread_local! {
    /// Whether the window is on its way out of full screen, to be hidden then. Only on
    /// the main thread.
    static HIDES: Cell<bool> = const { Cell::new(false) };
}

/// The app brings its own.
pub fn icon() -> Option<Arc<RgbaImage>> {
    None
}

/// Whether `show` and activating are enough to see it again.
pub fn can_come_back(_: &Window) -> bool {
    true
}

pub fn hide(window: &Window) {
    let Some(window) = native(window) else {
        return;
    };
    if !window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        window.orderOut(None);
        return;
    }
    // Hidden right away it would leave an empty black screen behind.
    if HIDES.replace(true) {
        return;
    }
    let center = NSNotificationCenter::defaultCenter();
    let observer = Rc::new(RefCell::new(
        None::<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    ));
    let (left, own) = (window.clone(), observer.clone());
    let done = RcBlock::new(move |_: NonNull<NSNotification>| {
        if HIDES.replace(false) {
            left.orderOut(None);
        }
        if let Some(own) = own.take() {
            // SAFETY: it is what the center gave.
            unsafe { NSNotificationCenter::defaultCenter().removeObserver(own.as_ref()) };
        }
    });
    // SAFETY: the window sends this on the main thread, where all of it stays.
    let added = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidExitFullScreenNotification),
            Some(&window),
            None,
            &done,
        )
    };
    observer.replace(Some(added));
    window.toggleFullScreen(None);
}

/// Closes the login window if the person is in that one. False if they aren't.
pub fn close_other(window: &Window) -> bool {
    let other = other(window);
    other.inspect(|other| other.performClose(None)).is_some()
}

/// The same for minimizing.
pub fn minimize_other(window: &Window) -> bool {
    let other = other(window);
    other
        .inspect(|other| other.performMiniaturize(None))
        .is_some()
}

/// The window the person is in, if it isn't the app's main one.
fn other(window: &Window) -> Option<Retained<NSWindow>> {
    let own = native(window)?;
    let key = NSApplication::sharedApplication(own.mtm()).keyWindow()?;
    (key != own).then_some(key)
}

/// Also one that is minimized. It still has to be activated.
pub fn show(window: &Window) {
    HIDES.set(false);
    if let Some(window) = native(window) {
        if window.isMiniaturized() {
            window.deminiaturize(None);
        }
        // Or it would come up behind the app the person is in.
        NSApplication::sharedApplication(window.mtm()).activate();
    }
}

fn native(window: &Window) -> Option<Retained<NSWindow>> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        // SAFETY: the view belongs to this window, which is there during the call, and
        // GPUI only gives out its window on the main thread.
        RawWindowHandle::AppKit(handle) => {
            unsafe { handle.ns_view.cast::<NSView>().as_ref() }.window()
        }
        _ => None,
    }
}
