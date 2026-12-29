//! Automations: a list of them, and one of them open.

mod inside;
mod list;
mod queue;

use std::time::Instant;

use gpui::{Context, Div, Entity, Focusable, Hsla, KeyDownEvent, Window, div, prelude::*, px};
use gpui::{ModifiersChangedEvent, Role, Toggled};

use super::dock::small_button;
use super::field::{self, Field};
use super::motion::out;
use super::parts::{Press, Pressed, press};
use super::stay::Stay;
use super::store::Change;
use super::theme::Colors;
use super::{Root, Tab, now_ms, words};
use crate::model::automation::{Automation, Key, Step};
use crate::platform::{NAME, Permission, permissions};
use crate::sessions::automations::Progress;

/// Longer names are cut when they are typed in.
const LONGEST_NAME: usize = 40;

pub struct Automations {
    rows: Stay<Automation>,
    /// The one that is open.
    open: Option<u64>,
    /// Whether it is about to be deleted.
    is_asked: bool,
    pub name: Entity<Field>,
    is_naming: bool,
    /// The click whose spot is shown, by its place in the queue.
    chosen: usize,
    /// The step that takes the next key that is pressed.
    listening: Option<usize>,
    held: queue::Held,
    /// The key that was just taken. While it is held, it comes again and again.
    taken: Option<String>,
    drag: Option<queue::Drag>,
    preview: inside::Preview,
}

impl Automations {
    pub fn new(c: Colors, window: &mut Window, cx: &mut Context<Root>) -> Automations {
        let name = cx.new(|cx| Field::new("Name", "Name", c, cx).low());
        cx.subscribe_in(&name, window, |root, _, event, window, cx| {
            // An automation takes the focus for a moment. Then the typing goes on.
            let is_away = *event == field::Event::Left && !window.is_window_active();
            if *event != field::Event::Changed && root.automations.is_naming && !is_away {
                root.end_naming(true, window, cx);
                if *event == field::Event::Enter {
                    root.focus_on("automation-name", 0, window, cx);
                }
            }
        })
        .detach();
        Automations {
            rows: Stay::default(),
            open: None,
            is_asked: false,
            name,
            is_naming: false,
            chosen: 0,
            listening: None,
            held: queue::Held::default(),
            taken: None,
            drag: None,
            preview: inside::Preview::default(),
        }
    }

    /// The id of the one that is open.
    pub fn open(&self) -> Option<u64> {
        self.open
    }
}

/// What stands below the timer.
fn status(automation: &Automation, progress: Option<&Progress>, now_ms: u64) -> String {
    if automation.on_since.is_none() {
        return "Off".to_owned();
    }
    if !automation.does_something() {
        return "Nothing to do".to_owned();
    }
    // One that was only just switched on runs at once.
    let next = progress.and_then(|progress| progress.next_ms);
    match next {
        None => "Running".to_owned(),
        Some(next) => {
            let left = next.saturating_sub(now_ms).div_ceil(1000);
            format!("Next in {}", words::clock(left * 1000))
        }
    }
}

/// As it is written on the page.
fn name_of(key: Key) -> String {
    match key {
        Key::Left => "←".to_owned(),
        Key::Right => "→".to_owned(),
        Key::Up => "↑".to_owned(),
        Key::Down => "↓".to_owned(),
        Key::LeftThenRight => "← then →".to_owned(),
        _ => {
            let name = String::from(key);
            let mut letters = name.chars();
            let first = letters.next().map(|first| first.to_ascii_uppercase());
            first.into_iter().chain(letters).collect()
        }
    }
}

/// All steps in one line, like `Key Space, wait 2 s, click`.
fn in_words(steps: &[Step]) -> String {
    let words = steps.iter().enumerate().map(|(i, step)| {
        let (first, rest) = match step {
            Step::Key(key) => ("Key", format!(" {}", name_of(*key))),
            Step::Click(_) => ("Click", String::new()),
            Step::Wait(seconds) => ("Wait", format!(" {seconds} s")),
        };
        match i {
            0 => first.to_owned() + &rest,
            _ => first.to_lowercase() + &rest,
        }
    });
    let words: Vec<_> = words.collect();
    match words.is_empty() {
        true => "No steps yet".to_owned(),
        false => words.join(", "),
    }
}

impl Root {
    fn all_automations(&self) -> &[Automation] {
        &self.store.settings().automations
    }

    fn opened(&self) -> Option<&Automation> {
        let id = self.automations.open?;
        self.all_automations().iter().find(|one| one.id == id)
    }

    fn progress_of(&self, id: u64) -> Option<&Progress> {
        let all = &self.store.state()?.automations;
        all.iter().find(|progress| progress.id == id)
    }

