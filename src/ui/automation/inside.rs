//! One automation: what it does, where it clicks, and in which accounts.

use std::sync::Arc;

use gpui::{
    Context, Div, MouseButton, MouseDownEvent, ObjectFit, RenderImage, Window, div, img,
    prelude::*, px,
};
use image::{Frame, RgbaImage};

use super::super::dock::{small_button, text_button};
use super::super::draw::Spot as Place;
use super::super::friends::{Grid, Tile};
use super::super::icons::Icon;
use super::super::parts::{BOLD, MEDIUM, Pressed, choice, digits, icon_button, name, press};
use super::super::store::Change;
use super::super::theme::Colors;
use super::super::{Root, Tab, measure_to, now_ms};
use super::status;
use crate::model::Account;
use crate::model::automation::{Automation, Every, INSIDE, Spot, Step, owner};
use crate::platform::{Permission, Picture};

const EVERY: [Every; 3] = [Every::One, Every::Five, Every::Ten];
/// The queue is never narrower, and the picture never wider.
const QUEUE: f32 = 306.;
const WIDEST: f32 = 560.;
const GAP: f32 = 16.;

#[derive(Default)]
pub struct Preview {
    is_on: bool,
    is_asking: bool,
    /// Whether there was an answer since it is on.
    is_known: bool,
    /// The account whose window it is.
    shown: Option<(u64, Arc<RenderImage>)>,
    place: Place,
}

/// How large the picture is on a page that is so wide.
fn size_of_picture(page: f32) -> (f32, f32) {
    let (width, height) = (f32::from(INSIDE.0), f32::from(INSIDE.1));
    let wide = ((page - GAP) * 0.562).min(page - GAP - QUEUE).min(WIDEST);
    (wide, wide * height / width)
}

/// The pixel of the window at these shares of the picture.
fn spot_at(across: f32, down: f32) -> Spot {
    let (width, height) = (f64::from(INSIDE.0), f64::from(INSIDE.1));
    Spot::from((f64::from(across) * width, f64::from(down) * height))
}

impl Root {
    pub(super) fn wants_preview(&self) -> bool {
        let clicks = |one: &Automation| one.steps.iter().any(|s| matches!(s, Step::Click(_)));
        self.is_seen && self.tab == Tab::Automation && self.opened().is_some_and(clicks)
    }

    /// Call it when something may have changed. The window gets its own size back as
    /// soon as nobody looks at its picture anymore.
    pub fn mind_preview(&mut self, cx: &mut Context<Root>) {
        let wants = self.wants_preview();
        if wants == self.automations.preview.is_on {
            return;
        }
        self.automations.preview.is_on = wants;
        if wants {
            self.ask_preview(cx);
            self.watch(cx);
        } else {
            self.backend.end_preview();
            self.show_picture(None, cx);
            self.automations.preview.is_known = false;
        }
    }

    /// Not again while the person is in another window, maybe the one on the picture:
    /// that would get the size for clicks over and over.
    pub fn ask_preview(&mut self, cx: &mut Context<Root>) {
        let preview = &self.automations.preview;
        let is_away = preview.is_known && !self.is_active;
        if !preview.is_on || preview.is_asking || is_away {
            return;
        }
        let Some(automation) = self.opened() else {
            return;
        };
        let id = automation.id;
        let accounts = self.store.accounts().iter().map(|one| one.user_id);
        let users = accounts
            .filter(|id| automation.users.contains(id))
            .collect();
        self.automations.preview.is_asking = true;
        let answer = self.backend.preview(users);
        cx.spawn(async move |root, cx| {
            let picture = answer.await.ok().flatten();
            let _ = root.update(cx, |root, cx| {
                root.automations.preview.is_asking = false;
                if !root.automations.preview.is_on {
                    return;
                }
                if root.automations.open == Some(id) {
                    root.automations.preview.is_known = true;
                    root.show_picture(picture, cx);
                } else {
                    // Another one was opened meanwhile.
                    root.ask_preview(cx);
                }
            });
        })
        .detach();
    }

