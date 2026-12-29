//! The window with Roblox's login page, in WebKit. Its browser keeps everything only
//! in memory, and all of it is gone with the window.
//!
//! Everything of it lives on the main thread. The functions here may be called on any
//! other one.

use std::cell::RefCell;
use std::path::Path;
use std::ptr::NonNull;

use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSHTTPCookie, NSNotification, NSString, NSURL, NSURLRequest};
use objc2_web_kit::{
    WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKWebView,
    WKWebViewConfiguration, WKWebsiteDataStore,
};
use tokio::sync::{oneshot, watch};
use url::Url;

use crate::login::{LOGIN_PAGE, allowed};
use crate::model::Secret;
use crate::web::SESSION_COOKIE;

const SIZE: CGSize = CGSize::new(480., 720.);
const LEAST: CGSize = CGSize::new(360., 480.);

/// What went wrong, in words.
type Failure = String;
/// None as long as nobody logged in.
type Cookie = Result<Option<Secret>, Failure>;

/// Closes when it is dropped.
pub struct Window(());

struct Open {
    window: Retained<NSWindow>,
    page: Retained<WKWebView>,
    /// The window and the page only point to it.
    _watcher: Retained<Watcher>,
}

thread_local! {
    /// Only on the main thread. There is at most one.
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

impl Window {
    /// Opens the window. Blocks until it is there. `gone` turns true when it is
    /// closed. The browser needs no folder for its profile.
    pub fn open(_: &Path, gone: watch::Sender<bool>) -> Result<Window, Failure> {
        let mut opened = Err("the app is ending".to_owned());
        DispatchQueue::main().exec_sync(|| opened = open(gone));
        opened.map(Window)
    }

    /// The session cookie, once Roblox has set it.
    pub async fn cookie(&self) -> Cookie {
        let (sender, answer) = oneshot::channel();
        DispatchQueue::main().exec_async(move || read_cookie(sender));
        answer
            .await
            .unwrap_or_else(|_| Err("the window is gone".into()))
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        DispatchQueue::main().exec_async(|| {
            // Not while it is borrowed: closing tells the watcher.
            if let Some(window) = window() {
                window.close();
            }
        });
    }
}

/// Whether this process is only there for the login window. Then that is over now.
pub fn ran_alone() -> bool {
    false
}

/// WebKit is a part of macOS.
pub fn has_webview() -> bool {
    true
}

/// Brings the open window to the front.
pub fn show_open() {
    DispatchQueue::main().exec_async(|| {
        if let (Some(window), Some(main)) = (window(), MainThreadMarker::new()) {
            if window.isMiniaturized() {
                window.deminiaturize(None);
            }
            NSApplication::sharedApplication(main).activate();
            window.makeKeyAndOrderFront(None);
        }
    });
}

/// Hides the open window, because the app is quitting.
pub fn hide_open() {
    DispatchQueue::main().exec_async(|| {
        if let Some(window) = window() {
            window.orderOut(None);
        }
    });
}

fn window() -> Option<Retained<NSWindow>> {
    OPEN.with_borrow(|open| Some(open.as_ref()?.window.clone()))
}

fn open(gone: watch::Sender<bool>) -> Result<(), Failure> {
    let main = MainThreadMarker::new().ok_or("not on the main thread")?;
    let address = NSURL::URLWithString(&NSString::from_str(LOGIN_PAGE));
    let address = address.ok_or("the address is wrong")?;
    let watcher = Watcher::new(main, gone);
    let area = CGRect::new(CGPoint::ZERO, SIZE);
    // SAFETY: on the main thread. The window isn't released when it is closed, because
    // `OPEN` does that, and the watcher is there as long as both that point to it.
    unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(main),
            area,
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window.setTitle(&NSString::from_str("Log in to Roblox"));
        window.setContentMinSize(LEAST);
        window.setDelegate(Some(ProtocolObject::from_ref(&*watcher)));

        let browser = WKWebViewConfiguration::new(main);
        browser.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(main));
        let page = WKWebView::initWithFrame_configuration(WKWebView::alloc(main), area, &browser);
        page.setNavigationDelegate(Some(ProtocolObject::from_ref(&*watcher)));
        page.loadRequest(&NSURLRequest::requestWithURL(&address));
        window.setContentView(Some(&page));
        window.center();
        NSApplication::sharedApplication(main).activate();
        window.makeKeyAndOrderFront(None);
        OPEN.set(Some(Open {
            window,
            page,
            _watcher: watcher,
        }));
    }
    Ok(())
}

fn read_cookie(answer: oneshot::Sender<Cookie>) {
    let page = OPEN.with_borrow(|open| Some(open.as_ref()?.page.clone()));
    // Without a window the question is dropped, which is an answer too.
    let Some(page) = page else {
        return;
    };
    let answer = RefCell::new(Some(answer));
    let done = RcBlock::new(move |cookies: NonNull<NSArray<NSHTTPCookie>>| {
        // SAFETY: macOS gives a list that outlives the call.
        let session = session_in(unsafe { cookies.as_ref() });
        if let Some(answer) = answer.take() {
            let _ = answer.send(Ok(session));
        }
    });
    // SAFETY: on the main thread, where the answer comes too.
    unsafe {
        let store = page.configuration().websiteDataStore();
        store.httpCookieStore().getAllCookies(&done);
    }
}

fn session_in(cookies: &NSArray<NSHTTPCookie>) -> Option<Secret> {
    let is_of_roblox = |domain: &str| {
        let domain = domain.trim_start_matches('.');
        domain == "roblox.com" || domain.ends_with(".roblox.com")
    };
    let session = cookies.iter().find(|cookie| {
        cookie.name().to_string() == SESSION_COOKIE && is_of_roblox(&cookie.domain().to_string())
    })?;
    let value = session.value().to_string();
    (!value.is_empty()).then(|| Secret::new(value))
}

struct Watched {
    gone: watch::Sender<bool>,
}

define_class!(
    // SAFETY: NSObject has no conditions for those that are made of it, and this one
    // has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TandemLoginWatcher"]
    #[ivars = Watched]
    struct Watcher;

    unsafe impl NSObjectProtocol for Watcher {}

    unsafe impl NSWindowDelegate for Watcher {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _: &NSNotification) {
            self.ivars().gone.send_replace(true);
            // Only once this call is over: the window is still in use.
            DispatchQueue::main().exec_async(|| drop(OPEN.take()));
        }
    }

    unsafe impl WKNavigationDelegate for Watcher {
        /// Only Roblox's own pages, and no new windows. What a page shows inside of
        /// itself, like a check for humans, is its own business.
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _: &WKWebView,
            action: &WKNavigationAction,
            decide: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            // SAFETY: only reads what macOS made for this call.
            let is_fine = unsafe {
                action.targetFrame().is_some_and(|frame| {
                    let address = action.request().URL().and_then(|url| url.absoluteString());
                    let address = address.and_then(|url| Url::parse(&url.to_string()).ok());
                    !frame.isMainFrame() || address.is_some_and(|url| allowed(&url))
                })
            };
            decide.call((match is_fine {
                true => WKNavigationActionPolicy::Allow,
                false => WKNavigationActionPolicy::Cancel,
            },));
        }
    }
);

impl Watcher {
    fn new(main: MainThreadMarker, gone: watch::Sender<bool>) -> Retained<Watcher> {
        let watcher = Watcher::alloc(main).set_ivars(Watched { gone });
        // SAFETY: that is how every object of its class starts.
        unsafe { msg_send![super(watcher), init] }
    }
}
