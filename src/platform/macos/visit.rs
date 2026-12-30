//! Presses keys and clicks in the window of a client, as a person would: the window
//! comes to the front, and everything is as before afterwards.
//!
//! macOS lets nobody make the window of another app see-through. So one that was
//! hidden can be seen meanwhile, unlike on Windows. All of it only works if the
//! person allowed it, see `permissions`.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSApplication, NSWorkspace};
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType,
    CGMouseButton, CGWarpMouseCursorPosition,
};

use super::plain::{Area, codes, point_of};
use super::windows::{Told, title_bar};
use super::{permissions, windows};
use crate::model::automation::{INSIDE, Key, Spot};
use crate::platform::drawing::Drawing;
use crate::platform::quiet::Client;
use crate::platform::{Permission, Press};

/// How long the window has to do what it was told.
const WITHIN: Duration = Duration::from_secs(3);
const LOOK_EVERY: Duration = Duration::from_millis(20);
// The same times as on Windows, where they were measured. Nobody has done that on a
// Mac yet.
const SETTLES: Duration = Duration::from_millis(400);
const HOLDS: Duration = Duration::from_millis(300);
const BETWEEN: Duration = Duration::from_millis(100);
const RESTS: Duration = Duration::from_millis(500);
const CLICKS: Duration = Duration::from_millis(50);
const FRAME: Duration = Duration::from_millis(16);
/// It does nothing in Roblox. It is the one that gets lost if the game doesn't listen
/// yet.
const F13: u16 = 105;

/// There is only one mouse and one keyboard. Who changes a window of Roblox for a
/// while has this too.
pub type Hands = MutexGuard<'static, ()>;

