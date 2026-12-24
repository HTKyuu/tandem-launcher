//! What all running accounts use.

use std::cmp::Ordering;
use std::collections::HashMap;

use gpui::{Context, Div, Role, Window, div, prelude::*, px, relative};

use super::draw::moved;
use super::face::Shape;
use super::groups::still_starting;
use super::parts::{MEDIUM, Press, Pressed, digits, name, press};
use super::stat::Stats;
use super::words::{KINDS, Kind, accounts};
use super::{Root, Tab, heading, nothing};
use crate::app::usage::{Load, Usage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Name,
    Number(Kind),
}

pub struct Perf {
    stats: Stats,
    /// None until the first answer.
    usages: Option<HashMap<u64, Usage>>,
    summary: String,
    by: Column,
    is_down: bool,
    /// The rows from top to bottom, by user id.
    order: Vec<u64>,
    /// Nothing moves away while somebody aims at it.
    is_aimed_at: bool,
    had_running: bool,
}

impl Default for Perf {
    fn default() -> Perf {
        Perf {
            stats: Stats::default(),
            usages: None,
            summary: String::new(),
            by: Column::Number(Kind::Ram),
            is_down: true,
            order: Vec::new(),
            is_aimed_at: false,
            had_running: false,
        }
    }
}

/// What all of them use together. None where nobody is known.
fn total(usages: &[Usage], kind: Kind) -> Option<f64> {
    let known = usages.iter().filter_map(|usage| kind.of(usage));
    let sum = known.reduce(|total, value| total + value)?;
    Some(match kind {
        // They are measured one after another, so it can be a little more than
        // there is.
        Kind::Cpu | Kind::Gpu => sum.min(100.),
        Kind::Ram | Kind::Vram => sum,
    })
}

struct Row {
    user_id: u64,
    name: String,
    usage: Option<Usage>,
}

/// Those without a value come last, whichever way it goes.
fn compare(a: &Row, b: &Row, by: Column, is_down: bool) -> Ordering {
    let way = |order: Ordering| if is_down { order.reverse() } else { order };
    let names = a.name.to_lowercase().cmp(&b.name.to_lowercase());
    let same = a.user_id.cmp(&b.user_id);
    let kind = match by {
        Column::Name => return way(names).then(same),
        Column::Number(kind) => kind,
    };
    let value = |row: &Row| row.usage.as_ref().and_then(|usage| kind.of(usage));
    let order = match (value(a), value(b)) {
        (Some(a), Some(b)) => way(a.total_cmp(&b)),
        (a, b) => a.is_none().cmp(&b.is_none()),
    };
    order.then(names).then(same)
}

impl Root {
    pub fn perf_measures(&self) -> bool {
        self.tab == Tab::Performance && !self.running().is_empty()
    }

    pub fn take_perf(&mut self, cx: &mut Context<Root>) {
        let has_running = !self.running().is_empty();
        let had = std::mem::replace(&mut self.perf.had_running, has_running);
        if had != has_running {
            self.perf_restart(cx);
        } else {
            self.sort_perf(false);
        }
    }

    /// What was measured before is long ago.
    pub fn perf_restart(&mut self, cx: &mut Context<Root>) {
        self.perf.stats.clear();
        self.perf.usages = None;
        self.perf.summary.clear();
        self.perf.is_aimed_at = false;
        self.sort_perf(true);
        if self.perf_measures() {
            self.measure(cx);
        }
    }

    pub fn take_load(&mut self, load: &Load) {
        if !self.perf_measures() {
            return;
        }
        let by_id = load
            .accounts
            .iter()
            .map(|usage| (usage.user_id, usage.clone()));
        self.perf.usages = Some(by_id.collect());
        self.perf.stats.add(|kind| total(&load.accounts, kind));
        let starting = still_starting(self.running());
        let more = (load.room_for as usize).saturating_sub(starting);
        let room = match more {
            0 => "no more fit".to_owned(),
            _ => format!("{more} more fit"),
        };
        self.perf.summary = match load.accounts.len() {
            0 => String::new(),
            open => format!("{}, {room}", accounts(open)),
        };
        self.sort_perf(false);
    }

    /// `now`: the rows move even under the pointer.
    fn sort_perf(&mut self, now: bool) {
        let mut rows: Vec<Row> = self
            .running()
            .iter()
            .map(|one| Row {
                user_id: one.user_id,
                name: self.store.account(one.user_id).display_name,
                usage: self
                    .perf
                    .usages
                    .as_ref()
                    .and_then(|usages| usages.get(&one.user_id))
                    .cloned(),
            })
            .collect();
        let perf = &mut self.perf;
        rows.sort_by(|a, b| compare(a, b, perf.by, perf.is_down));
        let ids: Vec<u64> = rows.iter().map(|row| row.user_id).collect();
        if now || !perf.is_aimed_at {
            perf.order = ids;
            return;
        }
        perf.order.retain(|id| ids.contains(id));
        let added = ids.iter().filter(|id| !perf.order.contains(id));
        let added: Vec<u64> = added.copied().collect();
        perf.order.extend(added);
    }

