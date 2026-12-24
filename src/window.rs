//! The window from the outside: when it opens, where it goes when it is closed,
//! and when the app ends.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use gpui::{
    App, AppContext, AsyncApp, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowOptions, px, size,
};
use tokio::sync::mpsc::UnboundedReceiver;
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, ShowWindow};

use crate::app::{Backend, Event};
use crate::shell::message;
use crate::ui::{self, Root};

pub const TITLE: &str = "Tandem Launcher";
/// So long the window waits for the first state. Usually it takes a moment.
const PATIENCE: Duration = Duration::from_secs(3);

pub fn options(is_shown: bool, cx: &App) -> WindowOptions {
    let area = Bounds::centered(None, size(px(900.), px(580.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(area)),
        window_min_size: Some(size(px(760.), px(480.))),
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            // Its own one is drawn there.
            appears_transparent: true,
            ..Default::default()
        }),
        // Whether something shows through is up to shell/glass.rs.
        window_background: WindowBackgroundAppearance::Transparent,
        show: is_shown,
        focus: is_shown,
        ..Default::default()
    }
}

thread_local! {
    /// Whether the app is ending. It may take a moment until all is put back.
    static ENDS: Cell<bool> = const { Cell::new(false) };
}

/// Opens the window and stays until the app quits. False if there can't be one.
pub fn run(backend: Arc<dyn Backend>, events: UnboundedReceiver<Event>) -> bool {
    let opened = Arc::new(AtomicBool::new(false));
    let works = opened.clone();
    gpui_platform::application().run(move |cx| {
        ui::prepare(cx);
        cx.spawn(async move |cx| {
            if live(backend, events, &works, cx).await.is_none() {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    opened.load(Ordering::SeqCst)
}

/// None if there is no window (any more).
async fn live(
    backend: Arc<dyn Backend>,
    mut events: UnboundedReceiver<Event>,
    works: &AtomicBool,
    cx: &mut AsyncApp,
) -> Option<()> {
    let first = cx.background_executor().timer(PATIENCE);
    let first = tokio::select! {
        event = events.recv() => event,
        _ = first => None,
    };
    let shown = backend.clone();
    let opening = cx.update(|cx| {
        let options = options(true, cx);
        cx.open_window(options, |window, cx| {
            let closed = shown.clone();
            window.on_window_should_close(cx, move |window, _| {
                if closed.is_busy() {
                    hide(window);
                    tell_once(&closed);
                } else {
                    quit(window, &closed);
                }
                // The window goes only when all is done.
                false
            });
            cx.new(|cx| Root::new(shown, window, cx))
        })
    });
    let window = opening.await.ok()?;
    works.store(true, Ordering::SeqCst);
    let mut next = first;
    loop {
        let event = match next.take() {
            Some(event) => event,
            None => events.recv().await?,
        };
        match event {
            Event::End => return None,
            // On its way out it doesn't come back.
            Event::Open if ENDS.get() => {}
            Event::Open => show(&window, cx)?,
            Event::Quit => ask_and_quit(&window, &backend, cx)?,
            event => {
                window
                    .update(cx, |root, window, cx| root.hear(event, window, cx))
                    .ok()?;
            }
        }
    }
}

fn hide(window: &gpui::Window) {
    if let Some(handle) = ui::hwnd(window) {
        // SAFETY: the handle is that of a window that is still there.
        let _ = unsafe { ShowWindow(handle, SW_HIDE) };
    }
}

/// Brings the window to the front, also out of the tray.
fn show(window: &WindowHandle<Root>, cx: &mut AsyncApp) -> Option<()> {
    let shown = window.update(cx, |_, window, _| {
        if let Some(handle) = ui::hwnd(window) {
            // SAFETY: the handle is that of a window that is still there.
            unsafe {
                let how = if IsIconic(handle).as_bool() {
                    SW_RESTORE
                } else {
                    SW_SHOW
                };
                let _ = ShowWindow(handle, how);
            }
        }
        window.activate_window();
    });
    shown.ok()
}

/// Says where the app has gone, the first time ever that it hides.
fn tell_once(backend: &Arc<dyn Backend>) {
    let told = backend.told_of_tray();
    thread::spawn(move || {
        // An error means that the app is ending.
        if let Ok(false) = told.blocking_recv() {
            message::tell_of_tray();
        }
    });
}

/// Hides the window at once. The app ends when `Event::End` comes.
fn quit(window: &gpui::Window, backend: &Arc<dyn Backend>) {
    if backend.quit() {
        ENDS.set(true);
        hide(window);
    }
}

/// Quits, but asks first if Roblox is open.
fn ask_and_quit(
    window: &WindowHandle<Root>,
    backend: &Arc<dyn Backend>,
    cx: &mut AsyncApp,
) -> Option<()> {
    thread_local! {
        static ASKING: Cell<bool> = const { Cell::new(false) };
    }
    if backend.running() == 0 {
        return window.update(cx, |_, window, _| quit(window, backend)).ok();
    }
    if ASKING.replace(true) {
        return Some(());
    }
    let (sender, answer) = tokio::sync::oneshot::channel();
    // The box blocks its thread until it is answered.
    thread::spawn(move || sender.send(message::ask_to_quit()));
    let (window, backend) = (*window, backend.clone());
    cx.spawn(async move |cx| {
        let quits = answer.await.unwrap_or(false);
        ASKING.set(false);
        if quits {
            // Fails only if the window is gone, and the app with it.
            let _ = window.update(cx, |_, window, _| quit(window, &backend));
        }
    })
    .detach();
    Some(())
}
