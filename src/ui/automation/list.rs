//! All automations below each other.

use gpui::{Context, Div, Window, div, prelude::*, px};

use super::super::draw::moved;
use super::super::face::{Bite, Shape};
use super::super::icons::{Icon, icon};
use super::super::parts::{MEDIUM, Pressed, digits, icon_button, name, press};
use super::super::store::Change;
use super::super::theme::Colors;
use super::super::{Root, heading, nothing, now_ms};
use super::{in_words, status};
use crate::model::automation::Automation;

/// So many pictures stand next to each other, then a number says how many more.
const FACES: usize = 3;

impl Root {
    fn add_automation(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let mut all = self.all_automations().to_vec();
        let id = all.iter().map(|one| one.id).max().unwrap_or(0) + 1;
        all.push(Automation {
            id,
            name: format!("Automation {id}"),
            ..Automation::default()
        });
        self.change(Change::Automations(all), window, cx);
        self.open_automation(id, window, cx);
    }

    pub(super) fn draw_automations(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let mut rows = std::mem::take(&mut self.automations.rows);
        rows.sweep(self.motion.now);
        let mut drawn = Vec::new();
        for row in rows.all() {
            let shown = row.shown(&mut self.motion);
            let content = self.draw_automation_row(&row.item, window, cx);
            drawn.push(
                moved(content)
                    .opacity(shown.opacity)
                    .by(0., shown.down)
                    .scale(shown.scale)
                    .inert(row.is_leaving()),
            );
        }
        let is_empty = rows.is_empty();
        self.automations.rows = rows;
        let focus = self.handle("add-automation", 0, cx);
        let hover = c.hover;
        let add = press("add-automation", &c)
            .focus(&focus)
            .h(px(30.))
            .px(px(10.))
            .gap(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(c.edge)
            .font_weight(MEDIUM)
            .whitespace_nowrap()
            .hover(move |style| style.bg(hover))
            .aria_label("Add automation")
            .on_press(cx.listener(|root, pressed: &Pressed, window, cx| {
                if pressed.count <= 1 {
                    root.add_automation(window, cx);
                }
            }))
            .child(icon(Icon::Plus).size(13.))
            .child("Add automation");
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_h(px(30.))
                    .child(heading("Automation"))
                    .child(add),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .mt(px(8.))
                    .children(drawn),
            )
            .when(is_empty, |page| {
                let line = "Press keys or click in your accounts every few minutes.";
                page.child(nothing("No automations yet", Some(line), &c))
            })
    }

    fn draw_automation_row(
        &mut self,
        automation: &Automation,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Div {
        let c = self.look.page;
        let id = automation.id;
        let is_on = automation.on_since.is_some();
        let progress = self.progress_of(id);
        let failed = progress.map_or(0, |progress| progress.failed.len());
        let (line, color) = match failed {
            1.. if is_on => (format!("{failed} didn't work"), c.warn),
            _ => (status(automation, progress, now_ms()), c.mute),
        };
        let faces = self.draw_few_faces(&automation.users, &c, window, cx);
        let switch = self.switch_of(automation, &c, cx);
        let focus = self.handle("open-automation", id, cx);
        let (hover, fg) = (c.hover, if is_on { c.fg } else { c.mute });
        let open =
            move |root: &mut Root, _: &Pressed, window: &mut Window, cx: &mut Context<Root>| {
                root.open_automation(id, window, cx);
            };
        let quiet = |text: String| {
            digits(name(text))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(c.mute)
        };
        let strong = |text: String| {
            name(text)
                .font_weight(MEDIUM)
                .line_height(px(18.))
                .text_color(fg)
        };
        div()
            .flex()
            .items_center()
            .h(px(56.))
            .pr(px(8.))
            .rounded(px(9.))
            .bg(c.soft)
            .shadow(c.rim())
            .hover(move |style| style.bg(hover))
            .child(
                press(("open-automation", id), &c)
                    .focus(&focus)
                    .round(9.)
                    .ring_inside()
                    .stays()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(px(14.))
                    .pr(px(14.))
                    .gap(px(16.))
                    .aria_label(format!("Open {}", automation.name))
                    .on_press(cx.listener(open))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(strong(automation.name.clone()))
                            .child(quiet(in_words(&automation.steps))),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_right()
                            .child(strong(format!("Every {}m", u32::from(automation.every))))
                            .child(quiet(line).text_color(color)),
                    )
                    .child(faces.when(!is_on, |faces| faces.opacity(0.6))),
            )
            .child(switch)
            .child(
                icon_button(
                    ("automation-arrow", id),
                    &c,
                    format!("Open {}", automation.name),
                    Icon::Forward,
                )
                .skipped(true)
                .ml(px(6.))
                .on_press(cx.listener(open)),
            )
    }

    /// All as wide as each other, so that the texts next to them stand in a column.
    fn draw_few_faces(
        &mut self,
        users: &[u64],
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Div {
        let more = users.len().saturating_sub(FACES);
        let shown = &users[..users.len().min(FACES)];
        let mut faces = Vec::new();
        for (i, &user_id) in shown.iter().enumerate() {
            let has_next = i + 1 < shown.len();
            let shape = Shape::face(24., c).bite(has_next.then_some(Bite(28., 12., 14.)));
            let account = self.store.account(user_id);
            let face = self.face(&account, shape, window, cx);
            faces.push(face.when(i > 0, |face| face.ml(px(-8.))));
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .w(px(82.))
            .child(moved(div().flex().children(faces)).glow(None))
            .when(more > 0, |faces| {
                faces.child(
                    digits(div())
                        .ml(px(5.))
                        .text_size(px(12.))
                        .text_color(c.mute)
                        .child(format!("+{more}")),
                )
            })
    }
}
