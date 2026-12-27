//! The saved presets, next to each other.

use gpui::{Context, Div, Focusable, Role, Window, div, prelude::*, px};

use super::super::draw::moved;
use super::super::icons::{Icon, icon};
use super::super::parts::{MEDIUM, Pressed, name, press, quiet_button};
use super::super::store::Change;
use super::super::theme::Colors;
use super::super::{Root, heading, tip};
use crate::model::preset::{ItemId, Preset};

/// Longer names are cut when they are typed in.
const LONGEST_NAME: usize = 40;
const HEIGHT: f32 = 52.;
/// The pictures of the items take up a square of this size.
const PICTURES: f32 = 42.;

impl Root {
    fn all_presets(&self) -> &[Preset] {
        &self.store.settings().presets
    }

    fn chosen_preset(&self) -> Option<&Preset> {
        let id = self.wardrobe.preset?;
        self.all_presets().iter().find(|one| one.id == id)
    }

    /// Saves what is picked, and asks for a name.
    fn add_preset(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let mut all = self.all_presets().to_vec();
        let id = all.iter().map(|one| one.id).max().unwrap_or(0) + 1;
        all.push(Preset {
            id,
            name: format!("Preset {id}"),
            items: self.wardrobe.picked.clone(),
        });
        self.wardrobe.preset = Some(id);
        self.change(Change::Presets(all), window, cx);
        self.begin_naming_preset(window, cx);
    }

    /// Picks all that is in it, or nothing if it is chosen already.
    fn choose_preset(&mut self, id: u64, cx: &mut Context<Root>) {
        let is_chosen = self.wardrobe.preset == Some(id);
        let preset = self.all_presets().iter().find(|one| one.id == id);
        let preset = preset.filter(|_| !is_chosen).cloned();
        self.wardrobe.preset = preset.as_ref().map(|one| one.id);
        self.wardrobe.picked = preset.map(|one| one.items).unwrap_or_default();
        self.wardrobe.is_asked = false;
        self.wardrobe.is_past = true;
        cx.notify();
    }

    fn delete_preset(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let Some(id) = self.wardrobe.preset.take() else {
            return;
        };
        self.wardrobe.is_asked = false;
        self.wardrobe.picked.clear();
        let mut all = self.all_presets().to_vec();
        all.retain(|one| one.id != id);
        self.change(Change::Presets(all), window, cx);
        self.focus.focus(window, cx);
    }

    pub(super) fn keep_preset(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        self.wardrobe.is_asked = false;
        self.focus_on("delete-preset", 0, window, cx);
        cx.notify();
    }

    fn begin_naming_preset(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let chosen = self.chosen_preset().map(|one| (one.id, one.name.clone()));
        let Some((id, name)) = chosen else {
            return;
        };
        self.wardrobe.naming = Some(id);
        self.wardrobe.name.update(cx, |field, cx| {
            field.set(name, cx);
            field.mark_all(cx);
        });
        let focus = self.wardrobe.name.focus_handle(cx);
        focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn end_naming_preset(
        &mut self,
        saves: bool,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        let Some(id) = self.wardrobe.naming.take() else {
            return;
        };
        let name = self.wardrobe.name.read(cx).text().trim();
        let name: String = name.chars().take(LONGEST_NAME).collect();
        let mut all = self.all_presets().to_vec();
        if let Some(one) = all.iter_mut().find(|one| one.id == id)
            && saves
            && !name.is_empty()
        {
            one.name = name;
        }
        if all != self.all_presets() {
            self.change(Change::Presets(all), window, cx);
        }
        cx.notify();
    }

    pub(super) fn draw_presets(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let head = self.draw_presets_head(&c, cx);
        let mut rows = std::mem::take(&mut self.wardrobe.rows);
        rows.sweep(self.motion.now);
        let mut drawn = Vec::new();
        for row in rows.all() {
            let shown = row.shown(&mut self.motion);
            let content = self.draw_preset(&row.item, &c, window, cx);
            drawn.push(
                moved(content)
                    .opacity(shown.opacity)
                    .by(0., shown.down)
                    .scale(shown.scale)
                    .inert(row.is_leaving()),
            );
        }
        self.wardrobe.rows = rows;
        let is_off = self.wardrobe.picked.is_empty() || self.wardrobe.preset.is_some();
        let hover = c.hover;
        let save = press("save-preset", &c)
            .round(9.)
            .off(is_off)
            .h(px(HEIGHT))
            .px(px(14.))
            .gap(px(8.))
            .rounded(px(9.))
            .border_1()
            .border_color(c.line)
            .font_weight(MEDIUM)
            .whitespace_nowrap()
            .aria_label("Save preset")
            .when(is_off, |button| button.text_color(c.mute).opacity(0.6))
            .when(!is_off, |button| button.hover(move |style| style.bg(hover)))
            .on_press(cx.listener(|root, pressed: &Pressed, window, cx| {
                if pressed.count <= 1 {
                    root.add_preset(window, cx);
                }
            }))
            .child(icon(Icon::Plus).size(13.))
            .child("Save preset");
        div().mt(px(16.)).child(head).child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .mt(px(4.))
                .children(drawn)
                .child(save),
        )
    }

