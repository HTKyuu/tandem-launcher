//! The grid with all free items. Only the rows that can be seen are drawn, and
//! only their pictures are loaded.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, Div, ImageSource, RenderImage, Role, Window, div, img, prelude::*, px};
use image::imageops::{self, FilterType};
use image::{Frame, RgbaImage};

use super::super::face::decode;
use super::super::parts::{Press, choice, name, plain_button, press, quiet_button};
use super::super::theme::Colors;
use super::super::{Root, heading, nothing, tip};
use super::Items;
use crate::avatars::{Group, Item, MOST_HATS};
use crate::model::preset::ItemId;

const GROUPS: [(Option<Group>, &str); 8] = [
    (None, "All"),
    (Some(Group::Characters), "Characters"),
    (Some(Group::Hair), "Hair"),
    (Some(Group::Hats), "Hats"),
    (Some(Group::Clothes), "Clothes"),
    (Some(Group::Shoes), "Shoes"),
    (Some(Group::Faces), "Faces"),
    (Some(Group::More), "More"),
];
const GAP: f32 = 6.;
/// The least an item is wide.
const LEAST: f32 = 83.;
/// The categories don't fit next to the heading in a window that is less wide.
const NARROW: f32 = 890.;
const HEIGHT: f32 = 102.;
const PICTURE: f32 = 72.;
/// So many rows more are drawn above and below.
const SPARE: usize = 2;
/// After that long a picture that didn't come is tried again.
const AGAIN: Duration = Duration::from_secs(30);

/// By the address and the size in real pixels.
pub type Pictures = HashMap<(String, u32), Picture>;

pub enum Picture {
    Loading,
    Ready(Arc<RenderImage>),
    Failed(Instant),
}

pub type Top = Rc<Cell<f32>>;

/// Puts one on or takes it off. It takes the place of those that can't be worn
/// with it, and a fourth hat that of the first.
fn toggle(picked: &mut Vec<ItemId>, new: &Item, all: &[Item]) {
    if let Some(at) = picked.iter().position(|id| *id == new.id) {
        picked.remove(at);
        return;
    }
    let find = |id: ItemId| all.iter().find(|item| item.id == id);
    picked.retain(|id| !find(*id).is_some_and(|item| new.replaces(item)));
    let is_hat = |id: &ItemId| find(*id).is_some_and(|item| item.group == Group::Hats);
    let hats: Vec<ItemId> = picked.iter().copied().filter(is_hat).collect();
    if new.group == Group::Hats && hats.len() >= MOST_HATS {
        picked.retain(|id| *id != hats[0]);
    }
    picked.push(new.id);
}

/// The rows to draw. `above` is how much of the grid is above the window.
fn seen(rows: usize, above: f32, window: f32) -> Range<usize> {
    let row = HEIGHT + GAP;
    let at_once = (window / row).ceil() as usize + 1 + 2 * SPARE;
    let first = (above / row).floor().max(0.) as usize;
    // After a search the page can still stand further down than it goes now.
    let first = first
        .saturating_sub(SPARE)
        .min(rows.saturating_sub(at_once));
    first..rows.min(first + at_once)
}

/// See-through as it comes, so that it fits on every ground.
fn render(picture: &RgbaImage, size: u32) -> RenderImage {
    let mut image = imageops::resize(picture, size, size, FilterType::CatmullRom);
    // Blue comes first.
    image.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    RenderImage::new(vec![Frame::new(image)])
}

impl Root {
    fn pick(&mut self, id: ItemId, cx: &mut Context<Root>) {
        let page = &mut self.wardrobe;
        let Items::Known(items) = &page.items else {
            return;
        };
        if let Some(item) = items.iter().find(|item| item.id == id) {
            // Those of a preset that aren't free any more can't be seen or taken out.
            let is_there = |id: &ItemId| items.iter().any(|item| item.id == *id);
            page.picked.retain(is_there);
            toggle(&mut page.picked, item, items);
        }
        // It isn't what was saved any more.
        page.preset = None;
        page.is_asked = false;
        page.is_past = true;
        cx.notify();
    }

    /// Those in the chosen category with the text of the search in their name.
    fn found(&self, cx: &Context<Root>) -> Vec<Item> {
        let text = self.wardrobe.search.read(cx).text().trim().to_lowercase();
        let group = self.wardrobe.group;
        let fits = |item: &&Item| {
            group.is_none_or(|group| group == item.group)
                && item.name.to_lowercase().contains(&text)
        };
        self.wardrobe.known().iter().filter(fits).cloned().collect()
    }

