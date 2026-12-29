//! The saved games and the field to add one.

use std::time::{Duration, Instant};

use gpui::{Context, Div, Entity, Focusable, Role, ScrollHandle, Window, div, prelude::*, px};

use super::dock::small_button;
use super::draw::moved;
use super::face::Shape;
use super::field::{self, Field};
use super::icons::{Icon, icon};
use super::motion::{fade, out};
use super::parts::{MEDIUM, Pressed, bar, digits, name, plain_button, press, quiet_button};
use super::stay::Stay;
use super::{Root, Tab, heading, nothing, tip};
use crate::link::parse_place;
use crate::model::Game;

const LIT: Duration = Duration::from_millis(1200);

pub struct Games {
    pub field: Entity<Field>,
    rows: Stay<Game>,
    scroll: ScrollHandle,
    /// What was added last, until its row is shown.
    adding: Option<Adding>,
    is_looking_up: bool,
    pub server_name: Entity<Field>,
    pub server_link: Entity<Field>,
    /// The game that gets a server, while its two fields are open.
    adding_to: Option<u64>,
    is_saving_server: bool,
    /// The row that shows that its game was there already.
    lit: Option<u64>,
    /// Nothing moves on a key.
    was_key: bool,
}

struct Adding {
    place_id: Option<u64>,
    was_saved: bool,
    is_saved: bool,
}

impl Games {
    pub fn new(c: super::theme::Colors, window: &mut Window, cx: &mut Context<Root>) -> Games {
        let field =
            cx.new(|cx| Field::new("Place ID or game link", "Place ID or game link", c, cx));
        cx.subscribe_in(&field, window, |root, _, event, window, cx| {
            if *event == field::Event::Enter {
                root.add_game(window, cx);
            }
        })
        .detach();
        let server_name = cx.new(|cx| Field::new("Server name", "Name (optional)", c, cx).low());
        let server_link = cx.new(|cx| {
            let label = "Private server link";
            Field::new(label, label, c, cx).low()
        });
        for field in [&server_name, &server_link] {
            cx.subscribe_in(field, window, |root, _, event, window, cx| {
                if *event == field::Event::Enter {
                    root.add_server(window, cx);
                }
            })
            .detach();
        }
        Games {
            field,
            server_name,
            server_link,
            adding_to: None,
            is_saving_server: false,
            rows: Stay::default(),
            scroll: ScrollHandle::new(),
            adding: None,
            is_looking_up: false,
            lit: None,
            was_key: false,
        }
    }
}

impl Root {
    pub fn take_games(&mut self, cx: &mut Context<Root>) {
        let games = self
            .saved_games()
            .iter()
            .map(|game| (game.place_id, game.clone()));
        let at_once = self.games.was_key || self.tab != Tab::Games;
        let games = games.collect();
        self.games.rows.show(games, Instant::now(), at_once);
        self.drop_server_form();
        self.show_added(cx);
    }

