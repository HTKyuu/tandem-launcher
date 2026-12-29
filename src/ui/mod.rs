//! The window. Everything in it is drawn from one state, `Root`, and each part
//! has a file of its own that adds to it.

mod accounts;
mod automation;
mod dock;
mod draw;
mod face;
pub mod field;
mod frame;
mod friends;
mod games;
mod groups;
mod heavy;
mod home;
mod icons;
mod menu;
mod motion;
mod notices;
mod parts;
mod perf;
mod reorder;
mod settings;
mod side;
mod stat;
mod stay;
mod store;
mod theme;
mod wardrobe;
mod words;

use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    AnyElement, AnyView, App, ClipboardItem, Context, Div, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, Render, Role, ScrollHandle, SharedString, Stateful, WeakEntity,
    Window, WindowControlArea, div, prelude::*, px, relative,
};

use crate::app::snapshot::Snapshot;
use crate::app::{Backend, Event};
use crate::model::Account;
use crate::platform::shell::glass;
use crate::platform::{ASKS_IN_WINDOW, Behind, DRAWS_FRAME, HAS_MENU_BAR};
use draw::{Glide, Spot, Spots, mark, moved};
use icons::{Icon, icon};
use menu::{Act, Menu};
use motion::{Motion, fade, out};
use parts::{BOLD, MEDIUM, Press, Pressed, icon_button, press};
use store::{Change, Store};
use theme::{Colors, Look};

const FONT: &str = "Onest";
pub const TITLE_BAR: f32 = 50.;
/// Where the title starts on macOS, right of the buttons of the window.
const BESIDE_THE_LIGHTS: f32 = 84.;
/// Where those are, so that they are in the middle of the title bar.
pub const LIGHTS: (f32, f32) = (18., 18.);
const EVERY: Duration = Duration::from_secs(1);
const COPIED: Duration = Duration::from_millis(1500);
/// Roblox gets 5 seconds to close by itself.
const CLOSING: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Home,
    Games,
    Friends,
    Avatar,
    Automation,
    Performance,
    Settings,
}

const TABS: [(Tab, &str, Icon); 7] = [
    (Tab::Home, "Home", Icon::Home),
    (Tab::Games, "Games", Icon::Games),
    (Tab::Friends, "Friends", Icon::Friends),
    (Tab::Avatar, "Avatar", Icon::Shirt),
    (Tab::Automation, "Automation", Icon::Automation),
    (Tab::Performance, "Performance", Icon::Performance),
    (Tab::Settings, "Settings", Icon::Settings),
];

pub struct Root {
    backend: Arc<dyn Backend>,
    store: Store,
    look: Look,
    behind: Option<(Behind, bool)>,
    motion: Motion,
    faces: face::Faces,
    /// Has the focus when nothing else does, so that Escape is always heard.
    focus: FocusHandle,
    /// Who had it on the last frame.
    last_focus: Option<FocusHandle>,
    /// Those that others give the focus to.
    handles: HashMap<motion::Key, FocusHandle>,
    tab: Tab,
    /// A page only fades in after another one.
    has_switched: bool,
    scrolls: [ScrollHandle; 7],
    menu: Menu,
    notices: notices::Notices,
    home: home::Home,
    dock: dock::Dock,
    games: games::Games,
    friends: friends::Friends,
    wardrobe: wardrobe::Wardrobe,
    automations: automation::Automations,
    /// Whether the person is in this window.
    is_active: bool,
    perf: perf::Perf,
    settings: settings::Page,
    accounts: accounts::Accounts,
    side: side::Side,
    /// What was copied a moment ago, and how often so far.
    copied: HashMap<motion::Key, u64>,
    login_is_open: bool,
    /// The second click of a double-click hits nothing.
    ignores_double: bool,
    /// Whether the title bar is pressed, but not moved yet.
    holds_bar: bool,
    /// Whether anybody can see the window. Nothing is measured otherwise.
    is_seen: bool,
    is_ticking: bool,
    is_measuring: bool,
    measured_at: Option<Instant>,
    dock_spot: Spot,
}

