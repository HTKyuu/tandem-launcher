//! Brings a client's window to the front for a moment, presses keys or clicks in it
//! like a person, and puts everything back.
//!
//! Roblox only listens to real input, and that only reaches the window in front. If
//! nobody could see the window before, it is see-through meanwhile. All of this is
//! what Windows offers every program.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
    MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_DOWN, VK_F1, VK_F13, VK_LBUTTON,
    VK_LEFT, VK_LWIN, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RETURN, VK_RIGHT, VK_RWIN, VK_SHIFT,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GW_HWNDPREV, GWL_EXSTYLE, GetAncestor, GetClientRect, GetCursorPos,
    GetForegroundWindow, GetLayeredWindowAttributes, GetSystemMetrics, GetWindow,
    GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, HWND_BOTTOM, IsHungAppWindow, IsIconic,
    IsWindow, IsZoomed, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, SET_WINDOW_POS_FLAGS,
    SHOW_WINDOW_CMD, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SMTO_ABORTIFHUNG, SW_HIDE, SW_RESTORE, SW_SHOWMAXIMIZED, SW_SHOWMINNOACTIVE,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageTimeoutW,
    SetCursorPos, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowLongPtrW,
    SetWindowPlacement, SetWindowPos, ShowWindowAsync, WINDOWPLACEMENT, WM_NULL,
    WPF_ASYNCWINDOWPLACEMENT, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WindowFromPoint,
};
use windows::core::BOOL;

pub use super::flush::flush;
use crate::model::automation::{INSIDE, Key, Spot};
use crate::platform::Press;
use crate::platform::drawing::Drawing;
use crate::platform::quiet::{Client, is_hidden_by_us, is_visible};

/// How long the window has to do what it was told.
const WITHIN: Duration = Duration::from_secs(3);
/// It takes a moment until the game listens. Measured, like all of these: shorter
/// ones lost one key in nine.
const SETTLES: Duration = Duration::from_millis(400);
/// How long a key is held. The game looks only once a frame.
const HOLDS: Duration = Duration::from_millis(300);
const BETWEEN: Duration = Duration::from_millis(100);
/// How long the mouse rests on the spot before it clicks.
const RESTS: Duration = Duration::from_millis(500);
const CLICKS: Duration = Duration::from_millis(50);
/// One frame of a fast screen.
const FRAME: Duration = Duration::from_millis(16);
/// How much of a see-through window is left, out of 255. Without any the mouse goes
/// through it.
pub(super) const NOTHING: u8 = 0;
const ALMOST_NOTHING: u8 = 1;

/// There is only one mouse and one keyboard. Who changes a window of Roblox for a
/// while has this too.
pub type Hands = MutexGuard<'static, ()>;

