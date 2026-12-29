//! What runs in the process of the window. All of it is on its main thread.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::{self, BufRead, Write};
use std::ptr::null_mut;
use std::{env, thread};

use libloading::Library;
use url::Url;

use super::{COOKIE, HIDE, READY, SHOW};
use crate::login::allowed;
use crate::web::SESSION_COOKIE;

const GTK: &str = "libgtk-3.so.0";
const WEBKIT: &str = "libwebkit2gtk-4.1.so.0";
const SOUP: &str = "libsoup-3.0.so.0";

const TITLE: &CStr = c"Log in to Roblox";
const SIZE: (c_int, c_int) = (480, 720);
const LEAST: (c_int, c_int) = (360, 480);
/// `WEBKIT_POLICY_DECISION_TYPE_NEW_WINDOW_ACTION`.
const NEW_WINDOW: c_int = 1;
const TRUE: c_int = 1;
const FALSE: c_int = 0;

/// Something of GTK, or of what belongs to it.
type Object = *mut c_void;
type Callback = unsafe extern "C" fn();

/// Declares functions of C libraries and finds them there.
macro_rules! functions {
    ($($name:ident($($argument:ty),*) $(-> $result:ty)?;)*) => {
        #[derive(Clone, Copy)]
        struct Functions {
            $($name: unsafe extern "C" fn($($argument),*) $(-> $result)?,)*
        }

        impl Functions {
            /// None if one of them isn't there. The libraries stay for good.
            fn load(libraries: &'static [Library]) -> Option<Functions> {
                Some(Functions {
                    $($name: {
                        let name = concat!(stringify!($name), "\0").as_bytes();
                        // SAFETY: the types are those of the headers of the libraries.
                        let found = libraries.iter().find_map(|library| unsafe {
                            library.get(name).ok()
                        });
                        *found?
                    },)*
                })
            }
        }
    };
}

functions! {
    g_set_prgname(*const c_char);
    g_signal_connect_data(Object, *const c_char, Callback, Object, Object, c_int) -> u64;
    g_idle_add(unsafe extern "C" fn(Object) -> c_int, Object) -> u32;
    g_error_free(Object);
    g_list_free_full(*mut List, unsafe extern "C" fn(Object));
    gtk_init_check(Object, Object) -> c_int;
    gtk_window_new(c_int) -> Object;
    gtk_window_set_title(Object, *const c_char);
    gtk_window_set_default_size(Object, c_int, c_int);
    gtk_window_present(Object);
    gtk_widget_set_size_request(Object, c_int, c_int);
    gtk_widget_show_all(Object);
    gtk_widget_hide(Object);
    gtk_container_add(Object, Object);
    gtk_main();
    gtk_main_quit();
    webkit_web_context_new_ephemeral() -> Object;
    webkit_web_context_get_cookie_manager(Object) -> Object;
    webkit_web_view_new_with_context(Object) -> Object;
    webkit_web_view_load_uri(Object, *const c_char);
    webkit_web_view_get_uri(Object) -> *const c_char;
    webkit_web_view_stop_loading(Object);
    webkit_policy_decision_ignore(Object);
    webkit_cookie_manager_get_cookies(
        Object, *const c_char, Object, Option<Answered>, Object
    );
    webkit_cookie_manager_get_cookies_finish(Object, Object, *mut Object) -> *mut List;
    soup_cookie_get_name(Object) -> *const c_char;
    soup_cookie_get_value(Object) -> *const c_char;
    soup_cookie_free(Object);
}

type Answered = unsafe extern "C" fn(Object, Object, Object);

/// `GList`.
#[repr(C)]
struct List {
    data: Object,
    next: *mut List,
    previous: *mut List,
}

struct Page {
    call: Functions,
    window: Object,
    view: Object,
    cookies: Object,
    /// Where it starts, and where it goes back to.
    start: CString,
    /// What was said last.
    session: Option<String>,
}