/// Call it once, before the window opens.
pub fn prepare(cx: &mut App) {
    let fonts = [
        include_bytes!("../../assets/fonts/Onest-400.ttf") as &'static [u8],
        include_bytes!("../../assets/fonts/Onest-500.ttf"),
        include_bytes!("../../assets/fonts/Onest-600.ttf"),
    ];
    let fonts = fonts.map(Cow::Borrowed).to_vec();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        // Then the texts are in the font of the system.
        eprintln!("the font can't be used: {error}");
    }
    field::bind_keys(cx);
    if ASKS_IN_WINDOW {
        cx.set_prompt_builder(frame::ask);
    }
}

impl Root {
    pub fn new(backend: Arc<dyn Backend>, window: &mut Window, cx: &mut Context<Root>) -> Root {
        let look = Look::new(Default::default(), Default::default(), is_light(window), 0);
        cx.set_global(look);
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        cx.observe_window_bounds(window, |root, _, cx| {
            root.cancel_drag(cx);
        })
        .detach();
        cx.observe_window_activation(window, |root, window, cx| {
            let is_active = window.is_window_active();
            root.is_active = is_active;
            root.notices_active(is_active, cx);
            if !is_active {
                root.cancel_drag(cx);
            }
            if is_active {
                // Something in the system may be different now.
                root.behind = None;
                root.backend.check_again();
                root.ask_preview(cx);
            }
            cx.notify();
        })
        .detach();
        let this = cx.weak_entity();
        window
            .observe_window_visibility(move |visibility, _, cx| {
                // Gone only when the app ends.
                let _ = this.update(cx, |root, cx| root.seen(visibility.is_visible(), cx));
            })
            .detach();

        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let c = look.page;
        let mut root = Root {
            backend,
            store: Store::default(),
            look,
            behind: None,
            motion: Motion::default(),
            faces: face::Faces::default(),
            focus,
            last_focus: None,
            handles: HashMap::new(),
            tab: Tab::Home,
            has_switched: false,
            scrolls: Default::default(),
            menu: Menu::new(cx),
            notices: notices::Notices::default(),
            home: home::Home::default(),
            dock: dock::Dock::new(),
            games: games::Games::new(c, window, cx),
            friends: friends::Friends::default(),
            wardrobe: wardrobe::Wardrobe::new(c, window, cx),
            automations: automation::Automations::new(c, window, cx),
            is_active: window.is_window_active(),
            perf: perf::Perf::default(),
            settings: settings::Page::default(),
            accounts: accounts::Accounts::new(c, window, cx),
            side: side::Side::new(cx),
            copied: HashMap::new(),
            login_is_open: false,
            ignores_double: false,
            holds_bar: false,
            is_seen: true,
            is_ticking: false,
            is_measuring: false,
            measured_at: None,
            dock_spot: Spot::default(),
        };
        root.notices_active(window.is_window_active(), cx);
        root
    }

    /// What another window needs to go on in place of this one.
    pub fn whereabouts(&self) -> (Option<Snapshot>, Tab) {
        (self.store.state().cloned(), self.tab)
    }

    pub fn go_on(
        &mut self,
        (state, tab): (Option<Snapshot>, Tab),
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        if let Some(state) = state {
            self.take(state, window, cx);
        }
        self.open_tab(tab, window, cx);
    }

    /// What comes from the backend. What has to do with the window itself is up to
    /// the caller.
    pub fn hear(&mut self, event: Event, window: &mut Window, cx: &mut Context<Root>) {
        match event {
            Event::State(state) => self.take(*state, window, cx),
            Event::Notice(text) => self.notice(text, cx),
            Event::Open | Event::Quit | Event::End => {}
        }
    }

