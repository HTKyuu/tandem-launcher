//! The accounts: their pictures in the title bar, the small list that opens from
//! them, and the list of all.

use std::time::Instant;

use gpui::{
    AnyElement, Context, Div, Entity, Focusable, FontWeight, HighlightStyle, MouseDownEvent, Role,
    ScrollHandle, StyledText, Window, div, prelude::*, px,
};

use super::dock::small_button;
use super::draw::{Spot, moved};
use super::face::{Bite, Shape};
use super::field::{self, Field};
use super::icons::{Icon, icon};
use super::motion::{fade, out};
use super::parts::{
    BOLD, MEDIUM, Press, Pressed, bar, digits, icon_button, name, press, quiet_button,
};
use super::stay::Stay;
use super::theme::{Colors, shadow};
use super::{Root, TITLE_BAR, full_name, measure_to, tip};
use crate::model::Account;

/// The others are only in the list of all.
const MOST: usize = 7;

pub struct Accounts {
    /// The small list.
    is_open: bool,
    pub is_all_open: bool,
    /// The account that is about to be signed out. One at a time.
    asked: Option<u64>,
    pub search: Entity<Field>,
    rows: Stay<Account>,
    scroll: ScrollHandle,
    spot: Spot,
    panel: gpui::FocusHandle,
    /// Nothing moves on a key.
    was_key: bool,
}

impl Accounts {
    pub fn new(c: Colors, window: &mut Window, cx: &mut Context<Root>) -> Accounts {
        let search = cx.new(|cx| Field::new("Search accounts", "Search", c, cx));
        cx.subscribe_in(&search, window, |root, _, event, _, cx| {
            if *event == field::Event::Changed {
                root.accounts.scroll.set_offset(Default::default());
                cx.notify();
            }
        })
        .detach();
        let panel = cx.focus_handle();
        // Tab, or a click on something else that takes the focus: it stays there.
        cx.on_focus_out(&panel, window, |root, _, window, cx| {
            if root.accounts.is_open && window.is_window_active() {
                root.accounts.is_open = false;
                root.accounts.asked = None;
                cx.notify();
            }
        })
        .detach();
        Accounts {
            is_open: false,
            is_all_open: false,
            asked: None,
            search,
            rows: Stay::default(),
            scroll: ScrollHandle::new(),
            spot: Spot::default(),
            panel,
            was_key: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open || self.is_all_open
    }
}

/// Whether an account is one that is looked for.
fn fits(account: &Account, wanted: &str) -> bool {
    let wanted = wanted.trim().to_lowercase();
    let wanted = wanted.strip_prefix('@').unwrap_or(&wanted);
    let names = [&account.name, &account.display_name];
    names
        .iter()
        .any(|name| name.to_lowercase().contains(wanted))
}

impl Root {
    pub fn take_accounts(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let accounts = self.store.accounts().to_vec();
        let is_there = |id: u64| accounts.iter().any(|one| one.user_id == id);
        // The buttons of a row that is gone may have the focus.
        let kinds = ["door", "sign-out", "cancel"];
        let is_lost = self.handles.iter().any(|((kind, id), handle)| {
            kinds.contains(kind) && !is_there(*id) && handle.is_focused(window)
        });
        if is_lost && self.accounts.is_all_open {
            self.accounts.search.focus_handle(cx).focus(window, cx);
        } else if is_lost {
            self.focus_on("pop-add", 0, window, cx);
        }
        self.accounts.asked = self.accounts.asked.filter(|id| is_there(*id));
        let at_once = self.accounts.was_key || !self.accounts.is_all_open;
        let rows = accounts.into_iter().map(|one| (one.user_id, one));
        self.accounts
            .rows
            .show(rows.collect(), Instant::now(), at_once);
    }

    fn toggle_accounts(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        if self.accounts.is_open {
            return self.close_popover(window, cx);
        }
        self.close_all_accounts(window, cx);
        self.accounts.is_open = true;
        self.focus_on("pop-add", 0, window, cx);
        cx.notify();
    }

    fn close_popover(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        if !std::mem::take(&mut self.accounts.is_open) {
            return;
        }
        self.accounts.asked = None;
        self.focus_on("faces", 0, window, cx);
        cx.notify();
    }