    fn show_picture(&mut self, picture: Option<(u64, Picture)>, cx: &mut Context<Root>) {
        let shown = picture.and_then(|(user_id, picture)| {
            // The window wants blue first, as they are.
            let image = RgbaImage::from_raw(picture.width, picture.height, picture.bgra)?;
            Some((user_id, Arc::new(RenderImage::new(vec![Frame::new(image)]))))
        });
        let before = std::mem::replace(&mut self.automations.preview.shown, shown);
        if let Some((_, before)) = before {
            // Not before the frame that still shows it is gone.
            cx.defer(move |cx| cx.drop_image(before, None));
        }
        cx.notify();
    }

    fn pick_spot(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Root>) {
        let place = self.automations.preview.place.get();
        let at = event.position - place.origin;
        let spot = spot_at(at.x / place.size.width, at.y / place.size.height);
        self.set_step(self.automations.chosen, Step::Click(Some(spot)), window, cx);
    }

    fn delete_automation(&mut self, id: u64, window: &mut Window, cx: &mut Context<Root>) {
        self.automations.is_naming = false;
        self.leave_automation(window, cx);
        self.has_switched = true;
        let mut all = self.all_automations().to_vec();
        all.retain(|one| one.id != id);
        self.change(Change::Automations(all), window, cx);
        self.focus_on("add-automation", 0, window, cx);
    }

