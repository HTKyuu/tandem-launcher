//! What an automation does, step by step. A step can be dragged to another place by
//! its handle.

use gpui::{
    Context, DispatchPhase, Div, FontWeight, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Window, div, prelude::*, px,
};

use super::super::Root;
use super::super::draw::moved;
use super::super::icons::{Icon, icon};
use super::super::motion::out;
use super::super::parts::{MEDIUM, Pressed, digits, icon_button, press};
use super::super::reorder;
use super::super::theme::Colors;
use super::name_of;
use crate::model::automation::{Automation, Key, LONGEST_WAIT, Step};

const HIGH: f32 = 40.;
/// From one step to the next.
const STEP: f32 = HIGH + 6.;
/// How long a new wait is, in seconds.
const WAIT: u8 = 2;

pub struct Drag {
    from: usize,
    start: Pixels,
    /// How far it is dragged down. None until the pointer has moved a bit.
    by: Option<Pixels>,
}

impl Drag {
    /// Where it goes if it is let go now, and how far it is dragged.
    fn to(&self, count: usize) -> Option<(usize, f32)> {
        let by = f32::from(self.by?);
        let last = count.saturating_sub(1) as f32;
        let to = (self.from as f32 + (by / STEP).round()).clamp(0., last) as usize;
        // It stays with the others.
        let from = self.from as f32 * STEP;
        Some((to, by.clamp(-from, last * STEP - from)))
    }
}

/// Shift or Ctrl count once they are let go, and only if nothing else was pressed with
/// them. The right Alt key of many keyboards is Ctrl and Alt.
#[derive(Default)]
pub enum Held {
    #[default]
    Nothing,
    One(Key),
    /// Until all are let go.
    More,
}

impl Held {
    /// What is held now. The key if it was pressed alone.
    pub fn now(&mut self, shift: bool, ctrl: bool, other: bool) -> Option<Key> {
        let before = std::mem::take(self);
        let one = match (shift, ctrl, other) {
            (false, false, false) => {
                return match before {
                    Held::One(key) => Some(key),
                    _ => None,
                };
            }
            (true, false, false) => Some(Key::Shift),
            (false, true, false) => Some(Key::Ctrl),
            _ => None,
        };
        *self = match (before, one) {
            (Held::Nothing, Some(key)) => Held::One(key),
            (Held::One(before), Some(key)) if before == key => Held::One(key),
            _ => Held::More,
        };
        None
    }

    /// Another key is pressed with it.
    pub fn spoil(&mut self) {
        if matches!(self, Held::One(_)) {
            *self = Held::More;
        }
    }
}

/// How far a step makes room while another one is dragged.
fn room(at: usize, from: usize, to: usize) -> f32 {
    if from < at && at <= to {
        -STEP
    } else if to <= at && at < from {
        STEP
    } else {
        0.
    }
}

/// None for those that can't be used.
pub fn key_of(pressed: &Keystroke) -> Option<Key> {
    let held = pressed.modifiers;
    if held.alt || held.platform || held.function {
        return None;
    }
    Key::named(&pressed.key)
}

/// The next longer or shorter one: one second at first, then larger steps.
fn other_wait(seconds: u8, longer: bool) -> u8 {
    const WAITS: [u8; 15] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 20, 30, 45, LONGEST_WAIT];
    let next = match longer {
        true => WAITS.iter().find(|&&one| one > seconds),
        false => WAITS.iter().rfind(|&&one| one < seconds),
    };
    next.copied().unwrap_or(seconds)
}

impl Root {
    fn change_steps(
        &mut self,
        change: impl FnOnce(&mut Vec<Step>),
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        if let Some(id) = self.automations.open {
            self.change_automation(id, |one| change(&mut one.steps), window, cx);
        }
    }

    pub(super) fn set_step(
        &mut self,
        at: usize,
        step: Step,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        let set = |steps: &mut Vec<Step>| {
            if let Some(old) = steps.get_mut(at) {
                *old = step;
            }
        };
        self.change_steps(set, window, cx);
    }

