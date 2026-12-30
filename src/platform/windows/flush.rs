//! Gives back what Direct3D keeps of a hidden client.
//!
//! It only lets go of old pictures when the window draws. A hidden one never does, so
//! after every teleport about 330 MB of the last place stay reserved. If a client has a
//! lot more than before, its window comes up see-through for a second. Clients that draw
//! with Vulkan don't need that, and never get to so much.

use std::collections::HashMap;
use std::sync::Mutex;
use std::thread::sleep;
use std::time::Duration;

use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, HWND_BOTTOM, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SetWindowLongPtrW, ShowWindowAsync, WS_EX_TOOLWINDOW,
};

use super::visit;
use super::visit::{clear, hands, hangs, height_of, locked, place, placement_of, wait};
use crate::platform::drawing::Drawing;
use crate::platform::processes::{ROBLOX, list};
use crate::platform::quiet::{Client, is_hidden_by_us, is_visible};

const MB: u64 = 1024 * 1024;
/// What a client in a game reserves at most as long as nothing is left over.
const USUAL: u64 = 1600 * MB;
/// About one teleport.
const TOO_MUCH: u64 = 300 * MB;
/// Measured: after 0.3 seconds most was still there, after one it was gone.
const DRAWS: Duration = Duration::from_secs(1);

/// What a client had left after its last flush. None until that is known: it takes a
/// moment until everything is gone.
type Left = Option<u64>;

/// Does nothing unless the client is hidden and has a lot more than after the last time.
/// Never takes the focus. Blocks for about a second.
pub fn flush(client: &Client, drawing: &Mutex<Drawing>) {
    static LEFT: Mutex<Option<HashMap<u32, Left>>> = Mutex::new(None);
    let Some(reserved) = client.reserved() else {
        return;
    };
    let mut known = locked(&LEFT);
    let known = known.get_or_insert_default();
    let left = known.entry(client.pid()).or_insert(Some(USUAL));
    if !is_too_much(left, reserved) {
        return;
    }
    // Windows uses the ids of ended ones again.
    if let Some(open) = list(ROBLOX) {
        known.retain(|pid, _| open.contains(pid));
    }
    draw_unseen(client, drawing);
}

fn is_too_much(left: &mut Left, reserved: u64) -> bool {
    match left {
        // Whatever is still there now belongs to the game.
        None => *left = Some(reserved.max(USUAL)),
        Some(before) if reserved >= *before + TOO_MUCH => {
            *left = None;
            return true;
        }
        Some(_) => {}
    }
    false
}

fn draw_unseen(client: &Client, drawing: &Mutex<Drawing>) {
    let _hands = hands();
    let Some(window) = client.front_window() else {
        return;
    };
    if !is_hidden_by_us(window) || hangs(window) {
        return;
    }
    // SAFETY: a window that is gone only gives errors, here and below.
    let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
    let placement = placement_of(window);
    locked(drawing).leave(window);
    clear(window, visit::NOTHING);
    // Or it would be on the taskbar meanwhile.
    unsafe {
        let now = GetWindowLongPtrW(window, GWL_EXSTYLE);
        SetWindowLongPtrW(window, GWL_EXSTYLE, now | WS_EX_TOOLWINDOW.0 as isize);
        let _ = ShowWindowAsync(window, SW_SHOWNOACTIVATE);
    }
    // Never above a game in full screen.
    place(window, Some(HWND_BOTTOM), SWP_NOMOVE | SWP_NOSIZE);
    if wait(|| visit::is_open(window)) {
        sleep(DRAWS);
    }
    let drawn = height_of(window);
    client.hide();
    wait(|| !is_visible(window));
    if let Some(placement) = placement {
        visit::put_placement(window, placement, SW_HIDE);
    }
    visit::solid(window, style);
    locked(drawing).take_back(window, drawn);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::quiet::tests::{HIDDEN, Helper, SHOWN, soon};
    use std::thread;
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    #[test]
    fn only_a_client_that_has_grown_a_lot_is_flushed() {
        let mut left = Some(USUAL);
        assert!(!is_too_much(&mut left, USUAL + TOO_MUCH - 1));
        assert!(is_too_much(&mut left, 2300 * MB));
        // What it has a minute later is what it needs, also if nothing went away.
        assert!(!is_too_much(&mut left, 2200 * MB));
        assert!(!is_too_much(&mut left, 2499 * MB));
        assert!(is_too_much(&mut left, 2500 * MB));
        assert!(!is_too_much(&mut left, 900 * MB));
        assert!(!is_too_much(&mut left, 1800 * MB));
        assert!(is_too_much(&mut left, 1900 * MB));
    }

    #[test]
    fn a_hidden_window_draws_for_a_second_without_the_focus() {
        let helper = Helper::start("normal");
        let (client, window) = (helper.client(), helper.main_window());
        soon(|| helper.main(), SHOWN);
        client.hide();
        soon(|| helper.main(), HIDDEN);
        let style = || unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        let before = style();
        let drawing = Mutex::default();

        thread::scope(|scope| {
            let flushing = scope.spawn(|| draw_unseen(&helper.client(), &drawing));
            soon(|| helper.main(), SHOWN);
            assert_ne!(style() & WS_EX_TOOLWINDOW.0 as isize, 0);
            assert_ne!(unsafe { GetForegroundWindow() }, window);
            flushing.join().unwrap();
        });

        soon(|| helper.main(), HIDDEN);
        assert_eq!(style(), before);
    }

    #[test]
    fn a_shown_window_is_left_alone() {
        let helper = Helper::start("normal");
        soon(|| helper.main(), SHOWN);
        draw_unseen(&helper.client(), &Mutex::default());
        assert_eq!(helper.main(), SHOWN);
    }
}