pub fn hands() -> Hands {
    static HANDS: Mutex<()> = Mutex::new(());
    HANDS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Presses all of it in the client's window. False if something couldn't be pressed:
/// then the rest isn't either. Takes the focus for about a second and blocks as long.
pub fn visit(client: &Client, presses: &[Press], drawing: &Mutex<Drawing>) -> bool {
    let _hands = hands();
    let can_be_used = |window: &HWND| !hangs(*window) && is_through(*window);
    let Some(window) = client.front_window().filter(can_be_used) else {
        return false;
    };
    // Nobody wants to lose what they are just dragging or typing. But who holds
    // something all the time is not waited for.
    wait(|| !holds_a_button() && !holds_a_modifier());
    let clicks = presses.iter().any(|press| matches!(press, Press::Click(_)));
    let front = unsafe { GetForegroundWindow() };
    let mouse = mouse_at();

    let raised = Raised::up(client, window, clicks, drawing);
    let mut worked = raised.is_up && bring_to_front(window);
    if worked {
        raised.keep_back();
        sleep(SETTLES);
        worked = presses.iter().all(|press| match press {
            Press::Key(key) => press_key(window, *key),
            Press::Click(spot) => click(window, *spot),
        });
    }
    // If the person went to another window meanwhile, they stay there.
    let now = unsafe { GetForegroundWindow() };
    let is_ours = now == window || now.is_invalid();
    let is_untouched = presses.iter().rev().any(|press| {
        let Press::Click(spot) = press else {
            return false;
        };
        point_of(window, *spot).is_some_and(is_mouse_at)
    });
    let give_back = || {
        if let Some(mouse) = mouse.filter(|_| clicks && (is_ours || is_untouched)) {
            let _ = unsafe { SetCursorPos(mouse.x, mouse.y) };
        }
        if is_ours && front != window && unsafe { IsWindow(Some(front)) }.as_bool() {
            bring_to_front(front);
        }
    };
    // One that nobody sees can go afterwards. One that is seen would lie above the
    // front one for a moment otherwise, and one that gets maximized comes to the front.
    if raised.is_clear && !raised.was_maximized() {
        give_back();
        raised.down(client, drawing);
    } else {
        raised.down(client, drawing);
        give_back();
    }
    worked
}

/// A window that is shown and has the size for clicks for a while, so that a spot can
/// be picked on a picture of it.
pub struct Posed {
    /// An `HWND`, which couldn't go to another thread.
    window: isize,
    was: WINDOWPLACEMENT,
    /// Where it was if it wasn't maximized. See `put_area`.
    area: RECT,
    /// Where it is since it got the size.
    fitted: Option<RECT>,
}

impl Posed {
    /// Changes nothing yet.
    pub fn new(window: HWND, _: &Hands) -> Option<Posed> {
        Some(Posed {
            window: window.0 as isize,
            was: placement_of(window)?,
            area: sizes(window)?.0,
            fitted: None,
        })
    }

    pub fn window(&self) -> HWND {
        HWND(self.window as *mut _)
    }

    /// Gives it the size if it has another one. False if that isn't possible now.
    pub fn hold(&mut self, hands: &Hands) -> bool {
        let window = self.window();
        if !is_open(window) || hangs(window) {
            return false;
        }
        let Some((now, _)) = sizes(window) else {
            return false;
        };
        if let Some(fitted) = self.fitted {
            if size_of_area(fitted) == size_of_area(now) {
                return true;
            }
            // The person gave it another size. That is its own one from now on.
            if let Some(new) = Posed::new(window, hands) {
                *self = new;
            }
        }
        let size = (i32::from(INSIDE.0), i32::from(INSIDE.1));
        // Not while the person may be dragging it.
        let is_fitted = !holds_a_button() && come_up(window, true) && fit(window, size);
        self.fitted = sizes(window).map(|(now, _)| now).filter(|_| is_fitted);
        is_fitted
    }

    /// Gives it its size back, whether it is still shown or not.
    pub fn release(self, _: &Hands) {
        let window = self.window();
        let Some(fitted) = self.fitted else {
            return;
        };
        if !is_visible(window) {
            put_placement(window, self.was, SW_HIDE);
        } else if !is_open(window) {
            put_placement(window, self.was, SW_SHOWMINNOACTIVE);
        } else if is_maximized(&self.was) {
            let front = unsafe { GetForegroundWindow() };
            put_placement(window, self.was, SW_SHOWMAXIMIZED);
            // That may bring it to the front.
            if is_through(window) && front != window && is_front(window) {
                bring_to_front(front);
            }
        } else if let Some((now, _)) = sizes(window)
            && size_of_area(now) == size_of_area(fitted)
        {
            // Where the person moved it, it stays.
            let mut area = self.area;
            if (now.left, now.top) != (fitted.left, fitted.top) {
                area.right += now.left - area.left;
                area.bottom += now.top - area.top;
                (area.left, area.top) = (now.left, now.top);
            }
            put_area(window, area);
        }
    }
}

fn size_of_area(area: RECT) -> (i32, i32) {
    (area.right - area.left, area.bottom - area.top)
}

/// A window that is up for a moment, and how it was before.
struct Raised {
    window: HWND,
    is_up: bool,
    /// Nobody saw it before, so nobody does now.
    is_clear: bool,
    /// It has another size than before.
    is_fitted: bool,
    was_hidden: bool,
    was_minimized: bool,
    style: isize,
    placement: Option<WINDOWPLACEMENT>,
    area: Option<RECT>,
    /// The next one above it.
    above: Option<HWND>,
}

impl Raised {
    /// Neither hidden nor minimized afterwards, and for clicks with the size for
    /// that. `down` has to follow, also if it isn't up.
    fn up(client: &Client, window: HWND, clicks: bool, drawing: &Mutex<Drawing>) -> Raised {
        // SAFETY: a window that is gone only gives errors, here and in the rest of
        // this file. What gets a pointer is done with it when it returns.
        let mut raised = unsafe {
            Raised {
                window,
                is_up: false,
                is_clear: !is_seen(window),
                is_fitted: clicks,
                was_hidden: is_hidden_by_us(window),
                was_minimized: IsIconic(window).as_bool(),
                style: GetWindowLongPtrW(window, GWL_EXSTYLE),
                placement: placement_of(window),
                area: sizes(window).map(|(area, _)| area),
                above: GetWindow(window, GW_HWNDPREV).ok(),
            }
        };
        // Or it would come back white, or be hidden again halfway.
        locked(drawing).leave(window);
        if raised.was_hidden {
            client.full_power();
        }
        if raised.is_clear {
            let left = if clicks { ALMOST_NOTHING } else { NOTHING };
            clear(window, left);
        }
        let size = if raised.was_hidden || raised.was_minimized {
            other_size(window)
        } else {
            (INSIDE.0.into(), INSIDE.1.into())
        };
        raised.is_up = come_up(window, clicks) && (!clicks || fit(window, size));
        raised
    }

    fn was_maximized(&self) -> bool {
        !self.was_hidden && !self.was_minimized && self.placement.as_ref().is_some_and(is_maximized)
    }

    /// Below all others, where it still gets the keys. The mouse needs it above.
    fn keep_back(&self) {
        if self.is_clear && !self.is_fitted {
            place(self.window, Some(HWND_BOTTOM), SWP_NOMOVE | SWP_NOSIZE);
        }
    }

    fn down(self, client: &Client, drawing: &Mutex<Drawing>) {
        let window = self.window;
        let drawn = height_of(window);
        if self.was_hidden {
            client.hide();
            wait(|| !is_visible(window));
            self.put_place(SW_HIDE);
        } else if self.was_minimized {
            self.put_place(SW_SHOWMINNOACTIVE);
            wait(|| unsafe { IsIconic(window) }.as_bool());
        } else {
            if self.is_fitted {
                if self.was_maximized() {
                    self.put_place(SW_SHOWMAXIMIZED);
                    // Or it would come to the front after everything else.
                    is_through(window);
                } else if let Some(area) = self.area {
                    put_area(window, area);
                }
            }
            if self.above.is_some() {
                place(window, self.above, SWP_NOMOVE | SWP_NOSIZE);
            }
        }
        if self.is_clear {
            solid(window, self.style);
        }
        locked(drawing).take_back(window, drawn);
    }

    fn put_place(&self, how: SHOW_WINDOW_CMD) {
        if let Some(placement) = self.placement {
            put_placement(self.window, placement, how);
        }
    }
}

pub(super) fn put_placement(window: HWND, mut placement: WINDOWPLACEMENT, how: SHOW_WINDOW_CMD) {
    placement.flags |= WPF_ASYNCWINDOWPLACEMENT;
    placement.showCmd = how.0 as u32;
    let _ = unsafe { SetWindowPlacement(window, &placement) };
}

fn is_maximized(placement: &WINDOWPLACEMENT) -> bool {
    placement.showCmd == SW_SHOWMAXIMIZED.0 as u32
}

/// For a window that is open. The placement of one that is snapped to a side of the
/// screen only knows where it was before that.
fn put_area(window: HWND, area: RECT) {
    let (width, height) = size_of_area(area);
    let how = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    let _ = unsafe { SetWindowPos(window, None, area.left, area.top, width, height, how) };
}

pub(super) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Polls until it is so. False if it takes too long.
pub(super) fn wait(is_so: impl Fn() -> bool) -> bool {
    wait_for(WITHIN, is_so)
}

fn wait_for(most: Duration, is_so: impl Fn() -> bool) -> bool {
    let began = Instant::now();
    while !is_so() {
        if began.elapsed() > most {
            return false;
        }
        sleep(Duration::from_millis(10));
    }
    true
}

pub(super) fn hangs(window: HWND) -> bool {
    unsafe { IsHungAppWindow(window) }.as_bool()
}

fn is_any_down(keys: &[VIRTUAL_KEY]) -> bool {
    let is_down = |key: &VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.0.into()) } < 0;
    keys.iter().any(is_down)
}

