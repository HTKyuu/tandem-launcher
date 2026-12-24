//! Accounts that are kept from being kicked for idling.

use gpui::{Context, Div, Window, div, prelude::*, px};

use super::dock::text_button;
use super::parts::digits;
use super::store::Change;
use super::{Root, heading, nothing};

impl Root {
    pub fn draw_automation(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let everyone: Vec<u64> = self
            .store
            .accounts()
            .iter()
            .map(|one| one.user_id)
            .collect();
        if everyone.is_empty() {
            return div()
                .child(heading("Anti AFK"))
                .child(nothing("No accounts yet", None, &c));
        }
        let count = self.store.settings().stay_active.len();
        let is_all = count == everyone.len();
        let accounts = self.draw_accounts(window, cx, |root, account, window, cx| {
            let id = account.user_id;
            let is_on = root.store.settings().stay_active.contains(&id);
            let press = move |root: &mut Root, window: &mut Window, cx: &mut Context<Root>| {
                let mut active = root.store.settings().stay_active.clone();
                match active.iter().position(|other| *other == id) {
                    Some(at) => _ = active.remove(at),
                    None => active.push(id),
                }
                root.change(Change::StayActive(active), window, cx);
            };
            root.draw_choice("active", account, is_on, None, press, window, cx)
        });
        let select = if is_all { "Select none" } else { "Select all" };
        let active = if is_all { Vec::new() } else { everyone };
        let line = "Rejoins before the kick, hidden only";
        div()
            .child(heading("Anti AFK"))
            .child(div().text_color(c.mute).child(line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .mt(px(8.))
                    .min_h(px(30.))
                    .child(
                        digits(div())
                            .flex_1()
                            .text_color(c.mute)
                            .child(format!("{count} selected")),
                    )
                    .child(text_button("active-all", &c, select).on_press(cx.listener(
                        move |root, _, window, cx| {
                            root.change(Change::StayActive(active.clone()), window, cx);
                        },
                    ))),
            )
            .child(accounts.mt(px(2.)))
    }
}
