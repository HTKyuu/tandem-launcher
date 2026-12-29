//! The window to log in: Roblox's own page in WebView2. Nothing else in the app
//! is a web page, and all of it ends with this window.
//!
//! It has a thread of its own, because WebView2 wants to be called only from the
//! thread that created it.

use std::cell::RefCell;
use std::path::Path;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc;
use std::{ptr, thread};

use tokio::sync::{oneshot, watch};
use url::Url;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC, CreateCoreWebView2EnvironmentWithOptions,
    GetAvailableCoreWebView2BrowserVersionString, ICoreWebView2, ICoreWebView2_2, ICoreWebView2_4,
    ICoreWebView2Controller, ICoreWebView2CookieList, ICoreWebView2Environment,
    ICoreWebView2EnvironmentOptions,
};
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DownloadStartingEventHandler,
    GetCookiesCompletedHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    take_pwstr,
};
use windows_for_webview2::Win32::Foundation::{
    E_POINTER, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_for_webview2::Win32::Graphics::Gdi::{
    COLOR_WINDOW, GetMonitorInfoW, HBRUSH, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows_for_webview2::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
};
use windows_for_webview2::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_for_webview2::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow,
};
use windows_for_webview2::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetMessageW, IDC_ARROW, IsIconic, LoadCursorW, LoadIconW, MINMAXINFO, MSG, PostMessageW,
    PostQuitMessage, RegisterClassExW, SW_HIDE, SW_RESTORE, SW_SHOWNORMAL, SWP_NOACTIVATE,
    SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow, ShowWindowAsync, TranslateMessage,
    WM_APP, WM_DESTROY, WM_DPICHANGED, WM_GETMINMAXINFO, WM_MOVE, WM_SETFOCUS, WM_SIZE,
    WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};
use windows_for_webview2::core::{HSTRING, Interface, PCWSTR, PWSTR, Result, w};

use crate::login::{LOGIN_PAGE, allowed};
use crate::model::Secret;
use crate::web::SESSION_COOKIE;

const WIDTH: i32 = 480;
const HEIGHT: i32 = 720;
const LEAST_WIDTH: i32 = 360;
const LEAST_HEIGHT: i32 = 480;
/// Somebody waits for the cookie.
const READ_COOKIE: u32 = WM_APP + 1;
const CLOSE: u32 = WM_APP + 2;

/// The open window, or 0. There is at most one.
static OPEN: AtomicIsize = AtomicIsize::new(0);

/// What went wrong, in words.
type Failure = String;
/// None as long as nobody logged in.
type Cookie = std::result::Result<Option<Secret>, Failure>;

pub struct Window {
    handle: isize,
    questions: mpsc::Sender<oneshot::Sender<Cookie>>,
}

impl Window {
    /// Opens the window with an empty browser profile in `profile`. Blocks until
    /// it is there. `gone` turns true, or loses its sender, when it is closed.
    pub fn open(profile: &Path, gone: watch::Sender<bool>) -> std::result::Result<Window, Failure> {
        let (questions, asked) = mpsc::channel();
        let (sender, opened) = mpsc::channel();
        let profile = HSTRING::from(profile);
        let run = move || {
            run(&profile, asked, &sender);
            OPEN.store(0, Ordering::SeqCst);
            gone.send_replace(true);
        };
        thread::Builder::new()
            .name("login".into())
            .spawn(run)
            .map_err(|error| error.to_string())?;
        let handle = opened
            .recv()
            .map_err(|_| "the window's thread ended".to_string())??;
        Ok(Window { handle, questions })
    }

    /// The session cookie, once Roblox has set it.
    pub async fn cookie(&self) -> Cookie {
        let (sender, answer) = oneshot::channel();
        // Both fail only if the window is gone.
        let _ = self.questions.send(sender);
        post(self.handle, READ_COOKIE);
        answer
            .await
            .unwrap_or_else(|_| Err("the window is gone".into()))
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // Fails if the person closed it, which is just as good.
        post(self.handle, CLOSE);
    }
}

/// Whether this process is only there for the login window. Then that is over now.
pub fn ran_alone() -> bool {
    false
}

/// Whether WebView2 is there. Windows 11 always has it.
pub fn has_webview() -> bool {
    let mut version = PWSTR::null();
    // SAFETY: `version` outlives the call, and `take_pwstr` frees what is in it.
    unsafe {
        let found = GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version);
        found.is_ok() && !take_pwstr(version).is_empty()
    }
}