thread_local! {
    static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

/// Only looks whether all of it is installed and fits.
pub fn is_there() -> bool {
    load().is_some()
}

fn load() -> Option<Functions> {
    use std::sync::OnceLock;
    static LIBRARIES: OnceLock<Option<Vec<Library>>> = OnceLock::new();
    let libraries = LIBRARIES.get_or_init(|| {
        // SAFETY: what they do when they are loaded is what every GTK app relies on.
        let load = |name: &&str| unsafe { Library::new(name) }.ok();
        [GTK, WEBKIT, SOUP].iter().map(load).collect()
    });
    Functions::load(libraries.as_ref()?)
}

/// Shows the page until the window is closed. None if that isn't possible.
pub fn run(start: &str) -> Option<()> {
    // On some graphics drivers the page would stay empty with it.
    const DMABUF: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
    if env::var_os(DMABUF).is_none() {
        // SAFETY: there is no other thread yet.
        unsafe { env::set_var(DMABUF, "1") };
    }
    let call = load()?;
    // SAFETY: all of it happens on this thread, as GTK wants it, and what it makes lives
    // until the process ends. Strings are copied or live as long.
    unsafe {
        // How the desktop knows which icon belongs to the window.
        let name = CString::new(crate::IDENTIFIER).ok()?;
        (call.g_set_prgname)(name.as_ptr());
        if (call.gtk_init_check)(null_mut(), null_mut()) == FALSE {
            return None;
        }
        let context = (call.webkit_web_context_new_ephemeral)();
        let cookies = (call.webkit_web_context_get_cookie_manager)(context);
        let view = (call.webkit_web_view_new_with_context)(context);
        let window = (call.gtk_window_new)(0);
        (call.gtk_window_set_title)(window, TITLE.as_ptr());
        (call.gtk_window_set_default_size)(window, SIZE.0, SIZE.1);
        (call.gtk_widget_set_size_request)(view, LEAST.0, LEAST.1);
        (call.gtk_container_add)(window, view);

        let connect = |object, signal: &CStr, callback: Callback| {
            let (none, after) = (null_mut(), 0);
            (call.g_signal_connect_data)(object, signal.as_ptr(), callback, none, none, after);
        };
        type Decide = unsafe extern "C" fn(Object, Object, c_int, Object) -> c_int;
        type Loads = unsafe extern "C" fn(Object, c_int, Object);
        type Happens = unsafe extern "C" fn(Object, Object);
        use std::mem::transmute;
        connect(window, c"destroy", transmute::<Happens, Callback>(closed));
        connect(
            view,
            c"decide-policy",
            transmute::<Decide, Callback>(decide),
        );
        connect(view, c"load-changed", transmute::<Loads, Callback>(loads));
        connect(cookies, c"changed", transmute::<Happens, Callback>(changed));

        let start = CString::new(start).ok()?;
        (call.webkit_web_view_load_uri)(view, start.as_ptr());
        PAGE.set(Some(Page {
            call,
            window,
            view,
            cookies,
            start,
            session: None,
        }));
        (call.gtk_widget_show_all)(window);
        (call.gtk_window_present)(window);
        listen(call);
        say(READY);
        (call.gtk_main)();
    }
    Some(())
}

/// To the app. It is the only one that reads this.
fn say(line: &str) {
    let mut out = io::stdout().lock();
    if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
        quit();
    }
}

fn quit() {
    if let Some(call) = PAGE.with_borrow(|page| page.as_ref().map(|page| page.call)) {
        // SAFETY: on the main thread, and nothing is borrowed.
        unsafe { (call.gtk_main_quit)() };
    }
}

/// Hears what the app wants, on another thread. If the app is gone, so is the window.
fn listen(call: Functions) {
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            let what = match &*line {
                SHOW => show as unsafe extern "C" fn(Object) -> c_int,
                HIDE => hide,
                _ => continue,
            };
            // SAFETY: this may be called on every thread. The main one does the rest.
            unsafe { (call.g_idle_add)(what, null_mut()) };
        }
        // SAFETY: the same.
        unsafe { (call.g_idle_add)(end, null_mut()) };
    });
}

/// The functions and objects, without anything borrowed: GTK may call back meanwhile.
fn parts() -> Option<(Functions, Object, Object, Object)> {
    PAGE.with_borrow(|page| {
        let page = page.as_ref()?;
        Some((page.call, page.window, page.view, page.cookies))
    })
}

unsafe extern "C" fn show(_: Object) -> c_int {
    if let Some((call, window, ..)) = parts() {
        // SAFETY: on the main thread, and the window is there until it is closed.
        unsafe { (call.gtk_window_present)(window) };
    }
    FALSE
}

