//! The window from the outside: when it opens, where it goes when it is closed,
//! and when the app ends.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use gpui::{
    App, AppContext, AsyncApp, Bounds, KeyBinding, Menu, MenuItem, OsAction, PromptButton,
    PromptLevel, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowDecorations,
    WindowHandle, WindowOptions, actions, point, px, size,
};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::IDENTIFIER;
use crate::app::{Backend, Event};
use crate::platform::shell::message;
use crate::platform::shell::window::{
    can_come_back, close_other, hide, icon, minimize_other, show as show_window,
};
use crate::platform::{ASKS_IN_WINDOW, DRAWS_FRAME, ENDS_AT_ONCE, HAS_MENU_BAR};
use crate::ui::field::{Copy, Cut, Paste, SelectAll, Undo};
use crate::ui::{self, LIGHTS, Root};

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
            // Only macOS has its own buttons there.
            traffic_light_position: Some(point(px(LIGHTS.0), px(LIGHTS.1))),
        }),
        // Whether something shows through is up to shell/glass.rs.
        window_background: WindowBackgroundAppearance::Transparent,
        // Only Windows moves it by the title bar without being asked.
        app_owns_titlebar_drag: HAS_MENU_BAR || DRAWS_FRAME,
        window_decorations: DRAWS_FRAME.then_some(WindowDecorations::Client),
        // By this Linux finds the name and the icon of the app.
        app_id: DRAWS_FRAME.then(|| IDENTIFIER.to_owned()),
        icon: icon(),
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
    let app = gpui_platform::application();
    // A click in the Dock, also when the window is only in the menu bar.
    app.on_reopen(|cx| {
        for window in cx.windows() {
            let _ = window.update(cx, |_, window, _| bring_back(window));
        }
    });
    app.run(move |cx| {
        ui::prepare(cx);
        if ENDS_AT_ONCE {
            let ending = backend.clone();
            cx.on_app_quit(move |_| {
                ending.end();
                async {}
            })
            .detach();
        }
        cx.spawn(async move |cx| {
            if live(backend, events, &works, cx).await.is_none() {
                // Nobody comes back to `run` then.
                if ENDS_AT_ONCE && !works.load(Ordering::SeqCst) {
                    message::could_not_start();
                }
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
    let mut window = open(backend.clone(), cx).await?;
    works.store(true, Ordering::SeqCst);
    if HAS_MENU_BAR {
        cx.update(|cx| add_menus(window, &backend, cx));
    }
    let mut next = first;
    loop {
        let event = match next.take() {
            Some(event) => event,
            None => events.recv().await?,
        };
        match event {
            Event::End => return None,
            Event::Open => {
                window = come_back(window, &backend, cx).await?;
                show(&window, cx)?;
            }
            Event::Quit => {
                if ASKS_IN_WINDOW && backend.running() > 0 {
                    window = come_back(window, &backend, cx).await?;
                }
                cx.update(|cx| ask_and_quit(window, backend.clone(), cx));
            }
            event => {
                window
                    .update(cx, |root, window, cx| root.hear(event, window, cx))
                    .ok()?;
            }
        }
    }
}

async fn open(backend: Arc<dyn Backend>, cx: &mut AsyncApp) -> Option<WindowHandle<Root>> {
    let opening = cx.update(|cx| {
        let options = options(true, cx);
        cx.open_window(options, |window, cx| {
            let closed = backend.clone();
            window.on_window_should_close(cx, move |window, cx| {
                close(window, &closed, cx);
                // The window goes only when all is done.
                false
            });
            cx.new(|cx| Root::new(backend, window, cx))
        })
    });
    opening.await.ok()
}

/// The window, or another one like it if this one can't be brought to the front. None if
/// there is none any more.
async fn come_back(
    window: WindowHandle<Root>,
    backend: &Arc<dyn Backend>,
    cx: &mut AsyncApp,
) -> Option<WindowHandle<Root>> {
    let can = window.update(cx, |_, window, _| can_come_back(window));
    if can.ok()? || ENDS.get() {
        return Some(window);
    }
    let Some(next) = open(backend.clone(), cx).await else {
        return Some(window);
    };
    let like = window.update(cx, |root, old, _| {
        // Only now: with the last window the app would end.
        old.remove_window();
        root.whereabouts()
    });
    let filled = next.update(cx, |root, window, cx| {
        if let Ok(like) = like {
            root.go_on(like, window, cx);
        }
    });
    filled.ok().map(|()| next)
}

/// Brings the window to the front, also out of the tray.
fn show(window: &WindowHandle<Root>, cx: &mut AsyncApp) -> Option<()> {
    window.update(cx, |_, window, _| bring_back(window)).ok()
}

/// On its way out it doesn't come back.
fn bring_back(window: &gpui::Window) {
    if !ENDS.get() {
        show_window(window);
        window.activate_window();
    }
}

/// What its close button does.
pub fn close(window: &gpui::Window, backend: &Arc<dyn Backend>, cx: &App) {
    if backend.closes_to_tray() {
        hide(window);
    } else if let Some(window) = window.window_handle().downcast() {
        ask_and_quit(window, backend.clone(), cx);
    }
}

actions!(
    window,
    [Quit, Close, Minimize, Zoom, HideApp, HideOthers, ShowAll]
);

/// The menus at the top of the screen, with the keys everybody knows from other apps.
fn add_menus(window: WindowHandle<Root>, backend: &Arc<dyn Backend>, cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-w", Close, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-h", HideApp, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
    ]);
    let quitting = backend.clone();
    cx.on_action(move |_: &Quit, cx| ask_and_quit(window, quitting.clone(), cx));
    // An action comes while the window is in use.
    let closing = backend.clone();
    cx.on_action(move |_: &Close, cx| {
        let backend = closing.clone();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                if !close_other(window) {
                    close(window, &backend, cx);
                }
            });
        });
    });
    cx.on_action(move |_: &Minimize, cx| {
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| {
                if !minimize_other(window) {
                    window.minimize_window();
                }
            });
        });
    });
    cx.on_action(move |_: &Zoom, cx| {
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| window.zoom_window());
        });
    });
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());

    // The first one gets the name of the app.
    cx.set_menus([
        Menu::new(TITLE).items([
            MenuItem::action("Hide Tandem Launcher", HideApp),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Tandem Launcher", Quit),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
            MenuItem::action("Close", Close),
        ]),
    ]);
}

