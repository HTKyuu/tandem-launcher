//! The play bar: the accounts, the game, the place ID and Play.

use std::time::Duration;

use gpui::{
    AnyElement, Bounds, Context, DispatchPhase, Div, Entity, Focusable, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ScrollHandle, Task, Window,
    div, point, prelude::*, px,
};

use super::draw::{Spot, Spots, mark, moved};
use super::face::{Bite, Shape};
use super::field::{self, Field, shine};
use super::groups::still_starting;
use super::icons::{Icon, icon};
use super::motion::{fade, out};
use super::parts::{BOLD, MEDIUM, Press, Pressed, Typed, bar, digits, name, plain_button, press};
use super::reorder::{self, lines, nearest};
use super::store::Change;
use super::theme::{Colors, shadow};
use super::{Root, Tab, full_name, measure_to, tip};
use crate::link::{PlaceError, parse_place};
use crate::lock::LockState;
use crate::model::{Account, Game};

const MOST_FACES: usize = 5;
const CLOSE_ROBLOX_ONCE: &str = "Close Roblox once so several windows can work.";
// The same sentences as in notices.rs.
const NOT_A_PLACE: &str = "That's not a place ID or game link.";
const PRIVATE_SERVER: &str = "Private server links don't work here yet.";
/// Without a key for this long, the person has finished typing.
const PAUSE: Duration = Duration::from_millis(600);
const GAP: f32 = 6.;
const CHIP: f32 = 32.;
/// How high the accounts get before they scroll.
const HIGHEST: f32 = 108.;
const LIST_ROW: f32 = 34.;
const LIST_ROWS: usize = 6;

pub struct Dock {
    pub field: Entity<Field>,
    has_place: bool,
    is_starting: bool,
    /// Asks first, because the accounts may not fit. Only as long as the choice is
    /// still the one that was asked about.
    crowd: Option<(String, Chosen)>,
    /// The order a person chose, until the backend has answered. It goes on top of
    /// whatever comes from there, so nothing undoes it.
    order: Option<Vec<u64>>,
    is_ordering: bool,
    /// Whether the bar says what is wrong with the text in the field.
    explains: bool,
    pause: Option<Task<()>>,
    scroll: ScrollHandle,
    /// How high the accounts are when they are open.
    unfolded: Spot,
    spots: Spots,
    drag: Option<Drag>,
    landing: Option<Landing>,
    /// From the start of a drag to the next press: letting go isn't a click.
    ignores_click: bool,
    list: List,
}

/// What Play would start now.
type Chosen = (String, Vec<u64>, Vec<u64>);

/// An account that is held, and dragged once the pointer has moved a bit.
struct Drag {
    user_id: u64,
    start: Point<Pixels>,
    pointer: Point<Pixels>,
    /// None until it is really dragged.
    way: Option<Way>,
}

struct Way {
    /// From the corner of the account to the pointer.
    grip: Point<Pixels>,
    /// The accounts in the order they had at the start.
    ids: Vec<u64>,
    from: usize,
    /// Where it would go now.
    place: usize,
    /// For each place it could have: the corners of all, in that order.
    corners: Vec<Vec<Point<Pixels>>>,
    size: gpui::Size<Pixels>,
    last_scroll: Option<std::time::Instant>,
}

/// The account that was let go glides to its place.
struct Landing {
    user_id: u64,
    from: Point<Pixels>,
}

/// The games to choose from, above their field.
struct List {
    is_open: bool,
    lit: Option<usize>,
    typed: Typed,
    spot: Spot,
    scroll: ScrollHandle,
}

impl Dock {
    pub fn new(c: Colors, window: &mut Window, cx: &mut Context<Root>) -> Dock {
        let field = cx.new(|cx| Field::new("Place ID", "Paste a place ID or link", c, cx));
        cx.subscribe_in(&field, window, |root, _, event, window, cx| match event {
            field::Event::Changed => {
                root.dock.pause = Some(cx.spawn(async move |root, cx| {
                    cx.background_executor().timer(PAUSE).await;
                    let _ = root.update(cx, |root, cx| root.explain(cx));
                }));
                cx.notify();
            }
            field::Event::Left => root.explain(cx),
            field::Event::Enter => root.start(false, window, cx),
        })
        .detach();
        Dock {
            field,
            has_place: false,
            is_starting: false,
            crowd: None,
            order: None,
            is_ordering: false,
            explains: false,
            pause: None,
            scroll: ScrollHandle::new(),
            unfolded: Spot::default(),
            spots: Spots::default(),
            drag: None,
            landing: None,
            ignores_click: false,
            list: List {
                is_open: false,
                lit: None,
                typed: Typed::default(),
                spot: Spot::default(),
                scroll: ScrollHandle::new(),
            },
        }
    }
}

/// The place in what was typed, if it can be played.
pub fn place_in(text: &str) -> Option<u64> {
    parse_place(text).ok().flatten()
}

/// Why a text can't be played. None if it can or if there is none.
fn problem_with(text: &str) -> Option<&'static str> {
    match parse_place(text) {
        Ok(_) => None,
        Err(PlaceError::PrivateServer) => Some(PRIVATE_SERVER),
        Err(PlaceError::NotAPlace) => Some(NOT_A_PLACE),
    }
}

/// What to say if so many accounts may not fit.
fn crowd(count: usize, room_for: usize, starting: usize) -> Option<String> {
    let more = room_for.saturating_sub(starting);
    if count <= more {
        return None;
    }
    let room = match more {
        0 => "This PC has no room for more.".to_owned(),
        _ => format!("This PC has room for about {more} more."),
    };
    Some(format!("{room} {count} may slow it down or close Roblox."))
}

