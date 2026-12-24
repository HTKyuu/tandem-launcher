//! The running Roblox windows: a card for each server, with a row for each
//! account.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{Context, Div, MouseButton, MouseDownEvent, Role, Window, div, prelude::*, px};

use super::dock::small_button;
use super::draw::moved;
use super::face::Shape;
use super::groups::{Group, can, groups, has_time, is_coming, reason_of, status_of};
use super::heavy::Heavy;
use super::icons::{Icon, icon};
use super::menu::{Act, Entry, Owner};
use super::motion::fade;
use super::parts::{BOLD, MEDIUM, Pressed, digits, icon_button, name};
use super::stay::Stay;
use super::words::{accounts, bytes};
use super::{Root, Tab, heading, nothing, now_ms, tip};
use crate::app::snapshot::RunningAccount;
use crate::app::usage::Load;
use crate::sessions::Phase;

#[derive(Default)]
pub struct Home {
    cards: Stay<Group>,
    rows: HashMap<u64, Stay<RunningAccount>>,
    groups: Vec<Group>,
    last_key: u64,
    /// Those that were told to close, since when.
    pub closing: HashMap<u64, Instant>,
    pub heavy: Heavy,
}

/// How often it is looked how much memory the accounts need.
const MEASURED_EVERY: Duration = Duration::from_secs(5);

impl Root {
    pub fn running(&self) -> &[RunningAccount] {
        self.store.state().map_or(&[], |state| &state.running)
    }

    pub fn running_one(&self, user_id: u64) -> Option<&RunningAccount> {
        self.running().iter().find(|one| one.user_id == user_id)
    }

    pub fn take_home(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let running = self.running().to_vec();
        let home = &mut self.home;
        let before = std::mem::take(&mut home.groups);
        home.groups = groups(&running, &before, &mut home.last_key);
        let now = Instant::now();
        // With keys nothing moves, and what nobody sees doesn't either.
        let at_once = window.last_input_was_keyboard() || self.tab != Tab::Home || !self.is_seen;
        for group in &home.groups {
            let rows = home.rows.entry(group.key).or_default();
            let its = group.running.iter().map(|one| (one.user_id, one.clone()));
            rows.show(its.collect(), now, at_once);
        }
        let cards = home.groups.iter().map(|group| (group.key, group.clone()));
        home.cards.show(cards.collect(), now, at_once);
        // Otherwise they are still needed on their way out.
        if at_once {
            let is_card = |key: &u64| home.groups.iter().any(|group| group.key == *key);
            home.rows.retain(|key, _| is_card(key));
        }
        let is_there = |id: &u64| running.iter().any(|one| one.user_id == *id);
        home.closing.retain(|id, _| is_there(id));
        home.heavy.sweep(&running, now_ms());

        // The row with the focus is gone: it goes to the one that follows, or else
        // to the one before.
        let users = |groups: &[Group]| -> Vec<u64> {
            let all = groups.iter().flat_map(|group| &group.running);
            all.map(|one| one.user_id).collect()
        };
        let old = users(&before);
        let has_focus = |id: &u64| {
            let handle = self.handles.get(&("dots", *id));
            handle.is_some_and(|handle| handle.is_focused(window))
        };
        if let Some(at) = old
            .iter()
            .position(has_focus)
            .filter(|at| !is_there(&old[*at]))
        {
            let next = old[at..]
                .iter()
                .chain(old[..at].iter().rev())
                .find(|id| is_there(id));
            match next.copied() {
                Some(id) => self.focus_on("dots", id, window, cx),
                None => self.focus.focus(window, cx),
            }
        }
    }

    /// Whether Home shows how long something has been open.
    pub fn home_has_time(&self) -> bool {
        self.tab == Tab::Home && self.running().iter().any(has_time)
    }

    pub fn home_measures(&self) -> bool {
        self.tab == Tab::Home && !self.running().is_empty()
    }

    /// Whether the last look is long enough ago.
    pub fn home_looks_again(&self) -> bool {
        let is_old = |at: Instant| at.elapsed() + Duration::from_millis(100) >= MEASURED_EVERY;
        self.home_measures() && self.measured_at.is_none_or(is_old)
    }

