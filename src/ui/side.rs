//! The panel at the right edge: what one account uses, or what its Roblox writes
//! down. Measures and reads only while it is open.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, Div, FocusHandle, FollowMode, FontWeight, ListAlignment, ListState, Role,
    ScrollHandle, Window, div, list, prelude::*, px,
};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

use super::draw::moved;
use super::face::Shape;
use super::groups::{is_coming, reason_of, status_of};
use super::icons::Icon;
use super::menu::{Act, Entry};
use super::motion::{fade, out};
use super::parts::{BOLD, Pressed, bar, choice, digits, icon_button, name, plain_button, scroll};
use super::stat::{NONE, Stats};
use super::theme::{Colors, shadow};
use super::words::{bytes, clock};
use super::{Root, TITLE_BAR, Tab, now_ms, tip};
use crate::app::snapshot::RunningAccount;
use crate::app::usage::{Details, Load, Usage};
use crate::log_view::{Kind, LogLine, Progress};
use crate::sessions::Phase;

/// As many as the backend sends at once.
const MOST_LINES: usize = 1000;
/// So far the panel comes: its width and the space beside it.
const BESIDE: f32 = 60.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Details,
    Logs,
}

pub struct Side {
    what: What,
    is_open: bool,
    /// The account it is open for, or was: while the panel goes, it stays as it
    /// was.
    one: Option<RunningAccount>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    stats: Stats,
    /// None until the backend has answered.
    usage: Option<Option<Usage>>,
    details: Option<Option<Details>>,
    is_asking: bool,
    everything: bool,
    lines: Rc<Vec<LogLine>>,
    list: ListState,
    progress: Option<Progress>,
    /// Another one whenever it starts from the beginning.
    reading: u64,
    is_read: bool,
}

impl Side {
    pub fn new(cx: &mut Context<Root>) -> Side {
        let list = ListState::new(0, ListAlignment::Top, px(200.)).measure_all();
        list.set_follow_mode(FollowMode::Tail);
        Side {
            what: What::Details,
            is_open: false,
            one: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            stats: Stats::default(),
            usage: None,
            details: None,
            is_asking: false,
            everything: false,
            lines: Rc::default(),
            list,
            progress: None,
            reading: 0,
            is_read: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    pub fn has_details(&self) -> bool {
        self.is_open && self.what == What::Details
    }

    pub fn has_logs(&self) -> bool {
        self.is_open && self.what == What::Logs
    }

    fn clear(&mut self) {
        self.stats.clear();
        self.usage = None;
        self.details = None;
        self.reading += 1;
        self.is_read = false;
        self.progress = None;
        self.lines = Rc::default();
        self.list.reset(0);
        self.list.set_follow_mode(FollowMode::Tail);
        self.scroll.set_offset(Default::default());
    }

    fn add(&mut self, new: Vec<LogLine>) {
        let lines = Rc::make_mut(&mut self.lines);
        let before = lines.len();
        self.list.splice(before..before, new.len());
        lines.extend(new);
        let too_many = lines.len().saturating_sub(MOST_LINES);
        lines.drain(..too_many);
        self.list.splice(0..too_many, 0);
    }
}

/// Where the account is, or what is the matter.
fn line_of(one: &RunningAccount) -> String {
    let game = one.game_name.clone();
    let place = one.place_id.map(|id| format!("place {id}"));
    let name = game.or(place).unwrap_or_else(|| "Roblox".to_owned());
    match one.phase {
        Phase::InGame => format!("In {name}"),
        Phase::InApp => "Open, in no game".to_owned(),
        _ if is_coming(one) => format!("{} {name}", status_of(one, now_ms())),
        _ => reason_of(one).unwrap_or_else(|| status_of(one, now_ms())),
    }
}

/// On the clock here, as in Roblox's own console. Empty for a line that goes on
/// from the one before.
fn time_of(line: &LogLine) -> String {
    let local = line.time.as_deref().and_then(local_time);
    local.map_or(String::new(), |[h, m, s]| format!("{h:02}:{m:02}:{s:02}"))
}

/// From a time in UTC like `2026-12-24T12:00:00.000Z`.
fn local_time(utc: &str) -> Option<[u16; 3]> {
    let number = |from: usize, to: usize| utc.get(from..to)?.parse::<u16>().ok();
    let utc = SYSTEMTIME {
        wYear: number(0, 4)?,
        wMonth: number(5, 7)?,
        wDayOfWeek: 0,
        wDay: number(8, 10)?,
        wHour: number(11, 13)?,
        wMinute: number(14, 16)?,
        wSecond: number(17, 19)?,
        wMilliseconds: 0,
    };
    let mut local = SYSTEMTIME::default();
    // SAFETY: both are there while the call runs.
    unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) }.ok()?;
    Some([local.wHour, local.wMinute, local.wSecond])
}

