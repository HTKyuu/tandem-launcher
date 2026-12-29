//! What macOS says about the windows of other apps. Where they are needs no
//! permission. To move one, the person has to allow it, see `permissions`.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::OnceLock;

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSWindow, NSWindowStyleMask};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect,
    CGSize,
};
use objc2_core_graphics::{
    CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption,
    kCGWindowAlpha, kCGWindowBounds, kCGWindowIsOnscreen, kCGWindowLayer, kCGWindowNumber,
    kCGWindowOwnerPID,
};

use super::plain::Area;

/// Smaller ones are no window that somebody plays in.
const LEAST: (f64, f64) = (200., 150.);

pub(super) struct Seen {
    pub(super) pid: u32,
    pub(super) number: u32,
    pub(super) area: Area,
    /// False if it is minimized or hidden, or on another desktop.
    pub(super) is_on_screen: bool,
}

/// The windows that somebody can play in, of all apps, the front one first.
pub(super) fn all() -> Vec<Seen> {
    let options = CGWindowListOption::OptionAll | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, 0) else {
        return Vec::new();
    };
    // SAFETY: macOS documents the list to hold dictionaries with texts as keys.
    let list: CFRetained<CFArray<CFDictionary<CFString, CFType>>> =
        unsafe { CFRetained::cast_unchecked(list) };
    list.iter().filter_map(|window| seen(&window)).collect()
}

fn seen(window: &CFDictionary<CFString, CFType>) -> Option<Seen> {
    // SAFETY: the names are constants of macOS.
    let (number, pid, layer, alpha, bounds, on_screen) = unsafe {
        (
            kCGWindowNumber,
            kCGWindowOwnerPID,
            kCGWindowLayer,
            kCGWindowAlpha,
            kCGWindowBounds,
            kCGWindowIsOnscreen,
        )
    };
    let count = |name: &CFString| window.get(name)?.downcast_ref::<CFNumber>()?.as_i64();
    if count(layer)? != 0 {
        return None;
    }
    let shows = window.get(alpha)?.downcast_ref::<CFNumber>()?.as_f64()? > 0.;
    let bounds = window.get(bounds)?;
    let mut area = CGRect::default();
    // SAFETY: the rectangle outlives the call.
    let is_known = unsafe {
        CGRectMakeWithDictionaryRepresentation(bounds.downcast_ref::<CFDictionary>(), &mut area)
    };
    let is_large = area.size.width >= LEAST.0 && area.size.height >= LEAST.1;
    let is_on_screen = window
        .get(on_screen)
        .and_then(|on| Some(on.downcast_ref::<CFBoolean>()?.as_bool()))
        .unwrap_or(false);
    (shows && is_known && is_large).then_some(Seen {
        pid: count(pid)?.try_into().ok()?,
        number: count(number)?.try_into().ok()?,
        area: Area {
            x: area.origin.x,
            y: area.origin.y,
            width: area.size.width,
            height: area.size.height,
        },
        is_on_screen,
    })
}

/// The front one of this client.
pub(super) fn front_of(pid: u32) -> Option<Seen> {
    let mut own: Vec<Seen> = all().into_iter().filter(|one| one.pid == pid).collect();
    let at = own.iter().position(|one| one.is_on_screen).unwrap_or(0);
    (at < own.len()).then(|| own.swap_remove(at))
}

/// How high the title bar of a normal window is on this macOS. The first call waits for
/// the main thread, so that one comes when the app starts, see `desk`.
pub(super) fn title_bar() -> f64 {
    static HEIGHT: OnceLock<f64> = OnceLock::new();
    let measure = |main| {
        let inside = CGRect::new(CGPoint::ZERO, CGSize::new(800., 600.));
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Resizable;
        let whole = NSWindow::frameRectForContentRect_styleMask(inside, style, main);
        whole.size.height - inside.size.height
    };
    *HEIGHT.get_or_init(|| {
        if let Some(main) = MainThreadMarker::new() {
            return measure(main);
        }
        let mut height = 28.;
        DispatchQueue::main().exec_sync(|| {
            if let Some(main) = MainThreadMarker::new() {
                height = measure(main);
            }
        });
        height
    })
}

type Element = *const c_void;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: libc::pid_t) -> Element;
    fn AXUIElementSetMessagingTimeout(element: Element, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: Element,
        name: &CFString,
        value: *mut *const CFType,
    ) -> i32;
    fn AXUIElementSetAttributeValue(element: Element, name: &CFString, value: &CFType) -> i32;
    fn AXValueCreate(kind: u32, value: *const c_void) -> *const CFType;
    fn AXValueGetValue(value: &CFType, kind: u32, result: *mut c_void) -> u8;
}