    fn add_step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Root>) {
        self.automations.listening = None;
        if matches!(step, Step::Click(_)) {
            self.automations.chosen = self.opened().map_or(0, |one| one.steps.len());
        }
        self.change_steps(|steps| steps.push(step), window, cx);
    }

    fn remove_step(&mut self, at: usize, window: &mut Window, cx: &mut Context<Root>) {
        self.automations.listening = None;
        self.change_steps(
            |steps| {
                if at < steps.len() {
                    steps.remove(at);
                }
            },
            window,
            cx,
        );
        let steps = self.opened().map_or(&[][..], |one| &one.steps);
        let chosen = self.automations.chosen;
        let chosen = if at < chosen { chosen - 1 } else { chosen };
        // Another click if this one is gone.
        let is_click = |at: &usize| matches!(steps.get(*at), Some(Step::Click(_)));
        let other = (0..steps.len()).rfind(is_click).unwrap_or(0);
        self.automations.chosen = if is_click(&chosen) { chosen } else { other };
        cx.notify();
    }

    fn move_step(&mut self, from: usize, to: usize, window: &mut Window, cx: &mut Context<Root>) {
        self.automations.listening = None;
        let count = self.opened().map_or(0, |one| one.steps.len());
        if from == to || from >= count || to >= count {
            return;
        }
        let places = reorder::moved(&(0..count).collect::<Vec<_>>(), from, to);
        let chosen = self.automations.chosen;
        let now = places.iter().position(|place| *place == chosen);
        self.automations.chosen = now.unwrap_or(0);
        let change = |steps: &mut Vec<Step>| *steps = reorder::moved(steps, from, to);
        self.change_steps(change, window, cx);
    }

    fn drag_step(&mut self, event: &MouseMoveEvent, cx: &mut Context<Root>) {
        let Some(drag) = &mut self.automations.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // It was let go where nobody noticed.
            self.cancel_step_drag(cx);
            return;
        }
        let by = event.position.y - drag.start;
        if drag.by.is_some() || by.abs() >= reorder::START {
            drag.by = Some(by);
            cx.notify();
        }
    }

    fn drop_step(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let Some(drag) = self.automations.drag.take() else {
            return;
        };
        let count = self.opened().map_or(0, |one| one.steps.len());
        if let Some((to, by)) = drag.to(count) {
            self.move_step(drag.from, to, window, cx);
            // All are in their new places already, and only this one still has a way
            // to go.
            for at in 0..count {
                self.motion.put(("step-y", at as u64), 0.);
            }
            let left = by - (to as f32 - drag.from as f32) * STEP;
            self.motion.put(("step-y", to as u64), left);
        }
        cx.notify();
    }

    /// It glides back. False if nothing was dragged.
    pub fn cancel_step_drag(&mut self, cx: &mut Context<Root>) -> bool {
        let drag = self.automations.drag.take();
        cx.notify();
        drag.is_some_and(|drag| drag.by.is_some())
    }

    pub(super) fn draw_queue(&mut self, automation: &Automation, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let steps = &automation.steps;
        let count = steps.len();
        let drag = self.automations.drag.as_ref();
        let drag = drag.and_then(|drag| Some((drag.from, drag.to(count)?)));
        let mut rows = Vec::new();
        let mut dragged = None;
        for (at, step) in steps.iter().enumerate() {
            let key = ("step-y", at as u64);
            let y = match drag {
                Some((from, (_, by))) if from == at => self.motion.put(key, by),
                Some((from, (to, _))) => self.motion.to(key, room(at, from, to), out(200)),
                None => self.motion.to(key, 0., out(200)),
            };
            let row = self.draw_step(at, step, &c, cx);
            let row = div()
                .absolute()
                .top(px(at as f32 * STEP))
                .left_0()
                .right_0()
                .child(moved(row).by(0., y));
            match drag {
                // Above the others.
                Some((from, _)) if from == at => dragged = Some(row),
                _ => rows.push(row),
            }
        }
        let add = |id: &'static str, text: &'static str, step: Step, cx: &mut Context<Root>| {
            let (hover, fg) = (c.hover, c.fg);
            press(id, &c)
                .round(9.)
                .flex_1()
                .justify_center()
                .h(px(34.))
                .gap(px(7.))
                .rounded(px(9.))
                .border_1()
                .border_color(c.line)
                .font_weight(MEDIUM)
                .text_color(c.mute)
                .hover(move |style| style.bg(hover).text_color(fg))
                .aria_label(format!("Add: {text}"))
                .on_press(cx.listener(move |root, _, window, cx| root.add_step(step, window, cx)))
                .child(icon(Icon::Plus).size(12.))
                .child(text)
        };
        let is_dragging = drag.is_some();
        div()
            .when(count > 0, |queue| {
                queue.child(
                    div()
                        .relative()
                        .h(px(count as f32 * STEP))
                        .when(is_dragging, |list| list.cursor_grabbing())
                        .children(rows)
                        .children(dragged),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(add("add-key", "Key", Step::Key(Key::LeftThenRight), cx))
                    .child(add("add-click", "Click", Step::Click(None), cx))
                    .child(add("add-wait", "Wait", Step::Wait(WAIT), cx)),
            )
            .children(self.automations.drag.is_some().then(|| follow(cx)))
    }

    fn draw_step(&mut self, at: usize, step: &Step, c: &Colors, cx: &mut Context<Root>) -> Div {
        let (shape, label) = match step {
            Step::Key(_) => (Icon::Key, "Key"),
            Step::Click(_) => (Icon::Click, "Click"),
            Step::Wait(_) => (Icon::Clock, "Wait"),
        };
        let is_chosen = matches!(step, Step::Click(_)) && self.automations.chosen == at;
        let drag = self.automations.drag.as_ref();
        let is_lifted = drag.is_some_and(|drag| drag.from == at && drag.by.is_some());
        let handle = self.handle("step", at as u64, cx);
        let grip = icon_button(("step", at), c, format!("Move {label}"), Icon::Grip)
            .focus(&handle)
            .stays()
            .cursor_grab()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, _, cx| {
                    root.automations.drag = Some(Drag {
                        from: at,
                        start: event.position.y,
                        by: None,
                    });
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                let to = match event.keystroke.key.as_str() {
                    "up" => at.checked_sub(1),
                    "down" => Some(at + 1),
                    _ => return,
                };
                cx.stop_propagation();
                let count = root.opened().map_or(0, |one| one.steps.len());
                if let Some(to) = to.filter(|to| *to < count) {
                    root.move_step(at, to, window, cx);
                    root.focus_on("step", to as u64, window, cx);
                }
            }));
        let title = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(10.))
            .child(icon(shape))
            .child(div().font_weight(MEDIUM).child(label));
        let row = div()
            .flex()
            .items_center()
            .h(px(HIGH))
            .px(px(5.))
            .gap(px(4.))
            .rounded(px(9.))
            .bg(match (is_chosen, is_lifted) {
                (true, _) => c.sel,
                (false, true) => c.hover,
                (false, false) => c.soft,
            })
            .shadow(if is_chosen { c.rim_on() } else { c.rim() })
            .child(grip);
        let row = match *step {
            Step::Key(key) => row.child(title).child(self.draw_key(at, key, c, cx)),
            Step::Wait(seconds) => row.child(title).child(self.draw_wait(at, seconds, c, cx)),
            Step::Click(spot) => {
                let text = match spot {
                    Some(spot) => format!("{}, {}", spot.x, spot.y),
                    None => "Pick a spot".to_owned(),
                };
                row.child(
                    press(("choose-step", at), c)
                        .round(7.)
                        .stays()
                        .flex_1()
                        .min_w_0()
                        .h(px(30.))
                        .pr(px(6.))
                        .aria_label(format!("Click, {text}"))
                        .aria_selected(is_chosen)
                        .on_press(cx.listener(move |root, _, _, cx| {
                            root.automations.listening = None;
                            root.automations.chosen = at;
                            cx.notify();
                        }))
                        .child(title)
                        .child(
                            digits(div())
                                .whitespace_nowrap()
                                .text_color(if is_chosen { c.fg } else { c.mute })
                                .child(text),
                        ),
                )
            }
        };
        row.child(
            icon_button(("remove-step", at), c, format!("Remove {label}"), Icon::X).on_press(
                cx.listener(move |root, pressed: &Pressed, window, cx| {
                    // The second click of a double-click would remove the next one.
                    if pressed.count <= 1 {
                        root.remove_step(at, window, cx);
                    }
                }),
            ),
        )
    }

    /// Pressing it makes it wait for a key. The pair isn't on any keyboard, so it has
    /// a button of its own then.
    fn draw_key(&mut self, at: usize, key: Key, c: &Colors, cx: &mut Context<Root>) -> Div {
        let is_listening = self.automations.listening == Some(at);
        let (hover, fg) = (c.hover, c.fg);
        let button = |id: &'static str, text: String, label: String| {
            press((id, at), c)
                .round(7.)
                .h(px(28.))
                .px(px(8.))
                .rounded(px(7.))
                .whitespace_nowrap()
                .aria_label(label)
                .child(text)
        };
        let text = match is_listening {
            true => "Press a key".to_owned(),
            false => name_of(key),
        };
        let label = format!("Key: {text}");
        let value = button("step-key", text, label)
            .text_color(if is_listening { c.fg } else { c.mute })
            .when(is_listening, |button| button.bg(c.sel).shadow(c.rim_on()))
            .when(!is_listening, |button| {
                button.hover(move |style| style.bg(hover).text_color(fg))
            })
            .on_press(cx.listener(move |root, _, _, cx| {
                let listening = &mut root.automations.listening;
                *listening = (*listening != Some(at)).then_some(at);
                root.automations.held = Held::default();
                cx.notify();
            }));
        let pair = is_listening.then(|| {
            let text = name_of(Key::LeftThenRight);
            button("step-pair", text, "Left, then right".to_owned())
                .text_color(c.mute)
                .hover(move |style| style.bg(hover).text_color(fg))
                .on_press(cx.listener(move |root, _, window, cx| {
                    root.set_key(at, Key::LeftThenRight, window, cx);
                }))
        });
        div()
            .flex()
            .flex_none()
            .gap(px(4.))
            // What is typed after a click somewhere else is meant for that.
            .when(is_listening, |buttons| {
                buttons.on_mouse_down_out(cx.listener(|root, _, _, cx| {
                    root.automations.listening = None;
                    cx.notify();
                }))
            })
            .child(value)
            .children(pair)
    }

    fn draw_wait(&mut self, at: usize, seconds: u8, c: &Colors, cx: &mut Context<Root>) -> Div {
        let button = |id: &'static str, label, shape, longer, cx: &mut Context<Root>| {
            let to = other_wait(seconds, longer);
            let is_off = to == seconds;
            icon_button((id, at), c, label, shape)
                .off(is_off)
                .when(is_off, |button| button.opacity(0.4))
                .on_press(cx.listener(move |root, _, window, cx| {
                    root.set_step(at, Step::Wait(to), window, cx);
                }))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .child(button("shorter", "Shorter", Icon::Minimize, false, cx))
            .child(
                digits(div())
                    .w(px(36.))
                    .text_center()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(c.mute)
                    .child(format!("{seconds} s")),
            )
            .child(button("longer", "Longer", Icon::Plus, true, cx))
    }
}