    pub fn home_load(&mut self, load: &Load) {
        let limit = u32::from(self.store.settings().memory_warning);
        let limit = u64::from(limit) * 1024 * 1024;
        let running = self.store.state().map_or(&[][..], |state| &state.running);
        self.home.heavy.take(load, limit, running, now_ms());
    }

    /// How many accounts need too much memory, with a button that restarts them.
    fn draw_heavy(&mut self, cx: &mut Context<Root>) -> Option<Div> {
        let count = self.home.heavy.left(self.running()).len();
        if count == 0 {
            return None;
        }
        let c = self.look.page;
        // Yellow can't be read over everything.
        let ground = (c.clear > 0.).then_some(self.look.solid);
        let focus = self.handle("restart-heavy", 0, cx);
        let text = digits(div())
            .id("heavy")
            .role(Role::Status)
            .font_weight(MEDIUM)
            .text_color(ground.unwrap_or(c).warn)
            .when_some(ground, |text, solid| {
                text.px(px(8.)).py(px(3.)).rounded(px(8.)).bg(solid.float)
            })
            .child(format!("{count} high memory"));
        let button = small_button("restart-heavy", &c, "Restart")
            .focus(&focus)
            .on_press(cx.listener(|root, pressed: &Pressed, window, cx| {
                if pressed.count > 1 {
                    return;
                }
                let users = root.home.heavy.left(root.running());
                root.home.heavy.told(&users);
                root.backend.rejoin(users, false);
                // The button goes.
                root.focus.focus(window, cx);
                cx.notify();
            }));
        let there = self.motion.from(("heavy", 0), 0., 1., fade(200));
        let both = div().flex().items_center().gap(px(10.));
        Some(div().child(moved(both.child(text).child(button)).opacity(there)))
    }

    fn can(&self, one: &RunningAccount) -> super::groups::Can {
        can(one, self.home.closing.contains_key(&one.user_id))
    }

    /// What the menu says now. Empty if its account or server is gone.
    pub fn entries_of(&self, owner: Owner) -> Vec<Vec<Entry>> {
        match owner {
            Owner::Row(user_id) => match self.running_one(user_id) {
                Some(one) => self.entries_of_row(one),
                None => Vec::new(),
            },
            Owner::Card(key) => match self.home.groups.iter().find(|group| group.key == key) {
                Some(group) => self.entries_of_card(group),
                None => Vec::new(),
            },
        }
    }

    fn entries_of_row(&self, one: &RunningAccount) -> Vec<Vec<Entry>> {
        let (id, can) = (one.user_id, self.can(one));
        let mut first = vec![Entry::new(Icon::Details, "Details", true, Act::Details(id))];
        if self.store.settings().developer_mode {
            first.push(Entry::new(Icon::Logs, "Logs", true, Act::Logs(id)));
        }
        first.push(self.window_entry(one));
        let restart = Act::Rejoin(vec![id], false);
        vec![
            first,
            vec![
                self.rejoin_entry(one),
                Entry::new(Icon::Restart, "Restart", can.restart, restart),
            ],
            vec![Entry::new(
                Icon::X,
                "Close Roblox",
                true,
                Act::Close(vec![id]),
            )],
        ]
    }

    pub fn window_entry(&self, one: &RunningAccount) -> Entry {
        let (icon, label) = match one.hidden {
            true => (Icon::Show, "Show window"),
            false => (Icon::Hide, "Hide window"),
        };
        let act = Act::Hide(vec![one.user_id], !one.hidden);
        Entry::new(icon, label, self.can(one).window, act)
    }

    pub fn rejoin_entry(&self, one: &RunningAccount) -> Entry {
        let act = Act::Rejoin(vec![one.user_id], true);
        Entry::new(Icon::Rejoin, "Rejoin server", self.can(one).rejoin, act)
    }

    /// Each does it for those that can.
    fn entries_of_card(&self, group: &Group) -> Vec<Vec<Entry>> {
        let those = |fits: &dyn Fn(&&RunningAccount) -> bool| -> Vec<u64> {
            let all = group.running.iter().filter(fits);
            all.map(|one| one.user_id).collect()
        };
        let hidden = those(&|one| self.can(one).window && one.hidden);
        let shown = those(&|one| self.can(one).window && !one.hidden);
        let back = those(&|one| self.can(one).rejoin);
        let entry = |icon, label, users: Vec<u64>, act: fn(Vec<u64>) -> Act| {
            Entry::new(icon, label, !users.is_empty(), act(users))
        };
        vec![
            vec![
                entry(Icon::Show, "Show all", hidden, |users| {
                    Act::Hide(users, false)
                }),
                entry(Icon::Hide, "Hide all", shown, |users| {
                    Act::Hide(users, true)
                }),
                entry(Icon::Rejoin, "Rejoin all", back, |users| {
                    Act::Rejoin(users, true)
                }),
            ],
            vec![entry(Icon::X, "Close all", those(&|_| true), Act::Close)],
        ]
    }

