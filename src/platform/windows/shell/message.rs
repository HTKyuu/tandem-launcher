//! Messages of Windows that come when the app has no window to show them in.

use windows::Win32::UI::WindowsAndMessaging::{
    IDOK, MB_DEFBUTTON2, MB_ICONWARNING, MB_OK, MB_OKCANCEL, MB_SETFOREGROUND, MB_TOPMOST,
    MESSAGEBOX_STYLE, MessageBoxW,
};
use windows::core::{PCWSTR, w};

use super::wide;

/// With the number of accounts that run. Blocks until it is answered.
pub fn ask_to_quit(running: usize) -> bool {
    let text = match running {
        1 => "The Roblox window of 1 account closes too.".to_owned(),
        _ => format!("The Roblox windows of {running} accounts close too."),
    };
    ask(
        w!("Quit Tandem Launcher?"),
        PCWSTR(wide(&text).as_ptr()),
        MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONWARNING,
    )
}

/// The window can't be opened, so there is nothing else to show it in.
pub fn could_not_start() {
    ask(
        w!("Tandem Launcher"),
        w!(
            "The window couldn't be opened. Update the driver of your graphics card, then try again."
        ),
        MB_OK | MB_ICONWARNING,
    );
}

/// On top of everything, because it comes only once. True for OK.
fn ask(title: PCWSTR, text: PCWSTR, style: MESSAGEBOX_STYLE) -> bool {
    let style = style | MB_SETFOREGROUND | MB_TOPMOST;
    // SAFETY: both texts outlive the call, and the box needs no window.
    unsafe { MessageBoxW(None, text, title, style) == IDOK }
}
