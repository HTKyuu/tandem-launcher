//! The icon in the tray, a second start of the app and the end of Windows. All
//! three come as messages to one window that nobody sees, on a thread of its own.
//!
//! The names are those that versions before 0.7 used, so an old one that is still
//! running and a new one also find each other.

use std::cell::RefCell;
use std::sync::mpsc;
use std::time::Duration;
use std::{ptr, thread};

use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, GetSystemMetrics,
    GetWindowThreadProcessId, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, MF_STRING, MSG,
    PostMessageW, RegisterClassExW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SMTO_NORMAL,
    SendMessageTimeoutW, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_COPYDATA, WM_ENDSESSION,
    WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::wide;

/// What the window sends to itself.
const FROM_TRAY: u32 = WM_APP + 1;
/// What the data of a second start is marked with: its folder and its arguments,
/// with zeros between them.
const SECOND_START: usize = 1543;
const TRAY_ICON: u32 = 1;
const OPEN: usize = 1;
const QUIT: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Show the window: a click in the tray or a second start.
    Open,
    Quit,
    /// Windows shuts down, and the app is ended as soon as this returns.
    End,
}

/// Held as long as the app runs, so that it is the only one.
pub struct Only {
    identifier: String,
    _mutex: HANDLE,
}

/// None if the app runs already. Then that one opens its window.
pub fn only_once(identifier: &str) -> Option<Only> {
    let name = wide(&format!("{identifier}-sim"));
    // SAFETY: the name ends with a zero and outlives the call.
    let mutex = unsafe { CreateMutexW(None, true, PCWSTR(name.as_ptr())) };
    // SAFETY: nothing was called in between.
    let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if exists {
        call_first(identifier);
        return None;
    }
    // Without a mutex the app runs all the same, only not so sure to be alone.
    Some(Only {
        identifier: identifier.into(),
        _mutex: mutex.unwrap_or_default(),
    })
}

fn call_first(identifier: &str) {
    let class = wide(&format!("{identifier}-sic"));
    let title = wide(&format!("{identifier}-siw"));
    let found = (0..40).find_map(|_| {
        // SAFETY: both names end with a zero and outlive the call.
        let window = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR(title.as_ptr())) };
        // It may have started only just now.
        window
            .inspect_err(|_| thread::sleep(Duration::from_millis(25)))
            .ok()
    });
    let Some(window) = found else {
        return;
    };
    let data = b"\0tandem-launcher";
    let data = COPYDATASTRUCT {
        dwData: SECOND_START,
        cbData: data.len() as u32,
        lpData: data.as_ptr().cast_mut().cast(),
    };
    // SAFETY: `data` outlives the call, which returns only when it was read.
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        // Only the program somebody just started may bring a window to the front.
        let _ = AllowSetForegroundWindow(process);
        SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM((&raw const data) as isize),
            SMTO_NORMAL,
            10_000,
            None,
        );
    }
}

struct Desk {
    calls: Box<dyn Fn(Call)>,
    icon: HICON,
    with_tray: bool,
    /// Explorer sends it when it was started again. Then the icon is gone.
    taskbar_created: u32,
}

thread_local! {
    static DESK: RefCell<Option<Desk>> = const { RefCell::new(None) };
}

/// Removes the icon when it is dropped. Otherwise it stays until the mouse is
/// over it.
pub struct Tray(isize);

impl Drop for Tray {
    fn drop(&mut self) {
        let window = HWND(ptr::with_exposed_provenance_mut(self.0 as usize));
        let data = icon_data(window);
        // SAFETY: `data` outlives the call.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }
}

impl Only {
    /// From now on `calls` hears of everything, on another thread.
    pub fn listen(&self, with_tray: bool, calls: impl Fn(Call) + Send + 'static) -> Option<Tray> {
        let class = wide(&format!("{}-sic", self.identifier));
        let title = wide(&format!("{}-siw", self.identifier));
        let (sender, window) = mpsc::channel();
        let listen = move || {
            // SAFETY: the text is static.
            let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
            DESK.set(Some(Desk {
                calls: Box::new(calls),
                icon: small_icon(),
                with_tray,
                taskbar_created,
            }));
            let window = create(&class, &title);
            if with_tray && let Some(window) = window {
                add_icon(window);
            }
            let _ = sender.send(window.map(|window| window.0.expose_provenance() as isize));
            let mut message = MSG::default();
            // SAFETY: `message` outlives the calls.
            unsafe {
                while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                    DispatchMessageW(&message);
                }
            }
        };
        thread::Builder::new()
            .name("desk".into())
            .spawn(listen)
            .ok()?;
        window.recv().ok()?.map(Tray)
    }
}

