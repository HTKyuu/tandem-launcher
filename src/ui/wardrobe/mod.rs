//! The Avatar page: accounts, saved presets and Roblox's free items.

mod items;
mod presets;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use gpui::{Context, Div, Entity, Window, div, prelude::*, px};

use super::dock::text_button;
use super::field::{self, Field};
use super::friends::{Grid, Tile, trouble};
use super::parts::{Pressed, digits, plain_button};
use super::stay::Stay;
use super::theme::Colors;
use super::{Root, Tab, heading, nothing};
use crate::avatars::{Dressing, Group, Item, Progress};
use crate::model::Account;
use crate::model::preset::{ItemId, Preset};

pub struct Wardrobe {
    selected: HashSet<u64>,
    progress: HashMap<u64, Progress>,
    is_running: bool,
    /// Wear was pressed and there is no answer yet.
    is_asking: bool,
    /// Other items are picked by now, so how it went says nothing about them.
    is_past: bool,
    items: Items,
    /// In the order they were picked.
    picked: Vec<ItemId>,
    /// The preset that all of the picked ones are from.
    preset: Option<u64>,
    rows: Stay<Preset>,
    /// Whether the preset is about to be deleted.
    is_asked: bool,
    pub name: Entity<Field>,
    /// The preset that gets a name.
    naming: Option<u64>,
    /// None shows all.
    group: Option<Group>,
    pub search: Entity<Field>,
    pictures: items::Pictures,
    /// How far down on the page the items begin.
    top: items::Top,
}

/// What Roblox gives away.
enum Items {
    /// Not asked for yet.
    Unknown,
    Loading,
    Failed,
    Known(Arc<[Item]>),
}

impl Wardrobe {
    pub fn new(c: Colors, window: &mut Window, cx: &mut Context<Root>) -> Wardrobe {
        let name = cx.new(|cx| Field::new("Name", "Name", c, cx).low());
        cx.subscribe_in(&name, window, |root, _, event, window, cx| {
            // Another program takes the focus for a moment. Then the typing goes on.
            let is_away = *event == field::Event::Left && !window.is_window_active();
            if *event != field::Event::Changed && root.wardrobe.naming.is_some() && !is_away {
                root.end_naming_preset(true, window, cx);
            }
        })
        .detach();
        let search = cx.new(|cx| Field::new("Search items", "Search", c, cx).low());
        cx.subscribe(&search, |_, _, event, cx| {
            if *event == field::Event::Changed {
                cx.notify();
            }
        })
        .detach();
        Wardrobe {
            selected: HashSet::new(),
            progress: HashMap::new(),
            is_running: false,
            is_asking: false,
            is_past: false,
            items: Items::Unknown,
            picked: Vec::new(),
            preset: None,
            rows: Stay::default(),
            is_asked: false,
            name,
            naming: None,
            group: None,
            search,
            pictures: HashMap::new(),
            top: items::Top::default(),
        }
    }

    fn known(&self) -> &[Item] {
        match &self.items {
            Items::Known(items) => items,
            _ => &[],
        }
    }

    fn item(&self, id: ItemId) -> Option<&Item> {
        self.known().iter().find(|item| item.id == id)
    }
}

/// What to say about an account that gets something to wear.
fn line(progress: &Progress, is_running: bool) -> Option<String> {
    let (items, all) = (progress.items, progress.all);
    let trouble = trouble(progress.problem, progress.wait_ms);
    trouble.or_else(|| match (progress.is_done, progress.has_changed) {
        (true, true) if items == all => Some("Done".to_owned()),
        (true, true) => Some(format!("{items} of {all} items")),
        (true, false) if is_running || items == 0 => Some("Didn't work".to_owned()),
        (false, _) if is_running => Some(format!("{items} of {all}")),
        // It was stopped.
        _ => None,
    })
}

/// What the button says that starts it.
fn wear(count: usize, is_preset: bool) -> String {
    match count {
        _ if is_preset => "Wear outfit".to_owned(),
        0 => "Wear".to_owned(),
        1 => "Wear 1 item".to_owned(),
        _ => format!("Wear {count} items"),
    }
}