/// The dragged step follows the pointer everywhere.
fn follow(cx: &mut Context<Root>) -> impl IntoElement + use<> {
    let root = cx.entity();
    gpui::canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let moving = root.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    moving.update(cx, |root, cx| root.drag_step(event, cx));
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    root.update(cx, |root, cx| root.drop_step(window, cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pressed_key_becomes_a_step_unless_it_leads_out_of_the_game() {
        let key = |name: &'static str| key_of(&Keystroke::parse(name).unwrap());
        assert_eq!(key("a"), Some(Key::Letter('a')));
        assert_eq!(key("5"), Some(Key::Digit('5')));
        assert_eq!(key("space"), Some(Key::Space));
        assert_eq!(key("left"), Some(Key::Left));
        assert_eq!(key("f12"), Some(Key::F(12)));
        assert_eq!(key("shift-w"), Some(Key::Letter('w')));
        for other in ["escape", "alt-f4", "delete", "f13"] {
            assert_eq!(key(other), None, "{other}");
        }
    }

    #[test]
    fn shift_and_ctrl_count_when_they_are_let_go_alone() {
        let last = |all: &[(bool, bool, bool)]| {
            let mut held = Held::default();
            let keys = all
                .iter()
                .map(|&(shift, ctrl, other)| held.now(shift, ctrl, other));
            keys.last().flatten()
        };
        let nothing = (false, false, false);
        let (shift, ctrl) = ((true, false, false), (false, true, false));
        assert_eq!(last(&[shift, nothing]), Some(Key::Shift));
        assert_eq!(last(&[ctrl, nothing]), Some(Key::Ctrl));
        assert_eq!(last(&[ctrl]), None);
        // The right Alt key, however it is let go.
        let both = (false, true, true);
        assert_eq!(last(&[ctrl, both, ctrl, nothing]), None);
        assert_eq!(last(&[ctrl, (true, true, false), shift, nothing]), None);
        let mut held = Held::default();
        held.now(false, true, false);
        held.spoil();
        assert_eq!(held.now(false, false, false), None);
    }

    #[test]
    fn a_dragged_step_goes_to_the_nearest_place() {
        let drag = |from, by: f32| {
            let drag = Drag {
                from,
                start: px(0.),
                by: Some(px(by)),
            };
            drag.to(4).unwrap()
        };
        assert_eq!(drag(1, 20.), (1, 20.));
        assert_eq!(drag(1, 24.), (2, 24.));
        assert_eq!(drag(1, -30.), (0, -30.));
        // Never out of the list.
        assert_eq!(drag(1, 900.), (3, 2. * STEP));
        assert_eq!(drag(1, -900.), (0, -STEP));
        let still = Drag {
            from: 1,
            start: px(0.),
            by: None,
        };
        assert_eq!(still.to(4), None);
    }

    #[test]
    fn the_others_make_room() {
        let rooms = |from, to| [0, 1, 2, 3].map(|at| room(at, from, to));
        // The dragged one itself follows the pointer.
        assert_eq!(rooms(0, 2)[1..], [-STEP, -STEP, 0.]);
        assert_eq!(rooms(3, 1)[..3], [0., STEP, STEP]);
        assert_eq!(rooms(2, 2), [0.; 4]);
    }

    #[test]
    fn waits_get_longer_in_larger_steps() {
        assert_eq!(other_wait(1, true), 2);
        assert_eq!(other_wait(10, true), 15);
        assert_eq!(other_wait(12, false), 10);
        assert_eq!([other_wait(1, false), other_wait(60, true)], [1, 60]);
    }
}