    /// Call it when the saved ones may be different.
    pub fn take_automations(&mut self) {
        let at_once = self.tab != Tab::Automation || self.automations.open.is_some();
        let all = self.all_automations().iter();
        let rows = all.map(|one| (one.id, one.clone())).collect();
        self.automations.rows.show(rows, Instant::now(), at_once);
        if self.opened().is_none() {
            self.automations.open = None;
        }
    }

    fn change_automation(
        &mut self,
        id: u64,
        change: impl FnOnce(&mut Automation),
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        let mut all = self.all_automations().to_vec();
        if let Some(one) = all.iter_mut().find(|one| one.id == id) {
            change(one);
        }
        if all != self.all_automations() {
            self.change(Change::Automations(all), window, cx);
        }
    }

    fn switch_automation(&mut self, id: u64, window: &mut Window, cx: &mut Context<Root>) {
        let switch = |one: &mut Automation| {
            one.on_since = match one.on_since {
                Some(_) => None,
                None => one.does_something().then(now_ms),
            };
        };
        self.change_automation(id, switch, window, cx);
    }

    fn open_automation(&mut self, id: u64, window: &mut Window, cx: &mut Context<Root>) {
        self.leave_automation(window, cx);
        self.automations.open = Some(id);
        let steps = self.opened().map_or(&[][..], |one| &one.steps);
        let first = steps.iter().position(|step| matches!(step, Step::Click(_)));
        self.automations.chosen = first.unwrap_or(0);
        self.scroll_of(Tab::Automation)
            .set_offset(Default::default());
        self.has_switched = true;
        cx.notify();
    }

    /// Back to the list.
    pub fn leave_automation(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        self.end_naming(true, window, cx);
        self.automations.is_asked = false;
        self.automations.listening = None;
        self.automations.drag = None;
        self.automations.open = None;
        cx.notify();
    }

    fn begin_naming(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let Some(name) = self.opened().map(|one| one.name.clone()) else {
            return;
        };
        self.automations.is_naming = true;
        self.automations.name.update(cx, |field, cx| {
            field.set(name, cx);
            field.mark_all(cx);
        });
        let focus = self.automations.name.focus_handle(cx);
        focus.focus(window, cx);
        cx.notify();
    }

    fn end_naming(&mut self, saves: bool, window: &mut Window, cx: &mut Context<Root>) {
        if !std::mem::take(&mut self.automations.is_naming) {
            return;
        }
        let name = self.automations.name.read(cx).text().trim();
        let name: String = name.chars().take(LONGEST_NAME).collect();
        if let Some(id) = self.automations.open
            && saves
            && !name.is_empty()
        {
            self.change_automation(id, |one| one.name = name, window, cx);
        }
        cx.notify();
    }

    /// Closes what is on top here. False if nothing was open.
    pub fn escape_automation(&mut self, window: &mut Window, cx: &mut Context<Root>) -> bool {
        if self.tab != Tab::Automation || self.automations.open.is_none() {
            return false;
        }
        if self.automations.is_naming {
            self.end_naming(false, window, cx);
            self.focus_on("automation-name", 0, window, cx);
        } else if self.automations.is_asked {
            self.automations.is_asked = false;
            self.focus_on("delete-automation", 0, window, cx);
        } else {
            self.close_automation(window, cx);
        }
        cx.notify();
        true
    }

    fn close_automation(&mut self, window: &mut Window, cx: &mut Context<Root>) {
        let id = self.automations.open;
        self.leave_automation(window, cx);
        self.has_switched = true;
        if let Some(id) = id {
            self.focus_on("open-automation", id, window, cx);
        }
    }

