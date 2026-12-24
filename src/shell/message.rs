//! Messages of Windows that come when the app has no window to show them in.

use windows::Win32::UI::WindowsAndMessaging::{
    IDOK, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_OKCANCEL, MB_SETFOREGROUND,
    MB_TOPMOST, MESSAGEBOX_STYLE, MessageBoxW,
};
use windows::core::{PCWSTR, w};

/// Says where the app has gone. A message of the tray icon wouldn't do: many
/// people have those switched off in Windows. Blocks until it is read.
pub fn tell_of_tray() {
    ask(
        w!("Tandem Launcher is still running"),
        w!(
            "It goes on in the tray while Roblox windows are open or accounts get friends.\n\n\
             Its icon is next to the clock, maybe behind the small arrow. Click it to open the \
             window again, or right-click it and choose Quit."
        ),
        MB_OK | MB_ICONINFORMATION,
    );
}

/// Blocks until it is answered.
pub fn ask_to_quit() -> bool {
    ask(
        w!("Quit Tandem Launcher?"),
        w!("Roblox windows are open. New ones may close them after you quit."),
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
    // SAFETY: both texts are static, and the box needs no window.
    unsafe { MessageBoxW(None, text, title, style) == IDOK }
}
