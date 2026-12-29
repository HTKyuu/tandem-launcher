//! Messages of macOS that come when the app has no window to show them in. They work
//! on every thread, and before the app has started.

use objc2_core_foundation::{CFString, CFUserNotification};

const CAUTION: usize = 2;
const DEFAULT_BUTTON: usize = 0;
/// The lowest two bits say which button it was.
const BUTTONS: usize = 3;

/// With the number of accounts that run. Blocks until it is answered.
pub fn ask_to_quit(running: usize) -> bool {
    let text = match running {
        1 => "The Roblox window of 1 account closes too.".to_owned(),
        _ => format!("The Roblox windows of {running} accounts close too."),
    };
    ask("Quit Tandem Launcher?", &text, "Quit", Some("Cancel"))
}

/// The window can't be opened, so there is nothing else to show it in.
pub fn could_not_start() {
    ask(
        "Tandem Launcher",
        "The window couldn't be opened. Restart your Mac, then try again.",
        "OK",
        None,
    );
}

/// True for the first button.
fn ask(title: &str, text: &str, yes: &str, no: Option<&str>) -> bool {
    let mut response = 0;
    // SAFETY: all texts outlive the call.
    let failed = unsafe {
        CFUserNotification::display_alert(
            0.,
            CAUTION,
            None,
            None,
            None,
            Some(&CFString::from_str(title)),
            Some(&CFString::from_str(text)),
            Some(&CFString::from_str(yes)),
            no.map(CFString::from_str).as_deref(),
            None,
            &mut response,
        )
    };
    failed == 0 && response & BUTTONS == DEFAULT_BUTTON
}