const POINT: u32 = 1;
const SIZE: u32 = 2;
/// A client that hangs doesn't hold up the launcher for longer.
const ANSWERS_WITHIN: f32 = 1.;

/// Something of another app that can be told what to do: the app itself or a window.
pub(super) struct Told(CFRetained<CFType>);

impl Told {
    pub(super) fn app(pid: u32) -> Option<Told> {
        // SAFETY: it gives a new object, or none.
        unsafe {
            let app = AXUIElementCreateApplication(pid.try_into().ok()?);
            let app = Told(CFRetained::from_raw(NonNull::new(app as *mut CFType)?));
            AXUIElementSetMessagingTimeout(app.element(), ANSWERS_WITHIN);
            Some(app)
        }
    }

    /// The window the person used last there. A minimized or hidden one may only be in
    /// the list of all.
    pub(super) fn main_window(&self) -> Option<Told> {
        let names = ["AXMainWindow", "AXFocusedWindow"];
        let window = names.into_iter().find_map(|name| self.get(name));
        let window = Told(window.or_else(|| self.first_window())?);
        // SAFETY: the element is there as long as `window`.
        unsafe { AXUIElementSetMessagingTimeout(window.element(), ANSWERS_WITHIN) };
        Some(window)
    }

    fn first_window(&self) -> Option<CFRetained<CFType>> {
        let all = self.get("AXWindows")?;
        let all = all.downcast_ref::<CFArray>()?;
        // SAFETY: macOS documents it as a list of elements.
        let all: &CFArray<CFType> = unsafe { all.cast_unchecked() };
        let is_normal = |window: &CFRetained<CFType>| {
            let kind = Told(window.clone()).get("AXSubrole");
            let is_it = |kind: &CFString| kind.to_string() == "AXStandardWindow";
            kind.is_some_and(|kind| kind.downcast_ref().is_some_and(is_it))
        };
        all.iter().find(is_normal)
    }

    fn element(&self) -> Element {
        (&raw const *self.0).cast()
    }

    fn get(&self, name: &str) -> Option<CFRetained<CFType>> {
        let name = CFString::from_str(name);
        let mut value = ptr::null();
        // SAFETY: what it gives belongs to the caller, and all outlive the call.
        unsafe {
            let result = AXUIElementCopyAttributeValue(self.element(), &name, &mut value);
            let value = NonNull::new(value.cast_mut()).filter(|_| result == 0)?;
            Some(CFRetained::from_raw(value))
        }
    }

    fn set(&self, name: &str, value: &CFType) -> bool {
        // SAFETY: all outlive the call.
        unsafe {
            AXUIElementSetAttributeValue(self.element(), &CFString::from_str(name), value) == 0
        }
    }

    pub(super) fn is_minimized(&self) -> bool {
        let minimized = self.get("AXMinimized");
        minimized.is_some_and(|on| {
            on.downcast_ref::<CFBoolean>()
                .is_some_and(CFBoolean::as_bool)
        })
    }

    pub(super) fn minimize(&self, on: bool) -> bool {
        self.set("AXMinimized", CFBoolean::new(on))
    }

    /// Of an app: the one the person is in. Works also while they are in another one.
    pub(super) fn bring_to_front(&self) -> bool {
        self.set("AXFrontmost", CFBoolean::new(true))
    }

    /// Of a window, with its title bar.
    pub(super) fn area(&self) -> Option<Area> {
        let (mut origin, mut size) = (CGPoint::ZERO, CGSize::ZERO);
        let (from, to) = (self.get("AXPosition")?, self.get("AXSize")?);
        // SAFETY: each result is of the kind that is asked for.
        let is_known = unsafe {
            AXValueGetValue(&from, POINT, (&raw mut origin).cast()) != 0
                && AXValueGetValue(&to, SIZE, (&raw mut size).cast()) != 0
        };
        is_known.then_some(Area {
            x: origin.x,
            y: origin.y,
            width: size.width,
            height: size.height,
        })
    }

    pub(super) fn put(&self, area: Area) -> bool {
        let origin = CGPoint::new(area.x, area.y);
        let size = CGSize::new(area.width, area.height);
        let set = |name, kind, value: *const c_void| {
            // SAFETY: the value is of that kind, and what is made belongs to the caller.
            let value = unsafe {
                let value = NonNull::new(AXValueCreate(kind, value).cast_mut());
                value.map(|value| CFRetained::from_raw(value))
            };
            value.is_some_and(|value| self.set(name, &value))
        };
        // The size once more, because the first place may have left too little room.
        set("AXSize", SIZE, (&raw const size).cast())
            && set("AXPosition", POINT, (&raw const origin).cast())
            && set("AXSize", SIZE, (&raw const size).cast())
    }
}