/// The accounts in this order. As in the backend, those that aren't in it come
/// last.
fn in_order(accounts: &[Account], order: &[u64]) -> Vec<Account> {
    let place = |account: &Account| order.iter().position(|id| *id == account.user_id);
    let mut accounts = accounts.to_vec();
    accounts.sort_by_key(|account| place(account).unwrap_or(order.len()));
    accounts
}

impl Root {
    pub fn take_dock(&mut self, cx: &mut Context<Root>) {
        if !std::mem::replace(&mut self.dock.has_place, true) {
            let last = self.store.settings().last_place;
            let text = last.map_or(String::new(), |id| id.to_string());
            self.dock.field.update(cx, |field, cx| field.set(text, cx));
        }
        let accounts = self.players();
        let ids: Vec<u64> = accounts.iter().map(|one| one.user_id).collect();
        // With other accounts, or another order, the places don't fit any more.
        let fits = |drag: &Drag| match &drag.way {
            Some(way) => way.ids == ids,
            None => ids.contains(&drag.user_id),
        };
        self.dock.drag.take_if(|drag| !fits(drag));
        let games = self.saved_games().len();
        if games == 0 {
            self.dock.list.is_open = false;
        }
        // Another game isn't lit instead of one that is gone.
        self.dock.list.lit = self.dock.list.lit.filter(|lit| *lit < games);
    }

    pub fn saved_games(&self) -> &[Game] {
        self.store.state().map_or(&[], |state| &state.games)
    }

    /// The accounts in the order they are seen.
    fn players(&self) -> Vec<Account> {
        in_order(
            self.store.accounts(),
            self.dock.order.as_deref().unwrap_or_default(),
        )
    }

    fn can_select(&self) -> Vec<Account> {
        let mut players = self.players();
        players.retain(|account| !account.needs_login);
        players
    }

    fn selected(&self) -> Vec<Account> {
        let chosen = &self.store.settings().selected;
        let mut players = self.can_select();
        players.retain(|account| chosen.contains(&account.user_id));
        players
    }

    /// The place in the field.
    pub fn place(&self, cx: &Context<Root>) -> Option<u64> {
        place_in(self.dock.field.read(cx).text())
    }

    /// Puts a game into the bar.
    pub fn choose_place(&mut self, place_id: u64, cx: &mut Context<Root>) {
        let text = place_id.to_string();
        self.dock.field.update(cx, |field, cx| field.set(text, cx));
        self.dock.pause = None;
        cx.notify();
    }

    fn explain(&mut self, cx: &mut Context<Root>) {
        self.dock.pause = None;
        self.dock.explains = true;
        cx.notify();
    }

    fn select(&mut self, accounts: Vec<Account>, window: &mut Window, cx: &mut Context<Root>) {
        let ids = accounts.iter().map(|account| account.user_id).collect();
        self.change(Change::Selected(ids), window, cx);
    }

    fn click_player(&mut self, user_id: u64, window: &mut Window, cx: &mut Context<Root>) {
        if self.store.account(user_id).needs_login {
            return self.open_login(cx);
        }
        let before = self.selected();
        let was = |id: u64| before.iter().any(|one| one.user_id == id);
        let mut now = self.can_select();
        now.retain(|one| was(one.user_id) != (one.user_id == user_id));
        self.select(now, window, cx);
    }

