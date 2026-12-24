//! Short sentences above the play bar. Each is there for about 5 seconds. They
//! only count while the window has the focus: when a start fails, Roblox is
//! usually in front of it.

use std::time::{Duration, Instant};

use gpui::{Context, IntoElement, Role, SharedString, Task, div, prelude::*, px};

use super::Root;
use super::draw::moved;
use super::icons::Icon;
use super::motion::out;
use super::parts::icon_button;
use super::theme::shadow;

const SHOWN: Duration = Duration::from_secs(5);
/// More, if the pointer is on them when the time is up.
const MORE: Duration = Duration::from_secs(1);
const AT_MOST: usize = 3;

#[derive(Default)]
pub struct Notices {
    /// From old to new.
    all: Vec<Notice>,
    last_id: u64,
    /// Since when they count, None while the window has no focus.
    since: Option<Instant>,
    is_read: bool,
    timer: Option<Task<()>>,
}

struct Notice {
    id: u64,
    text: SharedString,
    left: Duration,
    is_leaving: bool,
}

impl Notices {
    /// Takes the time that has passed from all.
    fn count(&mut self, now: Instant) {
        let Some(since) = self.since.replace(now) else {
            return;
        };
        for notice in &mut self.all {
            notice.left = notice.left.saturating_sub(now - since);
        }
    }

    fn add(&mut self, text: SharedString) {
        let staying = |notice: &&mut Notice| !notice.is_leaving;
        if let Some(same) = self
            .all
            .iter_mut()
            .filter(staying)
            .find(|one| one.text == text)
        {
            same.left = SHOWN;
            return;
        }
        let count = self.all.iter().filter(|one| !one.is_leaving).count();
        if count >= AT_MOST
            && let Some(oldest) = self.all.iter_mut().find(|one| !one.is_leaving)
        {
            oldest.is_leaving = true;
        }
        self.last_id += 1;
        self.all.push(Notice {
            id: self.last_id,
            text,
            left: SHOWN,
            is_leaving: false,
        });
    }

    fn time_is_up(&mut self) {
        for notice in &mut self.all {
            if notice.left.is_zero() {
                match self.is_read {
                    true => notice.left = MORE,
                    false => notice.is_leaving = true,
                }
            }
        }
    }

    fn next_end(&self) -> Option<Duration> {
        self.since?;
        let staying = self.all.iter().filter(|one| !one.is_leaving);
        staying.map(|one| one.left).min()
    }
}

impl Root {
    /// Call it once for each. The same text again only stays longer.
    pub fn notice(&mut self, text: impl Into<SharedString>, cx: &mut Context<Root>) {
        self.notices.count_from_now();
        self.notices.add(text.into());
        self.wait_for_notices(cx);
        cx.notify();
    }

    /// They may have names in them that mustn't be seen anymore.
    pub fn close_notices(&mut self) {
        self.notices.all.clear();
    }

    /// The window got the focus or lost it.
    pub fn notices_active(&mut self, is_active: bool, cx: &mut Context<Root>) {
        self.notices.count(Instant::now());
        self.notices.since = is_active.then(Instant::now);
        self.wait_for_notices(cx);
    }

    fn wait_for_notices(&mut self, cx: &mut Context<Root>) {
        self.notices.timer = self.notices.next_end().map(|time| {
            cx.spawn(async move |root, cx| {
                cx.background_executor().timer(time).await;
                // If the window is gone, nobody waits.
                let _ = root.update(cx, |root, cx| {
                    root.notices.count_from_now();
                    root.notices.time_is_up();
                    root.wait_for_notices(cx);
                    cx.notify();
                });
            })
        });
    }

    fn close_notice(&mut self, id: u64, with_keys: bool, cx: &mut Context<Root>) {
        self.notices.count_from_now();
        if with_keys {
            self.notices.all.retain(|one| one.id != id);
        } else if let Some(notice) = self.notices.all.iter_mut().find(|one| one.id == id) {
            notice.is_leaving = true;
        }
        self.wait_for_notices(cx);
        cx.notify();
    }

    pub fn draw_notices(
        &mut self,
        bottom: f32,
        cx: &mut Context<Root>,
    ) -> Option<impl IntoElement + use<>> {
        let c = self.look.solid;
        let mut drawn = Vec::new();
        let mut all = std::mem::take(&mut self.notices.all);
        all.retain(|notice| {
            let (goal, ms) = if notice.is_leaving {
                (0., 150)
            } else {
                (1., 200)
            };
            let key = ("notice", notice.id);
            let there = self.motion.from(key, 0., goal, out(ms).also_with_keys());
            if there == 0. && notice.is_leaving {
                return false;
            }
            let id = notice.id;
            let close = icon_button(("close-notice", id), &c, "Close notice", Icon::X).on_press(
                cx.listener(move |root, pressed: &super::parts::Pressed, _, cx| {
                    root.close_notice(id, pressed.with_keys, cx);
                }),
            );
            let row = div()
                .id(("notice", id))
                .role(Role::Status)
                .aria_label(notice.text.clone())
                .occlude()
                .flex()
                .items_center()
                .gap(px(6.))
                .max_w(px(420.))
                .pt(px(4.))
                .pb(px(4.))
                .pl(px(13.))
                .pr(px(5.))
                .border_1()
                .border_color(c.edge)
                .rounded(px(10.))
                .bg(c.float)
                .shadow(shadow(8., 24., 0.27))
                .on_hover(cx.listener(|root, is_over: &bool, _, _| {
                    root.notices.is_read = *is_over;
                }))
                .child(div().min_w_0().child(notice.text.clone()))
                .child(close);
            let down = if self.motion.reduced {
                0.
            } else {
                8. * (1. - there)
            };
            let row = moved(row).opacity(there).by(0., down).glow(None);
            drawn.push(row.inert(notice.is_leaving));
            true
        });
        if all.is_empty() {
            self.notices.is_read = false;
        }
        self.notices.all = all;
        (!drawn.is_empty()).then(|| {
            div()
                .absolute()
                .bottom(px(bottom + 12.))
                .left(px(12.))
                .right(px(12.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .children(drawn)
        })
    }
}

impl Notices {
    fn count_from_now(&mut self) {
        if self.since.is_some() {
            self.count(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(notices: &Notices) -> Vec<&str> {
        let staying = notices.all.iter().filter(|one| !one.is_leaving);
        staying.map(|one| one.text.as_ref()).collect()
    }

    #[test]
    fn there_are_three_at_most_and_the_same_one_only_once() {
        let mut notices = Notices::default();
        for text in ["a", "b", "a", "c", "d"] {
            notices.add(text.into());
        }
        assert_eq!(texts(&notices), ["b", "c", "d"]);
    }

    #[test]
    fn the_time_only_counts_while_the_window_has_the_focus() {
        let (mut notices, start) = (Notices::default(), Instant::now());
        notices.add("a".into());
        assert_eq!(notices.next_end(), None);
        notices.since = Some(start);
        notices.count(start + Duration::from_secs(3));
        assert_eq!(notices.next_end(), Some(Duration::from_secs(2)));
        notices.count(start + Duration::from_secs(6));
        notices.is_read = true;
        notices.time_is_up();
        assert_eq!(notices.next_end(), Some(MORE));
        notices.is_read = false;
        notices.count(start + Duration::from_secs(9));
        notices.time_is_up();
        assert!(texts(&notices).is_empty());
    }
}