    /// With what can be done with the chosen one.
    fn draw_presets_head(&mut self, c: &Colors, cx: &mut Context<Root>) -> Div {
        let line = div().flex().items_center().min_h(px(30.)).gap(px(4.));
        let Some(chosen) = self.chosen_preset().map(|one| one.name.clone()) else {
            return line.child(heading("Presets"));
        };
        let small =
            |id: &'static str, text: &'static str| quiet_button(id, c, text).font_weight(MEDIUM);
        if self.wardrobe.is_asked {
            let keep = self.handle("keep-preset", 0, cx);
            return line
                .child(
                    name(format!("Delete {chosen}?"))
                        .flex_1()
                        .text_size(px(14.))
                        .font_weight(super::super::BOLD),
                )
                .child(
                    small("keep-preset", "Keep")
                        .focus(&keep)
                        .on_press(cx.listener(|root, _, window, cx| root.keep_preset(window, cx))),
                )
                .child(
                    small("really-delete-preset", "Delete")
                        .text_color(c.bad)
                        .on_press(cx.listener(|root, pressed: &Pressed, window, cx| {
                            // The second click of a double-click on the first one.
                            if pressed.count <= 1 {
                                root.delete_preset(window, cx);
                            }
                        })),
                );
        }
        let delete = self.handle("delete-preset", 0, cx);
        line.child(heading("Presets").flex_1())
            .child(
                small("rename-preset", "Rename").on_press(
                    cx.listener(|root, _, window, cx| root.begin_naming_preset(window, cx)),
                ),
            )
            .child(
                small("delete-preset", "Delete")
                    .focus(&delete)
                    .on_press(cx.listener(|root, _, window, cx| {
                        root.wardrobe.is_asked = true;
                        // Not on Delete, or Enter twice would do it.
                        root.focus_on("keep-preset", 0, window, cx);
                        cx.notify();
                    })),
            )
    }

    fn draw_preset(
        &mut self,
        preset: &Preset,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Div {
        let id = preset.id;
        let is_on = self.wardrobe.preset == Some(id);
        let pictures = self.draw_few_items(&preset.items, window, cx);
        let ground = if is_on { c.sel } else { c.soft };
        let rim = if is_on { c.rim_on() } else { c.rim() };
        if self.wardrobe.naming == Some(id) {
            // Not a button: a click in the field is for the text.
            return div()
                .flex()
                .items_center()
                .h(px(HEIGHT))
                .pl(px(6.))
                .pr(px(10.))
                .gap(px(8.))
                .rounded(px(9.))
                .bg(ground)
                .shadow(rim)
                .child(pictures)
                .child(div().w(px(130.)).child(self.wardrobe.name.clone()));
        }
        let hover = c.hover;
        div().child(
            press(("preset", id), c)
                .round(9.)
                .role(Role::Button)
                .aria_label(preset.name.clone())
                .aria_selected(is_on)
                .tooltip(tip(preset.name.clone()))
                .h(px(HEIGHT))
                .max_w(px(200.))
                .pl(px(6.))
                .pr(px(12.))
                .gap(px(8.))
                .rounded(px(9.))
                .bg(ground)
                .shadow(rim)
                .font_weight(MEDIUM)
                .text_color(if is_on { c.fg } else { c.mute })
                .when(!is_on, |preset| preset.hover(move |style| style.bg(hover)))
                .on_press(cx.listener(move |root, pressed: &Pressed, _, cx| {
                    // A double-click would take it back.
                    if pressed.count <= 1 {
                        root.choose_preset(id, cx);
                    }
                }))
                .child(pictures)
                .child(name(preset.name.clone())),
        )
    }

    /// The first four, or a single one as large as those together.
    fn draw_few_items(
        &mut self,
        items: &[ItemId],
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Div {
        let size = match items.len() {
            ..=1 => PICTURES,
            _ => PICTURES / 2.,
        };
        let mut drawn = Vec::new();
        for &id in items.iter().take(4) {
            let item = self.wardrobe.item(id);
            let url = item.and_then(|item| item.picture.clone());
            drawn.push(self.item_picture(&url, size, window, cx));
        }
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .content_center()
            .size(px(PICTURES))
            .children(drawn)
    }
}