/// Brings the open window to the front.
pub fn show_open() {
    let window = handle(OPEN.load(Ordering::SeqCst));
    if !window.is_invalid() {
        // SAFETY: a window that is gone is only an error.
        unsafe {
            if IsIconic(window).as_bool() {
                let _ = ShowWindowAsync(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
    }
}

/// Hides the open window, because the app is quitting.
pub fn hide_open() {
    let window = handle(OPEN.load(Ordering::SeqCst));
    if !window.is_invalid() {
        // SAFETY: a window that is gone is only an error.
        let _ = unsafe { ShowWindowAsync(window, SW_HIDE) };
    }
}

fn handle(number: isize) -> HWND {
    HWND(ptr::with_exposed_provenance_mut(number as usize))
}

fn post(window: isize, message: u32) {
    // SAFETY: a window that is gone is only an error.
    unsafe {
        let _ = PostMessageW(Some(handle(window)), message, WPARAM(0), LPARAM(0));
    }
}

/// What the window's messages need. Only its thread has it.
struct State {
    questions: mpsc::Receiver<oneshot::Sender<Cookie>>,
    controller: Option<ICoreWebView2Controller>,
    /// The page couldn't be opened.
    failed: Option<Failure>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn run(
    profile: &HSTRING,
    questions: mpsc::Receiver<oneshot::Sender<Cookie>>,
    opened: &mpsc::Sender<std::result::Result<isize, Failure>>,
) {
    STATE.set(Some(State {
        questions,
        controller: None,
        failed: None,
    }));
    // SAFETY: this thread has only this window, and everything of WebView2 is gone
    // before COM is.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let window = match create() {
            Ok(window) => window,
            Err(error) => {
                let _ = opened.send(Err(error.to_string()));
                CoUninitialize();
                return;
            }
        };
        let number = window.0.expose_provenance() as isize;
        OPEN.store(number, Ordering::SeqCst);
        let _ = opened.send(Ok(number));
        if let Err(error) = open_page(window, profile) {
            fail(&error);
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        STATE.set(None);
        CoUninitialize();
    }
}

fn fail(error: &windows_for_webview2::core::Error) {
    STATE.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.failed = Some(error.to_string());
        }
    });
}

unsafe fn create() -> Result<HWND> {
    // SAFETY: all names are static, and the sizes are those of the variables.
    unsafe {
        let module = GetModuleHandleW(None)?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(on_message),
            hInstance: module.into(),
            // The one in assets/app.rc.
            hIcon: LoadIconW(Some(module.into()), PCWSTR(ptr::without_provenance(1)))
                .unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH(ptr::without_provenance_mut(COLOR_WINDOW.0 as usize + 1)),
            lpszClassName: w!("tandem-launcher-login"),
            ..Default::default()
        };
        // Fails from the second time on, because it is there already.
        RegisterClassExW(&class);

        let dpi = GetDpiForSystem();
        let mut area = RECT {
            right: scaled(WIDTH, dpi),
            bottom: scaled(HEIGHT, dpi),
            ..Default::default()
        };
        AdjustWindowRectExForDpi(
            &mut area,
            WS_OVERLAPPEDWINDOW,
            false,
            Default::default(),
            dpi,
        )?;
        let mut screen = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let known = GetMonitorInfoW(monitor, &mut screen).as_bool();
        let work = screen.rcWork;
        let (mut width, mut height) = (area.right - area.left, area.bottom - area.top);
        let (mut x, mut y) = (CW_USEDEFAULT, CW_USEDEFAULT);
        if known {
            width = width.min(work.right - work.left);
            height = height.min(work.bottom - work.top);
            x = work.left + (work.right - work.left - width) / 2;
            y = work.top + (work.bottom - work.top - height) / 2;
        }
        let window = CreateWindowExW(
            Default::default(),
            w!("tandem-launcher-login"),
            w!("Log in to Roblox"),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(module.into()),
            None,
        )?;
        let _ = ShowWindow(window, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(window);
        Ok(window)
    }
}

fn scaled(size: i32, dpi: u32) -> i32 {
    size * dpi as i32 / 96
}

/// Returns at once. The page follows when WebView2 is ready.
unsafe fn open_page(window: HWND, profile: &HSTRING) -> Result<()> {
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: `options` isn't shared yet, and the profile outlives the call.
    unsafe {
        options.set_additional_browser_arguments(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection".into(),
        );
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            profile,
            &ICoreWebView2EnvironmentOptions::from(options),
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
                move |result, environment| {
                    if let Err(error) = result.and_then(|()| with_browser(window, environment)) {
                        fail(&error);
                    }
                    Ok(())
                },
            )),
        )
    }
}

fn with_browser(window: HWND, browser: Option<ICoreWebView2Environment>) -> Result<()> {
    let browser = browser.ok_or(E_POINTER)?;
    let ready = move |result: Result<()>, controller: Option<ICoreWebView2Controller>| {
        let shown = result.and_then(|()| show_page(window, controller.ok_or(E_POINTER)?));
        if let Err(error) = shown {
            fail(&error);
        }
        Ok(())
    };
    // SAFETY: on the window's thread. A window that is gone is only an error.
    unsafe {
        browser.CreateCoreWebView2Controller(
            window,
            &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(ready)),
        )
    }
}