fn holds_a_button() -> bool {
    is_any_down(&[VK_LBUTTON, VK_RBUTTON, VK_MBUTTON])
}

fn holds_a_modifier() -> bool {
    is_any_down(&[VK_SHIFT, VK_CONTROL]) || leads_out()
}

/// Whether the person holds a key that makes another one mean something to Windows,
/// like Alt and F4.
fn leads_out() -> bool {
    is_any_down(&[VK_MENU, VK_LWIN, VK_RWIN])
}

fn mouse_at() -> Option<POINT> {
    let mut mouse = POINT::default();
    unsafe { GetCursorPos(&mut mouse) }.is_ok().then_some(mouse)
}

fn is_mouse_at(point: POINT) -> bool {
    let is_near = |at: POINT| (at.x - point.x).abs() <= 1 && (at.y - point.y).abs() <= 1;
    mouse_at().is_some_and(is_near)
}

pub(super) fn placement_of(window: HWND) -> Option<WINDOWPLACEMENT> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe { GetWindowPlacement(window, &mut placement) }
        .is_ok()
        .then_some(placement)
}

/// Whether some of it can be seen: not if it is hidden or minimized, or if others lie
/// above all of it.
fn is_seen(window: HWND) -> bool {
    const POINTS: i32 = 12;
    if !is_open(window) {
        return false;
    }
    let Some((area, _)) = sizes(window) else {
        return false;
    };
    // Never on the edge, where the frame can't be seen.
    let part = |from: i32, to: i32, at: i32| from + (to - from) * (2 * at + 1) / (2 * POINTS);
    (0..POINTS * POINTS).any(|at| {
        is_at(
            window,
            POINT {
                x: part(area.left, area.right, at % POINTS),
                y: part(area.top, area.bottom, at / POINTS),
            },
        )
    })
}

