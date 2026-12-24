//! The saved games and the field to add one.

use std::time::{Duration, Instant};

use gpui::{Context, Div, Entity, Focusable, Role, ScrollHandle, Window, div, prelude::*, px};

use super::dock::place_in;
use super::draw::moved;
use super::face::Shape;
use super::field::{self, Field};
use super::motion::{fade, out};
use super::parts::{MEDIUM, Pressed, bar, digits, name, plain_button, quiet_button};
use super::stay::Stay;
use super::{Root, Tab, heading, nothing, tip};
use crate::model::Game;

const LIT: Duration = Duration::from_millis(1200);

pub struct Games {
    pub field: Entity<Field>,
    rows: Stay<Game>,
    scroll: ScrollHandle,
    /// What was added last, until its row is shown.
    adding: Option<Adding>,
    is_looking_up: bool,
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
        Games {
            field,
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
        self.show_added(cx);
    }

    fn add_game(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        if self.games.is_looking_up {
            return;
        }
        let text = self.games.field.read(cx).text().to_owned();
        let place_id = place_in(&text);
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
        let is_chosen = self.place(cx) == Some(id);
        let is_lit = self.games.lit == Some(id);
        let how = if self.games.was_key {
            out(0)
        } else {
            fade(200)
        };
        let light = self.motion.to(("game-light", id), f32::from(is_lit), how);
        let picture = self.game_picture(game, Shape::game(&c), window, cx);
        div()
            .relative()
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(9.))
            .border_t_1()
            .border_color(c.line)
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
            )
    }
}