impl Root {
    /// Call it when the accounts or the saved presets may be different.
    pub fn take_wardrobe(&mut self) {
        let accounts = self.store.accounts();
        let can = |id: &u64| {
            let mut accounts = accounts.iter();
            accounts.any(|one| one.user_id == *id && !one.needs_login)
        };
        self.wardrobe.selected.retain(can);
        let presets = &self.store.settings().presets;
        let chosen = self.wardrobe.preset;
        if !presets.iter().any(|one| Some(one.id) == chosen) {
            self.wardrobe.preset = None;
            self.wardrobe.is_asked = false;
            self.wardrobe.naming = None;
        }
        let rows = presets.iter().map(|one| (one.id, one.clone())).collect();
        let at_once = self.tab != Tab::Avatar;
        self.wardrobe.rows.show(rows, Instant::now(), at_once);
    }

    pub fn ask_wardrobe(&mut self, cx: &mut Context<Root>) {
        let Dressing { running, accounts } = self.backend.dressing();
        self.wardrobe.is_running = running;
        let progress = accounts.into_iter().map(|one| (one.user_id, one));
        self.wardrobe.progress = progress.collect();
        cx.notify();
    }

    pub fn load_items(&mut self, cx: &mut Context<Root>) {
        match self.wardrobe.items {
            Items::Loading => return,
            // They stay until there are newer ones.
            Items::Known(_) => {}
            Items::Unknown | Items::Failed => self.wardrobe.items = Items::Loading,
        }
        let answer = self.backend.free_items();
        cx.spawn(async move |root, cx| {
            let items = answer.await.ok().flatten();
            let _ = root.update(cx, |root, cx| {
                match items {
                    Some(items) => root.wardrobe.items = Items::Known(items),
                    None if root.wardrobe.known().is_empty() => {
                        root.wardrobe.items = Items::Failed;
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Before another page opens.
    pub fn leave_wardrobe(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        self.end_naming_preset(true, window, cx);
        self.wardrobe.is_asked = false;
    }

    /// Closes what is on top here.
    pub fn escape_wardrobe(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        if self.wardrobe.naming.is_some() {
            self.end_naming_preset(false, window, cx);
        } else if self.wardrobe.is_asked {
            self.keep_preset(window, cx);
        }
    }

    fn wear(&mut self, cx: &mut Context<Root>) {
        if self.wardrobe.is_asking {
            return;
        }
        if self.wardrobe.is_running {
            self.backend.stop_wearing();
            return self.ask_wardrobe(cx);
        }
        self.wardrobe.is_asking = true;
        // What is picked from now on isn't part of it.
        self.wardrobe.is_past = false;
        let accounts = self.store.accounts().iter().map(|one| one.user_id);
        let users = accounts.filter(|id| self.wardrobe.selected.contains(id));
        let items = self.wardrobe.picked.clone();
        let is_all = self.wardrobe.preset.is_some();
        let answer = self.backend.wear(users.collect(), items, is_all);
        cx.spawn(async move |root, cx| {
            // If it doesn't work, a notice says why.
            let has_begun = answer.await.unwrap_or(false);
            let _ = root.update(cx, |root, cx| {
                root.wardrobe.is_asking = false;
                root.wardrobe.is_past |= !has_begun;
                root.ask_wardrobe(cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub fn draw_wardrobe(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Div {
        /// So many rows of accounts, or the items would be far below them.
        const ROWS: usize = 2;
        let c = self.look.page;
        if self.store.accounts().is_empty() {
            return div()
                .child(div().min_h(px(30.)).child(heading("Avatar")))
                .child(nothing("No accounts to dress", None, &c));
        }
        let head = self.draw_wardrobe_head(&c, cx);
        let grid = Grid {
            least: 170.,
            most: Some(ROWS),
        };
        let accounts = self.draw_accounts(grid, window, cx, Root::draw_wearer);
        let presets = self.draw_presets(window, cx);
        let items = self.draw_items(window, cx);
        div()
            .child(head)
            .child(accounts)
            .child(presets)
            .child(items)
    }

    fn draw_wardrobe_head(&mut self, c: &Colors, cx: &mut Context<Root>) -> Div {
        let accounts = self.store.accounts().iter();
        let can: HashSet<u64> = accounts
            .filter(|one| !one.needs_login)
            .map(|one| one.user_id)
            .collect();
        let page = &self.wardrobe;
        let (count, is_running) = (page.selected.len(), page.is_running);
        let is_all = count == can.len();
        let can_begin = count > 0 && !page.picked.is_empty();
        let can_go = !page.is_asking && (is_running || can_begin);
        let text = match is_running {
            true => "Stop".to_owned(),
            false => wear(page.picked.len(), page.preset.is_some()),
        };
        div()
            .flex()
            .items_center()
            .min_h(px(30.))
            .gap(px(4.))
            .child(heading("Avatar"))
            .child(
                digits(div())
                    .flex_1()
                    .ml(px(8.))
                    .text_color(c.mute)
                    .when(count > 0, |text| text.child(format!("{count} selected"))),
            )
            .when(!can.is_empty(), |head| {
                let text = if is_all { "Select none" } else { "Select all" };
                head.child(text_button("dress-all", c, text).on_press(cx.listener(
                    move |root, _, _, cx| {
                        root.wardrobe.selected = match is_all {
                            true => HashSet::new(),
                            false => can.clone(),
                        };
                        cx.notify();
                    },
                )))
            })
            .child(
                digits(div()).child(
                    plain_button("wear", c, text)
                        .round(8.)
                        .h(px(30.))
                        .min_w(px(104.))
                        .px(px(12.))
                        .rounded(px(8.))
                        .off(!can_go)
                        .when(!can_go, |button| button.text_color(c.mute))
                        .on_press(cx.listener(|root, pressed: &Pressed, _, cx| {
                            // The second click of a double-click would stop it again.
                            if pressed.count <= 1 {
                                root.wear(cx);
                            }
                        })),
                ),
            )
    }

    fn draw_wearer(
        &mut self,
        account: &Account,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Div {
        let id = account.user_id;
        let needs_login = account.needs_login;
        let page = &self.wardrobe;
        let progress = page.progress.get(&id);
        let progress = progress.filter(|_| page.is_running || !page.is_past && !page.is_asking);
        let tile = Tile {
            kind: "wearer",
            is_on: page.selected.contains(&id),
            below: match needs_login {
                true => Some("Log in again".to_owned()),
                false => progress.and_then(|progress| line(progress, page.is_running)),
            },
            beside: None,
            is_dim: false,
            is_off: needs_login && self.login_is_open,
        };
        let press = move |root: &mut Root, _: &mut Window, cx: &mut Context<Root>| {
            if root.store.account(id).needs_login {
                return root.open_login(cx);
            }
            if !root.wardrobe.selected.remove(&id) {
                root.wardrobe.selected.insert(id);
            }
            cx.notify();
        };
        self.draw_choice(account, tile, press, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pace::Problem;

    #[test]
    fn a_line_says_how_far_an_account_is_and_how_it_went() {
        let progress = Progress {
            user_id: 1,
            items: 2,
            all: 5,
            ..Progress::default()
        };
        let text = |progress: &Progress, is_running| line(progress, is_running).unwrap_or_default();
        assert_eq!(text(&progress, true), "2 of 5");
        // Stopped on the way.
        assert_eq!(text(&progress, false), "");
        let done = Progress {
            is_done: true,
            has_changed: true,
            ..progress
        };
        assert_eq!(text(&done, true), "2 of 5 items");
        assert_eq!(text(&Progress { items: 5, ..done }, false), "Done");
        let failed = Progress {
            has_changed: false,
            items: 0,
            ..done
        };
        assert_eq!(text(&failed, false), "Didn't work");
        let checked = Progress {
            problem: Some(Problem::HumanCheck),
            ..failed
        };
        assert_eq!(text(&checked, true), "Needs a human check");
    }

    #[test]
    fn the_button_says_what_it_puts_on() {
        assert_eq!(wear(0, false), "Wear");
        assert_eq!(wear(1, false), "Wear 1 item");
        assert_eq!(wear(5, false), "Wear 5 items");
        assert_eq!(wear(5, true), "Wear outfit");
    }
}