    pub fn draw_perf(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .min_h(px(30.))
            .child(heading("Performance"));
        if self.running().is_empty() {
            // The table is gone, and the pointer never leaves it.
            self.perf.is_aimed_at = false;
            return div()
                .child(head)
                .child(nothing("No Roblox windows open", None, &c));
        }
        let head = head.child(
            digits(div())
                .text_color(c.mute)
                .child(self.perf.summary.clone()),
        );
        let tiles = self
            .perf
            .stats
            .draw(&c, |tile| tile.flex_1().bg(c.soft).shadow(c.rim()));
        let columns = std::iter::once(Column::Name).chain(KINDS.map(Column::Number));
        let heads: Vec<_> = columns.map(|column| self.column_head(column, cx)).collect();
        let order = self.perf.order.clone();
        let rows: Vec<_> = order
            .into_iter()
            .map(|id| self.draw_usage(id, window, cx))
            .collect();
        div()
            .child(head)
            .child(div().flex().gap(px(8.)).mt(px(8.)).children(tiles))
            .child(div().flex().mt(px(10.)).children(heads))
            .child(
                div()
                    .id("usages")
                    .on_hover(cx.listener(|root, is_over: &bool, _, _| {
                        root.perf.is_aimed_at = *is_over;
                    }))
                    .children(rows),
            )
    }

    fn column_head(&mut self, column: Column, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let (id, text) = match column {
            Column::Name => ("by-name", "Account"),
            Column::Number(Kind::Cpu) => ("by-cpu", "CPU"),
            Column::Number(Kind::Ram) => ("by-ram", "RAM"),
            Column::Number(Kind::Gpu) => ("by-gpu", "GPU"),
            Column::Number(Kind::Vram) => ("by-vram", "VRAM"),
        };
        let is_it = self.perf.by == column;
        let arrow = match (is_it, self.perf.is_down) {
            (false, _) => "",
            (true, true) => " ↓",
            (true, false) => " ↑",
        };
        let fg = c.fg;
        cell(column).child(
            press(id, &c)
                .round(7.)
                .min_h(px(30.))
                .px(px(8.))
                .rounded(px(7.))
                .font_weight(MEDIUM)
                .aria_label(format!("Sort by {text}"))
                .text_color(if is_it { c.fg } else { c.mute })
                .hover(move |style| style.text_color(fg))
                .on_press(cx.listener(move |root, _: &Pressed, _, cx| {
                    let perf = &mut root.perf;
                    // The biggest first, but names from A on.
                    perf.is_down = match perf.by == column {
                        true => !perf.is_down,
                        false => column != Column::Name,
                    };
                    perf.by = column;
                    root.sort_perf(true);
                    cx.notify();
                }))
                .child(format!("{text}{arrow}")),
        )
    }

    fn draw_usage(&mut self, id: u64, window: &mut Window, cx: &mut Context<Root>) -> Press {
        let c = self.look.page;
        let account = self.store.account(id);
        let usage = self
            .perf
            .usages
            .as_ref()
            .map(|usages| usages.get(&id).cloned());
        let face = self.face(&account, Shape::face(24., &c), window, cx);
        let focus = self.handle("usage", id, cx);
        let hover = c.hover;
        let numbers = KINDS.map(|kind| {
            let value = usage
                .as_ref()
                .map(|usage| usage.as_ref().and_then(|usage| kind.of(usage)));
            let text = match value {
                Some(Some(value)) => kind.text(value),
                // It was asked, and there is none.
                Some(None) => "–".to_owned(),
                None => String::new(),
            };
            digits(cell(Column::Number(kind))).px(px(8.)).child(text)
        });
        press(("usage", id), &c)
            .focus(&focus)
            .round(0.)
            .ring_inside()
            .stays()
            .role(Role::Row)
            .aria_label(account.display_name.clone())
            .w_full()
            .h(px(38.))
            .border_t_1()
            .border_color(c.line)
            .hover(move |style| style.bg(hover))
            .on_press(cx.listener(move |root, _: &Pressed, window, cx| {
                root.open_details(id, window, cx);
            }))
            .child(
                cell(Column::Name)
                    .items_center()
                    .gap(px(10.))
                    .px(px(8.))
                    .child(moved(face).glow(None))
                    .child(name(account.display_name).font_weight(MEDIUM)),
            )
            .children(numbers)
    }
}

/// The names get a third, and the numbers share the rest.
fn cell(column: Column) -> Div {
    let cell = div().flex().min_w_0();
    match column {
        Column::Name => cell.flex_none().w(relative(0.34)),
        Column::Number(_) => cell.flex_1().justify_end().whitespace_nowrap(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(user_id: u64, cpu: f64, gpu: Option<f64>) -> Usage {
        Usage {
            user_id,
            cpu,
            ram: 100,
            reserved: 200,
            gpu,
            vram: None,
        }
    }

    #[test]
    fn the_total_is_never_more_than_there_is() {
        let all = [usage(1, 60., Some(2.)), usage(2, 55., None)];
        let totals = KINDS.map(|kind| total(&all, kind));
        assert_eq!(totals, [Some(100.), Some(200.), Some(2.), None]);
    }

    #[test]
    fn those_without_a_value_come_last_either_way() {
        let row = |user_id, name: &str, gpu| Row {
            user_id,
            name: name.to_owned(),
            usage: Some(usage(user_id, 0., gpu)),
        };
        let ids = |by, is_down| {
            let mut rows = [
                row(1, "Mika", None),
                row(2, "bee", Some(3.)),
                row(3, "Nova", Some(9.)),
                row(4, "Abe", Some(3.)),
            ];
            rows.sort_by(|a, b| compare(a, b, by, is_down));
            rows.map(|row| row.user_id)
        };
        assert_eq!(ids(Column::Number(Kind::Gpu), true), [3, 4, 2, 1]);
        assert_eq!(ids(Column::Number(Kind::Gpu), false), [4, 2, 3, 1]);
        assert_eq!(ids(Column::Name, false), [4, 2, 1, 3]);
        assert_eq!(ids(Column::Name, true), [3, 1, 2, 4]);
    }
}
