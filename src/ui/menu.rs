//! The menu of the 3-dot buttons. It also opens at the pointer with a right click.

use gpui::{
    Bounds, Context, FocusHandle, IntoElement, KeyDownEvent, Pixels, Point, Role, Window, div,
    point, prelude::*, px, size,
};

use super::Root;
use super::draw::moved;
use super::icons::{Icon, icon};
use super::motion::out;
use super::parts::{MEDIUM, Typed, name};
use super::theme::shadow;

/// What a menu is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// An account.
    Row(u64),
    /// All in one server, by the key of the group.
    Card(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Details(u64),
    Logs(u64),
    Hide(Vec<u64>, bool),
    Rejoin(Vec<u64>, bool),
    Close(Vec<u64>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub icon: Icon,
    pub label: &'static str,
    /// It can't be done now. The entry stays where it is.
    pub is_off: bool,
    pub act: Act,
}

impl Entry {
    pub fn new(icon: Icon, label: &'static str, is_on: bool, act: Act) -> Entry {
        Entry {
            icon,
            label,
            is_off: !is_on,
            act,
        }
    }
}

const WIDTH: f32 = 196.;
const ROW: f32 = 34.;
const LINE: f32 = 11.;
/// The space inside and the frame.
const EDGE: f32 = 6.;

pub struct Menu {
    pub is_open: bool,
    owner: Option<Owner>,
    /// The button, or only a point for a right click.
    at: Bounds<Pixels>,
    lit: Option<usize>,
    typed: Typed,
    /// What it says. Kept, because it is still seen on its way out.
    groups: Vec<Vec<Entry>>,
    focus: FocusHandle,
    /// What had the focus before.
    before: Option<FocusHandle>,
}

impl Menu {
    pub fn new(cx: &mut Context<Root>) -> Menu {
        Menu {
            is_open: false,
            owner: None,
            at: Bounds::default(),
            lit: None,
            typed: Typed::default(),
            groups: Vec::new(),
            focus: cx.focus_handle(),
            before: None,
        }
    }

    pub fn is_open_for(&self, owner: Owner) -> bool {
        self.is_open && self.owner == Some(owner)
    }

    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.groups.iter().flatten()
    }
}

/// The next entry that is on, from `lit` on in this direction, around both ends.
fn next(entries: &[bool], lit: Option<usize>, step: isize) -> Option<usize> {
    let count = entries.len() as isize;
    let start = match (lit, step > 0) {
        (Some(lit), _) => lit as isize,
        (None, true) => -1,
        (None, false) => 0,
    };
    let places = (1..=count).map(|i| (start + i * step).rem_euclid(count) as usize);
    places.into_iter().find(|&at| entries[at])
}

impl Root {
    /// For the button. The same button also closes it.
    pub fn toggle_menu(
        &mut self,
        owner: Owner,
        at: Bounds<Pixels>,
        with_keys: bool,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        match self.menu.is_open_for(owner) {
            true => self.close_menu(window, cx),
            false => self.open_menu(owner, at, with_keys, window, cx),
        }
    }

    pub fn open_menu_at(
        &mut self,
        owner: Owner,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        let at = Bounds::new(at, size(px(0.), px(0.)));
        self.open_menu(owner, at, false, window, cx);
    }

    fn open_menu(
        &mut self,
        owner: Owner,
        at: Bounds<Pixels>,
        light_first: bool,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        let groups = self.entries_of(owner);
        if groups.is_empty() {
            return;
        }
        if !self.menu.is_open {
            self.menu.before = window.focused(cx);
        } else {
            // It comes again in its new place.
            self.motion.put(("menu", 0), 0.);
        }
        self.menu.is_open = true;
        self.menu.owner = Some(owner);
        self.menu.at = at;
        self.menu.groups = groups;
        let is_on: Vec<bool> = self.menu.entries().map(|entry| !entry.is_off).collect();
        self.menu.lit = light_first.then(|| next(&is_on, None, 1)).flatten();
        self.menu.focus.focus(window, cx);
        cx.notify();
    }