/// Hides the window at once. The app ends when `Event::End` comes.
fn quit(window: &gpui::Window, backend: &Arc<dyn Backend>) {
    if backend.quit() {
        ENDS.set(true);
        hide(window);
    }
}

/// Quits, but asks first if that closes Roblox windows.
pub fn ask_and_quit(window: WindowHandle<Root>, backend: Arc<dyn Backend>, cx: &App) {
    thread_local! {
        static ASKING: Cell<bool> = const { Cell::new(false) };
    }
    if ENDS.get() || ASKING.replace(true) {
        return;
    }
    cx.spawn(async move |cx| {
        let running = backend.running();
        let quits = running == 0
            || if ASKS_IN_WINDOW {
                ask_in(window, running, cx).await
            } else {
                let (sender, answer) = tokio::sync::oneshot::channel();
                // The box blocks its thread until it is answered.
                thread::spawn(move || sender.send(message::ask_to_quit(running)));
                answer.await.unwrap_or(false)
            };
        ASKING.set(false);
        if quits {
            // Fails only if the window is gone, and the app with it.
            let _ = window.update(cx, |_, window, _| quit(window, &backend));
        }
    })
    .detach();
}

/// The same question as `message::ask_to_quit`, for where the system has none. False if
/// it wasn't answered.
async fn ask_in(window: WindowHandle<Root>, running: usize, cx: &mut AsyncApp) -> bool {
    let more = match running {
        1 => "The Roblox window of 1 account closes too.".to_owned(),
        _ => format!("The Roblox windows of {running} accounts close too."),
    };
    let asked = window.update(cx, |_, window, cx| {
        bring_back(window);
        let answers = [PromptButton::cancel("Cancel"), PromptButton::ok("Quit")];
        let text = "Quit Tandem Launcher?";
        window.prompt(PromptLevel::Warning, text, Some(&more), &answers, cx)
    });
    match asked {
        Ok(answer) => answer.await == Ok(1),
        Err(_) => false,
    }
}