    /// One at a time: the backend can't tell in which order two came. If it fails,
    /// a notice says so and the old order comes back.
    fn save_order(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let Some(order) = self.dock.order.clone() else {
            return;
        };
        if std::mem::replace(&mut self.dock.is_ordering, true) {
            return;
        }
        let answer = self.backend.order_accounts(order.clone());
        cx.spawn_in(window, async move |root, cx| {
            let state = answer.await.ok().flatten();
            let _ = root.update_in(cx, |root, window, cx| {
                root.dock.is_ordering = false;
                let failed = state.is_none();
                if failed || root.dock.order.as_ref() == Some(&order) {
                    root.dock.order = None;
                }
                if let Some(state) = state {
                    root.take(state, window, cx);
                }
                root.save_order(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn can_play(&self, cx: &Context<Root>) -> bool {
        let is_held = self
            .store
            .state()
            .is_some_and(|state| state.lock == LockState::Held);
        !self.dock.is_starting && is_held && !self.selected().is_empty() && self.place(cx).is_some()
    }

    fn chosen(&self, cx: &Context<Root>) -> Chosen {
        let text = self.dock.field.read(cx).text().to_owned();
        let selected = self.selected().iter().map(|one| one.user_id).collect();
        let running = self.running().iter().map(|one| one.user_id).collect();
        (text, selected, running)
    }

    /// `is_sure`: also if they may not fit.
    fn start(&mut self, is_sure: bool, window: &mut Window, cx: &mut Context<Root>) {
        if !self.can_play(cx) {
            return;
        }
        self.dock.is_starting = true;
        cx.notify();
        let place = self.dock.field.read(cx).text().to_owned();
        cx.spawn_in(window, async move |root, cx| {
            // The first account may get the only window, so the order comes first.
            while root
                .update(cx, |root, _| root.dock.is_ordering)
                .unwrap_or(false)
            {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
            let load = root.update(cx, |root, _| (!is_sure).then(|| root.backend.load()));
            let load = match load {
                Ok(Some(load)) => load.await.ok().flatten(),
                _ => None,
            };
            let accepted = root.update(cx, |root, cx| {
                let chosen = root.chosen(cx);
                let is_new = |id: &&u64| !chosen.2.contains(id);
                let count = chosen.1.iter().filter(is_new).count();
                let starting = still_starting(root.running());
                // Not knowing it is no reason not to play.
                let text = load.and_then(|load| crowd(count, load.room_for as usize, starting));
                match text.filter(|_| count > 0) {
                    Some(text) => {
                        root.dock.crowd = Some((text, chosen));
                        None
                    }
                    None => {
                        root.dock.crowd = None;
                        Some(root.backend.play(chosen.1, place))
                    }
                }
            });
            let accepted = match accepted {
                Ok(Some(accepted)) => Some(accepted.await.unwrap_or(false)),
                _ => None,
            };
            let _ = root.update_in(cx, |root, window, cx| {
                root.dock.is_starting = false;
                match accepted {
                    Some(true) => root.open_tab(Tab::Home, window, cx),
                    // A notice says why.
                    Some(false) if root.handle("play", 0, cx).is_focused(window) => {
                        root.dock.field.focus_handle(cx).focus(window, cx);
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn draw_dock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> impl IntoElement + use<> {
        let c = self.look.page;
        let text = self.dock.field.read(cx).text().to_owned();
        let problem = problem_with(&text);
        if problem.is_none() {
            // The next wrong text has to wait for a pause again.
            self.dock.explains = false;
        }
        let lock = self.store.state().map(|state| state.lock);
        let busy = match lock {
            Some(LockState::Busy) => Some(CLOSE_ROBLOX_ONCE),
            _ => problem.filter(|_| self.dock.explains),
        };
        let now = self.chosen(cx);
        if self
            .dock
            .crowd
            .as_ref()
            .is_some_and(|(_, chosen)| *chosen != now)
        {
            self.dock.crowd = None;
        }
        let crowded = self.dock.crowd.as_ref().map(|(text, _)| text.clone());

        let head = self.draw_head(window, cx);
        let fold = self.draw_fold(window, cx);
        let game = self.draw_picker(cx);
        let play = self.draw_play(cx);
        div()
            .mx(px(12.))
            .mb(px(12.))
            .p(px(12.))
            .rounded(px(12.))
            .bg(c.soft)
            .shadow(c.rim())
            .children(busy.map(|text| {
                div()
                    .id("busy")
                    .role(Role::Status)
                    .aria_label(text)
                    .mb(px(10.))
                    .font_weight(MEDIUM)
                    .child(text)
            }))
            .children(crowded.map(|text| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .mb(px(10.))
                    .font_weight(MEDIUM)
                    .child(div().flex_1().min_w_0().child(text))
                    .child(
                        small_button("anyway", &c, "Start anyway").on_press(cx.listener(
                            |root, pressed: &Pressed, window, cx| {
                                if pressed.count > 1 {
                                    return;
                                }
                                // The button goes.
                                root.focus_on("play", 0, window, cx);
                                root.start(true, window, cx);
                            },
                        )),
                    )
            }))
            .child(head)
            .children(fold)
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .mt(px(10.))
                    .child(game)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(label("Place ID", &c))
                            .child(digits(div()).child(self.dock.field.clone())),
                    )
                    .child(play),
            )
    }

    /// Who is selected, and what opens the accounts.
    fn draw_head(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let head = div().flex().items_center().justify_between().min_h(px(30.));
        if self.store.accounts().is_empty() {
            let add = self.add_account_button("dock-add", &c, cx);
            return head.child(
                add.mx(px(-9.))
                    .py(px(6.))
                    .px(px(9.))
                    .gap(px(9.))
                    .bg(gpui::transparent_black())
                    .shadow(Vec::new()),
            );
        }
        let (selected, can_select) = (self.selected(), self.can_select().len());
        let is_open = self.store.settings().players_open;
        let shown = &selected[..selected.len().min(MOST_FACES)];
        let mut faces = Vec::new();
        for (i, account) in shown.iter().enumerate() {
            let bite = (i + 1 < shown.len()).then_some(Bite(28., 12., 14.));
            let face = self.face(account, Shape::face(24., &c).bite(bite), window, cx);
            faces.push(face.when(i > 0, |face| face.ml(px(-8.))));
        }
        let text = match &selected[..] {
            [] => "Choose accounts".to_owned(),
            [one] => one.display_name.clone(),
            all => format!("{} accounts selected", all.len()),
        };
        let turned = self
            .motion
            .to(("fold-arrow", 0), f32::from(is_open), out(200));
        let hover = c.hover;
        let has_faces = !faces.is_empty();
        let arrow = press("fold", &c)
            .aria_expanded(is_open)
            .aria_label(text.clone())
            .gap(px(9.))
            .max_w(px(320.))
            .min_h(px(30.))
            .ml(px(if has_faces { -4. } else { -9. }))
            .pl(px(if has_faces { 4. } else { 9. }))
            .pr(px(9.))
            .py(px(3.))
            .rounded(px(8.))
            .font_weight(MEDIUM)
            .hover(move |style| style.bg(hover))
            .on_press(cx.listener(|root, _, window, cx| {
                let is_open = root.store.settings().players_open;
                root.change(Change::PlayersOpen(!is_open), window, cx);
            }))
            .when(has_faces, |button| {
                button.child(moved(div().flex().flex_none().children(faces)).glow(None))
            })
            .child(name(text))
            .child(icon(Icon::Up).turn(turned / 2.));
        let is_all = selected.len() == can_select;
        let all = (is_open && can_select > 0).then(|| {
            text_button(
                "select-all",
                &c,
                if is_all { "Select none" } else { "Select all" },
            )
            .on_press(cx.listener(move |root, _, window, cx| {
                let all = if is_all {
                    Vec::new()
                } else {
                    root.can_select()
                };
                root.select(all, window, cx);
            }))
        });
        head.child(arrow).children(all)
    }

    /// All accounts, folded away or not.
    fn draw_fold(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Option<AnyElement> {
        let accounts = self.players();
        if accounts.is_empty() {
            return None;
        }
        let is_open = self.store.settings().players_open;
        let open = self.motion.to(("fold", 0), f32::from(is_open), out(200));
        let there = self
            .motion
            .to(("fold-fade", 0), f32::from(is_open), fade(150));
        if open == 0. && !is_open {
            return None;
        }
        let c = self.look.page;
        self.scroll_with_drag(window);
        let offsets = self.offsets(&accounts);
        let first = self.first_seen(&accounts);
        let is_dragging = self
            .dock
            .drag
            .as_ref()
            .is_some_and(|drag| drag.way.is_some());
        let count = accounts.len();
        let mut chips = Vec::new();
        for (i, account) in accounts.iter().enumerate() {
            let id = account.user_id;
            // They come one after another, but the last one not much later.
            let wait = (i as u64 * 30).min(210);
            let how = if is_open {
                out(200).after(wait)
            } else {
                out(200)
            };
            let up = self.motion.from(("chip", id), 1., f32::from(is_open), how);
            let is_lifted = self.lifted() == Some(id);
            let chip = self.draw_chip(account, first == Some(id) && count > 1, window, cx);
            let chip = chip
                .child(mark(&self.dock.spots, i))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |root, event: &MouseDownEvent, _, _| {
                        root.dock.ignores_click = false;
                        root.dock.landing = None;
                        if count > 1 {
                            root.dock.drag = Some(Drag {
                                user_id: id,
                                start: event.position,
                                pointer: event.position,
                                way: None,
                            });
                        }
                    }),
                )
                .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                    root.move_with_keys(id, event, window, cx);
                }))
                .on_press(cx.listener(move |root, pressed: &Pressed, window, cx| {
                    if !root.dock.ignores_click || pressed.with_keys {
                        root.click_player(id, window, cx);
                    }
                }));
            let offset = offsets[i];
            let down = if self.motion.reduced {
                0.
            } else {
                8. * (1. - up)
            };
            chips.push(
                moved(chip)
                    .opacity(if is_lifted { 0. } else { 1. })
                    .by(offset.x.into(), f32::from(offset.y) + down),
            );
        }
        let players = div()
            .id("players")
            .role(Role::Group)
            .aria_label("Accounts")
            .flex()
            .flex_wrap()
            .gap(px(GAP))
            // On the right there is room for the scrollbar.
            .pr(px(10.))
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.dock.scroll)
            .children(chips);
        let view = bar(
            "players",
            &self.dock.scroll,
            &c,
            !self.motion.reduced,
            players,
        )
        .max_h(px(HIGHEST))
        .mt(px(10.))
        .mr(px(-10.));
        let full = self.dock.unfolded.get().size.height;
        let view = div()
            .flex_none()
            .child(view)
            .child(measure_to(self.dock.unfolded.clone()));
        let fold = div()
            .relative()
            .when(is_dragging, |fold| fold.cursor_grabbing())
            .when(open < 1., |fold| {
                fold.h(full * open).overflow_hidden().flex().flex_col()
            })
            .child(view.relative())
            .children(self.dock.drag.is_some().then(|| self.follow_drag(cx)));
        Some(
            moved(fold)
                .opacity(there)
                .inert(!is_open)
                .into_any_element(),
        )
    }

    fn draw_chip(
        &mut self,
        account: &Account,
        is_main: bool,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Press {
        let c = self.look.page;
        let id = account.user_id;
        let needs_login = account.needs_login;
        let is_on = !needs_login && self.store.settings().selected.contains(&id);
        let is_running = self.running_one(id).is_some();
        let ground = if is_on { c.picture_on } else { c.picture };
        let bite = is_running.then_some(Bite(21., 21., 6.));
        let shape = Shape::face(24., &c).on(ground).bite(bite);
        let face = self.face(account, shape, window, cx);
        let focus = self.handle("player", id, cx);
        let hover = c.hover;
        let is_running_text = if is_running { ", running" } else { "" };
        press(("player", id), &c)
            .focus(&focus)
            .round(16.)
            .ring_inside()
            .aria_label(format!("{}{is_running_text}", account.display_name))
            .when(!needs_login, |chip| chip.aria_selected(is_on))
            .off(needs_login && self.login_is_open)
            .tooltip(tip(format!("{}{is_running_text}", full_name(account))))
            .h(px(CHIP))
            .max_w(px(220.))
            .gap(px(8.))
            .pl(px(4.))
            .pr(px(11.))
            .rounded_full()
            .font_weight(MEDIUM)
            .bg(if is_on { c.sel } else { c.soft })
            .shadow(if is_on { c.rim_on() } else { c.rim() })
            .text_color(if is_on { c.fg } else { c.mute })
            .when(!is_on, |chip| chip.hover(move |style| style.bg(hover)))
            .child(
                moved(face.when(is_running, |face| {
                    face.child(
                        div()
                            .absolute()
                            .left(px(17.))
                            .top(px(17.))
                            .size(px(8.))
                            .rounded_full()
                            .bg(c.fg),
                    )
                }))
                .glow(None),
            )
            .child(
                div()
                    .min_w_0()
                    .child(name(account.display_name.clone()).line_height(px(16.)))
                    .when(is_main, |who| {
                        who.child(
                            div()
                                .text_size(px(10.))
                                .line_height(px(10.))
                                .text_color(c.mute)
                                .child("Main"),
                        )
                    }),
            )
            .when(needs_login, |chip| {
                chip.child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(c.fg)
                        .underline()
                        .child("Log in again"),
                )
            })
    }

    fn draw_picker(&mut self, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let place = self.place(cx);
        let games = self.saved_games();
        let chosen = games.iter().find(|game| Some(game.place_id) == place);
        let has_games = !games.is_empty();
        let text = match (chosen, has_games, place) {
            (Some(game), ..) => game.name.clone(),
            (None, false, _) => "No saved games".to_owned(),
            (None, true, None) => "Select a game".to_owned(),
            (None, true, Some(_)) => "Other game".to_owned(),
        };
        let is_chosen = chosen.is_some();
        let is_open = self.dock.list.is_open;
        let focus = self.handle("picker", 0, cx);
        let edge = c.edge;
        let spot = self.dock.list.spot.clone();
        div()
            .flex_1()
            .min_w_0()
            .child(label("Game", &c).when(is_open, |label| label.opacity(0.)))
            .child(
                press("picker", &c)
                    .focus(&focus)
                    .round(10.)
                    .stays()
                    .off(!has_games)
                    .role(Role::ComboBox)
                    .aria_label(format!("Game: {text}"))
                    .aria_expanded(is_open)
                    .w_full()
                    .h(px(38.))
                    .px(px(11.))
                    .gap(px(8.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(if is_open { c.lit } else { c.line })
                    .bg(c.glass)
                    .text_size(px(13.5))
                    .text_color(if is_chosen { c.fg } else { c.mute })
                    .when(is_open, |field| field.shadow(shine(&c)))
                    .when(!is_open && has_games, |field| {
                        field.hover(move |style| style.border_color(edge))
                    })
                    .on_key_down(cx.listener(Root::list_key))
                    .on_press(cx.listener(|root, pressed: &Pressed, window, cx| {
                        match root.dock.list.is_open {
                            // Enter chooses what is lit, see `list_key`.
                            true if pressed.with_keys => {}
                            true => drop(root.close_list(window, cx)),
                            false => root.open_list(pressed.with_keys, cx),
                        }
                    }))
                    .child(name(text).flex_1())
                    .child(icon(Icon::Down).size(14.).color(c.mute))
                    .child(measure_to(spot)),
            )
    }

    fn open_list(&mut self, with_keys: bool, cx: &mut Context<Root>) {
        let place = self.place(cx);
        let games = self.saved_games();
        let chosen = games.iter().position(|game| Some(game.place_id) == place);
        self.dock.list.is_open = true;
        self.dock.list.lit = chosen.or(with_keys.then_some(0));
        if let Some(lit) = self.dock.list.lit {
            self.dock.list.scroll.scroll_to_item(lit);
        }
        cx.notify();
    }

    /// False if it wasn't open.
    pub fn close_list(&mut self, _: &mut Window, cx: &mut Context<Root>) -> bool {
        cx.notify();
        std::mem::take(&mut self.dock.list.is_open)
    }

    fn choose_game(&mut self, at: usize, window: &mut Window, cx: &mut Context<Root>) {
        if let Some(game) = self.saved_games().get(at) {
            let place_id = game.place_id;
            self.choose_place(place_id, cx);
        }
        self.close_list(window, cx);
    }

    /// The field keeps the focus while the list is open.
    fn list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Root>) {
        let count = self.saved_games().len();
        let key = event.keystroke.key.as_str();
        if count == 0 {
            return;
        }
        if !self.dock.list.is_open {
            if matches!(key, "down" | "up") {
                self.open_list(true, cx);
                cx.stop_propagation();
            }
            return;
        }
        let last = count - 1;
        let lit = self.dock.list.lit;
        let next = match key {
            "down" => lit.map_or(0, |lit| (lit + 1).min(last)),
            "up" => lit.map_or(last, |lit| lit.saturating_sub(1)),
            "home" | "pageup" => 0,
            "end" | "pagedown" => last,
            "enter" | "space" => {
                if let Some(lit) = lit {
                    self.choose_game(lit, window, cx);
                    // Letting go of the key would press the field and open the list
                    // again.
                    window.prevent_default();
                }
                return cx.stop_propagation();
            }
            "tab" => {
                self.close_list(window, cx);
                return cx.stop_propagation();
            }
            _ => {
                let names = self.saved_games().iter().map(|game| game.name.to_string());
                let names: Vec<_> = names.collect();
                match self.dock.list.typed.find(event, &names, lit) {
                    Some(at) => at,
                    None => return,
                }
            }
        };
        self.dock.list.lit = Some(next);
        self.dock.list.scroll.scroll_to_item(next);
        cx.stop_propagation();
        cx.notify();
    }

    pub fn draw_list(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Option<AnyElement> {
        let is_open = self.dock.list.is_open;
        let (goal, ms) = if is_open { (1., 180) } else { (0., 130) };
        let there = self.motion.from(("list", 0), 0., goal, out(ms));
        if there == 0. && !is_open {
            return None;
        }
        let c = self.look.solid;
        let place = self.place(cx);
        let games = self.saved_games().to_vec();
        let lit = self.dock.list.lit;
        let mut rows = Vec::new();
        for (i, game) in games.iter().enumerate() {
            let shape = Shape {
                size: 22.,
                radius: 6.,
                text: 11.,
                // It can also be seen on the lit row.
                ground: super::theme::mix(c.fg.into(), 0.16, c.over.into()).into(),
                bite: None,
            };
            let picture = self.game_picture(game, shape, window, cx);
            let is_chosen = Some(game.place_id) == place;
            rows.push(
                div()
                    .id(("game-choice", game.place_id))
                    .tooltip(tip(game.name.clone()))
                    .role(Role::ListBoxOption)
                    .aria_label(game.name.clone())
                    .aria_selected(is_chosen)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(LIST_ROW))
                    .px(px(9.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .when(lit == Some(i), |row| row.bg(c.fg.opacity(0.1)))
                    .on_mouse_move(cx.listener(move |root, _, _, cx| {
                        if root.dock.list.lit != Some(i) {
                            root.dock.list.lit = Some(i);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.ignores_double = true;
                        root.choose_game(i, window, cx);
                    }))
                    .child(picture)
                    .child(name(game.name.clone()).flex_1())
                    .when(is_chosen, |row| row.child(icon(Icon::Check).color(c.mute))),
            );
        }
        let spot = self.dock.list.spot.get();
        let scrolls = games.len() > LIST_ROWS;
        let high = games.len().min(LIST_ROWS) as f32 * LIST_ROW + 12.;
        let view = div()
            .id("games")
            .role(Role::ListBox)
            .flex()
            .flex_col()
            .size_full()
            .py(px(5.))
            .pl(px(5.))
            .pr(px(if scrolls { 10. } else { 5. }))
            .overflow_y_scroll()
            .track_scroll(&self.dock.list.scroll)
            .children(rows);
        let list = div()
            .id("list")
            .occlude()
            .when(is_open, |list| {
                let field = self.dock.list.spot.clone();
                list.on_mouse_down_out(cx.listener(
                    move |root, event: &MouseDownEvent, window, cx| {
                        // The field itself closes it.
                        if !field.get().contains(&event.position) {
                            root.close_list(window, cx);
                        }
                    },
                ))
            })
            .w(spot.size.width)
            .h(px(high))
            .border_1()
            .border_color(c.fg.opacity(0.11))
            .rounded(px(12.))
            .bg(c.float)
            .shadow(shadow(4., 24., 0.27))
            .font_weight(MEDIUM)
            .child(
                bar(
                    "games",
                    &self.dock.list.scroll,
                    &c,
                    !self.motion.reduced,
                    view,
                )
                .size_full(),
            );
        let scale = if self.motion.reduced {
            1.
        } else {
            0.96 + 0.04 * there
        };
        let list = moved(list)
            .opacity(there)
            .scale(scale)
            .origin(0.5, 1.)
            .glow(None)
            .inert(!is_open);
        let place = div()
            .absolute()
            .left(spot.left())
            .top(spot.top() - px(high + 6.))
            .child(list);
        Some(place.into_any_element())
    }

    fn draw_play(&mut self, cx: &mut Context<Root>) -> Press {
        let c = self.look.page;
        let can_play = self.can_play(cx);
        let is_busy = self.dock.is_starting || still_starting(self.running()) > 0;
        let there = self.motion.to(
            ("play-busy", 0),
            f32::from(is_busy),
            out(160).also_with_keys(),
        );
        let focus = self.handle("play", 0, cx);
        let hover = c.acth;
        let layer = |drawn: super::icons::Drawn, there: f32| {
            let drawn = drawn.opacity(there).scale(0.8 + 0.2 * there);
            div().absolute().top_0().left_0().child(drawn)
        };
        let mut ring = icon(Icon::Ring);
        if there > 0. {
            ring = match self.motion.reduced {
                true => ring.opacity(1. - 0.6 * self.motion.pulse(900)),
                false => ring.turn(self.motion.turn(700)),
            };
        }
        press("play", &c)
            .focus(&focus)
            .round(10.)
            .off(!can_play)
            .aria_label("Play")
            .h(px(38.))
            .min_w(px(104.))
            .px(px(14.))
            .gap(px(8.))
            .justify_center()
            .rounded(px(10.))
            .text_size(px(14.))
            .font_weight(BOLD)
            .bg(if can_play { c.act } else { c.off })
            .when(can_play, |play| {
                play.shadow(c.rim_on()).hover(move |style| style.bg(hover))
            })
            .when(!can_play, |play| play.text_color(c.mute))
            .on_press(cx.listener(|root, pressed: &Pressed, window, cx| {
                // The second click of a double-click can come after the answer.
                if pressed.count <= 1 {
                    root.start(false, window, cx);
                }
            }))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .size(px(15.))
                    .child(layer(icon(Icon::Play), 1. - there))
                    .child(layer(ring, there)),
            )
            .child("Play")
    }

    // Dragging. The dragged account itself can't be seen meanwhile: a copy of it
    // follows the pointer above everything, or the list would cut it off.

    fn lifted(&self) -> Option<u64> {
        let drag = self.dock.drag.as_ref().filter(|drag| drag.way.is_some());
        let landing = self.dock.landing.as_ref().map(|landing| landing.user_id);
        drag.map(|drag| drag.user_id).or(landing)
    }

    /// Who comes first in the order that is seen now.
    fn first_seen(&self, accounts: &[Account]) -> Option<u64> {
        let ids: Vec<u64> = accounts.iter().map(|one| one.user_id).collect();
        let way = self.dock.drag.as_ref().and_then(|drag| drag.way.as_ref());
        let ids = match way {
            Some(way) if way.from < ids.len() => reorder::moved(&ids, way.from, way.place),
            _ => ids,
        };
        ids.first().copied()
    }

    /// How far each account is from the place it has in the list.
    fn offsets(&mut self, accounts: &[Account]) -> Vec<Point<Pixels>> {
        let way = self.dock.drag.as_ref().and_then(|drag| drag.way.as_ref());
        let goal = |i: usize| {
            let Some(way) = way.filter(|way| way.corners.len() == accounts.len()) else {
                return Point::default();
            };
            if i == way.from {
                return Point::default();
            }
            let rest = if i < way.from { i } else { i - 1 };
            let then = if rest < way.place { rest } else { rest + 1 };
            way.corners[way.place][then] - way.corners[way.from][i]
        };
        let goals: Vec<_> = (0..accounts.len()).map(goal).collect();
        let all = accounts.iter().zip(goals);
        all.map(|(account, goal)| {
            let id = account.user_id;
            let x = self.motion.to(("chip-x", id), goal.x.into(), out(200));
            let y = self.motion.to(("chip-y", id), goal.y.into(), out(200));
            point(px(x), px(y))
        })
        .collect()
    }

    fn follow_drag(&self, cx: &mut Context<Root>) -> impl IntoElement + use<> {
        let root = cx.entity();
        gpui::canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                let moving = root.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        moving.update(cx, |root, cx| root.drag_to(event, window, cx));
                    }
                });
                let pressing = root.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button != MouseButton::Left {
                        pressing.update(cx, |root, cx| root.cancel_drag(cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        root.update(cx, |root, cx| root.drop_dragged(window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn drag_to(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Root>) {
        let Some(drag) = &mut self.dock.drag else {
            return;
        };
        // It was let go where nobody noticed.
        if event.pressed_button != Some(MouseButton::Left) {
            self.cancel_drag(cx);
            return;
        }
        drag.pointer = event.position;
        let gone = event.position - drag.start;
        if drag.way.is_none() && f32::hypot(gone.x.into(), gone.y.into()) < reorder::START.into() {
            return;
        }
        if drag.way.is_none() {
            let (user_id, start) = (drag.user_id, drag.start);
            let way = self.way_of(user_id, start);
            self.dock.ignores_click = true;
            if let Some(drag) = &mut self.dock.drag {
                drag.way = way;
            }
        }
        self.find_place();
        window.refresh();
        cx.notify();
    }

    fn way_of(&self, user_id: u64, start: Point<Pixels>) -> Option<Way> {
        let accounts = self.players();
        let from = accounts.iter().position(|one| one.user_id == user_id)?;
        let spots = self.dock.spots.borrow();
        let spots = spots.get(..accounts.len())?;
        let widths: Vec<Pixels> = spots.iter().map(|spot| spot.size.width).collect();
        // The space on the right is for the scrollbar.
        let room = self.dock.scroll.bounds().size.width - px(10.);
        let corners = (0..accounts.len()).map(|place| {
            let widths = reorder::moved(&widths, from, place);
            lines(&widths, room, px(GAP), px(CHIP + GAP))
        });
        Some(Way {
            grip: start - spots[from].origin,
            ids: accounts.iter().map(|one| one.user_id).collect(),
            from,
            place: from,
            corners: corners.collect(),
            size: spots[from].size,
            last_scroll: None,
        })
    }

    /// The place nearest to the pointer. Above and below the list the nearest line
    /// that can be seen counts.
    fn find_place(&mut self) {
        let list = self.dock.scroll.bounds();
        let scrolled = self.dock.scroll.offset().y;
        let Some(drag) = &mut self.dock.drag else {
            return;
        };
        let Some(way) = &mut drag.way else { return };
        let corner = drag.pointer - way.grip;
        let lowest = (list.bottom() - way.size.height).max(list.top());
        let y = corner.y.clamp(list.top(), lowest);
        let to = point(corner.x - list.left(), y - list.top() - scrolled);
        let slots: Vec<_> = way
            .corners
            .iter()
            .enumerate()
            .map(|(i, all)| all[i])
            .collect();
        way.place = nearest(&slots, to);
    }

    /// Scrolls while the pointer is at the edge. Runs before every frame.
    fn scroll_with_drag(&mut self, window: &mut Window) {
        let (now, scroll) = (self.motion.now, self.dock.scroll.clone());
        let list = scroll.bounds();
        let Some(drag) = &mut self.dock.drag else {
            return;
        };
        let Some(way) = &mut drag.way else { return };
        let speed = reorder::speed(drag.start.y, drag.pointer.y, list.top(), list.bottom());
        if speed == 0. {
            way.last_scroll = None;
            return;
        }
        if let Some(last) = way.last_scroll.replace(now) {
            let ms = now.saturating_duration_since(last).as_secs_f32() * 1000.;
            let mut offset = scroll.offset();
            offset.y = (offset.y - px(speed * ms.min(50.))).clamp(-scroll.max_offset().y, px(0.));
            scroll.set_offset(offset);
        }
        window.request_animation_frame();
        self.find_place();
    }

    fn drop_dragged(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let Some(drag) = self.dock.drag.take() else {
            return;
        };
        let Some(way) = drag.way else { return };
        let ids: Vec<u64> = self.players().iter().map(|one| one.user_id).collect();
        if way.from >= ids.len() || way.corners.len() != ids.len() {
            return;
        }
        // Everybody glides from where it is seen now to where it belongs.
        for (i, id) in ids.iter().enumerate().filter(|(i, _)| *i != way.from) {
            let rest = if i < way.from { i } else { i - 1 };
            let then = if rest < way.place { rest } else { rest + 1 };
            let jump = way.corners[way.place][then] - way.corners[way.from][i];
            for (key, jump) in [(("chip-x", *id), jump.x), (("chip-y", *id), jump.y)] {
                let now = self.motion.to(key, jump.into(), out(200));
                self.motion.put(key, now - f32::from(jump));
            }
        }
        self.land(drag.user_id, drag.pointer - way.grip);
        if way.place != way.from {
            self.dock.order = Some(reorder::moved(&ids, way.from, way.place));
            self.save_order(window, cx);
        }
        window.refresh();
        cx.notify();
    }

    fn land(&mut self, user_id: u64, from: Point<Pixels>) {
        self.dock.landing = Some(Landing { user_id, from });
        self.motion.put(("landing", 0), 0.);
    }

    /// Everything glides back. False if nothing was dragged.
    pub fn cancel_drag(&mut self, cx: &mut Context<Root>) -> bool {
        if self.cancel_step_drag(cx) {
            return true;
        }
        let Some(drag) = self.dock.drag.take() else {
            return false;
        };
        let Some(way) = drag.way else { return false };
        self.land(drag.user_id, drag.pointer - way.grip);
        cx.notify();
        true
    }

    /// The copy at the pointer.
    pub fn draw_dragged(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Option<AnyElement> {
        let id = self.lifted()?;
        let accounts = self.players();
        let at = accounts.iter().position(|one| one.user_id == id)?;
        let drag = self.dock.drag.as_ref();
        let corner = match drag.and_then(|drag| Some(drag.pointer - drag.way.as_ref()?.grip)) {
            Some(corner) => corner,
            None => {
                let from = self.dock.landing.as_ref()?.from;
                let done = self.motion.to(("landing", 0), 1., out(200));
                let goal = self.landing_place(&accounts, at)?;
                if done >= 1. {
                    self.dock.landing = None;
                    // Without it for one frame it would be nowhere.
                    window.refresh();
                }
                from + (goal - from) * done
            }
        };
        let is_main = self.first_seen(&accounts) == Some(id);
        let solid = self.look.solid;
        let page = std::mem::replace(&mut self.look.page, solid);
        let chip = self.draw_chip(&accounts[at], is_main, window, cx);
        self.look.page = page;
        let is_on = self.store.settings().selected.contains(&id);
        let chip = chip
            .when(!is_on, |chip| chip.bg(solid.over))
            .shadow(shadow(4., 14., 0.33));
        let copy = div().absolute().left(corner.x).top(corner.y).child(chip);
        Some(moved(copy).glow(None).inert(true).into_any_element())
    }

    /// Where the account belongs, also if it only just got there.
    fn landing_place(&self, accounts: &[Account], at: usize) -> Option<Point<Pixels>> {
        let spots = self.dock.spots.borrow();
        let list: Bounds<Pixels> = self.dock.scroll.bounds();
        // Those of the last frame, in the order of this one.
        let widths: Vec<Pixels> = spots
            .get(..accounts.len())?
            .iter()
            .map(|s| s.size.width)
            .collect();
        let corners = lines(&widths, list.size.width - px(10.), px(GAP), px(CHIP + GAP));
        Some(list.origin + corners[at] + point(px(0.), self.dock.scroll.offset().y))
    }

    fn move_with_keys(
        &mut self,
        user_id: u64,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        let held = event.keystroke.modifiers;
        if !held.control || held.shift || held.alt || held.platform || self.dock.drag.is_some() {
            return;
        }
        let ids: Vec<u64> = self.players().iter().map(|one| one.user_id).collect();
        let Some(from) = ids.iter().position(|id| *id == user_id) else {
            return;
        };
        let line = |direction: f32| {
            let way = self.way_of(user_id, Point::default())?;
            let slots: Vec<_> = way
                .corners
                .iter()
                .enumerate()
                .map(|(i, all)| all[i])
                .collect();
            let to = slots[from] + point(px(0.), px(direction * (CHIP + GAP)));
            Some(nearest(&slots, to))
        };
        let place = match event.keystroke.key.as_str() {
            "left" => from.checked_sub(1),
            "right" => Some(from + 1).filter(|place| *place < ids.len()),
            "up" => line(-1.),
            "down" => line(1.),
            _ => return,
        };
        cx.stop_propagation();
        if let Some(place) = place.filter(|place| *place != from) {
            self.dock.order = Some(reorder::moved(&ids, from, place));
            self.dock.scroll.scroll_to_item(place);
            self.save_order(window, cx);
            cx.notify();
        }
    }
}

fn label(text: &'static str, c: &Colors) -> Div {
    div()
        .mb(px(5.))
        .text_size(px(12.))
        .line_height(px(16.8))
        .text_color(c.mute)
        .child(text)
}

/// A lower one, for a line of text.
pub fn small_button(id: impl Into<gpui::ElementId>, c: &Colors, text: &'static str) -> Press {
    plain_button(id, c, text)
        .round(8.)
        .h(px(30.))
        .px(px(10.))
        .rounded(px(8.))
}

/// Only text, but as strong as the rest.
pub fn text_button(id: impl Into<gpui::ElementId>, c: &Colors, text: &'static str) -> Press {
    let hover = c.hover;
    press(id, c)
        .min_h(px(30.))
        .px(px(10.))
        .rounded(px(8.))
        .font_weight(MEDIUM)
        .hover(move |style| style.bg(hover))
        .aria_label(text)
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_why_a_text_cant_be_played() {
        assert_eq!(problem_with(""), None);
        assert_eq!(problem_with("4820173365"), None);
        assert_eq!(problem_with("harbor"), Some(NOT_A_PLACE));
        let link = "https://www.roblox.com/games/4820173365/a?privateServerLinkCode=1";
        assert_eq!(problem_with(link), Some(PRIVATE_SERVER));
    }

    #[test]
    fn it_warns_only_if_they_may_not_fit() {
        assert_eq!(crowd(3, 5, 2), None);
        let text = crowd(4, 5, 2).unwrap();
        let room = "This PC has room for about 3 more.";
        assert_eq!(text, format!("{room} 4 may slow it down or close Roblox."));
        assert!(
            crowd(1, 1, 2)
                .unwrap()
                .starts_with("This PC has no room for more. 1 may")
        );
    }

    #[test]
    fn those_that_arent_in_the_order_come_last() {
        let account = |user_id| Account {
            user_id,
            ..Account::default()
        };
        let accounts = [1, 2, 3, 4].map(account);
        let ids: Vec<u64> = in_order(&accounts, &[4, 2])
            .iter()
            .map(|one| one.user_id)
            .collect();
        assert_eq!(ids, [4, 2, 1, 3]);
    }
}