    fn open_all_accounts(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        self.accounts.is_open = false;
        self.accounts.asked = None;
        self.close_side(window, cx);
        self.accounts.is_all_open = true;
        self.accounts
            .search
            .update(cx, |search, cx| search.set("", cx));
        self.accounts.scroll.set_offset(Default::default());
        self.accounts.search.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn close_all_accounts(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        if !std::mem::take(&mut self.accounts.is_all_open) {
            return;
        }
        self.accounts.asked = None;
        let has_more = self.store.accounts().len() > MOST;
        self.focus_on(if has_more { "more" } else { "faces" }, 0, window, cx);
        cx.notify();
    }

    /// Closes what is on top of these. False if nothing was open.
    pub fn escape_accounts(&mut self, window: &mut Window, cx: &mut Context<Root>) -> bool {
        if !self.accounts.is_open() {
            return false;
        }
        if let Some(id) = self.accounts.asked {
            // Only the question, not the whole list.
            self.answer(id, window, cx);
        } else if self.accounts.is_open {
            self.close_popover(window, cx);
        } else {
            self.close_all_accounts(window, cx);
        }
        true
    }

    /// The question is closed, whatever the answer.
    fn answer(&mut self, user_id: u64, window: &mut Window, cx: &mut Context<Root>) {
        self.accounts.asked = None;
        self.focus_on("door", user_id, window, cx);
        cx.notify();
    }

    /// The pictures at the top right.
    pub fn draw_faces(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> impl IntoElement + use<> {
        let c = self.look.page;
        let accounts = self.store.accounts().to_vec();
        let shown = &accounts[..accounts.len().min(MOST)];
        let others = accounts.len() - shown.len();
        let mut faces = Vec::new();
        for (i, account) in shown.iter().enumerate() {
            let has_next = i + 1 < shown.len() || others > 0;
            let shape = Shape::face(28., &c).bite(has_next.then_some(Bite(33., 14., 16.)));
            let face = self.face(account, shape, window, cx);
            faces.push(face.when(i > 0, |face| face.ml(px(-9.))));
        }
        if faces.is_empty() {
            let nobody = div().flex().items_center().justify_center().size(px(28.));
            faces.push(
                nobody
                    .rounded_full()
                    .bg(c.picture)
                    .child(icon(Icon::Person)),
            );
        }
        let (focus, focus_more) = (self.handle("faces", 0, cx), self.handle("more", 0, cx));
        let (hover, fg) = (c.hover, c.fg);
        let button = press("faces", &c)
            .focus(&focus)
            .round(17.)
            .occlude()
            .aria_label("Your accounts")
            .aria_expanded(self.accounts.is_open)
            .p(px(3.))
            .rounded_full()
            .hover(move |style| style.bg(hover))
            .on_press(cx.listener(|root, _: &Pressed, window, cx| root.toggle_accounts(window, cx)))
            .child(moved(div().flex().children(faces)).glow(None));
        let more = (others > 0).then(|| {
            press("more", &c)
                .focus(&focus_more)
                .round(14.)
                .occlude()
                .aria_label(format!("{others} more, show all accounts"))
                .when(!self.accounts.is_all_open, |more| {
                    more.tooltip(tip("All accounts"))
                })
                .justify_center()
                .h(px(28.))
                .min_w(px(28.))
                .ml(px(-12.))
                .px(px(5.))
                .border(px(1.5))
                .border_dashed()
                .border_color(c.mute)
                .rounded_full()
                .text_size(px(12.))
                .font_weight(BOLD)
                .hover(move |style| style.bg(hover).border_color(fg))
                .on_press(cx.listener(|root, _: &Pressed, window, cx| {
                    match root.accounts.is_all_open {
                        true => root.close_all_accounts(window, cx),
                        false => root.open_all_accounts(window, cx),
                    }
                }))
                .child(digits(div()).child(format!("+{others}")))
        });
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .child(button)
            .children(more)
            .child(measure_to(self.accounts.spot.clone()))
    }

    pub fn draw_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Option<AnyElement> {
        let is_open = self.accounts.is_open;
        let (goal, ms) = if is_open { (1., 180) } else { (0., 130) };
        let there = self.motion.from(("accounts", 0), 0., goal, out(ms));
        if there == 0. && !is_open {
            return None;
        }
        let c = self.look.solid;
        let accounts = self.store.accounts().to_vec();
        let mut rows = Vec::new();
        for account in accounts.iter().take(MOST) {
            rows.push(self.popover_row(account, window, cx));
        }
        let hover = c.hover;
        let all = (accounts.len() > MOST).then(|| {
            press("show-all", &c)
                .w_full()
                .min_h(px(34.))
                .mb(px(4.))
                .gap(px(15.))
                .px(px(12.))
                .rounded(px(8.))
                .font_weight(MEDIUM)
                .hover(move |style| style.bg(hover))
                .on_press(
                    cx.listener(|root, _: &Pressed, window, cx| root.open_all_accounts(window, cx)),
                )
                .child(icon(Icon::Friends).color(c.mute))
                .child(format!("Show all {}", accounts.len()))
        });
        let add = self
            .add_account_button("pop-add", &c, cx)
            .w_full()
            .gap(px(15.));
        let spot = self.accounts.spot.get();
        let panel = div()
            .id("accounts")
            .role(Role::Dialog)
            .aria_label("Your accounts")
            .track_focus(&self.accounts.panel)
            .occlude()
            .when(is_open, |panel| {
                let faces = self.accounts.spot.clone();
                panel.on_mouse_down_out(cx.listener(
                    move |root, event: &MouseDownEvent, window, cx| {
                        // The pictures themselves close it.
                        if !faces.get().contains(&event.position) {
                            root.close_popover(window, cx);
                        }
                    },
                ))
            })
            .w(px(232.))
            .p(px(6.))
            .border_1()
            .border_color(c.edge)
            .rounded(px(12.))
            .bg(c.float)
            .shadow(shadow(12., 32., 0.33))
            .child(div().mb(px(4.)).children(rows))
            .children(all)
            .child(add);
        let scale = if self.motion.reduced {
            1.
        } else {
            0.96 + 0.04 * there
        };
        let panel = moved(panel)
            .opacity(there)
            .scale(scale)
            // From the last picture.
            .origin(1. - 18. / 232., 0.)
            .glow(None)
            .inert(!is_open);
        let right = window.viewport_size().width - spot.right();
        let place = div().absolute().right(right).top(spot.bottom() + px(6.));
        Some(place.child(panel).into_any_element())
    }

    fn popover_row(
        &mut self,
        account: &Account,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> AnyElement {
        let c = self.look.solid;
        let id = account.user_id;
        self.forget_question(id, window, cx);
        let row = div()
            .id(("listed", id))
            .flex()
            .items_center()
            .gap(px(10.))
            .py(px(5.))
            .px(px(8.));
        if self.accounts.asked == Some(id) {
            let (sign_out, cancel) = self.answers(id, &c, cx);
            return row
                .flex_wrap()
                .justify_end()
                .gap(px(6.))
                .pt(px(8.))
                .pb(px(10.))
                .child(
                    div()
                        .w_full()
                        .child(format!("Sign out {}?", account.display_name)),
                )
                .child(sign_out)
                .child(cancel)
                .into_any_element();
        }
        let face = self.face(account, Shape::face(24., &c), window, cx);
        let focus = self.handle("door", id, cx);
        let is_login_open = self.login_is_open;
        row.tooltip(tip(full_name(account)))
            .child(face)
            .child(name(account.display_name.clone()).flex_1())
            .when(account.needs_login, |row| {
                row.child(
                    press(("log-in", id), &c)
                        .off(is_login_open)
                        .flex_none()
                        .min_h(px(28.))
                        .px(px(2.))
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .font_weight(MEDIUM)
                        .underline()
                        .aria_label(format!("Log in again: {}", account.display_name))
                        .when(is_login_open, |button| button.text_color(c.mute))
                        .on_press(cx.listener(|root, _: &Pressed, _, cx| root.open_login(cx)))
                        .child("Log in"),
                )
            })
            .child(
                icon_button(
                    ("door", id),
                    &c,
                    format!("Sign out {}", account.display_name),
                    Icon::SignOut,
                )
                .focus(&focus)
                .my(px(-2.))
                .mr(px(-4.))
                .on_press(cx.listener(move |root, _: &Pressed, window, cx| {
                    root.ask_to_sign_out(id, window, cx);
                })),
            )
            .into_any_element()
    }

    fn ask_to_sign_out(&mut self, user_id: u64, window: &mut Window, cx: &mut Context<Root>) {
        self.accounts.asked = Some(user_id);
        self.focus_on("cancel", user_id, window, cx);
        cx.notify();
    }

    /// The question goes when the focus does.
    fn forget_question(&mut self, id: u64, window: &Window, cx: &mut Context<Root>) {
        if self.accounts.asked == Some(id)
            && !self.handle("sign-out", id, cx).is_focused(window)
            && !self.handle("cancel", id, cx).is_focused(window)
        {
            self.accounts.asked = None;
        }
    }

    fn answers(&mut self, id: u64, c: &Colors, cx: &mut Context<Root>) -> (Press, Press) {
        let (focus_yes, focus_no) = (
            self.handle("sign-out", id, cx),
            self.handle("cancel", id, cx),
        );
        // The second click of a double-click on the door answers nothing.
        let yes = small_button(("sign-out", id), c, "Sign out")
            .focus(&focus_yes)
            .on_press(cx.listener(move |root, pressed: &Pressed, window, cx| {
                if pressed.count <= 1 {
                    root.accounts.was_key = pressed.with_keys;
                    root.answer(id, window, cx);
                    // Not while it runs. Then a notice says so.
                    root.backend.remove_account(id);
                }
            }));
        let no = quiet_button(("cancel", id), c, "Cancel")
            .focus(&focus_no)
            .on_press(cx.listener(move |root, pressed: &Pressed, window, cx| {
                if pressed.count <= 1 {
                    root.answer(id, window, cx);
                }
            }));
        (yes, no)
    }

    pub fn draw_all_accounts(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Option<AnyElement> {
        let is_open = self.accounts.is_all_open;
        let (goal, ms) = if is_open { (1., 180) } else { (0., 130) };
        let there = self.motion.from(("all-accounts", 0), 0., goal, fade(ms));
        let grown = self.motion.from(("all-accounts-box", 0), 0., goal, out(ms));
        if there == 0. && !is_open {
            return None;
        }
        let c = self.look.solid;
        let wanted = self.accounts.search.read(cx).text().to_owned();
        let mut rows = std::mem::take(&mut self.accounts.rows);
        rows.sweep(self.motion.now);
        let mut drawn = Vec::new();
        for row in rows.all().iter().filter(|row| fits(&row.item, &wanted)) {
            let shown = row.shown(&mut self.motion);
            let content = self.all_row(&row.item, window, cx);
            drawn.push(
                moved(content)
                    .opacity(shown.opacity)
                    .by(0., shown.down)
                    .scale(shown.scale)
                    .inert(row.is_leaving()),
            );
        }
        let found_none = drawn.is_empty() && !rows.is_empty();
        self.accounts.rows = rows;
        let count = self.store.accounts().len();
        let add = self.add_account_button("all-add", &c, cx).w_full();
        let list = div()
            .id("all-accounts")
            .role(Role::List)
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.accounts.scroll)
            .px(px(8.))
            .children(drawn)
            .when(found_none, |list| {
                list.child(
                    div()
                        .py(px(24.))
                        .flex()
                        .justify_center()
                        .text_color(c.mute)
                        .child("No account found"),
                )
            });
        let list = bar(
            "all-accounts",
            &self.accounts.scroll,
            &c,
            !self.motion.reduced,
            list,
        );
        let boxed = div()
            .id("all-accounts-box")
            .role(Role::Dialog)
            .aria_label("Accounts")
            .occlude()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(440.))
            .max_h(px(560.).min(window.viewport_size().height - px(TITLE_BAR + 16.)))
            .pt(px(14.))
            .px(px(16.))
            .pb(px(16.))
            .border_1()
            .border_color(c.edge)
            .rounded(px(14.))
            .bg(c.over)
            .shadow(shadow(12., 32., 0.33))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .mb(px(10.))
                    .child(div().text_size(px(14.)).font_weight(BOLD).child("Accounts"))
                    .child(
                        digits(div())
                            .flex_1()
                            .text_color(c.mute)
                            .child(count.to_string()),
                    )
                    .child(
                        icon_button("close-accounts", &c, "Close accounts", Icon::X)
                            .mr(px(-6.))
                            .on_press(cx.listener(|root, _: &Pressed, window, cx| {
                                root.close_all_accounts(window, cx);
                            })),
                    ),
            )
            .child(div().flex_none().child(self.accounts.search.clone()))
            .child(list.mt(px(8.)).mb(px(10.)).mx(px(-8.)))
            .child(div().flex_none().child(add));
        let scale = if self.motion.reduced {
            1.
        } else {
            0.97 + 0.03 * grown
        };
        let boxed = moved(boxed).scale(scale).glow(None);
        let ground = div()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.467))
            .child(
                // The window can still be moved, and closed.
                div()
                    .id("behind-accounts")
                    .occlude()
                    .absolute()
                    .top(px(TITLE_BAR))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .pt(px(4.))
                    .px(px(12.))
                    .pb(px(12.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_any_mouse_down(cx.listener(|root, _, window, cx| {
                        root.close_all_accounts(window, cx);
                    }))
                    .child(
                        div()
                            .id("in-accounts")
                            .flex()
                            .justify_center()
                            .w_full()
                            .max_w(px(440.))
                            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                            .child(boxed),
                    ),
            );
        Some(
            moved(ground)
                .opacity(there)
                .glow(None)
                .inert(!is_open)
                .into_any_element(),
        )
    }

    fn all_row(&mut self, account: &Account, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.solid;
        let id = account.user_id;
        let face = self.face(account, Shape::face(28., &c), window, cx);
        self.forget_question(id, window, cx);
        let row = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .min_h(px(44.))
            .py(px(4.))
            .child(face);
        if self.accounts.asked == Some(id) {
            let (sign_out, cancel) = self.answers(id, &c, cx);
            let question = format!("Sign out {}?", account.display_name);
            return row
                .on_mouse_down_out(cx.listener(|root, _, _, cx| {
                    root.accounts.asked = None;
                    cx.notify();
                }))
                .child(div().flex_1().min_w_0().child(question))
                .child(sign_out)
                .child(cancel);
        }
        let focus = self.handle("door", id, cx);
        let is_login_open = self.login_is_open;
        row.child(
            div()
                .id(("full-name", id))
                .flex_1()
                .min_w_0()
                .tooltip(tip(full_name(account)))
                .child(div().truncate().child(both_names(account, &c))),
        )
        .when(account.needs_login, |row| {
            row.child(
                small_button(("log-in-again", id), &c, "Log in again")
                    .off(is_login_open)
                    .aria_label(format!("Log in again: {}", account.display_name))
                    .when(is_login_open, |button| button.text_color(c.mute))
                    .on_press(cx.listener(|root, pressed: &Pressed, _, cx| {
                        // The second click of a double-click on `Sign out` in the
                        // question.
                        if pressed.count <= 1 {
                            root.open_login(cx);
                        }
                    })),
            )
        })
        .child(
            quiet_button(("sign-out-of", id), &c, "Sign out")
                .focus(&focus)
                .aria_label(format!("Sign out {}", account.display_name))
                .on_press(cx.listener(move |root, pressed: &Pressed, window, cx| {
                    if pressed.count <= 1 {
                        root.ask_to_sign_out(id, window, cx);
                    }
                })),
        )
    }
}

/// `Nova @nova`, the second one quieter.
fn both_names(account: &Account, c: &Colors) -> StyledText {
    let first = account.display_name.len();
    let text = match account.name.is_empty() {
        true => account.display_name.clone(),
        false => format!("{}  @{}", account.display_name, account.name),
    };
    let strong = HighlightStyle {
        font_weight: Some(FontWeight::MEDIUM),
        ..Default::default()
    };
    let quiet = HighlightStyle {
        color: Some(c.mute),
        ..Default::default()
    };
    let end = text.len();
    let parts = [(0..first, strong), (first..end, quiet)];
    StyledText::new(text).with_highlights(parts.into_iter().filter(|(part, _)| !part.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_finds_an_account_by_either_name() {
        let account = Account {
            name: "novabuilds".into(),
            display_name: "Nova".into(),
            ..Account::default()
        };
        assert!(fits(&account, " NOVA "));
        assert!(fits(&account, "@novab"));
        assert!(fits(&account, ""));
        assert!(!fits(&account, "mika"));
    }
}