    /// The focus goes back to where it was.
    pub fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        if !std::mem::take(&mut self.menu.is_open) {
            return;
        }
        if self.menu.focus.is_focused(window)
            && let Some(before) = self.menu.before.take()
        {
            before.focus(window, cx);
        }
        cx.notify();
    }

    /// Call it whenever the entries may have changed.
    pub fn refresh_menu(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let Some(owner) = self.menu.owner.filter(|_| self.menu.is_open) else {
            return;
        };
        let groups = self.entries_of(owner);
        if groups.is_empty() {
            return self.close_menu(window, cx);
        }
        self.menu.groups = groups;
        // Another one isn't lit instead: the person may be about to press Enter.
        let is_on = |at: &usize| {
            self.menu
                .entries()
                .nth(*at)
                .is_some_and(|entry| !entry.is_off)
        };
        self.menu.lit = self.menu.lit.filter(is_on);
    }

    fn choose_entry(&mut self, at: usize, window: &mut Window, cx: &mut Context<Root>) {
        let entry = self.menu.entries().nth(at).cloned();
        let Some(entry) = entry.filter(|entry| self.menu.is_open && !entry.is_off) else {
            return;
        };
        self.close_menu(window, cx);
        // The second click of a double-click would hit what is below.
        self.ignores_double = true;
        self.act(entry.act, window, cx);
    }

    fn menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Root>) {
        let is_on: Vec<bool> = self.menu.entries().map(|entry| !entry.is_off).collect();
        let lit = self.menu.lit;
        self.menu.lit = match event.keystroke.key.as_str() {
            "down" => next(&is_on, lit, 1),
            "up" => next(&is_on, lit, -1),
            "home" => next(&is_on, None, 1),
            "end" => next(&is_on, None, -1),
            "enter" | "space" => {
                if let Some(lit) = lit.filter(|_| !event.is_held) {
                    self.choose_entry(lit, window, cx);
                }
                return cx.stop_propagation();
            }
            "tab" => {
                self.close_menu(window, cx);
                return cx.stop_propagation();
            }
            _ => {
                let label = |entry: &Entry| match entry.is_off {
                    true => String::new(),
                    false => entry.label.to_owned(),
                };
                let labels: Vec<_> = self.menu.entries().map(label).collect();
                match self.menu.typed.find(event, &labels, lit) {
                    Some(at) => Some(at),
                    None => return,
                }
            }
        };
        cx.stop_propagation();
        cx.notify();
    }

    pub fn draw_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Option<impl IntoElement + use<>> {
        let is_open = self.menu.is_open;
        let (goal, ms) = if is_open { (1., 180) } else { (0., 130) };
        let there = self.motion.from(("menu", 0), 0., goal, out(ms));
        if there == 0. && !is_open {
            return None;
        }
        let c = self.look.solid;
        let lines = self.menu.groups.len().saturating_sub(1) as f32;
        let height = self.menu.entries().count() as f32 * ROW + lines * LINE + 2. * EDGE;
        let (view, at) = (window.viewport_size(), self.menu.at);
        let is_button = at.size.width > px(0.);
        let left = match is_button {
            true => at.right() - px(WIDTH),
            false => at.left(),
        };
        let left = left.min(view.width - px(WIDTH + 8.)).max(px(8.));
        let gap = if is_button { px(4.) } else { px(2.) };
        let below = at.bottom() + gap;
        let fits = below + px(height + 8.) <= view.height;
        let top = match fits {
            true => below,
            false => (at.top() - gap - px(height)).max(px(8.)),
        };
        let from = ((at.center().x - left) / px(WIDTH)).clamp(0., 1.);

        let mut rows = Vec::new();
        let mut place = 0;
        for (i, group) in self.menu.groups.iter().enumerate() {
            if i > 0 {
                let line = div().h(px(1.)).my(px(5.)).mx(px(9.));
                rows.push(line.bg(c.fg.opacity(0.11)).into_any_element());
            }
            for entry in group {
                let at = place;
                place += 1;
                let is_lit = self.menu.lit == Some(at);
                let is_off = entry.is_off;
                rows.push(
                    div()
                        // Another label is another entry, which wasn't pressed.
                        .id((entry.label, at))
                        .role(Role::MenuItem)
                        .aria_label(entry.label)
                        .aria_selected(is_lit)
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .h(px(ROW))
                        .px(px(9.))
                        .rounded(px(7.))
                        .when(is_lit, |row| row.bg(c.fg.opacity(0.1)))
                        .when(is_off, |row| row.text_color(c.mute))
                        .when(!is_off, |row| {
                            row.cursor_pointer()
                                .on_mouse_move(cx.listener(move |root, _, _, cx| {
                                    if root.menu.lit != Some(at) {
                                        root.menu.lit = Some(at);
                                        cx.notify();
                                    }
                                }))
                                .on_click(cx.listener(move |root, _, window, cx| {
                                    root.choose_entry(at, window, cx);
                                }))
                        })
                        .child(icon(entry.icon).color(c.mute).opacity(if is_off {
                            0.5
                        } else {
                            1.
                        }))
                        .child(name(entry.label).flex_1())
                        .into_any_element(),
                );
            }
        }

        let menu = div()
            .id("menu")
            .role(Role::Menu)
            .track_focus(&self.menu.focus)
            .on_key_down(cx.listener(Root::menu_key))
            .when(is_open, |menu| {
                menu.on_mouse_down_out(cx.listener(
                    |root, event: &gpui::MouseDownEvent, window, cx| {
                        // The button itself closes it.
                        let is_button = root.menu.at.contains(&event.position);
                        if !is_button || event.button != gpui::MouseButton::Left {
                            root.close_menu(window, cx);
                        }
                    },
                ))
            })
            .on_hover(cx.listener(|root, is_over: &bool, _, cx| {
                if !is_over && root.menu.lit.take().is_some() {
                    cx.notify();
                }
            }))
            .occlude()
            .w(px(WIDTH))
            .p(px(EDGE - 1.))
            .border_1()
            .border_color(c.fg.opacity(0.11))
            .rounded(px(12.))
            .bg(c.float)
            .shadow(shadow(4., 24., 0.27))
            .font_weight(MEDIUM)
            .children(rows);
        let scale = if self.motion.reduced {
            1.
        } else {
            0.96 + 0.04 * there
        };
        let menu = moved(menu)
            .opacity(there)
            .scale(scale)
            .origin(from, if fits { 0. } else { 1. })
            .glow(None)
            .inert(!is_open);
        let place = point(left, top);
        Some(div().absolute().left(place.x).top(place.y).child(menu))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_skip_what_is_off_and_go_around() {
        let on = [false, true, false, true];
        assert_eq!(next(&on, None, 1), Some(1));
        assert_eq!(next(&on, Some(1), 1), Some(3));
        assert_eq!(next(&on, Some(3), 1), Some(1));
        assert_eq!(next(&on, Some(1), -1), Some(3));
        assert_eq!(next(&on, None, -1), Some(3));
        assert_eq!(next(&[false, false], None, 1), None);
        assert_eq!(next(&[false, true], Some(1), 1), Some(1));
    }
}