/// Whether nothing else is above it there.
fn is_at(window: HWND, point: POINT) -> bool {
    unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) == window }
}

pub(crate) fn is_open(window: HWND) -> bool {
    is_visible(window) && !unsafe { IsIconic(window) }.as_bool()
}

/// Makes it see-through, and lets it come and go without an animation, which would be
/// seen all the same.
pub(super) fn clear(window: HWND, left: u8) {
    set_animated(window, false);
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) | WS_EX_LAYERED.0 as isize;
        SetWindowLongPtrW(window, GWL_EXSTYLE, style);
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), left, LWA_ALPHA);
    }
}

pub(super) fn solid(window: HWND, style: isize) {
    unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, style) };
    set_animated(window, true);
}

/// Undoes `clear` if a launcher ended before it could. A window of Roblox itself is
/// never see-through.
pub(crate) fn solid_if_left(window: HWND) {
    let (mut left, mut how) = (u8::MAX, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
    unsafe {
        let known = GetLayeredWindowAttributes(window, None, Some(&mut left), Some(&mut how));
        if known.is_ok() && how.contains(LWA_ALPHA) && left <= ALMOST_NOTHING {
            let ours = WS_EX_LAYERED | WS_EX_TOOLWINDOW;
            let style = GetWindowLongPtrW(window, GWL_EXSTYLE) & !(ours.0 as isize);
            solid(window, style);
        }
    }
}

fn set_animated(window: HWND, on: bool) {
    let off = BOOL::from(!on);
    // Without it the window is only seen for a moment.
    let _ = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&raw const off).cast(),
            size_of_val(&off) as u32,
        )
    };
}

/// Neither hidden nor minimized afterwards, and with `normal` not maximized.
fn come_up(window: HWND, normal: bool) -> bool {
    let is_done = || is_open(window) && !(normal && unsafe { IsZoomed(window) }.as_bool());
    // One that was maximized before it was minimized needs it twice.
    for _ in 0..2 {
        if is_done() {
            return true;
        }
        if !is_visible(window) {
            let _ = unsafe { ShowWindowAsync(window, SW_SHOWMINNOACTIVE) };
        }
        let _ = unsafe { ShowWindowAsync(window, SW_RESTORE) };
        if !wait(|| is_open(window)) || !is_through(window) {
            return false;
        }
        wait_for(SETTLES, is_done);
    }
    is_done()
}

/// Waits until the window has done what it is just doing. One that comes up doesn't
/// count as minimized anymore a moment before it has its place and size back. False
/// if it hangs.
fn is_through(window: HWND) -> bool {
    let most = WITHIN.as_millis() as u32;
    // A message that means nothing. It is only answered in between.
    let answered = unsafe {
        SendMessageTimeoutW(
            window,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            most,
            None,
        )
    };
    answered.0 != 0
}

/// The window with its frame, and the width and height inside of it.
fn sizes(window: HWND) -> Option<(RECT, (i32, i32))> {
    let (mut outside, mut inside) = (RECT::default(), RECT::default());
    unsafe {
        GetWindowRect(window, &mut outside).ok()?;
        GetClientRect(window, &mut inside).ok()?;
    }
    Some((outside, (inside.right, inside.bottom)))
}

pub(super) fn height_of(window: HWND) -> i32 {
    sizes(window).map_or(0, |(outside, _)| outside.bottom - outside.top)
}

/// The size for clicks. If it has just that one, it is one pixel higher: Roblox only
/// draws again after it was minimized once it gets another one.
fn other_size(window: HWND) -> (i32, i32) {
    let (width, height) = (i32::from(INSIDE.0), i32::from(INSIDE.1));
    match sizes(window) {
        Some((_, inside)) if inside == (width, height) => (width, height + 1),
        _ => (width, height),
    }
}