fn text_of(line: &LogLine) -> String {
    format!("{:8} {}", time_of(line), line.text)
}

impl Root {
    pub fn open_details(&mut self, user_id: u64, window: &mut Window, cx: &mut Context<Root>) {
        self.open_side(What::Details, user_id, window, cx);
    }

    pub fn open_logs(&mut self, user_id: u64, window: &mut Window, cx: &mut Context<Root>) {
        self.open_side(What::Logs, user_id, window, cx);
    }

    fn open_side(&mut self, what: What, user_id: u64, window: &mut Window, cx: &mut Context<Root>) {
        let Some(one) = self.running_one(user_id).cloned() else {
            return;
        };
        let is_same = self
            .side
            .one
            .as_ref()
            .is_some_and(|before| before.user_id == user_id);
        if !self.side.is_open || !is_same || self.side.what != what {
            self.side.clear();
        }
        self.side.what = what;
        self.side.one = Some(one);
        self.side.is_open = true;
        self.side.focus.focus(window, cx);
        if what == What::Details {
            self.measure(cx);
        }
        self.ask_side(cx);
        self.watch(cx);
        cx.notify();
    }

    pub fn close_side(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        if !std::mem::take(&mut self.side.is_open) {
            return;
        }
        if self.side.focus.contains_focused(window, cx)
            && let Some(one) = &self.side.one
        {
            // Back to where it was opened.
            let user_id = one.user_id;
            let is_there = self.running_one(user_id).is_some();
            match self.tab {
                Tab::Home if is_there => self.focus_on("dots", user_id, window, cx),
                Tab::Performance if is_there => self.focus_on("usage", user_id, window, cx),
                _ => self.focus.focus(window, cx),
            }
        }
        cx.notify();
    }

    /// Call it after Home has its state.
    pub fn take_side(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let Some(before) = self.side.one.as_ref().filter(|_| self.side.is_open) else {
            return;
        };
        match self.running_one(before.user_id).cloned() {
            Some(now) => self.side.one = Some(now),
            None => self.close_side(window, cx),
        }
    }

    /// Streamer mode went on or off. The names are in the lines, too.
    pub fn names_changed(&mut self, cx: &mut Context<Root>) {
        if self.side.what == What::Logs {
            self.side.clear();
            self.ask_side(cx);
        }
    }

    pub fn side_load(&mut self, load: &Load) {
        let Some(one) = self.side.one.as_ref().filter(|_| self.side.has_details()) else {
            return;
        };
        let usage = load
            .accounts
            .iter()
            .find(|usage| usage.user_id == one.user_id)
            .cloned();
        self.side
            .stats
            .add(|kind| usage.as_ref().and_then(|usage| kind.of(usage)));
        self.side.usage = Some(usage);
    }

