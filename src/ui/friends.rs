//! Accounts that become friends with each other.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use gpui::{Context, Div, Hsla, Role, Window, div, prelude::*, px};

use super::dock::text_button;
use super::draw::moved;
use super::face::Shape;
use super::parts::{MEDIUM, Pressed, digits, name, plain_button, press};
use super::stay::Stay;
use super::{Root, Tab, full_name, heading, nothing, tip};
use crate::friends::{Friending, Progress};
use crate::model::Account;
use crate::pace::Problem;

#[derive(Default)]
pub struct Friends {
    rows: Stay<Account>,
    selected: HashSet<u64>,
    progress: HashMap<u64, Progress>,
    is_running: bool,
    /// Start was pressed and there is no answer yet.
    is_asking: bool,
    /// Whether all accounts are shown where only a few rows would be.
    is_unfolded: bool,
}

/// How accounts stand next to each other.
#[derive(Clone, Copy)]
pub struct Grid {
    /// The least one is wide.
    pub least: f32,
    /// So many rows. Then the last one opens the rest.
    pub most: Option<usize>,
}

impl Grid {
    pub const ALL: Grid = Grid {
        least: 190.,
        most: None,
    };
}

/// How an account that can be selected looks.
pub struct Tile {
    pub kind: &'static str,
    pub is_on: bool,
    /// A line below its name.
    pub below: Option<String>,
    /// Something next to it, in its color.
    pub beside: Option<(String, Hsla)>,
    pub is_dim: bool,
    /// It can't be pressed.
    pub is_off: bool,
}

/// What to say about an account that can't go on, or not yet.
pub fn trouble(problem: Option<Problem>, wait_ms: Option<u64>) -> Option<String> {
    match (problem, wait_ms) {
        (Some(Problem::LoginExpired), _) => Some("Has to log in again".to_owned()),
        (Some(Problem::HumanCheck), _) => Some("Needs a human check".to_owned()),
        (Some(Problem::Limited), _) => Some("Too many requests".to_owned()),
        (None, Some(ms)) => Some(format!("Retrying in {}s", ms.div_ceil(1000).max(1))),
        (None, None) => None,
    }
}

/// What to say about an account that is made friends with others.
fn line(progress: &Progress, is_running: bool) -> String {
    let (friends, others) = (progress.friends, progress.others);
    trouble(progress.problem, progress.wait_ms).unwrap_or_else(|| match is_running {
        _ if friends == others => format!("Friends with all {others}"),
        true => format!("{friends} of {others}"),
        false => format!("Friends with {friends} of {others}"),
    })
}

impl Root {
    pub fn take_friends(&mut self) {
        let accounts = self.store.accounts().to_vec();
        let can = |id: &u64| {
            accounts
                .iter()
                .any(|one| one.user_id == *id && !one.needs_login)
        };
        self.friends.selected.retain(can);
        let at_once = !matches!(self.tab, Tab::Friends | Tab::Avatar | Tab::Automation);
        let rows = accounts.into_iter().map(|one| (one.user_id, one));
        self.friends
            .rows
            .show(rows.collect(), Instant::now(), at_once);
    }

    pub fn ask_friends(&mut self, cx: &mut Context<Root>) {
        let Friending { running, accounts } = self.backend.friending();
        self.friends.is_running = running;
        let progress = accounts.into_iter().map(|one| (one.user_id, one));
        self.friends.progress = progress.collect();
        cx.notify();
    }

    /// The accounts that are selected here, in their order.
    fn befriended(&self) -> Vec<u64> {
        let accounts = self.store.accounts().iter().map(|one| one.user_id);
        accounts
            .filter(|id| self.friends.selected.contains(id))
            .collect()
    }