    fn take(&mut self, state: Snapshot, window: &mut Window, cx: &mut Context<Root>) {
        let before = self.store.settings().clone();
        self.store.take(state);
        self.settings_changed(&before, window, cx);
        self.take_home(window, cx);
        self.take_dock();
        self.take_games(cx);
        self.take_friends();
        self.take_wardrobe();
        self.take_automations();
        self.take_perf(cx);
        self.take_settings();
        self.take_accounts(window, cx);
        self.take_side(window, cx);
        self.refresh_menu(window, cx);
        self.watch(cx);
        cx.notify();
    }

    /// Saves it. It shows at once.
    fn change(&mut self, change: Change, window: &mut Window, cx: &mut Context<Root>) {
        let before = self.store.settings().clone();
        if self.store.change(change) {
            self.save(window, cx);
        }
        self.settings_changed(&before, window, cx);
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let Some(settings) = self.store.to_save() else {
            return;
        };
        let answer = self.backend.save_settings(settings);
        cx.spawn_in(window, async move |root, cx| {
            // If it failed, a notice says so.
            let saved = answer.await.ok();
            let _ = root.update_in(cx, |root, window, cx| {
                let before = root.store.settings().clone();
                root.store.saved(saved);
                root.settings_changed(&before, window, cx);
                root.save(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn settings_changed(
        &mut self,
        before: &crate::model::Settings,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        let now = self.store.settings();
        let hides_names = now.streamer_mode && !before.streamer_mode;
        let is_other_limit = now.memory_warning != before.memory_warning;
        let are_others = now.automations != before.automations;
        let are_other_presets = now.presets != before.presets;
        if now.streamer_mode != before.streamer_mode {
            self.names_changed(cx);
        }
        if is_other_limit {
            self.home.heavy = Default::default();
            self.measured_at = None;
        }
        if hides_names {
            self.close_notices();
        }
        if are_others {
            self.take_automations();
        }
        if are_other_presets {
            self.take_wardrobe();
        }
        if !self.store.settings().developer_mode && self.side.has_logs() {
            self.close_side(window, cx);
        }
    }

    /// Fits everything to the theme and the transparency. Runs before every frame.
    fn dress(&mut self, window: &Window, cx: &mut Context<Root>) {
        let settings = self.store.settings();
        let (transparency, light) = (settings.transparency, is_light(window));
        let look = Look::new(settings.theme, settings.style, light, transparency);
        if look != self.look {
            self.look = look;
            cx.set_global(look);
            self.forget_faces(cx);
            for (field, colors) in [
                (&self.games.field, look.page),
                (&self.games.server_name, look.page),
                (&self.games.server_link, look.page),
                (&self.automations.name, look.page),
                (&self.wardrobe.name, look.page),
                (&self.wardrobe.search, look.page),
                (&self.accounts.search, look.solid),
            ] {
                field.update(cx, |field, _| field.colors = colors);
            }
        }
        let allowed = self
            .store
            .state()
            .is_none_or(|state| state.windows_transparency);
        let behind = (Behind::at(transparency, allowed), !look.light);
        if self.behind != Some(behind) {
            self.behind = Some(behind);
            glass::put_behind(window, behind.0, behind.1);
        }
    }

    pub fn seen(&mut self, is_seen: bool, cx: &mut Context<Root>) {
        if is_seen == self.is_seen {
            return;
        }
        self.is_seen = is_seen;
        if is_seen {
            self.perf_restart(cx);
            self.tick(cx);
            self.watch(cx);
        }
        // Nothing is drawn while it isn't seen, so that wouldn't notice.
        self.mind_preview(cx);
        cx.notify();
    }

    /// Starts the clock if there is something that changes every second.
    fn watch(&mut self, cx: &mut Context<Root>) {
        if self.is_ticking || !self.has_ticks() {
            return;
        }
        self.is_ticking = true;
        cx.spawn(async move |root: WeakEntity<Root>, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let goes_on = root.update(cx, |root, cx| {
                    root.is_ticking = root.has_ticks();
                    if root.is_ticking {
                        root.tick(cx);
                    }
                    root.is_ticking
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn has_ticks(&self) -> bool {
        self.is_seen
            && (self.home_has_time()
                || self.home_measures()
                || self.perf_measures()
                || matches!(self.tab, Tab::Friends | Tab::Avatar)
                || self.automation_has_time()
                || self.side.is_open())
    }

    fn tick(&mut self, cx: &mut Context<Root>) {
        if self.tab == Tab::Friends {
            self.ask_friends(cx);
        }
        if self.tab == Tab::Avatar {
            self.ask_wardrobe(cx);
        }
        if self.perf_measures() || self.side.has_details() || self.home_looks_again() {
            self.measure(cx);
        }
        self.ask_side(cx);
        self.ask_preview(cx);
        cx.notify();
    }

    /// Asks what the running accounts use. One answer is for all who show it.
    fn measure(&mut self, cx: &mut Context<Root>) {
        if std::mem::replace(&mut self.is_measuring, true) {
            return;
        }
        self.measured_at = Some(Instant::now());
        let answer = self.backend.load();
        cx.spawn(async move |root, cx| {
            let load = answer.await.ok().flatten();
            let _ = root.update(cx, |root, cx| {
                root.is_measuring = false;
                if let Some(load) = load {
                    root.take_load(&load);
                    root.home_load(&load);
                    root.side_load(&load);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// By the name it has in the address of a demo.
    #[cfg(feature = "demo")]
    pub fn show_tab(&mut self, name: &str, window: &mut Window, cx: &mut Context<Root>) {
        let tab = TABS
            .iter()
            .find(|(_, label, _)| label.eq_ignore_ascii_case(name));
        if let Some((tab, ..)) = tab {
            self.open_tab(*tab, window, cx);
        }
    }

    fn open_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Root>) {
        if tab == self.tab {
            return;
        }
        self.close_side(window, cx);
        self.leave_automation(window, cx);
        self.leave_wardrobe(window, cx);
        self.tab = tab;
        self.has_switched = true;
        if tab == Tab::Performance {
            self.perf_restart(cx);
        }
        if tab == Tab::Friends {
            self.ask_friends(cx);
        }
        if tab == Tab::Avatar {
            self.ask_wardrobe(cx);
            self.load_items(cx);
        }
        self.watch(cx);
        cx.notify();
    }

    fn scroll_of(&self, tab: Tab) -> ScrollHandle {
        let at = TABS.iter().position(|one| one.0 == tab);
        self.scrolls[at.unwrap_or(0)].clone()
    }

    /// The same one every time.
    fn handle(&mut self, kind: &'static str, id: u64, cx: &mut Context<Root>) -> FocusHandle {
        let new = || cx.focus_handle();
        self.handles.entry((kind, id)).or_insert_with(new).clone()
    }

    fn focus_on(
        &mut self,
        kind: &'static str,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        let handle = self.handle(kind, id, cx);
        handle.focus(window, cx);
    }

    /// Opens the login window, also to log in again. Does nothing while one is
    /// open.
    fn open_login(&mut self, cx: &mut Context<Root>) {
        if std::mem::replace(&mut self.login_is_open, true) {
            return;
        }
        let closed = self.backend.add_account();
        cx.spawn(async move |root, cx| {
            // An error means that the app is ending.
            let _ = closed.await;
            let _ = root.update(cx, |root, cx| {
                root.login_is_open = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// `Add account`. Says so while the login window is open.
    fn add_account_button(
        &mut self,
        id: &'static str,
        c: &Colors,
        cx: &mut Context<Root>,
    ) -> Press {
        let is_open = self.login_is_open;
        let text = if is_open {
            "Login window is open"
        } else {
            "Add account"
        };
        let hover = c.hover;
        let focus = self.handle(id, 0, cx);
        press(id, c)
            .focus(&focus)
            .off(is_open)
            .gap(px(10.))
            .py(px(9.))
            .px(px(12.))
            .rounded(px(8.))
            .bg(c.soft)
            .shadow(c.rim())
            .font_weight(MEDIUM)
            .when(is_open, |button| button.text_color(c.mute))
            .when(!is_open, |button| {
                button.hover(move |style| style.bg(hover))
            })
            .aria_label(text)
            .on_press(cx.listener(|root, pressed: &Pressed, _, cx| {
                // The second click of a double-click may belong to what was here
                // before.
                if pressed.count <= 1 {
                    root.open_login(cx);
                }
            }))
            .child(icon(Icon::Plus))
            .child(text)
    }

    /// Copies something. Its icon becomes a check mark for a moment. Off without a
    /// text.
    fn copy_button(
        &mut self,
        key: motion::Key,
        label: &'static str,
        c: &Colors,
        content: impl IntoElement,
        text: Option<impl Fn(&Root) -> String + 'static>,
        cx: &mut Context<Root>,
    ) -> Press {
        let is_done = self.copied.contains_key(&key);
        let done = self
            .motion
            .to(("copied", hash(key)), f32::from(is_done), out(160));
        let hover = c.hover;
        let is_off = text.is_none();
        let one = |shape, there: f32| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(icon(shape).opacity(there).scale(0.8 + 0.2 * there))
        };
        let icons = div()
            .relative()
            .flex_none()
            .size(px(15.))
            .child(one(Icon::Copy, 1. - done))
            .child(one(Icon::Check, done));
        press(key, c)
            .off(is_off)
            .round(6.)
            .min_h(px(28.))
            .px(px(7.))
            .gap(px(7.))
            .rounded(px(6.))
            .aria_label(format!("Copy {label}"))
            .when(!is_off, |button| button.hover(move |style| style.bg(hover)))
            .when_some(text, |button, text| {
                button.on_press(cx.listener(move |root, _, _, cx| {
                    let text = text(root);
                    root.copy(key, text, cx);
                }))
            })
            .child(content)
            .child(icons)
    }

    fn copy(&mut self, key: motion::Key, text: String, cx: &mut Context<Root>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let times = self.copied.get(&key).map_or(1, |times| times + 1);
        self.copied.insert(key, times);
        cx.spawn(async move |root, cx| {
            cx.background_executor().timer(COPIED).await;
            let _ = root.update(cx, |root, cx| {
                // Not if it was copied again meanwhile.
                if root.copied.get(&key) == Some(&times) {
                    root.copied.remove(&key);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Root>) {
        match act {
            Act::Details(user_id) => self.open_details(user_id, window, cx),
            Act::Logs(user_id) => self.open_logs(user_id, window, cx),
            Act::Hide(user_ids, hidden) => self.backend.set_hidden(user_ids, hidden),
            Act::Rejoin(user_ids, same_server) => self.backend.rejoin(user_ids, same_server),
            Act::Close(user_ids) => {
                for user_id in user_ids {
                    self.close_roblox(user_id, cx);
                }
            }
        }
        cx.notify();
    }

    fn close_roblox(&mut self, user_id: u64, cx: &mut Context<Root>) {
        // It can be asked for again while it closes.
        let since = Instant::now();
        self.home.closing.insert(user_id, since);
        // What goes wrong comes as a notice.
        drop(self.backend.close_running(user_id));
        cx.spawn(async move |root, cx| {
            cx.background_executor().timer(CLOSING).await;
            let _ = root.update(cx, |root, cx| {
                // It is still there, so it can be tried again.
                if root.home.closing.get(&user_id) == Some(&since) {
                    root.home.closing.remove(&user_id);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Closes what is on top.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        if self.cancel_drag(cx) || self.close_list(window, cx) {
            return;
        }
        if self.menu.is_open {
            return self.close_menu(window, cx);
        }
        if self.escape_accounts(window, cx) {
            return;
        }
        if self.side.is_open() {
            return self.close_side(window, cx);
        }
        if self.tab == Tab::Games && self.close_server_form(window, cx) {
            return;
        }
        if self.escape_automation(window, cx) {
            return;
        }
        self.escape_wardrobe(window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Root>) {
        match event.keystroke.key.as_str() {
            "escape" => self.escape(window, cx),
            "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
            "tab" => window.focus_next(cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Whatever had the focus may be gone. Then nobody would hear a key.
    fn keep_focus(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        // A question over the window has it until it is answered.
        if window.has_active_prompt() {
            return;
        }
        let now = window.focused(cx);
        // One that only just got it isn't on the last frame yet.
        let is_old = now.is_some() && now == self.last_focus;
        if now.is_none() || is_old && !self.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        self.last_focus = window.focused(cx);
    }

    fn title_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> impl IntoElement + use<> {
        let c = self.look.page;
        let is_maximized = window.is_maximized();
        let faces = self.draw_faces(window, cx);
        // macOS draws its own ones at the left, but not in full screen.
        let left = match HAS_MENU_BAR && !window.is_fullscreen() {
            true => BESIDE_THE_LIGHTS,
            false => 18.5,
        };
        let (label, shape) = match is_maximized {
            true => ("Restore", Icon::Restore),
            false => ("Maximize", Icon::Maximize),
        };
        let bar = div()
            .id("title-bar")
            .when(DRAWS_FRAME, |bar| self.moves_window(bar, cx));
        type Does = fn(&mut Root, &mut Window, &mut Context<Root>);
        let button = |id: &'static str, label: &'static str, shape, area, does: Does| {
            icon_button(id, &c, label, shape)
                .w(px(32.))
                .h(px(30.))
                .skipped(true)
                .no_ring()
                .occlude()
                .window_control_area(area)
                // Windows presses them itself.
                .when(DRAWS_FRAME, |button| {
                    button.on_press(cx.listener(move |root, _: &Pressed, window, cx| {
                        does(root, window, cx);
                    }))
                })
        };
        bar.flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(TITLE_BAR))
            .pl(px(left))
            .pr(px(10.))
            .window_control_area(WindowControlArea::Drag)
            // Only Windows moves the window by itself there.
            .when(HAS_MENU_BAR, |bar| {
                bar.on_mouse_down(MouseButton::Left, |event, window, _| {
                    match event.click_count {
                        2 => window.titlebar_double_click(),
                        _ => window.start_window_move(),
                    }
                })
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(px(9.))
                    .text_size(px(14.5))
                    .font_weight(BOLD)
                    .child(div().mt(px(1.)).child(icon(Icon::Logo).size(19.)))
                    .child("Tandem Launcher"),
            )
            .child(faces)
            .when(!HAS_MENU_BAR && frame::has_own_buttons(window), |bar| {
                bar.child(
                    div()
                        .flex()
                        .gap(px(2.))
                        .child(button(
                            "minimize",
                            "Minimize",
                            Icon::Minimize,
                            WindowControlArea::Min,
                            |_, window, _| window.minimize_window(),
                        ))
                        .child(button(
                            "maximize",
                            label,
                            shape,
                            WindowControlArea::Max,
                            |_, window, _| window.zoom_window(),
                        ))
                        .child(button(
                            "close",
                            "Close",
                            Icon::X,
                            WindowControlArea::Close,
                            |root, window, cx| crate::window::close(window, &root.backend, cx),
                        )),
                )
            })
    }

    /// Makes the bar move the window, as people know it from other apps. That begins only
    /// with a real move, or a double-click would never arrive.
    fn moves_window(&self, bar: Stateful<Div>, cx: &mut Context<Root>) -> Stateful<Div> {
        bar.on_mouse_down(
            MouseButton::Left,
            cx.listener(|root, event: &MouseDownEvent, window, _| {
                root.holds_bar = event.click_count == 1;
                if event.click_count == 2 {
                    window.zoom_window();
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|root, _, _, _| root.holds_bar = false),
        )
        .on_mouse_down(MouseButton::Right, |event, window, _| {
            window.show_window_menu(event.position);
        })
        .on_mouse_move(cx.listener(|root, event: &MouseMoveEvent, window, _| {
            if std::mem::take(&mut root.holds_bar) && event.dragging() {
                window.start_window_move();
            }
        }))
    }

    fn navigation(&mut self, cx: &mut Context<Root>) -> impl IntoElement + use<> {
        let c = self.look.page;
        let spots = Spots::default();
        let chosen = TABS
            .iter()
            .position(|(tab, ..)| *tab == self.tab)
            .unwrap_or(0);
        let handles: Vec<_> = (0..TABS.len())
            .map(|i| self.handle("tab", i as u64, cx))
            .collect();
        let buttons = TABS.iter().enumerate().map(|(i, &(tab, name, shape))| {
            let (is_on, fg) = (i == chosen, c.fg);
            press(name, &c)
                .focus(&handles[i])
                .skipped(!is_on)
                .role(Role::Tab)
                .aria_label(name)
                .aria_selected(is_on)
                .h(px(34.))
                .w_full()
                .px(px(10.))
                .gap(px(10.))
                .rounded(px(8.))
                .font_weight(MEDIUM)
                .text_color(if is_on { c.fg } else { c.mute })
                .hover(move |style| style.text_color(fg))
                .on_press(cx.listener(move |root, _, window, cx| root.open_tab(tab, window, cx)))
                .child(mark(&spots, i))
                .child(icon(shape))
                .child(name)
        });
        let buttons: Vec<_> = buttons.collect();
        div()
            .id("tabs")
            .role(Role::TabList)
            .flex_none()
            .w(px(156.))
            .py(px(4.))
            .px(px(10.))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(Glide {
                        id: "tab-light".into(),
                        spots,
                        chosen,
                        color: c.sel,
                        radius: 8.,
                        shadow: c.rim_on(),
                        moves: !self.motion.keys && !self.motion.reduced,
                    })
                    .children(buttons),
            )
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                let next = match event.keystroke.key.as_str() {
                    "down" | "right" => (chosen + 1) % TABS.len(),
                    "up" | "left" => (chosen + TABS.len() - 1) % TABS.len(),
                    "home" => 0,
                    "end" => TABS.len() - 1,
                    _ => return,
                };
                cx.stop_propagation();
                root.open_tab(TABS[next].0, window, cx);
                root.focus_on("tab", next as u64, window, cx);
            }))
    }

    fn page(&mut self, window: &mut Window, cx: &mut Context<Root>) -> AnyElement {
        let c = self.look.page;
        let at = TABS
            .iter()
            .position(|(tab, ..)| *tab == self.tab)
            .unwrap_or(0);
        let first = if self.has_switched { 0. } else { 1. };
        // The list and each automation come in like pages.
        let inside = self.automations.open().unwrap_or(0) * TABS.len() as u64;
        let there = self
            .motion
            .from(("page", inside + at as u64), first, 1., fade(180));
        let (id, content) = match self.tab {
            // Only its list scrolls.
            Tab::Games => {
                let page = self.draw_games(window, cx);
                return enter(page, there, self.motion.reduced);
            }
            Tab::Home => ("home", self.draw_home(window, cx)),
            Tab::Friends => ("friends", self.draw_friends(window, cx)),
            Tab::Avatar => ("avatar", self.draw_wardrobe(window, cx)),
            Tab::Automation => ("automation", self.draw_automation(window, cx)),
            Tab::Performance => ("performance", self.draw_perf(window, cx)),
            Tab::Settings => ("settings", self.draw_settings(window, cx)),
        };
        let content = content.pt(px(4.)).pr(px(18.)).pb(px(14.)).pl(px(12.));
        let page = parts::scroll(id, &self.scrolls[at], &c, !self.motion.reduced, content);
        enter(page.size_full(), there, self.motion.reduced)
    }
}

/// A page comes from a little below.
fn enter(page: Div, there: f32, reduced: bool) -> AnyElement {
    let down = if reduced { 0. } else { 6. * (1. - there) };
    moved(page).opacity(there).by(0., down).into_any_element()
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.dress(window, cx);
        self.motion.reduced = cx.reduce_motion();
        self.motion
            .begin(Instant::now(), window.last_input_was_keyboard());
        self.keep_focus(window, cx);
        self.mind_preview(cx);
        let c = self.look.page;
        let is_known = self.store.state().is_some();
        let is_covered = self.accounts.is_all_open;

        let title = self.title_bar(window, cx);
        let navigation = self.navigation(cx);
        let page = is_known.then(|| self.page(window, cx));
        let dock = is_known.then(|| self.draw_dock(window, cx));
        let dock_spot = self.dock_spot.clone();
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(navigation)
                    .child(div().flex_1().min_w_0().h_full().children(page)),
            )
            .child(
                div()
                    .flex_none()
                    .relative()
                    .children(dock)
                    .child(measure_to(dock_spot)),
            );
        let base = div()
            .size_full()
            .flex()
            .flex_col()
            .child(title)
            .child(moved(body.w_full()).inert(is_covered));

        let above = [
            self.draw_side(window, cx),
            self.draw_popover(window, cx),
            self.draw_all_accounts(window, cx),
            self.draw_games_to_choose(window, cx),
            self.draw_servers_to_choose(window, cx),
            self.draw_dragged(window, cx),
            self.draw_menu(window, cx)
                .map(IntoElement::into_any_element),
        ];
        let bottom = f32::from(self.dock_spot.get().size.height);
        let notices = self.draw_notices(bottom, cx);
        if self.motion.end() {
            window.request_animation_frame();
        }

        let edges = frame::edges(window);
        frame::framed(div(), window, &c)
            .id("root")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Root::hear_key))
            .on_modifiers_changed(cx.listener(Root::hear_modifiers))
            .on_key_down(cx.listener(Root::key))
            .capture_any_mouse_down(cx.listener(|root, event: &MouseDownEvent, _, cx| {
                if event.click_count > 1 && root.ignores_double {
                    cx.stop_propagation();
                }
                if event.click_count == 1 {
                    root.ignores_double = false;
                }
            }))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(c.glass)
            .text_color(c.fg)
            .font_family(FONT)
            .text_size(px(13.))
            .line_height(relative(1.4))
            .child(moved(base).glow(c.glow()))
            .children(above.into_iter().flatten())
            .children(notices)
            .children(edges)
    }
}

/// Keeps where the parent is.
fn measure_to(spot: Spot) -> impl IntoElement {
    gpui::canvas(move |bounds, _, _| spot.set(bounds), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

fn is_light(window: &Window) -> bool {
    use gpui::WindowAppearance::{Light, VibrantLight};
    matches!(window.appearance(), Light | VibrantLight)
}

/// The time on the clock, as the backend counts it.
fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as u64)
}

fn hash(key: motion::Key) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

/// `Nova (@nova)`.
fn full_name(account: &Account) -> SharedString {
    match account.name.is_empty() {
        true => account.display_name.clone().into(),
        false => format!("{} (@{})", account.display_name, account.name).into(),
    }
}

/// The small text that comes when the pointer rests on something.
fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| {
        let text = text.clone();
        cx.new(|_| Tip(text)).into()
    }
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.global::<Look>().solid;
        div()
            .font_family(FONT)
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(c.fg)
            .max_w(px(360.))
            .py(px(4.))
            .px(px(8.))
            .border_1()
            .border_color(c.edge)
            .rounded(px(7.))
            .bg(c.over)
            .child(self.0.clone())
    }
}

/// The name of a page.
fn heading(text: &'static str) -> Div {
    div().text_size(px(14.)).font_weight(BOLD).child(text)
}

/// What stands in the middle while there is nothing else.
fn nothing(text: &'static str, line: Option<&'static str>, c: &Colors) -> Div {
    div()
        .py(px(44.))
        .flex()
        .flex_col()
        .items_center()
        .text_color(c.mute)
        .child(
            div()
                .text_size(px(14.))
                .font_weight(MEDIUM)
                .text_color(c.fg)
                .child(text),
        )
        .children(line)
}

type Listener<T> = Rc<dyn Fn(&T, &mut Window, &mut App)>;