fn show_page(window: HWND, controller: ICoreWebView2Controller) -> Result<()> {
    // SAFETY: on the window's thread, and all variables outlive the calls.
    unsafe {
        let page = controller.CoreWebView2()?;
        let settings = page.Settings()?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsWebMessageEnabled(false)?;

        let mut token = 0;
        let navigate = |_: Option<ICoreWebView2>, event: Option<_>| {
            let event: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2NavigationStartingEventArgs =
                event.ok_or(E_POINTER)?;
            let mut address = PWSTR::null();
            event.Uri(&mut address)?;
            let address = Url::parse(&take_pwstr(address));
            if !address.is_ok_and(|address| allowed(&address)) {
                event.SetCancel(true)?;
            }
            Ok(())
        };
        page.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(navigate)),
            &mut token,
        )?;
        // Handled, but without a new window.
        page.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, event| {
                event.ok_or(E_POINTER)?.SetHandled(true)
            })),
            &mut token,
        )?;
        page.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, event| {
                event.ok_or(E_POINTER)?.SetCancel(true)
            })),
            &mut token,
        )?;

        let mut area = RECT::default();
        GetClientRect(window, &mut area)?;
        controller.SetBounds(area)?;
        controller.SetIsVisible(true)?;
        page.Navigate(&HSTRING::from(LOGIN_PAGE))?;
        let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    }
    STATE.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.controller = Some(controller);
        }
    });
    Ok(())
}

/// Not the state itself: calls to WebView2 can bring new messages.
fn controller() -> Option<ICoreWebView2Controller> {
    STATE.with_borrow(|state| state.as_ref()?.controller.clone())
}

fn answer_questions() {
    let (questions, failed) = STATE.with_borrow(|state| match state {
        Some(state) => (state.questions.try_iter().collect(), state.failed.clone()),
        None => (Vec::new(), None),
    });
    for question in questions {
        if let Some(failure) = &failed {
            let _ = question.send(Err(failure.clone()));
            continue;
        }
        let Some(controller) = controller() else {
            // The page is still being opened.
            let _ = question.send(Ok(None));
            continue;
        };
        read_cookie(&controller, question);
    }
}

fn read_cookie(controller: &ICoreWebView2Controller, question: oneshot::Sender<Cookie>) {
    // If a call fails, the question is dropped, which is an answer too.
    let answer = |result: Result<()>, cookies: Option<ICoreWebView2CookieList>| {
        let cookie = result.and_then(|()| match cookies {
            Some(cookies) => session_in(&cookies),
            None => Ok(None),
        });
        let _ = question.send(cookie.map_err(|error| error.to_string()));
        Ok(())
    };
    // SAFETY: on the window's thread, and the address outlives the call.
    unsafe {
        let _ = (|| {
            let page = controller.CoreWebView2()?.cast::<ICoreWebView2_2>()?;
            page.CookieManager()?.GetCookies(
                &HSTRING::from(LOGIN_PAGE),
                &GetCookiesCompletedHandler::create(Box::new(answer)),
            )
        })();
    }
}

fn session_in(cookies: &ICoreWebView2CookieList) -> Result<Option<Secret>> {
    // SAFETY: the texts are freed by `take_pwstr`.
    unsafe {
        let mut count = 0;
        cookies.Count(&mut count)?;
        for number in 0..count {
            let cookie = cookies.GetValueAtIndex(number)?;
            let mut name = PWSTR::null();
            cookie.Name(&mut name)?;
            if take_pwstr(name) != SESSION_COOKIE {
                continue;
            }
            let mut value = PWSTR::null();
            cookie.Value(&mut value)?;
            let value = take_pwstr(value);
            if !value.is_empty() {
                return Ok(Some(Secret::new(value)));
            }
        }
    }
    Ok(None)
}

unsafe extern "system" fn on_message(
    window: HWND,
    message: u32,
    wide: WPARAM,
    long: LPARAM,
) -> LRESULT {
    // SAFETY: Windows gives what belongs to each message, and what fails doesn't
    // change anything.
    unsafe {
        match message {
            READ_COOKIE => answer_questions(),
            CLOSE => {
                let _ = DestroyWindow(window);
            }
            WM_SIZE => {
                let mut area = RECT::default();
                if let Some(controller) = controller()
                    && GetClientRect(window, &mut area).is_ok()
                {
                    let _ = controller.SetBounds(area);
                }
            }
            WM_MOVE => {
                if let Some(controller) = controller() {
                    let _ = controller.NotifyParentWindowPositionChanged();
                }
            }
            WM_SETFOCUS => {
                if let Some(controller) = controller() {
                    let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                }
            }
            WM_GETMINMAXINFO => {
                let limits = &mut *ptr::with_exposed_provenance_mut::<MINMAXINFO>(long.0 as usize);
                let dpi = GetDpiForWindow(window).max(96);
                limits.ptMinTrackSize = POINT {
                    x: scaled(LEAST_WIDTH, dpi),
                    y: scaled(LEAST_HEIGHT, dpi),
                };
            }
            WM_DPICHANGED => {
                let area = *ptr::with_exposed_provenance::<RECT>(long.0 as usize);
                let _ = SetWindowPos(
                    window,
                    None,
                    area.left,
                    area.top,
                    area.right - area.left,
                    area.bottom - area.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            WM_DESTROY => {
                let controller = STATE.with_borrow_mut(|state| state.as_mut()?.controller.take());
                if let Some(controller) = controller {
                    let _ = controller.Close();
                }
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(window, message, wide, long),
        }
    }
    LRESULT(0)
}