/// Makes it this large inside, with all of it on its screen. A window that insists on
/// another size is fine too, because it does so every time.
fn fit(window: HWND, size: (i32, i32)) -> bool {
    for _ in 0..2 {
        let Some((outside, inside)) = sizes(window) else {
            return false;
        };
        let width = outside.right - outside.left - inside.0 + size.0;
        let height = outside.bottom - outside.top - inside.1 + size.1;
        let screen = screen_of(window).unwrap_or(outside);
        let x = place_in(outside.left, width, screen.left, screen.right);
        let y = place_in(outside.top, height, screen.top, screen.bottom);
        if inside == size && (x, y) == (outside.left, outside.top) {
            break;
        }
        let how = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        let _ = unsafe { SetWindowPos(window, None, x, y, width, height, how) };
        wait_for(SETTLES, || {
            sizes(window).is_some_and(|(outside, inside)| {
                inside == size && (outside.left, outside.top) == (x, y)
            })
        });
    }
    sizes(window).is_some_and(|(_, (width, height))| width > 0 && height > 0)
}

/// Where something this long has to begin to lie between both ends.
fn place_in(at: i32, length: i32, first: i32, last: i32) -> i32 {
    at.min(last - length).max(first)
}

/// Its screen without the taskbar.
fn screen_of(window: HWND) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let screen = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(screen, &mut info).as_bool()
    }
    .then_some(info.rcWork)
}

pub(super) fn place(window: HWND, after: Option<HWND>, how: SET_WINDOW_POS_FLAGS) {
    let how = how | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    let _ = unsafe { SetWindowPos(window, after, 0, 0, 0, 0, how) };
}

/// Windows lets only the program do this that had the last input. An empty move of the
/// mouse is enough for that.
fn bring_to_front(window: HWND) -> bool {
    let is_front = || is_front(window);
    for round in 0..3 {
        if is_front() {
            return true;
        }
        if round > 0 {
            mouse(MOUSEEVENTF_MOVE, 0, 0);
        }
        let _ = unsafe { SetForegroundWindow(window) };
        if wait_for(HOLDS, is_front) {
            return true;
        }
    }
    false
}

fn is_front(window: HWND) -> bool {
    unsafe { GetForegroundWindow() == window }
}

/// False if Windows doesn't take it, for example while the PC is locked.
fn send(kind: INPUT) -> bool {
    // SAFETY: the input is a whole one of the given size.
    unsafe { SendInput(&[kind], size_of::<INPUT>() as i32) == 1 }
}

fn mouse(how: MOUSE_EVENT_FLAGS, x: i32, y: i32) -> bool {
    send(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: x,
                dy: y,
                dwFlags: how,
                ..Default::default()
            },
        },
    })
}

fn key(code: VIRTUAL_KEY, up: bool) -> bool {
    let mut how = KEYBD_EVENT_FLAGS(0);
    if up {
        how |= KEYEVENTF_KEYUP;
    }
    if [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN].contains(&code) {
        how |= KEYEVENTF_EXTENDEDKEY;
    }
    send(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: code,
                wScan: unsafe { MapVirtualKeyW(code.0.into(), MAPVK_VK_TO_VSC) } as u16,
                dwFlags: how,
                ..Default::default()
            },
        },
    })
}

/// What is pressed one after another.
fn codes(key: Key) -> Vec<VIRTUAL_KEY> {
    let one = match key {
        Key::Letter(one) | Key::Digit(one) => VIRTUAL_KEY(one.to_ascii_uppercase() as u16),
        Key::F(number) => VIRTUAL_KEY(VK_F1.0 + u16::from(number) - 1),
        Key::Left => VK_LEFT,
        Key::Right => VK_RIGHT,
        Key::Up => VK_UP,
        Key::Down => VK_DOWN,
        Key::LeftThenRight => return vec![VK_LEFT, VK_RIGHT],
        Key::Space => VK_SPACE,
        Key::Enter => VK_RETURN,
        Key::Tab => VK_TAB,
        Key::Shift => VK_SHIFT,
        Key::Ctrl => VK_CONTROL,
    };
    vec![one]
}

fn press_key(window: HWND, wanted: Key) -> bool {
    // This one does nothing. It is the one that gets lost if the game doesn't listen
    // yet.
    hold(window, VK_F13, BETWEEN)
        && codes(wanted)
            .into_iter()
            .all(|code| hold(window, code, HOLDS))
}