    pub(super) fn draw_items(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let chosen = GROUPS
            .iter()
            .position(|group| group.0 == self.wardrobe.group);
        let groups = choice(
            "item-group",
            "Category",
            &c,
            GROUPS.map(|group| group.1),
            chosen.unwrap_or(0),
            cx.listener(|root, at: &usize, _, cx| {
                root.wardrobe.group = GROUPS[*at].0;
                cx.notify();
            }),
        );
        let has_picked = !self.wardrobe.picked.is_empty();
        // In a narrow window they get a line of their own.
        let is_narrow = window.viewport_size().width < px(NARROW);
        let search = div()
            .flex_none()
            .w(px(if is_narrow { 92. } else { 112. }))
            .child(self.wardrobe.search.clone());
        let title = div()
            .flex()
            .flex_1()
            .items_center()
            .min_h(px(32.))
            .gap(px(8.))
            .child(heading("Items"))
            .child(div().flex_1().when(has_picked, |space| {
                space.flex().child(
                    quiet_button("clear-items", &c, "Clear").on_press(cx.listener(
                        |root, _, _, cx| {
                            root.wardrobe.picked.clear();
                            root.wardrobe.preset = None;
                            root.wardrobe.is_asked = false;
                            root.wardrobe.is_past = true;
                            cx.notify();
                        },
                    )),
                )
            }));
        let choices = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(groups)
            .child(search);
        let head = div()
            .flex()
            .when(is_narrow, |head| head.flex_col())
            .mt(px(16.))
            .mb(px(8.))
            .gap(px(if is_narrow { 4. } else { 8. }))
            .child(title)
            .child(choices);
        let page = div().child(head);
        match self.wardrobe.items {
            Items::Unknown | Items::Loading => page.child(nothing("Loading items…", None, &c)),
            Items::Failed => page
                .child(nothing("The items couldn't be loaded", None, &c).pb(px(12.)))
                .child(
                    div().flex().justify_center().child(
                        plain_button("load-items", &c, "Try again")
                            .on_press(cx.listener(|root, _, _, cx| root.load_items(cx))),
                    ),
                ),
            Items::Known(_) => {
                let found = self.found(cx);
                match found.is_empty() {
                    true => page.child(nothing("No items found", None, &c)),
                    false => page.child(self.draw_grid(&found, window, cx)),
                }
            }
        }
    }