    fn make_friends(&mut self, cx: &mut Context<Root>) {
        if self.friends.is_asking {
            return;
        }
        if self.friends.is_running {
            self.backend.stop_friends();
            return self.ask_friends(cx);
        }
        self.friends.is_asking = true;
        let answer = self.backend.make_friends(self.befriended());
        cx.spawn(async move |root, cx| {
            // If it doesn't work, a notice says why.
            let _ = answer.await;
            let _ = root.update(cx, |root, cx| {
                root.friends.is_asking = false;
                root.ask_friends(cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub fn draw_friends(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let accounts = self.store.accounts();
        let has_accounts = !accounts.is_empty();
        let can: HashSet<u64> = accounts
            .iter()
            .filter(|one| !one.needs_login)
            .map(|one| one.user_id)
            .collect();
        let (count, is_running) = (self.friends.selected.len(), self.friends.is_running);
        let is_all = count == can.len();
        let can_go = !self.friends.is_asking && (is_running || count >= 2);

        let drawn = self.draw_accounts(Grid::ALL, window, cx, Root::draw_friend);
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_h(px(30.))
                    .gap(px(4.))
                    .child(heading("Friends"))
                    .child(
                        digits(div())
                            .flex_1()
                            .ml(px(8.))
                            .text_color(c.mute)
                            .when(count > 0, |text| text.child(format!("{count} selected"))),
                    )
                    .when(!can.is_empty(), |head| {
                        let text = if is_all { "Select none" } else { "Select all" };
                        head.child(text_button("befriend-all", &c, text).on_press(cx.listener(
                            move |root, _, _, cx| {
                                root.friends.selected = match is_all {
                                    true => HashSet::new(),
                                    false => can.clone(),
                                };
                                cx.notify();
                            },
                        )))
                    })
                    .when(has_accounts, |head| {
                        let text = if is_running { "Stop" } else { "Make friends" };
                        head.child(
                            plain_button("befriend", &c, text)
                                .round(8.)
                                .h(px(30.))
                                .min_w(px(104.))
                                .px(px(12.))
                                .rounded(px(8.))
                                .off(!can_go)
                                .when(!can_go, |button| button.text_color(c.mute))
                                .on_press(cx.listener(|root, pressed: &Pressed, _, cx| {
                                    // The second click of a double-click would stop
                                    // it again.
                                    if pressed.count <= 1 {
                                        root.make_friends(cx);
                                    }
                                })),
                        )
                    }),
            )
            .child(drawn)
            .when(!has_accounts, |page| {
                page.child(nothing("No accounts to befriend", None, &c))
            })
    }

    /// All accounts, each drawn by `draw`, as many next to each other as fit.
    pub fn draw_accounts(
        &mut self,
        grid: Grid,
        window: &mut Window,
        cx: &mut Context<Root>,
        draw: impl Fn(&mut Root, &Account, &mut Window, &mut Context<Root>) -> Div,
    ) -> Div {
        let mut rows = std::mem::take(&mut self.friends.rows);
        rows.sweep(self.motion.now);
        let room = f32::from(window.viewport_size().width) - 156. - 30.;
        let columns = ((room + 6.) / (grid.least + 6.)).floor().max(1.) as usize;
        let all = rows.all().len();
        let most = grid.most.map_or(all, |most| most * columns);
        let is_folded = all > most && !self.friends.is_unfolded;
        let shown = if is_folded { most.max(1) - 1 } else { all };
        let more = (all > most).then(|| self.draw_more(all - shown, cx));
        let mut drawn = Vec::new();
        for row in &rows.all()[..shown] {
            let shown = row.shown(&mut self.motion);
            let content = draw(self, &row.item, window, cx);
            drawn.push(
                moved(content)
                    .opacity(shown.opacity)
                    .by(0., shown.down)
                    .scale(shown.scale)
                    .inert(row.is_leaving()),
            );
        }
        self.friends.rows = rows;
        div()
            .grid()
            .grid_cols(columns as u16)
            .gap(px(6.))
            .mt(px(8.))
            .children(drawn)
            .children(more)
    }

    /// Opens the accounts that don't fit, or puts them away again.
    fn draw_more(&mut self, hidden: usize, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let (text, label) = match hidden {
            0 => ("Show less".to_owned(), "Show less".to_owned()),
            _ => (format!("+{hidden}"), format!("Show {hidden} more accounts")),
        };
        let focus = self.handle("more-accounts", 0, cx);
        let (hover, fg) = (c.hover, c.fg);
        let button = press("more-accounts", &c)
            .focus(&focus)
            .round(9.)
            .ring_inside()
            .aria_label(label)
            .w_full()
            .h(px(40.))
            .justify_center()
            .rounded(px(9.))
            .bg(c.soft)
            .shadow(c.rim())
            .font_weight(MEDIUM)
            .text_color(c.mute)
            .hover(move |style| style.bg(hover).text_color(fg))
            .on_press(cx.listener(|root, _, _, cx| {
                root.friends.is_unfolded = !root.friends.is_unfolded;
                cx.notify();
            }))
            .child(digits(div()).child(text));
        div().min_w_0().child(button)
    }

    fn draw_friend(
        &mut self,
        account: &Account,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Div {
        let id = account.user_id;
        let needs_login = account.needs_login;
        let is_on = self.friends.selected.contains(&id);
        let text = match needs_login {
            true => Some("Log in again".to_owned()),
            false => {
                let progress = self.friends.progress.get(&id);
                progress.map(|progress| line(progress, self.friends.is_running))
            }
        };
        let press = move |root: &mut Root, _: &mut Window, cx: &mut Context<Root>| {
            if root.store.account(id).needs_login {
                return root.open_login(cx);
            }
            if !root.friends.selected.remove(&id) {
                root.friends.selected.insert(id);
            }
            cx.notify();
        };
        let tile = Tile {
            kind: "friend",
            is_on,
            below: text,
            beside: None,
            is_dim: false,
            is_off: needs_login && self.login_is_open,
        };
        self.draw_choice(account, tile, press, window, cx)
    }

    /// An account that can be selected.
    pub fn draw_choice(
        &mut self,
        account: &Account,
        tile: Tile,
        on_press: impl Fn(&mut Root, &mut Window, &mut Context<Root>) + 'static,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Div {
        let c = self.look.page;
        let Tile {
            kind,
            is_on,
            below,
            beside,
            is_dim,
            is_off,
        } = tile;
        // Then pressing it opens the login.
        let needs_login = account.needs_login && below.is_some();
        let ground = if is_on { c.picture_on } else { c.picture };
        let face = self.face(account, Shape::face(28., &c).on(ground), window, cx);
        let hover = c.hover;
        let mute = if is_on { c.fg } else { c.mute };
        let button = press((kind, account.user_id), &c)
            .round(9.)
            .ring_inside()
            .off(is_off)
            .role(Role::Button)
            .aria_label(account.display_name.clone())
            .when(!needs_login, |button| button.aria_selected(is_on))
            .tooltip(tip(full_name(account)))
            .w_full()
            .h(px(40.))
            .gap(px(9.))
            .pl(px(8.))
            .pr(px(5.))
            .rounded(px(9.))
            .bg(if is_on { c.sel } else { c.soft })
            .shadow(if is_on { c.rim_on() } else { c.rim() })
            .when(!is_on && !is_off, |button| {
                button.hover(move |style| style.bg(hover))
            })
            .when(is_dim, |button| button.opacity(0.45))
            .on_press(cx.listener(move |root, _, window, cx| on_press(root, window, cx)))
            .child(moved(face).glow(None))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(mute)
                    .child(
                        name(account.display_name.clone())
                            .font_weight(MEDIUM)
                            .line_height(px(17.)),
                    )
                    .children(below.map(|text| {
                        digits(name(text))
                            .text_size(px(12.))
                            .line_height(px(15.))
                            .when(needs_login, |line| line.underline())
                    })),
            )
            .children(beside.map(|(text, color)| {
                name(text)
                    .max_w(px(90.))
                    .pr(px(7.))
                    .text_size(px(12.))
                    .text_color(color)
            }));
        div().min_w_0().child(button)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_the_problem_before_the_progress() {
        let progress = |friends, wait_ms, problem| Progress {
            user_id: 1,
            friends,
            others: 3,
            wait_ms,
            problem,
        };
        let limited = progress(1, Some(900), Some(Problem::Limited));
        assert_eq!(line(&limited, true), "Too many requests");
        assert_eq!(
            line(&progress(1, Some(14_200), None), true),
            "Retrying in 15s"
        );
        assert_eq!(line(&progress(1, Some(0), None), true), "Retrying in 1s");
        assert_eq!(line(&progress(1, None, None), true), "1 of 3");
        assert_eq!(line(&progress(1, None, None), false), "Friends with 1 of 3");
        assert_eq!(line(&progress(3, None, None), true), "Friends with all 3");
    }
}