    fn add_game(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        if self.games.is_looking_up {
            return;
        }
        let text = self.games.field.read(cx).text().to_owned();
        let place_id = parse_place(&text).ok().flatten();
        let was_saved = self
            .saved_games()
            .iter()
            .any(|game| Some(game.place_id) == place_id);
        self.games.was_key = window.last_input_was_keyboard();
        self.games.adding = Some(Adding {
            place_id,
            was_saved,
            is_saved: false,
        });
        self.set_looking_up(true, cx);
        let saved = self.backend.add_game(text);
        cx.spawn_in(window, async move |root, cx| {
            // If it doesn't work, a notice says why.
            let is_saved = saved.await.unwrap_or(false);
            let _ = root.update_in(cx, |root, window, cx| {
                root.set_looking_up(false, cx);
                if is_saved {
                    root.games.field.update(cx, |field, cx| field.set("", cx));
                    if let Some(adding) = &mut root.games.adding {
                        adding.is_saved = true;
                    }
                    root.show_added(cx);
                } else {
                    root.games.adding = None;
                    if root.tab == Tab::Games && !root.accounts.is_open() {
                        root.games.field.focus_handle(cx).focus(window, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn set_looking_up(&mut self, now: bool, cx: &mut Context<Root>) {
        self.games.is_looking_up = now;
        self.games
            .field
            .update(cx, |field, _| field.is_locked = now);
        cx.notify();
    }

    fn open_server_form(&mut self, id: u64, window: &mut Window, cx: &mut Context<Root>) {
        if self.games.is_saving_server {
            return;
        }
        self.games.adding_to = Some(id);
        for field in [&self.games.server_name, &self.games.server_link] {
            field.update(cx, |field, cx| field.set("", cx));
        }
        self.games.server_name.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// False if it wasn't open, or if it can't be closed now.
    pub fn close_server_form(&mut self, window: &mut Window, cx: &mut Context<Root>) -> bool {
        if self.games.is_saving_server {
            return false;
        }
        let Some(id) = self.games.adding_to.take() else {
            return false;
        };
        self.focus_on("add-server", id, window, cx);
        cx.notify();
        true
    }

    /// If its game is gone.
    fn drop_server_form(&mut self) {
        let is_there = |id| self.saved_games().iter().any(|game| game.place_id == id);
        if !self.games.is_saving_server && !self.games.adding_to.is_some_and(is_there) {
            self.games.adding_to = None;
        }
    }

    fn add_server(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let Some(id) = self.games.adding_to else {
            return;
        };
        if self.games.is_saving_server {
            return;
        }
        let link = self.games.server_link.read(cx).text().to_owned();
        if link.trim().is_empty() {
            return self.games.server_link.focus_handle(cx).focus(window, cx);
        }
        let name = self.games.server_name.read(cx).text().to_owned();
        self.set_saving_server(true, cx);
        let saved = self.backend.add_server(id, name, link);
        cx.spawn_in(window, async move |root, cx| {
            // If it doesn't work, a notice says why.
            let is_saved = saved.await.unwrap_or(false);
            let _ = root.update_in(cx, |root, window, cx| {
                root.set_saving_server(false, cx);
                // The person may do something else by now.
                let is_here = root.tab == Tab::Games
                    && !root.accounts.is_open()
                    && root.is_on_server_form(window, cx);
                root.drop_server_form();
                match is_saved {
                    true if is_here => drop(root.close_server_form(window, cx)),
                    true => root.games.adding_to = None,
                    false if is_here && root.games.adding_to.is_some() => {
                        root.games.server_link.focus_handle(cx).focus(window, cx);
                    }
                    false => {}
                }
            });
        })
        .detach();
    }

    fn is_on_server_form(&mut self, window: &Window, cx: &mut Context<Root>) -> bool {
        let button = self.handle("save-server", 0, cx).is_focused(window);
        let fields = [&self.games.server_name, &self.games.server_link];
        button
            || fields
                .iter()
                .any(|field| field.focus_handle(cx).is_focused(window))
    }

    fn set_saving_server(&mut self, now: bool, cx: &mut Context<Root>) {
        self.games.is_saving_server = now;
        for field in [&self.games.server_name, &self.games.server_link] {
            field.update(cx, |field, _| field.is_locked = now);
        }
        cx.notify();
    }

    /// Brings the added game into view. The state with it can come before or after
    /// the answer.
    fn show_added(&mut self, cx: &mut Context<Root>) {
        let Some(adding) = self.games.adding.as_ref().filter(|adding| adding.is_saved) else {
            return;
        };
        let place_id = adding.place_id;
        let Some(at) = self
            .saved_games()
            .iter()
            .position(|game| Some(game.place_id) == place_id)
        else {
            return;
        };
        let was_saved = adding.was_saved;
        self.games.adding = None;
        self.games.scroll.scroll_to_item(at);
        if was_saved {
            // Otherwise nothing would seem to have happened.
            self.games.lit = place_id;
            cx.spawn(async move |root, cx| {
                cx.background_executor().timer(LIT).await;
                let _ = root.update(cx, |root, cx| {
                    root.games.lit = None;
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub fn draw_games(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let is_looking_up = self.games.is_looking_up;
        let mut rows = std::mem::take(&mut self.games.rows);
        rows.sweep(self.motion.now);
        let mut drawn = Vec::new();
        for row in rows.all() {
            let shown = row.shown(&mut self.motion);
            let content = self.draw_game(&row.item, window, cx);
            drawn.push(
                moved(content)
                    .opacity(shown.opacity)
                    .by(0., shown.down)
                    .scale(shown.scale)
                    .inert(row.is_leaving()),
            );
        }
        // The last one fades out first.
        let is_empty = rows.is_empty();
        self.games.rows = rows;
        let list = div()
            .id("game-list")
            .role(Role::List)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.games.scroll)
            // On the left there is room for the light of a row.
            .pl(px(8.))
            .pr(px(18.))
            .pb(px(14.))
            .children(drawn);
        let list = bar(
            "game-list",
            &self.games.scroll,
            &c,
            !self.motion.reduced,
            list,
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .pt(px(4.))
            .pl(px(12.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .min_h(px(30.))
                    .child(heading("Games")),
            )
            .child(
                digits(div())
                    .flex()
                    .flex_none()
                    .gap(px(8.))
                    .pt(px(10.))
                    .pb(px(12.))
                    .mr(px(18.))
                    .child(div().flex_1().min_w_0().child(self.games.field.clone()))
                    .child(
                        plain_button(
                            "add-game",
                            &c,
                            if is_looking_up {
                                "Looking up…"
                            } else {
                                "Add"
                            },
                        )
                        .min_w(px(116.))
                        .off(is_looking_up)
                        .when(is_looking_up, |button| button.text_color(c.mute))
                        .on_press(cx.listener(
                            |root, pressed: &Pressed, window, cx| {
                                // The second click of a double-click can come after
                                // the answer.
                                if pressed.count <= 1 {
                                    root.add_game(window, cx);
                                }
                            },
                        )),
                    ),
            )
            .when(is_empty, |page| {
                page.child(nothing(
                    "No games saved",
                    Some("Add one with its place ID or link."),
                    &c,
                ))
            })
            .when(!is_empty, |page| page.child(list.flex_1().ml(px(-8.))))
    }

    fn draw_game(&mut self, game: &Game, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let id = game.place_id;
        let is_chosen = self.place() == Some(id);
        let is_lit = self.games.lit == Some(id);
        let how = if self.games.was_key {
            out(0)
        } else {
            fade(200)
        };
        let light = self.motion.to(("game-light", id), f32::from(is_lit), how);
        let picture = self.game_picture(game, Shape::game(&c), window, cx);
        let servers = self.draw_servers(game, cx);
        let row = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(12.))
            .when(light > 0., |row| {
                let under = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-8.))
                    .right(px(-8.));
                row.child(under.rounded(px(8.)).bg(c.hover.opacity(light)))
            })
            .child(moved(picture).glow(None))
            .child(
                div()
                    .id(("game", id))
                    .flex_1()
                    .min_w_0()
                    .tooltip(tip(game.name.clone()))
                    .child(name(game.name.clone()).font_weight(MEDIUM))
                    .child(digits(div()).text_color(c.mute).child(id.to_string())),
            )
            .child(
                plain_button(
                    ("select-game", id),
                    &c,
                    if is_chosen { "Selected" } else { "Select" },
                )
                .w(px(88.))
                .px_0()
                .when(is_chosen, |button| button.bg(c.sel).shadow(c.rim_on()))
                .on_press(cx.listener(move |root, _, _, cx| root.choose_place(id, cx))),
            )
            .child(
                quiet_button(("remove-game", id), &c, "Remove")
                    .ml(px(-4.))
                    .mr(px(-8.))
                    .font_weight(MEDIUM)
                    .aria_label(format!("Remove {}", game.name))
                    .on_press(cx.listener(move |root, pressed: &Pressed, _, _| {
                        // The second click of a double-click can hit the row that
                        // came up.
                        if pressed.count <= 1 {
                            root.games.was_key = pressed.with_keys;
                            root.backend.remove_game(id);
                        }
                    })),
            );
        div()
            .py(px(9.))
            .border_t_1()
            .border_color(c.line)
            .child(row)
            .child(servers)
    }

    /// The private servers of a game, and what adds one.
    fn draw_servers(&mut self, game: &Game, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let id = game.place_id;
        let rows = game.servers.iter().map(|server| {
            let server_id = server.id;
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .min_h(px(30.))
                .child(name(server.name.clone()).flex_1())
                .child(
                    // Only with the game it is one of a kind.
                    quiet_button(
                        gpui::ElementId::from(format!("remove-server-{id}-{server_id}")),
                        &c,
                        "Remove",
                    )
                    .mr(px(-8.))
                    .font_weight(MEDIUM)
                    .aria_label(format!("Remove {}", server.name))
                    .on_press(cx.listener(
                        move |root, pressed: &Pressed, _, _| {
                            // As with the games.
                            if pressed.count <= 1 {
                                root.backend.remove_server(id, server_id);
                            }
                        },
                    )),
                )
        });
        let rows: Vec<_> = rows.collect();
        let is_adding = self.games.adding_to == Some(id);
        let end = match is_adding {
            true => self.draw_server_form(cx),
            false => {
                let focus = self.handle("add-server", id, cx);
                let hover = c.hover;
                let add = press(("add-server", id), &c)
                    .focus(&focus)
                    .gap(px(8.))
                    .h(px(30.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .bg(c.soft)
                    .shadow(c.rim())
                    .font_weight(MEDIUM)
                    .hover(move |style| style.bg(hover))
                    .aria_label(format!("Add server to {}", game.name))
                    .on_press(cx.listener(move |root, _, window, cx| {
                        root.open_server_form(id, window, cx);
                    }))
                    .child(icon(Icon::Plus).size(14.))
                    .child("Add server");
                div().flex().child(add)
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .pt(px(6.))
            // Below the name of the game.
            .pl(px(48.))
            .children(rows)
            .child(end)
    }

    fn draw_server_form(&mut self, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let is_saving = self.games.is_saving_server;
        let focus = self.handle("save-server", 0, cx);
        let there = self.motion.from(("server-form", 0), 0., 1., fade(150));
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .opacity(there)
            .child(
                div()
                    .w(px(150.))
                    .flex_none()
                    .child(self.games.server_name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.games.server_link.clone()),
            )
            .child(
                small_button("save-server", &c, if is_saving { "Adding…" } else { "Add" })
                    .focus(&focus)
                    .min_w(px(64.))
                    .off(is_saving)
                    .when(is_saving, |button| button.text_color(c.mute))
                    .on_press(cx.listener(|root, pressed: &Pressed, window, cx| {
                        if pressed.count <= 1 {
                            root.add_server(window, cx);
                        }
                    })),
            )
            .child(
                quiet_button("leave-server", &c, "Cancel")
                    .ml(px(-4.))
                    .mr(px(-8.))
                    .font_weight(MEDIUM)
                    .off(is_saving)
                    .on_press(cx.listener(|root, _, window, cx| {
                        root.close_server_form(window, cx);
                    })),
            )
    }
}