unsafe extern "C" fn hide(_: Object) -> c_int {
    if let Some((call, window, ..)) = parts() {
        // SAFETY: the same.
        unsafe { (call.gtk_widget_hide)(window) };
    }
    FALSE
}

unsafe extern "C" fn end(_: Object) -> c_int {
    quit();
    FALSE
}

unsafe extern "C" fn closed(_: Object, _: Object) {
    quit();
    PAGE.take();
}

/// There is only this one window.
unsafe extern "C" fn decide(_: Object, decision: Object, kind: c_int, _: Object) -> c_int {
    match parts() {
        Some((call, ..)) if kind == NEW_WINDOW => {
            // SAFETY: WebKit gives a decision that is still open.
            unsafe { (call.webkit_policy_decision_ignore)(decision) };
            TRUE
        }
        _ => FALSE,
    }
}

/// The page itself, not a part of it, goes somewhere. Only Roblox's pages are for this
/// window.
unsafe extern "C" fn loads(_: Object, _: c_int, _: Object) {
    let Some((call, _, view, _)) = parts() else {
        return;
    };
    // SAFETY: on the main thread, and the address is copied before anything else happens.
    unsafe {
        let address = text((call.webkit_web_view_get_uri)(view));
        let is_start = PAGE.with_borrow(|page| {
            let start = page.as_ref().map(|page| page.start.as_bytes());
            start.is_some_and(|start| address.as_ref().is_some_and(|at| at.as_bytes() == start))
        });
        let is_allowed = || {
            let address = address.as_ref().and_then(|at| Url::parse(at).ok());
            address.is_some_and(|address| allowed(&address))
        };
        if !is_start && !is_allowed() {
            (call.webkit_web_view_stop_loading)(view);
            // It lives as long as the process, see `run`.
            let start = PAGE.with_borrow(|page| page.as_ref().map(|page| page.start.clone()));
            if let Some(start) = start {
                (call.webkit_web_view_load_uri)(view, start.as_ptr());
            }
            return;
        }
    }
    ask_for_cookies();
}

unsafe extern "C" fn changed(_: Object, _: Object) {
    ask_for_cookies();
}

fn ask_for_cookies() {
    let Some((call, _, _, cookies)) = parts() else {
        return;
    };
    let start = PAGE.with_borrow(|page| page.as_ref().map(|page| page.start.clone()));
    if let Some(start) = start {
        // SAFETY: on the main thread. The address is copied, and the answer comes here.
        unsafe {
            let answer: Option<Answered> = Some(answered);
            (call.webkit_cookie_manager_get_cookies)(
                cookies,
                start.as_ptr(),
                null_mut(),
                answer,
                null_mut(),
            );
        }
    }
}

unsafe extern "C" fn answered(cookies: Object, answer: Object, _: Object) {
    let Some((call, ..)) = parts() else {
        return;
    };
    // SAFETY: the list and what is in it belong to this function now.
    let session = unsafe {
        let mut error = null_mut();
        let list = (call.webkit_cookie_manager_get_cookies_finish)(cookies, answer, &mut error);
        if !error.is_null() {
            (call.g_error_free)(error);
        }
        let mut session = None;
        let mut next = list.cast_const();
        while !next.is_null() {
            let cookie = (*next).data;
            if text((call.soup_cookie_get_name)(cookie)).as_deref() == Some(SESSION_COOKIE) {
                session = text((call.soup_cookie_get_value)(cookie));
            }
            next = (*next).next;
        }
        (call.g_list_free_full)(list, call.soup_cookie_free);
        session
    };
    // A line break would make two lines of it.
    let is_whole = |one: &String| !one.is_empty() && !one.contains(char::is_control);
    let Some(session) = session.filter(is_whole) else {
        return;
    };
    let is_new = PAGE.with_borrow_mut(|page| {
        page.as_mut().is_some_and(|page| {
            let is_new = page.session.as_ref() != Some(&session);
            page.session = Some(session.clone());
            is_new
        })
    });
    if is_new {
        say(&format!("{COOKIE}{session}"));
    }
}

/// # Safety
/// It has to be a text with a zero at its end, or null.
unsafe fn text(from: *const c_char) -> Option<String> {
    // SAFETY: as above.
    let text = (!from.is_null()).then(|| unsafe { CStr::from_ptr(from) })?;
    Some(text.to_string_lossy().into_owned())
}