fn create(class: &[u16], title: &[u16]) -> Option<HWND> {
    // SAFETY: the names end with a zero and outlive the calls.
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        let description = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(on_message),
            hInstance: module.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&description);
        // Not one only for messages: those don't hear of the taskbar and of the
        // end of Windows.
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            None,
        )
        .ok()
    }
}

/// The icon in assets/app.rc.
fn small_icon() -> HICON {
    // SAFETY: the number stands for a name, and the icon lives as long as the app.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return HICON::default();
        };
        let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        LoadImageW(
            Some(module.into()),
            PCWSTR(ptr::without_provenance(1)),
            IMAGE_ICON,
            width,
            height,
            LR_DEFAULTCOLOR,
        )
        .map(|icon| HICON(icon.0))
        .unwrap_or_default()
    }
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: TRAY_ICON,
        ..Default::default()
    }
}

fn add_icon(window: HWND) {
    let mut data = icon_data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = FROM_TRAY;
    data.hIcon = DESK.with_borrow(|desk| desk.as_ref().map(|desk| desk.icon).unwrap_or_default());
    for (to, from) in data.szTip.iter_mut().zip(wide("Tandem Launcher")) {
        *to = from;
    }
    // SAFETY: `data` outlives the call.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &data);
    }
}

fn call(call: Call) {
    DESK.with_borrow(|desk| {
        if let Some(desk) = desk {
            (desk.calls)(call);
        }
    });
}

unsafe extern "system" fn on_message(
    window: HWND,
    message: u32,
    wide: WPARAM,
    long: LPARAM,
) -> LRESULT {
    match message {
        FROM_TRAY => match long.0 as u32 {
            WM_LBUTTONUP => call(Call::Open),
            WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(window),
            _ => {}
        },
        WM_COPYDATA => {
            call(Call::Open);
            return LRESULT(1);
        }
        WM_ENDSESSION if wide.0 != 0 => call(Call::End),
        // Programs that want all windows closed mean the app.
        WM_CLOSE => call(Call::Quit),
        _ => {
            let again = DESK.with_borrow(|desk| {
                desk.as_ref()
                    .is_some_and(|desk| desk.with_tray && desk.taskbar_created == message)
            });
            if again {
                add_icon(window);
            }
            // SAFETY: passes on what came.
            return unsafe { DefWindowProcW(window, message, wide, long) };
        }
    }
    LRESULT(0)
}

fn show_menu(window: HWND) {
    // SAFETY: the menu is there until it is destroyed after its last use.
    let chosen = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, OPEN, w!("Open"));
        let _ = AppendMenuW(menu, MF_STRING, QUIT, w!("Quit"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without it the menu stays when somebody clicks elsewhere.
        let _ = SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
        let chosen = TrackPopupMenu(menu, flags, at.x, at.y, None, window, None);
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        chosen.0 as usize
    };
    match chosen {
        OPEN => call(Call::Open),
        QUIT => call(Call::Quit),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::Duration;
    use std::{env, process};

    use super::*;

    /// Tells the second start in the test below which name the first one has.
    const NAME: &str = "TANDEM_TEST_NAME";

    #[test]
    fn a_second_start_does_nothing_but_tell_the_first() {
        if let Ok(name) = env::var(NAME) {
            // This is the second start.
            assert!(only_once(&name).is_none());
            return;
        }
        let name = format!("tandem-test-{}", process::id());
        let only = only_once(&name).unwrap();
        let (sender, calls) = mpsc::channel();
        let _window = only.listen(false, move |call| sender.send(call).unwrap());

        let second = Command::new(env::current_exe().unwrap())
            .arg("platform::windows::shell::desk::tests::a_second_start_does_nothing_but_tell_the_first")
            .arg("--exact")
            .env(NAME, &name)
            .status()
            .unwrap();

        assert!(second.success());
        assert_eq!(calls.recv_timeout(Duration::from_secs(5)), Ok(Call::Open));
        assert!(calls.try_recv().is_err());
    }
}