    pub fn draw_home(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let count = self.running().len();
        let mut cards = std::mem::take(&mut self.home.cards);
        cards.sweep(self.motion.now);
        self.home
            .rows
            .retain(|key, _| cards.all().iter().any(|card| card.id == *key));
        let mut drawn = Vec::new();
        for card in cards.all() {
            let shown = card.shown(&mut self.motion);
            let content = self.draw_card(&card.item, window, cx);
            drawn.push(
                moved(content)
                    .opacity(shown.opacity)
                    .by(0., shown.down)
                    .scale(shown.scale)
                    .inert(card.is_leaving()),
            );
        }
        // The last one fades out first.
        let is_empty = cards.is_empty();
        self.home.cards = cards;
        let empty = is_empty.then(|| {
            let there = self.motion.from(("home-empty", 0), 0., 1., fade(240));
            moved(nothing("No Roblox windows open", None, &c)).opacity(there)
        });
        let heavy = self.draw_heavy(cx);
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_h(px(30.))
                    .child(heading("Running"))
                    .when(count > 0, |head| {
                        let count = digits(div()).text_color(c.mute).child(accounts(count));
                        head.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .children(heavy)
                                .child(count),
                        )
                    }),
            )
            .children(drawn)
            .children(empty)
    }

    fn draw_card(&mut self, group: &Group, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let head = group.head(now_ms());
        let key = group.key;
        let copy = |id: Option<String>| id.map(|id| move |_: &Root| id.clone());
        let place = copy(head.place_id.map(|id| id.to_string()));
        let place = self.id_button(("copy-place", key), "Place ID", place, cx);
        let game = self.id_button(("copy-game", key), "Game ID", copy(head.game_id), cx);
        let dots = self.dots(
            Owner::Card(key),
            format!("Actions for all in {}", head.name),
            cx,
        );

        let mut rows = self.home.rows.remove(&key).unwrap_or_default();
        rows.sweep(self.motion.now);
        let mut drawn = Vec::new();
        for row in rows.all() {
            let shown = row.shown(&mut self.motion);
            let is_heavy = self.home.heavy.of(row.id).is_some();
            let is_warning = (is_heavy || row.item.phase == Phase::Kicked) && c.clear > 0.;
            let content = self.draw_row(&row.item, window, cx);
            drawn.push(
                moved(content)
                    .opacity(shown.opacity)
                    .by(0., shown.down)
                    .scale(shown.scale)
                    .glow(if is_warning { None } else { c.glow() })
                    .inert(row.is_leaving()),
            );
        }
        self.home.rows.insert(key, rows);
        let columns = if window.viewport_size().width <= px(800.) {
            1
        } else {
            2
        };

        div()
            .mt(px(8.))
            .py(px(12.))
            .px(px(14.))
            .border_1()
            .border_color(c.line)
            .rounded(px(12.))
            .child(
                div()
                    .id(("card", key))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                            root.open_menu_at(Owner::Card(key), event.position, window, cx);
                        }),
                    )
                    .child(
                        div()
                            .id(("card-name", key))
                            .flex_1()
                            .min_w_0()
                            .tooltip(tip(format!("{}\n{}", head.name, head.line)))
                            .child(name(head.name).text_size(px(14.)).font_weight(BOLD))
                            .child(name(head.line).text_color(c.mute)),
                    )
                    .child(place)
                    .child(game)
                    .child(div().mr(px(5.)).child(dots)),
            )
            .child(
                div()
                    .grid()
                    .grid_cols(columns)
                    .gap(px(6.))
                    .mt(px(10.))
                    .children(drawn),
            )
    }

    fn id_button(
        &mut self,
        key: super::motion::Key,
        label: &'static str,
        text: Option<impl Fn(&Root) -> String + 'static>,
        cx: &mut Context<Root>,
    ) -> super::parts::Press {
        let c = self.look.page;
        let is_off = text.is_none();
        self.copy_button(key, label, &c, label, text, cx)
            .when(is_off, |button| button.text_color(c.mute))
    }

    fn dots(&mut self, owner: Owner, label: String, cx: &mut Context<Root>) -> super::parts::Press {
        let c = self.look.page;
        let (kind, id) = match owner {
            Owner::Row(id) => ("dots", id),
            Owner::Card(key) => ("card-dots", key),
        };
        let focus = self.handle(kind, id, cx);
        let is_open = self.menu.is_open_for(owner);
        icon_button((kind, id), &c, label, Icon::Dots)
            .focus(&focus)
            .aria_expanded(is_open)
            .when(is_open, |button| button.bg(c.sel).text_color(c.fg))
            .on_press(cx.listener(move |root, pressed: &Pressed, window, cx| {
                root.toggle_menu(owner, pressed.at, pressed.with_keys, window, cx);
            }))
    }

    fn draw_row(
        &mut self,
        one: &RunningAccount,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Div {
        let page = self.look.page;
        let is_kicked = one.phase == Phase::Kicked;
        let heavy = self.home.heavy.of(one.user_id);
        let is_warning = is_kicked || heavy.is_some();
        let is_glass = page.clear > 0.;
        // Yellow can't be read over everything, so over glass it takes its ground
        // along.
        let c = if is_warning { self.look.solid } else { page };
        let id = one.user_id;
        let account = self.store.account(id);
        let is_closing = self.home.closing.contains_key(&id);
        let there = f32::from(!one.hidden);
        let there = self.motion.to(("row-shown", id), there, fade(200));
        let mut strength = 0.6 + 0.4 * there;
        if is_coming(one) {
            strength *= 1. - 0.6 * self.motion.pulse(900);
        }
        if is_closing {
            strength *= 0.5;
        }
        let name_strength = if is_glass { 1. } else { 0.8 + 0.2 * there };
        let reason = reason_of(one);
        let status = match reason {
            // The line under the name says it already.
            Some(_) => String::new(),
            None => status_of(one, now_ms()),
        };
        let face = self.face(&account, Shape::face(28., &c), window, cx);
        let dots = self.dots(
            Owner::Row(id),
            format!("Actions for {}", account.display_name),
            cx,
        );
        let reason_color = if is_kicked { c.warn } else { c.mute };
        let heavy = heavy.map(|reserved| {
            let there = self.motion.from(("row-heavy", id), 0., 1., fade(200));
            let text = digits(div())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .text_size(px(10.8))
                .text_color(c.warn)
                .child(icon(Icon::Warning).size(14.))
                .child(bytes(reserved as f64));
            moved(text).opacity(there)
        });
        div()
            .flex()
            .items_center()
            .min_w_0()
            .h(px(40.))
            .gap(px(9.))
            .pl(px(8.))
            .pr(px(5.))
            .rounded(px(9.))
            .bg(if is_warning && is_glass {
                c.float
            } else {
                c.soft
            })
            .shadow(match is_warning && is_glass {
                true => vec![super::theme::inside(c.line)],
                false => c.rim(),
            })
            .when(is_closing, |row| row.text_color(c.mute))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.open_menu_at(Owner::Row(id), event.position, window, cx);
                }),
            )
            .child(moved(face).opacity(strength).glow(None))
            .child(
                div()
                    .id(("row-name", id))
                    .role(Role::Label)
                    .flex_1()
                    .min_w_0()
                    .tooltip(tip(match &reason {
                        Some(reason) => format!("{}\n{reason}", super::full_name(&account)),
                        None => super::full_name(&account).to_string(),
                    }))
                    .child(
                        moved(
                            name(account.display_name.clone())
                                .font_weight(MEDIUM)
                                .line_height(px(17.)),
                        )
                        .opacity(name_strength),
                    )
                    .when_some(reason, |texts, reason| {
                        texts.child(
                            name(reason)
                                .text_size(px(12.))
                                .line_height(px(15.))
                                .text_color(reason_color),
                        )
                    }),
            )
            .children(heavy)
            .when(!status.is_empty(), |row| {
                row.child(
                    digits(div())
                        .flex_none()
                        .text_size(px(10.8))
                        .text_color(c.mute)
                        .child(status),
                )
            })
            .child(dots)
    }
}