    /// Before anybody else hears it: while a step waits for its key, every key is
    /// for that.
    pub fn hear_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Root>) {
        let pressed = &event.keystroke.key;
        let Some(at) = self.automations.listening else {
            // Or it would press the button that has the focus.
            if event.is_held && self.automations.taken.as_ref() == Some(pressed) {
                cx.stop_propagation();
            } else {
                self.automations.taken = None;
            }
            return;
        };
        cx.stop_propagation();
        if event.is_held {
            return;
        }
        self.automations.held.spoil();
        self.automations.taken = Some(pressed.clone());
        if event.keystroke.key == "escape" {
            self.automations.listening = None;
            cx.notify();
        } else if let Some(key) = queue::key_of(&event.keystroke) {
            self.set_key(at, key, window, cx);
        }
    }

    pub fn hear_modifiers(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) {
        let Some(at) = self.automations.listening else {
            return;
        };
        let now = event.modifiers;
        let is_other = now.alt || now.platform || now.function;
        if let Some(key) = self.automations.held.now(now.shift, now.control, is_other) {
            self.set_key(at, key, window, cx);
        }
    }

    fn set_key(&mut self, at: usize, key: Key, window: &mut Window, cx: &mut Context<Root>) {
        self.automations.listening = None;
        self.set_step(at, Step::Key(key), window, cx);
        cx.notify();
    }

    /// Whether something here changes every second.
    pub fn automation_has_time(&self) -> bool {
        let is_any_on = self
            .all_automations()
            .iter()
            .any(|one| one.on_since.is_some());
        self.tab == Tab::Automation && (is_any_on || self.wants_preview())
    }

    /// What to do about a permission that is missing. None if the person gave it.
    pub(super) fn ask_row(
        &self,
        permission: Permission,
        c: &Colors,
        cx: &mut Context<Root>,
    ) -> Option<Div> {
        let state = self.store.state()?;
        if !state.missing.contains(&permission) {
            return None;
        }
        let c = *c;
        let line = |text: String| {
            let text = div().flex_1().min_w_0().text_color(c.mute).child(text);
            div().flex().items_center().gap(px(10.)).child(text)
        };
        // Then there is nothing to allow.
        if let Some(reason) = permissions::why_not(permission) {
            return Some(line(reason.to_owned()));
        }
        let (id, text) = match permission {
            Permission::Input => (
                "allow-input",
                format!("{NAME} doesn't let Tandem Launcher press keys yet."),
            ),
            Permission::Pictures => (
                "allow-pictures",
                format!("{NAME} doesn't let Tandem Launcher see Roblox windows yet."),
            ),
            Permission::Flags => (
                "allow-flags",
                format!("{NAME} doesn't let Tandem Launcher change Roblox's graphics yet."),
            ),
        };
        let ask = cx.listener(move |root, _: &Pressed, _, _| root.backend.ask_for(permission));
        Some(line(text).child(small_button(id, &c, "Allow").on_press(ask)))
    }

    pub fn draw_automation(&mut self, window: &mut Window, cx: &mut Context<Root>) -> Div {
        let allow = self.ask_row(Permission::Input, &self.look.page, cx);
        let page = match self.opened().cloned() {
            Some(automation) => self.draw_inside(&automation, window, cx),
            None => self.draw_automations(window, cx),
        };
        match allow {
            Some(allow) => div().child(allow.mb(px(14.))).child(page),
            None => page,
        }
    }

    /// Switches it on and off. It can't be switched on if it has nothing to do.
    fn switch_of(&mut self, automation: &Automation, c: &Colors, cx: &mut Context<Root>) -> Press {
        const KNOB: f32 = 14.;
        let id = automation.id;
        let is_on = automation.on_since.is_some();
        let is_off = !is_on && !automation.does_something();
        let there = self
            .motion
            .to(("automation-switch", id), f32::from(is_on), out(160));
        let color = |on: Hsla, off: Hsla| if is_on { on } else { off };
        press(("switch-automation", id), c)
            .round(10.)
            .off(is_off)
            .role(Role::Switch)
            .aria_label(format!("Run {}", automation.name))
            .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
            .w(px(34.))
            .h(px(20.))
            .px(px(3.))
            .rounded_full()
            .bg(color(c.act, c.sel))
            .shadow(if is_on { c.rim_on() } else { c.rim() })
            .when(is_off, |switch| switch.opacity(0.5))
            .on_press(cx.listener(move |root, _, window, cx| {
                root.switch_automation(id, window, cx);
            }))
            .child(
                div()
                    .flex_none()
                    .ml(px(KNOB * there))
                    .size(px(KNOB))
                    .rounded_full()
                    .bg(color(c.fg, c.mute)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::automation::Spot;

    #[test]
    fn steps_in_words() {
        let steps = [
            Step::Key(Key::LeftThenRight),
            Step::Wait(2),
            Step::Click(Some(Spot { x: 1, y: 2 })),
        ];
        assert_eq!(in_words(&steps), "Key ← then →, wait 2 s, click");
        assert_eq!(in_words(&steps[2..]), "Click");
        assert_eq!(in_words(&[]), "No steps yet");
        let names = [Key::Letter('e'), Key::Digit('5'), Key::F(5), Key::Space].map(name_of);
        assert_eq!(names, ["E", "5", "F5", "Space"]);
    }

    #[test]
    fn the_status_says_when_it_runs_next() {
        let mut automation = Automation {
            id: 1,
            steps: vec![Step::Key(Key::Space)],
            users: vec![1],
            ..Automation::default()
        };
        let progress = |next_ms| Progress {
            id: 1,
            next_ms,
            is_running: next_ms.is_none(),
            failed: Vec::new(),
        };
        let now = 1_000_000;
        assert_eq!(status(&automation, None, now), "Off");
        automation.on_since = Some(1);
        assert_eq!(status(&automation, None, now), "Running");
        assert_eq!(status(&automation, Some(&progress(None)), now), "Running");
        let next = progress(Some(now + 251_200));
        assert_eq!(status(&automation, Some(&next), now), "Next in 4:12");
        let past = progress(Some(now - 5));
        assert_eq!(status(&automation, Some(&past), now), "Next in 0:00");
        automation.steps = vec![Step::Click(None), Step::Wait(5)];
        assert_eq!(status(&automation, Some(&next), now), "Nothing to do");
    }
}
