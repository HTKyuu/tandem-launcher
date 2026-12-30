//! Presses keys and clicks in the window of a client, as a person would: the window
//! comes to the front, and everything is as before afterwards. One that was hidden can
//! be seen meanwhile.
//!
//! Only where a person is logged in with X11, see `permissions`.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use x11rb::protocol::xproto::{
    BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, KeyButMask,
    MOTION_NOTIFY_EVENT,
};

use super::permissions;
use super::quiet::is_there;
use super::x11::{self, Area, Window};
use crate::model::automation::{INSIDE, Key, Spot};
use crate::platform::drawing::Drawing;
use crate::platform::quiet::Client;
use crate::platform::{Permission, Press};

/// How long the window has to do what it was told.
const WITHIN: Duration = Duration::from_secs(3);
const LOOK_EVERY: Duration = Duration::from_millis(20);
// The same times as on Windows, where they were measured. Nobody has done that on
// Linux yet.
const SETTLES: Duration = Duration::from_millis(400);
const HOLDS: Duration = Duration::from_millis(300);
const BETWEEN: Duration = Duration::from_millis(100);
const RESTS: Duration = Duration::from_millis(500);
const CLICKS: Duration = Duration::from_millis(50);
const FRAME: Duration = Duration::from_millis(16);
/// X11 counts the keys of Linux from here on.
const BEFORE: u8 = 8;
const LEFT_BUTTON: u8 = 1;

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
    if !permissions::has(Permission::Input) || !super::runtimes::allows_presses(client.kind) {
        return false;
    }
    // Nobody wants to lose what they are just dragging or typing. But who holds
    // something all the time is not waited for.
    wait(|| !holds_something());
    let clicks = presses.iter().any(|press| matches!(press, Press::Click(_)));
    let front = front();
    let mouse = mouse_at();

    let raised = Raised::up(client, clicks);
    let own = raised.window.map(|window| window.number);
    let worked = raised.is_up && {
        sleep(SETTLES);
        let number = own.expect("it is up");
        presses.iter().all(|press| match press {
            Press::Key(key) => press_key(number, *key),
            Press::Click(spot) => click(number, *spot),
        })
    };
    // If the person went to another app meanwhile, they stay there.
    let is_ours = own.is_some() && self::front() == own;
    raised.down(client);
    if clicks
        && is_ours
        && let Some(mouse) = mouse
    {
        press(MOTION_NOTIFY_EVENT, 0, mouse);
    }
    if is_ours
        && front != own
        && let Some(front) = front
    {
        x11::with(|x| x.activate(front));
    }
    worked
}

/// A client that is up for a moment, and how it was before.
struct Raised {
    is_up: bool,
    was_hidden: bool,
    was_minimized: bool,
    window: Option<Window>,
    /// Where it was, if it got another size for the clicks.
    was: Option<Area>,
}

impl Raised {
    /// `down` has to follow, also if it isn't up.
    fn up(client: &Client, for_clicks: bool) -> Raised {
        let window = client.windows().first().copied();
        let mut raised = Raised {
            is_up: false,
            was_hidden: window.is_some_and(|window| !is_there(&window)),
            was_minimized: window.is_some_and(|window| window.is_minimized),
            window,
            was: None,
        };
        let Some(Window { number, area, .. }) = window else {
            return raised;
        };
        client.show();
        raised.is_up = wait(|| front() == Some(number));
        if raised.is_up && for_clicks {
            raised.is_up = fit(number);
            let now = x11::with(|x| x.area(number));
            raised.was = now.filter(|now| !has_same_size(*now, area)).map(|_| area);
        }
        raised
    }

    fn down(self, client: &Client) {
        if let Some(window) = self.window {
            if let Some(was) = self.was {
                x11::with(|x| x.resize(window.number, was.width, was.height));
            }
            if self.was_minimized {
                x11::with(|x| x.minimize(window.number));
            }
        }
        if self.was_hidden {
            client.hide();
        }
    }
}

pub(super) fn has_same_size(one: Area, other: Area) -> bool {
    (one.width, one.height) == (other.width, other.height)
}