    fn draw_grid(&mut self, found: &[Item], window: &mut Window, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let size = window.viewport_size();
        let room = f32::from(size.width) - 156. - 30.;
        let columns = ((room + GAP) / (LEAST + GAP)).floor().max(1.) as usize;
        let rows = found.len().div_ceil(columns);
        let scroll = self.scroll_of(super::Tab::Avatar);
        let above = -f32::from(scroll.offset().y) - self.wardrobe.top.get();
        let seen = seen(rows, above, f32::from(size.height));
        let there = found.chunks(columns).skip(seen.start).take(seen.len());
        let mut drawn = Vec::new();
        for item in there.flatten() {
            drawn.push(self.draw_item(item, &c, window, cx));
        }
        let top = self.wardrobe.top.clone();
        let measure = gpui::canvas(
            move |bounds, window, _| {
                let now = f32::from(bounds.top() - scroll.bounds().top() - scroll.offset().y);
                // The rows above were still drawn for the old place.
                if (top.replace(now) - now).abs() > HEIGHT {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        );
        let row = HEIGHT + GAP;
        div()
            .relative()
            .h(px(rows as f32 * row - GAP))
            .child(measure.absolute().top_0().left_0().size_full())
            .child(
                div()
                    .absolute()
                    .top(px(seen.start as f32 * row))
                    .left_0()
                    .w_full()
                    .grid()
                    .grid_cols(columns as u16)
                    .gap(px(GAP))
                    .children(drawn),
            )
    }

    fn draw_item(
        &mut self,
        item: &Item,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Press {
        let id = item.id;
        let is_on = self.wardrobe.picked.contains(&id);
        let picture = self.item_picture(&item.picture, PICTURE, window, cx);
        let hover = c.hover;
        press((id.kind(), id.number()), c)
            .round(9.)
            .ring_inside()
            .role(Role::Button)
            .aria_label(item.name.clone())
            .aria_selected(is_on)
            .tooltip(tip(item.name.clone()))
            .flex_col()
            .min_w_0()
            .w_full()
            .h(px(HEIGHT))
            .pt(px(6.))
            .px(px(6.))
            .rounded(px(9.))
            .bg(if is_on { c.sel } else { c.soft })
            .shadow(if is_on { c.rim_on() } else { c.rim() })
            .text_color(if is_on { c.fg } else { c.mute })
            .when(!is_on, |item| item.hover(move |style| style.bg(hover)))
            .on_press(cx.listener(move |root, _, _, cx| root.pick(id, cx)))
            .child(picture)
            .child(
                name(item.name.clone())
                    .max_w_full()
                    .mt(px(2.))
                    .text_size(px(11.5))
                    .line_height(px(15.)),
            )
    }

    /// Nothing until it is there.
    pub(super) fn item_picture(
        &mut self,
        url: &Option<String>,
        size: f32,
        window: &Window,
        cx: &mut Context<Root>,
    ) -> Div {
        let place = div().flex_none().size(px(size));
        let Some(url) = url else {
            return place;
        };
        let key = (url.clone(), (size * window.scale_factor()).round() as u32);
        match self.wardrobe.pictures.get(&key) {
            Some(Picture::Ready(picture)) => {
                let picture = img(ImageSource::Render(picture.clone()));
                return place.child(picture.size(px(size)));
            }
            Some(Picture::Loading) => return place,
            Some(Picture::Failed(since)) if since.elapsed() < AGAIN => return place,
            Some(Picture::Failed(_)) | None => {}
        }
        self.wardrobe.pictures.insert(key.clone(), Picture::Loading);
        let answer = self.backend.picture(url.clone());
        cx.spawn(async move |root, cx| {
            let file = answer.await.ok().flatten();
            let size = key.1.max(1);
            let read = async move { Some(render(&decode(&file?, 150)?, size)) };
            let picture = match cx.background_spawn(read).await {
                Some(picture) => Picture::Ready(Arc::new(picture)),
                None => Picture::Failed(Instant::now()),
            };
            let _ = root.update(cx, |root, cx| {
                root.wardrobe.pictures.insert(key, picture);
                cx.notify();
            });
        })
        .detach();
        place
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avatars::Asset;

    fn item(number: u64, kind: u16) -> Item {
        Item {
            id: ItemId::Asset(number),
            name: String::new(),
            picture: None,
            group: Group::of(kind),
            assets: vec![Asset::new(number, kind)],
            figure: None,
            collectible: String::new(),
        }
    }

    #[test]
    fn picking_takes_the_place_of_what_cant_be_worn_with_it() {
        // Two of hair, a shirt, pants and four hats.
        let kinds = [41, 41, 11, 12, 8, 8, 8, 8];
        let all: Vec<Item> = (1..).zip(kinds).map(|(id, kind)| item(id, kind)).collect();
        let mut picked = Vec::new();
        let mut pick = |numbers: &[usize]| {
            for number in numbers {
                toggle(&mut picked, &all[number - 1], &all);
            }
            picked.iter().map(|id| id.number()).collect::<Vec<_>>()
        };
        assert_eq!(pick(&[1, 3, 4]), [1, 3, 4]);
        assert_eq!(pick(&[2]), [3, 4, 2]);
        assert_eq!(pick(&[3]), [4, 2]);
        assert_eq!(pick(&[5, 6, 7]), [4, 2, 5, 6, 7]);
        assert_eq!(pick(&[8]), [4, 2, 6, 7, 8]);
    }

    #[test]
    fn only_rows_near_the_window_are_drawn() {
        // The window has room for 5 and a bit.
        let window = 600.;
        assert_eq!(seen(30, -300., window), 0..11);
        assert_eq!(seen(30, 0., window), 0..11);
        assert_eq!(seen(30, 1080., window), 8..19);
        assert_eq!(seen(30, 9999., window), 19..30);
        assert_eq!(seen(3, 1080., window), 0..3);
    }

    #[test]
    fn a_picture_stays_see_through() {
        let picture = RgbaImage::from_pixel(150, 150, image::Rgba([1, 2, 3, 0]));
        let drawn = render(&picture, 72);
        assert_eq!(drawn.as_bytes(0).unwrap()[..4], [3, 2, 1, 0]);
    }
}