    pub(super) fn draw_inside(
        &mut self,
        automation: &Automation,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Div {
        let c = self.look.page;
        let head = self.draw_inside_head(automation, &c, cx);
        let queue = self.draw_queue(automation, cx);
        let title = |text: &'static str| div().font_weight(MEDIUM).child(text);
        let quiet = |text: String| digits(name(text)).text_color(c.mute);
        let line = status(automation, self.progress_of(automation.id), now_ms());
        let over = |left: Div, right: Div| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .h(px(28.))
                .child(left)
                .child(right)
        };
        let queue = div()
            .flex_1()
            .min_w_0()
            .child(over(title("Queue"), quiet(line)))
            .child(queue);
        let preview = self.wants_preview().then(|| {
            let page = f32::from(window.viewport_size().width) - 156. - 30.;
            let (wide, high) = size_of_picture(page);
            let whose = self.automations.preview.shown.as_ref();
            let whose = whose.map(|(user_id, _)| self.store.account(*user_id).display_name);
            div()
                .flex_none()
                .w(px(wide))
                .child(over(
                    title("Click position"),
                    quiet(whose.unwrap_or_default()),
                ))
                .child(self.draw_preview(automation, wide, high, &c, cx))
        });
        let accounts = self.draw_users(automation, &c, window, cx);
        div()
            .child(head)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(GAP))
                    .mt(px(4.))
                    .child(queue)
                    .children(preview),
            )
            .child(accounts)
    }

    fn draw_inside_head(
        &mut self,
        automation: &Automation,
        c: &Colors,
        cx: &mut Context<Root>,
    ) -> Div {
        let id = automation.id;
        let head = div().flex().items_center().h(px(34.)).gap(px(10.)).child(
            icon_button("leave-automation", c, "All automations", Icon::Back)
                .ml(px(-8.))
                .on_press(cx.listener(|root, _, window, cx| root.close_automation(window, cx))),
        );
        if self.automations.is_asked {
            let keep = self.handle("keep-automation", 0, cx);
            return head
                .child(
                    name(format!("Delete {}?", automation.name))
                        .flex_1()
                        .text_size(px(14.))
                        .font_weight(BOLD),
                )
                .child(
                    small_button("keep-automation", c, "Keep")
                        .focus(&keep)
                        .on_press(cx.listener(|root, _, window, cx| {
                            root.escape_automation(window, cx);
                        })),
                )
                .child(
                    small_button("really-delete", c, "Delete")
                        .text_color(c.bad)
                        .on_press(cx.listener(move |root, pressed: &Pressed, window, cx| {
                            // The second click of a double-click on the bin.
                            if pressed.count <= 1 {
                                root.delete_automation(id, window, cx);
                            }
                        })),
                );
        }
        let hover = c.hover;
        let focus = self.handle("automation-name", 0, cx);
        let title = match self.automations.is_naming {
            true => div().flex_1().child(self.automations.name.clone()),
            false => div().flex().flex_1().min_w_0().child(
                press("automation-name", c)
                    .focus(&focus)
                    .round(7.)
                    .stays()
                    .min_w_0()
                    .max_w_full()
                    .h(px(28.))
                    .ml(px(-6.))
                    .px(px(6.))
                    .rounded(px(7.))
                    .text_size(px(14.))
                    .font_weight(BOLD)
                    .hover(move |style| style.bg(hover))
                    .aria_label(format!("Rename {}", automation.name))
                    .on_press(cx.listener(|root, _, window, cx| root.begin_naming(window, cx)))
                    .child(name(automation.name.clone())),
            ),
        };
        let chosen = EVERY.iter().position(|every| *every == automation.every);
        let texts = EVERY.map(|every| format!("{}m", u32::from(every)));
        let every = choice(
            "automation-every",
            "Every",
            c,
            texts,
            chosen.unwrap_or(0),
            cx.listener(move |root, at: &usize, window, cx| {
                let every = EVERY[*at];
                root.change_automation(id, |one| one.every = every, window, cx);
            }),
        );
        let bin = self.handle("delete-automation", 0, cx);
        head.child(title)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .text_color(c.mute)
                    .child("Every")
                    .child(every),
            )
            .child(self.switch_of(automation, c, cx))
            .child(
                icon_button("delete-automation", c, "Delete automation", Icon::Bin)
                    .focus(&bin)
                    .mx(px(-4.))
                    .on_press(cx.listener(|root, _, window, cx| {
                        root.automations.is_asked = true;
                        root.automations.listening = None;
                        // Not on Delete, or Enter twice would do it.
                        root.focus_on("keep-automation", 0, window, cx);
                        cx.notify();
                    })),
            )
    }

    /// The window of a selected account, with a ring around the spot that is clicked.
    fn draw_preview(
        &mut self,
        automation: &Automation,
        wide: f32,
        high: f32,
        c: &Colors,
        cx: &mut Context<Root>,
    ) -> Div {
        let preview = &self.automations.preview;
        let frame = div()
            .relative()
            .w(px(wide))
            .h(px(high))
            .rounded(px(9.))
            .overflow_hidden()
            .bg(c.soft)
            .shadow(c.rim());
        let Some((_, picture)) = &preview.shown else {
            let allow = self
                .ask_row(Permission::Pictures, c, cx)
                .map(|row| row.w_full().mb(px(14.)).text_left());
            let texts = div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .px(px(24.))
                .text_center()
                .text_color(c.mute)
                .children(allow)
                .child(
                    div()
                        .font_weight(MEDIUM)
                        .text_color(c.fg)
                        .child("No window shown"),
                )
                .child("Show the window of a selected account to pick the spot.");
            // Not for the blink until the first picture is there.
            return frame.when(preview.is_known, |frame| frame.child(texts));
        };
        let spot = match automation.steps.get(self.automations.chosen) {
            Some(Step::Click(spot)) => *spot,
            _ => None,
        };
        let ring = spot.map(|spot| {
            const RING: f32 = 28.;
            let part = |at: u16, of: u16| (f32::from(at) + 0.5) / f32::from(of);
            // White with a dark line on both sides can be seen on everything. All of it
            // are borders: a shadow would also lie on the spot itself.
            let dark = gpui::black().opacity(0.6);
            let circle = |size: f32| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(size))
                    .rounded_full()
            };
            circle(RING)
                .absolute()
                .left(px(part(spot.x, INSIDE.0) * wide - RING / 2.))
                .top(px(part(spot.y, INSIDE.1) * high - RING / 2.))
                .border_1()
                .border_color(dark)
                .child(
                    circle(RING - 2.)
                        .border_2()
                        .border_color(gpui::white())
                        .child(
                            circle(RING - 6.)
                                .border_1()
                                .border_color(dark)
                                .child(circle(6.).bg(dark).child(circle(4.).bg(gpui::white()))),
                        ),
                )
        });
        frame
            .cursor_crosshair()
            .on_mouse_down(MouseButton::Left, cx.listener(Root::pick_spot))
            .child(
                img(picture.clone())
                    .size_full()
                    .rounded(px(9.))
                    .object_fit(ObjectFit::Fill),
            )
            .child(measure_to(preview.place.clone()))
            .children(ring)
    }

    fn draw_users(
        &mut self,
        automation: &Automation,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Div {
        let id = automation.id;
        let all = self.all_automations().to_vec();
        let is_taken = |user_id: u64| owner(&all, user_id).is_some_and(|one| one.id != id);
        let accounts = self.store.accounts().iter().map(|one| one.user_id);
        let free: Vec<u64> = accounts.filter(|user_id| !is_taken(*user_id)).collect();
        let count = automation.users.len();
        let is_all = free.iter().all(|id| automation.users.contains(id));
        let failed = self.progress_of(id).map(|one| one.failed.clone());
        let failed = failed.unwrap_or_default();
        let tiles = {
            let (all, users) = (all.clone(), automation.users.clone());
            move |root: &mut Root,
                  account: &Account,
                  window: &mut Window,
                  cx: &mut Context<Root>| {
                let user_id = account.user_id;
                let is_on = users.contains(&user_id);
                let taken = owner(&all, user_id).filter(|one| one.id != id);
                let c = root.look.page;
                let beside = match taken {
                    Some(other) => Some((other.name.clone(), c.mute)),
                    None if is_on && failed.contains(&user_id) => {
                        Some(("Didn't work".to_owned(), c.warn))
                    }
                    None => None,
                };
                let tile = Tile {
                    kind: "automated",
                    is_on,
                    below: None,
                    beside,
                    is_dim: taken.is_some(),
                    // It can still be taken out.
                    is_off: taken.is_some() && !is_on,
                };
                let press = move |root: &mut Root, window: &mut Window, cx: &mut Context<Root>| {
                    let change = |one: &mut Automation| match is_on {
                        true => one.users.retain(|one| *one != user_id),
                        false => one.users.push(user_id),
                    };
                    root.change_automation(id, change, window, cx);
                };
                root.draw_choice(account, tile, press, window, cx)
            }
        };
        let drawn = self.draw_accounts(Grid::ALL, window, cx, tiles);
        div()
            .mt(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_h(px(30.))
                    .child(digits(div()).text_color(c.mute).child(match count {
                        0 => "Pick the accounts".to_owned(),
                        _ => format!("{count} selected"),
                    }))
                    .when(!free.is_empty(), |line| {
                        let text = if is_all { "Select none" } else { "Select all" };
                        let button = text_button("automate-all", c, text).mr(px(-10.));
                        line.child(button.on_press(cx.listener(move |root, _, window, cx| {
                            let change = |one: &mut Automation| match is_all {
                                true => one.users.clear(),
                                // Those that are gray here stay too.
                                false => {
                                    let mut more = free.clone();
                                    more.retain(|user_id| !one.users.contains(user_id));
                                    one.users.extend(more);
                                }
                            };
                            root.change_automation(id, change, window, cx);
                        })))
                    }),
            )
            .child(drawn.mt(px(2.)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_keeps_its_shape_and_leaves_room_for_the_queue() {
        let (wide, high) = size_of_picture(714.);
        assert!((wide - 392.).abs() < 1. && (high - 309.).abs() < 1.);
        assert_eq!(size_of_picture(574.).0, 574. - 16. - 306.);
        assert_eq!(size_of_picture(2000.).0, WIDEST);
    }

    #[test]
    fn a_place_on_the_picture_is_a_pixel_of_the_window() {
        assert_eq!(spot_at(0., 0.), Spot { x: 0, y: 0 });
        assert_eq!(spot_at(0.5, 0.5), Spot { x: 400, y: 315 });
        assert_eq!(spot_at(1., 1.2), Spot { x: 799, y: 629 });
    }
}