pub fn hands() -> Hands {
    static HANDS: Mutex<()> = Mutex::new(());
    HANDS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Only Direct3D keeps what a hidden window doesn't draw anymore, and that is only on
/// Windows.
pub fn flush(_: &Client, _: &Mutex<Drawing>) {}

/// Presses all of it in the client's window. False if something couldn't be pressed:
/// then the rest isn't either. Takes the focus for about a second and blocks as long.
pub fn visit(client: &Client, presses: &[Press], _: &Mutex<Drawing>) -> bool {
    let _hands = hands();
    if !permissions::has(Permission::Input) {
        return false;
    }
    autoreleasepool(|_| visit_now(client, presses))
}

fn visit_now(client: &Client, presses: &[Press]) -> bool {
    let pid = client.0.pid;
    let Some(app) = Told::app(pid) else {
        return false;
    };
    // Nobody wants to lose what they are just dragging or typing. But who holds
    // something all the time is not waited for.
    wait(|| !holds_something());
    let clicks = presses.iter().any(|press| matches!(press, Press::Click(_)));
    let front = front_app();
    let mouse = mouse_at();

    let raised = Raised::up(client, &app, clicks);
    let worked = raised.is_up && {
        sleep(SETTLES);
        presses.iter().all(|press| match press {
            Press::Key(key) => press_key(pid, *key),
            Press::Click(spot) => click(pid, *spot),
        })
    };
    // If the person went to another app meanwhile, they stay there.
    let is_ours = front_app() == Some(pid);
    raised.down(client);
    if clicks
        && is_ours
        && let Some(mouse) = mouse
    {
        CGWarpMouseCursorPosition(mouse);
    }
    if is_ours
        && front != Some(pid)
        && let Some(front) = front
    {
        bring_to_front(front);
    }
    worked
}

/// The app itself has to do that on its main thread.
fn bring_to_front(pid: u32) {
    if pid != std::process::id() {
        if let Some(app) = Told::app(pid) {
            app.bring_to_front();
        }
        return;
    }
    DispatchQueue::main().exec_async(|| {
        if let Some(main) = MainThreadMarker::new() {
            NSApplication::sharedApplication(main).activate();
        }
    });
}

/// A client that is up for a moment, and how it was before.
struct Raised {
    is_up: bool,
    was_hidden: bool,
    was_minimized: bool,
    window: Option<Told>,
    /// Where it was, if it got another size for the clicks.
    was: Option<Area>,
}

impl Raised {
    /// `down` has to follow, also if it isn't up.
    fn up(client: &Client, app: &Told, for_clicks: bool) -> Raised {
        let pid = client.0.pid;
        let mut raised = Raised {
            is_up: false,
            was_hidden: client.is_hidden(),
            was_minimized: false,
            window: None,
            was: None,
        };
        if raised.was_hidden {
            client.put_back();
        }
        // One that was hidden comes back a moment later.
        wait(|| app.main_window().is_some());
        raised.window = app.main_window();
        let Some(window) = &raised.window else {
            return raised;
        };
        raised.was_minimized = window.is_minimized();
        if raised.was_minimized {
            window.minimize(false);
        }
        app.bring_to_front();
        let is_there = || windows::front_of(pid).is_some_and(|window| window.is_on_screen);
        let mut is_up = wait(|| front_app() == Some(pid) && is_there());
        if is_up && for_clicks {
            let before = window.area();
            is_up = fit(window);
            raised.was = before.filter(|before| window.area() != Some(*before));
        }
        raised.is_up = is_up;
        raised
    }

    fn down(self, client: &Client) {
        if let Some(window) = &self.window {
            if let Some(was) = self.was {
                window.put(was);
            }
            if self.was_minimized {
                window.minimize(true);
            }
        }
        if self.was_hidden {
            client.hide_again();
        }
    }
}

/// The same window in the size for clicks.
pub(super) fn fitted(now: Area) -> Area {
    Area {
        width: f64::from(INSIDE.0),
        height: f64::from(INSIDE.1) + title_bar(),
        ..now
    }
}

/// Makes it as large inside as the spots are meant for. A window that insists on
/// another size is fine too, because it does so every time.
pub(super) fn fit(window: &Told) -> bool {
    let Some(now) = window.area() else {
        return false;
    };
    let fitted = fitted(now);
    if now == fitted {
        return true;
    }
    let worked = window.put(fitted);
    // Roblox needs a few frames for its own menus to find their places.
    sleep(BETWEEN);
    worked
}

/// Polls until it is so. False if it takes too long.
fn wait(is_so: impl Fn() -> bool) -> bool {
    let until = Instant::now() + WITHIN;
    while !is_so() {
        if Instant::now() >= until {
            return false;
        }
        sleep(LOOK_EVERY);
    }
    true
}

/// The process of the app the person is in.
pub(super) fn front_app() -> Option<u32> {
    let front = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    front.processIdentifier().try_into().ok()
}

fn mouse_at() -> Option<CGPoint> {
    CGEvent::new(None).map(|event| CGEvent::location(Some(&event)))
}

fn holds_something() -> bool {
    let state = CGEventSourceStateID::HIDSystemState;
    holds_a_button() || CGEventSource::flags_state(state).intersects(modifiers())
}

pub(super) fn holds_a_button() -> bool {
    let state = CGEventSourceStateID::HIDSystemState;
    [CGMouseButton::Left, CGMouseButton::Right]
        .into_iter()
        .any(|button| CGEventSource::button_state(state, button))
}

/// With one of these another key means something to macOS or to Roblox.
fn modifiers() -> CGEventFlags {
    CGEventFlags::MaskCommand
        | CGEventFlags::MaskControl
        | CGEventFlags::MaskAlternate
        | CGEventFlags::MaskShift
}

fn press_key(pid: u32, wanted: Key) -> bool {
    let codes = codes(wanted);
    !codes.is_empty()
        && hold(pid, F13, BETWEEN)
        && codes.into_iter().all(|code| hold(pid, code, HOLDS))
}

/// Not if the person is in another app.
fn hold(pid: u32, code: u16, how_long: Duration) -> bool {
    if front_app() != Some(pid) || !key(code, true) {
        return false;
    }
    sleep(how_long);
    // In any case, or it would stay pressed.
    let is_up = wait(|| key(code, false));
    sleep(BETWEEN);
    is_up
}

fn key(code: u16, down: bool) -> bool {
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState);
    let Some(event) = CGEvent::new_keyboard_event(source.as_deref(), code, down) else {
        return false;
    };
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    true
}

fn click(pid: u32, spot: Spot) -> bool {
    let at = || {
        let window = windows::front_of(pid).filter(|window| window.is_on_screen)?;
        let (x, y) = point_of(spot, window.area, title_bar());
        Some(CGPoint::new(x, y))
    };
    let Some(point) = at() else {
        return false;
    };
    // Roblox only believes that the mouse is there if it also moves.
    for across in [0., 1., 0.] {
        let beside = CGPoint::new(point.x + across, point.y);
        if !mouse(CGEventType::MouseMoved, beside) {
            return false;
        }
        sleep(FRAME);
    }
    sleep(RESTS);
    // Somebody may be moving it, or the window.
    mouse(CGEventType::MouseMoved, point);
    sleep(FRAME);
    let is_near = |now: CGPoint| (now.x - point.x).abs() < 1.5 && (now.y - point.y).abs() < 1.5;
    let is_there = mouse_at().is_some_and(is_near) && at().is_some_and(is_near);
    if !is_there || front_app() != Some(pid) || !mouse(CGEventType::LeftMouseDown, point) {
        return false;
    }
    sleep(CLICKS);
    let is_up = wait(|| mouse(CGEventType::LeftMouseUp, point));
    sleep(BETWEEN);
    is_up
}

fn mouse(what: CGEventType, at: CGPoint) -> bool {
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState);
    let event = CGEvent::new_mouse_event(source.as_deref(), what, at, CGMouseButton::Left);
    let Some(event) = event else {
        return false;
    };
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    true
}