/// Not if another window is in front.
fn hold(window: HWND, code: VIRTUAL_KEY, how_long: Duration) -> bool {
    wait(|| !leads_out());
    if leads_out() || !is_front(window) || hangs(window) || !key(code, false) {
        return false;
    }
    sleep(how_long);
    // In any case, or it would stay pressed. Windows may refuse it for a moment.
    let is_up = wait(|| key(code, true));
    sleep(BETWEEN);
    is_up
}

/// All screens together.
#[derive(Clone, Copy)]
struct Screens {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

impl Screens {
    fn now() -> Screens {
        unsafe {
            Screens {
                left: GetSystemMetrics(SM_XVIRTUALSCREEN),
                top: GetSystemMetrics(SM_YVIRTUALSCREEN),
                width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
                height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
            }
        }
    }

    /// What Windows calls this pixel when the mouse is sent there: it goes from 0 to
    /// 65535 over all of them.
    fn units(self, point: POINT) -> (i32, i32) {
        let unit = |at: i32, size: i32| {
            (f64::from(at) * 65535. / f64::from((size - 1).max(1))).round() as i32
        };
        (
            unit(point.x - self.left, self.width),
            unit(point.y - self.top, self.height),
        )
    }
}

fn move_to(point: POINT) -> bool {
    let (x, y) = Screens::now().units(point);
    let how = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    mouse(how, x, y)
}

/// The same place in a window that has another size.
fn scaled(at: u16, of: u16, size: i32) -> i32 {
    // From the middle of one pixel to the one that is there.
    (2 * i32::from(at) + 1) * size / (2 * i32::from(of))
}

/// The pixel of the screen.
fn point_of(window: HWND, spot: Spot) -> Option<POINT> {
    let (_, (width, height)) = sizes(window)?;
    let mut point = POINT {
        x: scaled(spot.x, INSIDE.0, width),
        y: scaled(spot.y, INSIDE.1, height),
    };
    unsafe { ClientToScreen(window, &mut point) }
        .as_bool()
        .then_some(point)
}

fn click(window: HWND, spot: Spot) -> bool {
    let Some(point) = point_of(window, spot) else {
        return false;
    };
    // Roblox only believes that the mouse is there if it also moves.
    for across in [0, 1, 0] {
        let beside = POINT {
            x: point.x + across,
            ..point
        };
        if !move_to(beside) {
            return false;
        }
        sleep(FRAME);
    }
    sleep(RESTS);
    // Somebody may be moving it.
    let is_there = (0..5).any(|_| {
        move_to(point);
        sleep(FRAME);
        is_mouse_at(point)
    });
    if !is_there || !is_front(window) || !is_at(window, point) || hangs(window) {
        return false;
    }
    // Windows swaps the buttons only afterwards.
    let (down, up) = match unsafe { GetSystemMetrics(SM_SWAPBUTTON) } {
        0 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        _ => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
    };
    if !mouse(down, 0, 0) {
        return false;
    }
    sleep(CLICKS);
    let is_up = wait(|| mouse(up, 0, 0));
    sleep(BETWEEN);
    is_up
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::quiet::tests::{
        HIDDEN, Helper, SETTLED, SHOWN, State, is_limited, slowed, soon,
    };
    use crate::platform::quiet::{is_hidden_by_us, tests::INPUTS_OF_CLICKS};

    const ON_THE_TASKBAR: State = State {
        visible: true,
        minimized: true,
        maximized: false,
    };

    fn style(window: HWND) -> isize {
        unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) }
    }

    fn is_clear(window: HWND) -> bool {
        style(window) & WS_EX_LAYERED.0 as isize != 0
    }

    fn area(window: HWND) -> RECT {
        sizes(window).unwrap().0
    }

    fn inside(window: HWND) -> (i32, i32) {
        sizes(window).unwrap().1
    }

    #[test]
    fn a_hidden_window_comes_up_unseen_and_is_hidden_as_before() {
        let helper = Helper::start("normal");
        let (client, window) = (helper.client(), helper.main_window());
        let drawing = Mutex::default();
        soon(|| helper.main(), SHOWN);
        let (before, looks) = (area(window), style(window));
        for clicks in [false, true] {
            client.hide();
            client.limit_ram(Some(50 * 1024 * 1024));
            soon(|| helper.main(), HIDDEN);

            let raised = Raised::up(&client, window, clicks, &drawing);

            assert!(raised.is_up && raised.is_clear);
            assert_eq!(helper.main(), SHOWN);
            assert!(is_clear(window));
            assert_eq!(slowed(&client), (false, false));
            assert!(!is_limited(&client));
            if clicks {
                assert_eq!(inside(window), (800, 630));
            } else {
                // One pixel, or Vulkan stays white.
                assert_eq!((area(window).bottom - before.bottom).abs(), 1);
            }
            // Nobody else touches it meanwhile.
            locked(&drawing).keep(&[helper.pid()]);

            raised.down(&client, &drawing);

            soon(|| helper.main(), HIDDEN);
            assert!(is_hidden_by_us(window));
            assert_eq!(style(window), looks);
            assert_eq!(slowed(&client), (true, true));
            locked(&drawing).keep(&[helper.pid()]);
            client.bring_back();
            soon(|| helper.main(), SHOWN);
            // It has its place back a moment after it isn't minimized anymore.
            let place = |area: RECT| (area.left, area.top, area.right);
            soon(|| place(area(window)), (0, 0, before.right));
            let after = area(window);
            assert!((after.bottom - before.bottom).abs() <= 1);
        }
    }

    #[test]
    fn a_shown_window_never_gets_see_through() {
        let helper = Helper::start("on top");
        let (client, window) = (helper.client(), helper.main_window());
        let drawing = Mutex::default();
        soon(|| helper.main(), SHOWN);
        soon(|| is_seen(window), true);
        let (before, looks) = (area(window), style(window));

        let raised = Raised::up(&client, window, true, &drawing);
        assert!(raised.is_up && !raised.is_clear && !is_clear(window));
        assert_eq!(inside(window), (800, 630));
        raised.down(&client, &drawing);
        soon(|| area(window), before);
        assert_eq!((helper.main(), style(window)), (SHOWN, looks));

        // Keys don't need another size.
        let raised = Raised::up(&client, window, false, &drawing);
        assert_eq!((area(window), is_clear(window)), (before, false));
        raised.down(&client, &drawing);
        sleep(SETTLED);
        assert_eq!((area(window), helper.main()), (before, SHOWN));
    }

    #[test]
    fn a_minimized_window_goes_back_to_the_taskbar() {
        let helper = Helper::start("normal");
        let (client, window) = (helper.client(), helper.main_window());
        let drawing = Mutex::default();
        client.put_back();
        soon(|| helper.main(), ON_THE_TASKBAR);

        let raised = Raised::up(&client, window, true, &drawing);
        assert!(raised.is_up && is_clear(window));
        raised.down(&client, &drawing);

        soon(|| helper.main(), ON_THE_TASKBAR);
        assert!(!is_clear(window));
        assert_eq!(slowed(&client), (false, false));
    }

    #[test]
    fn a_maximized_window_is_maximized_again() {
        let helper = Helper::start("maximized");
        let (client, window) = (helper.client(), helper.main_window());
        let drawing = Mutex::default();
        soon(|| helper.main().maximized, true);

        let raised = Raised::up(&client, window, true, &drawing);
        assert!(raised.is_up);
        assert_eq!(
            (helper.main().maximized, inside(window)),
            (false, (800, 630))
        );
        raised.down(&client, &drawing);

        soon(|| helper.main().maximized, true);
    }

    fn put(window: HWND, [left, top, width, height]: [i32; 4]) {
        let right = left + width;
        let bottom = top + height;
        let area = RECT {
            left,
            top,
            right,
            bottom,
        };
        put_area(window, area);
        soon(|| sizes(window).unwrap().0, area);
    }

    /// Not while whoever sits at this PC holds a mouse button.
    fn hold_soon(posed: &mut Posed, hands: &Hands) {
        let is_held = (0..200).any(|_| {
            sleep(BETWEEN / 4);
            posed.hold(hands)
        });
        assert!(is_held);
    }

    #[test]
    fn a_posed_window_gets_back_what_the_person_gave_it() {
        let helper = Helper::start("normal");
        let window = helper.main_window();
        soon(|| helper.main(), SHOWN);
        let before = area(window);
        let hands = hands();
        let held = || {
            let mut posed = Posed::new(window, &hands).unwrap();
            hold_soon(&mut posed, &hands);
            assert_eq!(inside(window), (800, 630));
            posed
        };

        held().release(&hands);
        soon(|| area(window), before);

        // Moved meanwhile, it stays there.
        let posed = held();
        let (width, height) = size_of_area(area(window));
        put(window, [40, 30, width, height]);
        posed.release(&hands);
        let moved = RECT {
            left: 40,
            top: 30,
            right: 40 + before.right - before.left,
            bottom: 30 + before.bottom - before.top,
        };
        soon(|| area(window), moved);

        // Another size is its own one from then on.
        let mut posed = held();
        put(window, [10, 20, 500, 400]);
        let own = area(window);
        hold_soon(&mut posed, &hands);
        assert_eq!(inside(window), (800, 630));
        posed.release(&hands);
        soon(|| area(window), own);
    }

    #[test]
    fn a_window_that_is_only_visited_has_no_picture() {
        let helper = Helper::start("normal");
        let (client, window) = (helper.client(), helper.main_window());
        let drawing = Mutex::default();
        client.hide();
        soon(|| helper.main(), HIDDEN);
        let camera = crate::platform::camera::Camera::default();
        let round = camera.round();
        let clients = [(7, helper.client())];
        std::thread::scope(|scope| {
            let hands = hands();
            let raised = Raised::up(&client, window, true, &drawing);
            assert!(client.shown_window().is_some());
            let picture = scope.spawn(|| camera.picture(round, &clients));
            sleep(SETTLED);
            raised.down(&client, &drawing);
            drop(hands);
            assert!(picture.join().unwrap().is_none());
        });
        assert_eq!(helper.main(), HIDDEN);
    }

    #[test]
    fn a_window_that_was_left_see_through_gets_solid_again() {
        let helper = Helper::start("normal");
        let window = helper.main_window();
        let looks = style(window);
        clear(window, NOTHING);
        assert!(is_clear(window));
        solid_if_left(window);
        assert_eq!(style(window), looks);
        // One that is see-through by itself stays so.
        clear(window, 200);
        solid_if_left(window);
        assert!(is_clear(window));
    }

    #[test]
    #[ignore = "takes the focus and the mouse"]
    fn keys_and_clicks_arrive_and_everything_is_back() {
        for hidden in [true, false] {
            let helper = Helper::start("focusable");
            let (client, window) = (helper.client(), helper.main_window());
            let drawing = Mutex::default();
            soon(|| helper.main(), SHOWN);
            if hidden {
                client.hide();
                soon(|| helper.main(), HIDDEN);
            }
            let (front, mouse) = (unsafe { GetForegroundWindow() }, mouse_at());
            let spot = Spot { x: 332, y: 279 };
            assert!(visit(&client, &[Press::Click(spot)], &drawing));
            assert_eq!(helper.input(), INPUTS_OF_CLICKS | 279 << 16 | 332);
            assert!(visit(&client, &[Press::Key(Key::LeftThenRight)], &drawing));
            let codes = [VK_F13, VK_LEFT, VK_RIGHT];
            let pressed = codes.iter().fold(0, |all, code| all << 8 | code.0 as isize);
            assert_eq!(helper.input(), pressed);
            assert_eq!(
                (unsafe { GetForegroundWindow() }, mouse_at()),
                (front, mouse)
            );
            soon(|| helper.main(), if hidden { HIDDEN } else { SHOWN });
            assert!(!is_clear(window));
        }
    }

    #[test]
    fn a_window_is_moved_onto_the_screen() {
        assert_eq!(place_in(100, 816, 0, 1920), 100);
        assert_eq!(place_in(1500, 816, 0, 1920), 1104);
        assert_eq!(place_in(-300, 816, 0, 1920), 0);
        // On the screen to the left.
        assert_eq!(place_in(-300, 816, -1920, 0), -816);
        // Larger than the screen: the title bar stays there.
        assert_eq!(place_in(50, 1300, 0, 1280), 0);
    }

    #[test]
    fn the_mouse_is_sent_to_the_right_pixel_on_every_screen() {
        // One to the left of the main one, and a bit higher.
        let screens = Screens {
            left: -2560,
            top: -200,
            width: 4480,
            height: 1440,
        };
        // As Windows does it.
        let pixel = |unit: i32, size: i32| (f64::from(unit) * f64::from(size - 1) / 65535.).round();
        for (x, y) in [(-2560, -200), (0, 0), (333, 279), (1919, 1239)] {
            let (across, down) = screens.units(POINT { x, y });
            assert_eq!(pixel(across, 4480) as i32 - 2560, x);
            assert_eq!(pixel(down, 1440) as i32 - 200, y);
        }
    }

    #[test]
    fn a_spot_is_the_same_one_in_another_size() {
        assert!((0..INSIDE.0).all(|x| scaled(x, INSIDE.0, 800) == i32::from(x)));
        assert_eq!(scaled(400, 800, 1600), 801);
        assert_eq!([scaled(0, 630, 631), scaled(629, 630, 631)], [0, 630]);
    }
}