    /// Asks for what is new. One question at a time.
    pub fn ask_side(&mut self, cx: &mut Context<Root>) {
        let Some(one) = self.side.one.as_ref().filter(|_| self.side.is_open) else {
            return;
        };
        if std::mem::replace(&mut self.side.is_asking, true) {
            return;
        }
        let (user_id, reading) = (one.user_id, self.side.reading);
        let (details, logs) = match self.side.what {
            What::Details => (Some(self.backend.details(user_id)), None),
            What::Logs => {
                let (from, all) = (self.side.progress.clone(), self.side.everything);
                (None, Some(self.backend.logs(user_id, from, all)))
            }
        };
        cx.spawn(async move |root, cx| {
            let details = match details {
                Some(details) => Some(details.await.ok().flatten()),
                None => None,
            };
            let part = match logs {
                Some(logs) => logs.await.ok().flatten(),
                None => None,
            };
            let _ = root.update(cx, |root, cx| {
                root.side.is_asking = false;
                // Meanwhile it is open for something else.
                if root.side.reading != reading {
                    return root.ask_side(cx);
                }
                match details {
                    Some(details) => root.side.details = Some(details),
                    None => {
                        root.side.is_read = true;
                        if let Some(part) = part {
                            if part.fresh {
                                root.side.lines = Rc::default();
                                root.side.list.reset(0);
                            }
                            root.side.progress = Some(part.progress);
                            root.side.add(part.lines);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn draw_side(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Option<AnyElement> {
        let is_open = self.side.is_open;
        let goal = f32::from(is_open);
        let how = if is_open { out(280) } else { out(200) };
        let there = match self.motion.reduced {
            true => self.motion.from(("side", 0), 0., goal, fade(200)),
            false => self.motion.from(("side", 0), 0., goal, how.drawer()),
        };
        if there == 0. && !is_open {
            return None;
        }
        let one = self.side.one.clone()?;
        let c = self.look.solid;
        let wide = match self.side.what {
            What::Details => px(318.),
            What::Logs => px(480.).min(window.viewport_size().width - px(20.)),
        };
        let account = self.store.account(one.user_id);
        let face = self.face(&account, Shape::face(28., &c), window, cx);
        let line = line_of(&one);
        let is_warning = one.phase == Phase::Kicked;
        let content = match self.side.what {
            What::Details => self.draw_details(&one, &c, cx),
            What::Logs => self.draw_logs(&c, cx),
        };
        let panel = div()
            .id("side")
            .role(Role::Dialog)
            .aria_label(account.display_name.clone())
            .track_focus(&self.side.focus)
            .occlude()
            .w(wide)
            .h(window.viewport_size().height - px(TITLE_BAR + 10.))
            .flex()
            .flex_col()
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
                    .gap(px(10.))
                    .child(face)
                    .child(
                        div()
                            .id("side-name")
                            .flex_1()
                            .min_w_0()
                            .tooltip(tip(format!("{}\n{line}", account.display_name)))
                            .child(
                                name(account.display_name)
                                    .text_size(px(14.))
                                    .font_weight(BOLD),
                            )
                            .child(name(line).text_color(if is_warning { c.warn } else { c.mute })),
                    )
                    .child(
                        icon_button("close-side", &c, "Close", Icon::X)
                            .mr(px(-6.))
                            .on_press(cx.listener(|root, _: &Pressed, window, cx| {
                                root.close_side(window, cx);
                            })),
                    ),
            )
            .children(content);
        let panel = match self.motion.reduced {
            true => moved(panel).opacity(there),
            false => moved(panel).by((f32::from(wide) + BESIDE) * (1. - there), 0.),
        };
        let place = div().absolute().top(px(TITLE_BAR)).right(px(10.));
        Some(
            place
                .child(panel.glow(None).inert(!is_open))
                .into_any_element(),
        )
    }

    fn draw_details(
        &mut self,
        one: &RunningAccount,
        c: &Colors,
        cx: &mut Context<Root>,
    ) -> Vec<Div> {
        let (is_in_app, is_joining) = (one.phase == Phase::InApp, one.phase == Phase::Joining);
        let has_time = is_in_app || one.phase == Phase::InGame;
        let time = match has_time {
            true => clock(now_ms().saturating_sub(one.since_ms)),
            false => NONE.to_owned(),
        };
        // In the app the place is only where it was before.
        let place = one.place_id.filter(|_| !is_in_app).map(|id| id.to_string());
        let game = one.game_id.clone().filter(|_| !is_in_app && !is_joining);
        let place = self.copied_id("side-place", "Place ID", place, c, cx);
        let game = self.copied_id("side-game", "Game ID", game, c, cx);
        let known = |text: Option<Option<String>>| match text {
            Some(text) => text.unwrap_or_else(|| NONE.to_owned()),
            None => String::new(),
        };
        let details = self.side.details.as_ref();
        let size = details.map(|details| {
            let window = details.as_ref()?.window.as_ref()?;
            let is = if one.hidden { "Hidden" } else { "Shown" };
            Some(format!("{is}, {} × {}", window.width, window.height))
        });
        let pid = details.map(|details| Some(details.as_ref()?.pid.to_string()));
        let usage = self.side.usage.as_ref();
        let reserved = usage.map(|usage| Some(bytes(usage.as_ref()?.reserved as f64)));
        let line = |label: &'static str, value: AnyElement| {
            digits(div())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .h(px(28.))
                .child(div().flex_none().text_color(c.mute).child(label))
                .child(value)
        };
        let text = |text: String| div().child(text).into_any_element();
        let mut tiles = self
            .side
            .stats
            .draw(c, |tile| tile.flex_1().bg(c.fg.opacity(0.06)));
        let below = tiles.split_off(2);
        let content = div()
            .px(px(8.))
            .child(div().flex().gap(px(8.)).children(tiles))
            .child(div().flex().gap(px(8.)).mt(px(8.)).children(below))
            .child(
                div()
                    .mt(px(10.))
                    .child(line(
                        if is_in_app {
                            "In no game for"
                        } else {
                            "In this server"
                        },
                        text(time),
                    ))
                    .child(line("Place ID", place))
                    .child(line("Game ID", game))
                    .child(line("Window", text(known(size))))
                    .child(line("Process ID", text(known(pid))))
                    .child(line("Reserved memory", text(known(reserved)))),
            );
        let content = scroll("side", &self.side.scroll, c, !self.motion.reduced, content);

        let id = one.user_id;
        let is_closing = self.home.closing.contains_key(&id);
        // A leaving panel still has an account that is gone.
        let is_there = self.running_one(id).is_some();
        let hide = Entry {
            label: if one.hidden { "Show" } else { "Hide" },
            ..self.window_entry(one)
        };
        let rejoin = Entry {
            label: "Rejoin",
            ..self.rejoin_entry(one)
        };
        let close = Entry::new(Icon::X, "Close Roblox", !is_closing, Act::Close(vec![id]));
        let buttons = [
            ("side-window", hide),
            ("side-rejoin", rejoin),
            ("side-close", close),
        ];
        let buttons = buttons.into_iter().map(|(id, entry)| {
            let is_off = entry.is_off || !is_there;
            let act = entry.act;
            plain_button(id, c, entry.label)
                .round(9.)
                .flex_auto()
                .h(px(34.))
                .px(px(10.))
                .rounded(px(9.))
                .off(is_off)
                .when(is_off, |button| button.text_color(c.mute))
                .on_press(cx.listener(move |root, _: &Pressed, window, cx| {
                    root.act(act.clone(), window, cx);
                }))
        });
        let buttons: Vec<_> = buttons.collect();
        vec![
            content.flex_1().mt(px(12.)).mx(px(-8.)),
            div()
                .flex()
                .flex_none()
                .gap(px(6.))
                .mt(px(10.))
                .children(buttons),
        ]
    }

    /// An ID that can be copied.
    fn copied_id(
        &mut self,
        key: &'static str,
        label: &'static str,
        id: Option<String>,
        c: &Colors,
        cx: &mut Context<Root>,
    ) -> AnyElement {
        let is_off = id.is_none();
        let text = id.clone().unwrap_or_else(|| NONE.to_owned());
        let copied = id.map(|id| move |_: &Root| id.clone());
        let button = self.copy_button((key, 0), label, c, name(text).min_w_0(), copied, cx);
        let button = button
            .max_w_full()
            .when(is_off, |button| button.text_color(c.mute));
        div()
            .flex()
            .justify_end()
            .min_w_0()
            .mr(px(-7.))
            .child(button)
            .into_any_element()
    }

    fn draw_logs(&mut self, c: &Colors, cx: &mut Context<Root>) -> Vec<Div> {
        let choose = cx.listener(|root, at: &usize, _, cx| {
            let everything = *at == 1;
            if root.side.everything != everything {
                root.side.everything = everything;
                root.side.clear();
                root.ask_side(cx);
                cx.notify();
            }
        });
        let shown = usize::from(self.side.everything);
        let what = choice(
            "logs",
            "What to show",
            c,
            vec!["Game", "Everything"],
            shown,
            choose,
        );
        let is_empty = self.side.lines.is_empty();
        let copied = (!is_empty).then_some(|root: &Root| {
            let lines: Vec<String> = root.side.lines.iter().map(text_of).collect();
            lines.join("\n")
        });
        let copy = self.copy_button(("copy-logs", 0), "Logs", c, "Copy", copied, cx);
        let copy = copy.when(is_empty, |button| button.text_color(c.mute));
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .mt(px(12.))
            .child(what)
            .child(copy);

        let ground = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .mt(px(10.))
            .py(px(8.))
            .rounded(px(10.))
            .bg(c.fg.opacity(0.06));
        if is_empty {
            let text = if self.side.is_read { "Nothing yet" } else { "" };
            let text = div()
                .py(px(24.))
                .flex()
                .justify_center()
                .text_color(c.mute)
                .child(text);
            return vec![head, ground.child(text)];
        }
        let (lines, colors) = (self.side.lines.clone(), *c);
        let drawn = list(self.side.list.clone(), move |at, _, _| {
            match lines.get(at) {
                Some(line) => draw_line(line, &colors).into_any_element(),
                None => div().into_any_element(),
            }
        });
        let drawn = drawn.size_full();
        let moves = !self.motion.reduced;
        let drawn = bar("logs", &self.side.list, c, moves, drawn).flex_1();
        vec![head, ground.child(drawn)]
    }
}

fn draw_line(line: &LogLine, c: &Colors) -> Div {
    let text = div().flex_1().min_w_0().child(line.text.clone());
    let text = match line.kind {
        Kind::Event => text.font_weight(FontWeight::SEMIBOLD),
        Kind::Print => text,
        Kind::Warning => text.text_color(c.warn),
        Kind::Error => text.text_color(c.bad),
        Kind::Other => text.text_color(c.mute),
    };
    digits(div())
        .w_full()
        .flex()
        .gap(px(8.))
        .py(px(1.))
        .px(px(10.))
        .text_size(px(12.))
        .line_height(px(18.))
        .child(
            div()
                .flex_none()
                .w(px(54.))
                .whitespace_nowrap()
                .text_color(c.mute)
                .child(time_of(line)),
        )
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_is_on_the_clock_here() {
        let line = |time: Option<&str>| LogLine {
            time: time.map(str::to_owned),
            kind: Kind::Print,
            text: "Hello".to_owned(),
        };
        // The minutes and seconds are the same almost everywhere.
        let time = time_of(&line(Some("2026-12-24T12:34:56.789Z")));
        assert_eq!((time.len(), &time[5..]), (8, ":56"));
        assert_eq!(time_of(&line(None)), "");
        assert_eq!(time_of(&line(Some("nonsense"))), "");
        assert_eq!(text_of(&line(None)), "         Hello");
    }
}