/// Makes the window as large as the spots are meant for. One that insists on another
/// size is fine too, because it does so every time.
pub(super) fn fit(window: u32) -> bool {
    let Some(now) = x11::with(|x| x.area(window)) else {
        return false;
    };
    if (now.width, now.height) == INSIDE {
        return true;
    }
    let worked = x11::with(|x| x.resize(window, INSIDE.0, INSIDE.1)).is_some();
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

/// The window the person is in.
fn front() -> Option<u32> {
    x11::with(|x| x.front()).flatten()
}

fn mouse_at() -> Option<(i16, i16)> {
    x11::with(|x| x.mouse()).map(|(at, _)| at)
}

fn held() -> KeyButMask {
    x11::with(|x| x.mouse()).map_or(KeyButMask::default(), |(_, held)| held)
}

/// With one of these keys another one means something to the desktop or to Roblox.
fn holds_something() -> bool {
    let modifiers = KeyButMask::SHIFT | KeyButMask::CONTROL | KeyButMask::MOD1 | KeyButMask::MOD4;
    holds_a_button() || u16::from(held() & modifiers) != 0
}

pub(super) fn holds_a_button() -> bool {
    u16::from(held() & (KeyButMask::BUTTON1 | KeyButMask::BUTTON3)) != 0
}

fn press(kind: u8, detail: u8, at: (i16, i16)) -> bool {
    x11::with(|x| x.press(kind, detail, at)).is_some()
}

fn press_key(window: u32, wanted: Key) -> bool {
    let codes = codes(wanted);
    // This one gets lost if the game doesn't listen yet. One with a name, like F13 on
    // Windows, could open something here: GNOME and KDE have their settings on that.
    let idle = x11::with(|x| x.idle_key()).flatten();
    !codes.is_empty()
        && idle.is_none_or(|code| hold(window, code, BETWEEN))
        && codes.into_iter().all(|code| hold(window, code, HOLDS))
}

/// Not if the person is in another app.
fn hold(window: u32, code: u8, how_long: Duration) -> bool {
    if front() != Some(window) || !press(KEY_PRESS_EVENT, code, (0, 0)) {
        return false;
    }
    sleep(how_long);
    // In any case, or it would stay pressed.
    let is_up = wait(|| press(KEY_RELEASE_EVENT, code, (0, 0)));
    sleep(BETWEEN);
    is_up
}

fn click(window: u32, spot: Spot) -> bool {
    let at = || x11::with(|x| x.area(window)).map(|area| point_of(spot, area));
    let Some(point) = at() else {
        return false;
    };
    // Roblox only believes that the mouse is there if it also moves.
    for across in [0, 1, 0] {
        let beside = (point.0.saturating_add(across), point.1);
        if !press(MOTION_NOTIFY_EVENT, 0, beside) {
            return false;
        }
        sleep(FRAME);
    }
    sleep(RESTS);
    // Somebody may be moving it, or the window.
    press(MOTION_NOTIFY_EVENT, 0, point);
    sleep(FRAME);
    let is_there = mouse_at() == Some(point) && at() == Some(point);
    if !is_there || front() != Some(window) || !press(BUTTON_PRESS_EVENT, LEFT_BUTTON, (0, 0)) {
        return false;
    }
    sleep(CLICKS);
    let is_up = wait(|| press(BUTTON_RELEASE_EVENT, LEFT_BUTTON, (0, 0)));
    sleep(BETWEEN);
    is_up
}

/// Where a spot of the inside of a window is on the screen. The window may have another
/// size than the one the spot was picked in.
fn point_of(spot: Spot, window: Area) -> (i16, i16) {
    let along = |start: i16, at: u16, of: u16, size: u16| {
        let into = (2 * u32::from(at) + 1) * u32::from(size) / (2 * u32::from(of));
        start.saturating_add(i16::try_from(into).unwrap_or(i16::MAX))
    };
    (
        along(window.x, spot.x, INSIDE.0, window.width),
        along(window.y, spot.y, INSIDE.1, window.height),
    )
}

/// The number of a key by its place on the keyboard, where a US one has it. That is
/// also how games name them.
fn codes(key: Key) -> Vec<u8> {
    // The numbers of `linux/input-event-codes.h`.
    let one = match key {
        Key::Letter(one) | Key::Digit(one) => match printed(one) {
            Some(code) => code,
            None => return Vec::new(),
        },
        Key::F(number @ 1..=10) => 58 + number,
        Key::F(number @ 11..=12) => 76 + number,
        Key::F(_) => return Vec::new(),
        Key::Up => 103,
        Key::Left => 105,
        Key::Right => 106,
        Key::Down => 108,
        Key::LeftThenRight => return vec![105 + BEFORE, 106 + BEFORE],
        Key::Space => 57,
        Key::Enter => 28,
        Key::Tab => 15,
        Key::Shift => 42,
        Key::Ctrl => 29,
    };
    vec![one + BEFORE]
}

fn printed(key: char) -> Option<u8> {
    // Each row with the number of its first key.
    const ROWS: [(u8, &str); 4] = [
        (2, "1234567890"),
        (16, "qwertyuiop"),
        (30, "asdfghjkl"),
        (44, "zxcvbnm"),
    ];
    ROWS.iter().find_map(|(first, row)| {
        let at = row.chars().position(|one| one == key)?;
        Some(first + u8::try_from(at).ok()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_codes_of_linux() {
        // From linux/input-event-codes.h.
        for (key, code) in [
            (Key::Digit('1'), 2),
            (Key::Digit('0'), 11),
            (Key::Letter('q'), 16),
            (Key::Letter('p'), 25),
            (Key::Letter('a'), 30),
            (Key::Letter('l'), 38),
            (Key::Letter('z'), 44),
            (Key::Letter('m'), 50),
            (Key::F(1), 59),
            (Key::F(10), 68),
            (Key::F(11), 87),
            (Key::F(12), 88),
            (Key::Space, 57),
        ] {
            assert_eq!(codes(key), [code + 8], "{key:?}");
        }
        assert_eq!(codes(Key::LeftThenRight), [113, 114]);
        assert!(codes(Key::F(13)).is_empty());
        assert!(codes(Key::Letter('ä')).is_empty());
    }

    #[test]
    fn a_spot_is_the_same_place_in_a_window_of_any_size() {
        let window = |width, height| Area {
            x: 100,
            y: -50,
            width,
            height,
        };
        let spot = |x, y| Spot::from((f64::from(x), f64::from(y)));
        assert_eq!(point_of(spot(0, 0), window(800, 630)), (100, -50));
        assert_eq!(point_of(spot(799, 629), window(800, 630)), (899, 579));
        assert_eq!(point_of(spot(400, 315), window(1600, 1260)), (901, 581));
    }
}
