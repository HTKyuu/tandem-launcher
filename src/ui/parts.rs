//! The parts everything is built of: buttons, choices, sliders, scrolling.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Div, ElementId, FocusHandle, FontWeight, Hsla,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Role,
    ScrollHandle, SharedString, Stateful, StyleRefinement, Window, div, point, prelude::*, px,
};

use super::draw::{Bar, Glide, Shrink, Spot, mark};
use super::theme::Colors;

pub const MEDIUM: FontWeight = FontWeight::MEDIUM;
pub const BOLD: FontWeight = FontWeight::SEMIBOLD;

/// How a button was pressed.
pub struct Pressed {
    /// Where the button is.
    pub at: Bounds<Pixels>,
    pub with_keys: bool,
    /// The second press of a double-click has 2.
    pub count: usize,
}

type OnPress = Rc<dyn Fn(&Pressed, &mut Window, &mut App)>;

/// A button. It gets a little smaller while it is pressed and has a frame when
/// the keyboard is on it.
#[derive(IntoElement)]
pub struct Press {
    id: ElementId,
    inner: Stateful<Div>,
    focus: Option<FocusHandle>,
    ring: Hsla,
    halo: Hsla,
    radius: f32,
    /// The frame is inside, for what is cut off at the edge.
    is_ring_inside: bool,
    has_ring: bool,
    shrinks: bool,
    is_off: bool,
    in_tab_order: bool,
    role: Role,
    on_press: Option<OnPress>,
}

pub fn press(id: impl Into<ElementId>, colors: &Colors) -> Press {
    let id = id.into();
    Press {
        inner: div().id(id.clone()).flex().flex_none().items_center(),
        id,
        focus: None,
        ring: colors.fg,
        halo: colors.halo,
        radius: 8.,
        is_ring_inside: false,
        has_ring: true,
        shrinks: true,
        is_off: false,
        in_tab_order: true,
        role: Role::Button,
        on_press: None,
    }
}

impl Press {
    pub fn on_press(mut self, act: impl Fn(&Pressed, &mut Window, &mut App) + 'static) -> Self {
        self.on_press = Some(Rc::new(act));
        self
    }

    /// The corners.
    pub fn round(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    pub fn ring_inside(mut self) -> Self {
        self.is_ring_inside = true;
        self
    }

    pub fn no_ring(mut self) -> Self {
        self.has_ring = false;
        self
    }

    /// It keeps its size when it is pressed.
    pub fn stays(mut self) -> Self {
        self.shrinks = false;
        self
    }

    /// It can't be used now. The keyboard still finds it, so that its focus
    /// doesn't jump away from a button that is only off for a moment.
    pub fn off(mut self, is_off: bool) -> Self {
        self.is_off = is_off;
        self
    }

    /// Tab doesn't stop at it.
    pub fn skipped(mut self, is_skipped: bool) -> Self {
        self.in_tab_order = !is_skipped;
        self
    }

    /// What it is for screen readers.
    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    pub fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }
}

impl Styled for Press {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}

impl ParentElement for Press {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(elements);
    }
}

impl InteractiveElement for Press {
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.inner.interactivity()
    }
}

impl StatefulInteractiveElement for Press {}

impl RenderOnce for Press {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = self.focus.unwrap_or_else(|| {
            let key = ElementId::NamedChild(self.id.clone().into(), "focus".into());
            let handle = window.use_keyed_state(key, cx, |_, cx| cx.focus_handle());
            handle.read(cx).clone()
        });
        let focus = focus.tab_stop(self.in_tab_order);
        let has_ring =
            self.has_ring && focus.is_focused(window) && window.last_input_was_keyboard();
        let spot = Spot::default();
        let mut inner = self.inner.relative().track_focus(&focus).role(self.role);
        if !self.is_off {
            inner = inner.cursor_pointer();
            if let Some(act) = self.on_press {
                let spot = spot.clone();
                inner = inner.on_click(move |event: &ClickEvent, window, cx| {
                    if !event.standard_click() {
                        return;
                    }
                    let pressed = Pressed {
                        at: spot.get(),
                        with_keys: event.is_keyboard(),
                        count: event.click_count(),
                    };
                    act(&pressed, window, cx);
                });
            }
        } else {
            inner = inner.cursor_default();
        }
        if has_ring {
            inner = inner.child(ring(self.ring, self.halo, self.radius, self.is_ring_inside));
        }
        Shrink {
            id: ElementId::NamedChild(self.id.into(), "press".into()),
            child: inner.into_any_element(),
            is_on: self.shrinks && !self.is_off,
            spot,
        }
    }
}

/// The frame of what the keyboard is on.
fn ring(color: Hsla, halo: Hsla, radius: f32, is_inside: bool) -> impl IntoElement {
    let out = if is_inside { 0. } else { 4. };
    div()
        .absolute()
        .top(px(-out))
        .left(px(-out))
        .right(px(-out))
        .bottom(px(-out))
        .rounded(px(radius + out))
        .border_2()
        .border_color(color)
        .when(halo.a > 0., |ring| {
            ring.shadow(vec![gpui::BoxShadow {
                color: halo,
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(1.),
                inset: false,
            }])
        })
}

/// Text that is cut off with dots where it ends.
pub fn name(text: impl Into<SharedString>) -> Div {
    div().min_w_0().truncate().child(text.into())
}

/// Digits that are all as wide as each other, so that nothing jumps.
pub fn digits(element: Div) -> Div {
    element.font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
        "tnum".to_owned(),
        1,
    )])))
}

/// The button with a frame around it.
pub fn plain_button(id: impl Into<ElementId>, c: &Colors, text: impl Into<SharedString>) -> Press {
    let hover = c.hover;
    press(id, c)
        .round(10.)
        .h(px(38.))
        .px(px(16.))
        .justify_center()
        .rounded(px(10.))
        .border_1()
        .border_color(c.edge)
        .font_weight(MEDIUM)
        .whitespace_nowrap()
        .hover(move |style| style.bg(hover))
        .child(text.into())
}

/// The button that is only quiet text.
pub fn quiet_button(id: impl Into<ElementId>, c: &Colors, text: impl Into<SharedString>) -> Press {
    let (hover, fg) = (c.hover, c.fg);
    press(id, c)
        .min_h(px(30.))
        .px(px(8.))
        .rounded(px(8.))
        .text_color(c.mute)
        .whitespace_nowrap()
        .hover(move |style| style.bg(hover).text_color(fg))
        .child(text.into())
}

/// A small square one with an icon, like the one with three dots.
pub fn icon_button(
    id: impl Into<ElementId>,
    c: &Colors,
    label: impl Into<SharedString>,
    icon: super::icons::Icon,
) -> Press {
    let (hover, fg) = (c.hover, c.fg);
    press(id, c)
        .round(7.)
        .size(px(28.))
        .justify_center()
        .rounded(px(7.))
        .text_color(c.mute)
        .hover(move |style| style.bg(hover).text_color(fg))
        .aria_label(label)
        .child(super::icons::icon(icon))
}

/// One of a few, as buttons next to each other with one light below them that
/// glides to the chosen one. The arrow keys choose too.
type OnChoose = Rc<dyn Fn(&usize, &mut Window, &mut App)>;
pub type OnSlide = Rc<dyn Fn(&Slide, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Choice {
    id: &'static str,
    label: SharedString,
    texts: Vec<SharedString>,
    chosen: usize,
    colors: Colors,
    choose: OnChoose,
}

pub fn choice<T: Into<SharedString>>(
    id: &'static str,
    label: impl Into<SharedString>,
    colors: &Colors,
    texts: impl IntoIterator<Item = T>,
    chosen: usize,
    choose: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Choice {
    Choice {
        id,
        label: label.into(),
        texts: texts.into_iter().map(Into::into).collect(),
        chosen,
        colors: *colors,
        choose: Rc::new(choose),
    }
}

impl RenderOnce for Choice {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = self.colors;
        let count = self.texts.len();
        let focus = window.use_keyed_state(ElementId::Name(self.id.into()), cx, |_, cx| {
            (0..count).map(|_| cx.focus_handle()).collect::<Vec<_>>()
        });
        let focus = focus.read(cx).clone();
        let spots = super::draw::Spots::default();
        let (keys, chosen) = (focus.clone(), self.chosen);
        let choose = self.choose.clone();
        let buttons: Vec<_> = self
            .texts
            .into_iter()
            .enumerate()
            .map(|(i, text)| {
                let choose = self.choose.clone();
                press((self.id, i), &c)
                    .round(7.)
                    .focus(&focus[i])
                    .skipped(i != chosen)
                    .min_h(px(28.))
                    .px(px(11.))
                    .rounded(px(7.))
                    .font_weight(MEDIUM)
                    .whitespace_nowrap()
                    .text_color(if i == chosen { c.fg } else { c.mute })
                    .role(Role::RadioButton)
                    .aria_selected(i == chosen)
                    .aria_label(text.clone())
                    .on_press(move |_, window, cx| choose(&i, window, cx))
                    .child(mark(&spots, i))
                    .child(text)
            })
            .collect();
        div()
            .id(self.id)
            .role(Role::RadioGroup)
            .aria_label(self.label)
            .relative()
            .flex_none()
            .flex()
            .p(px(3.))
            .rounded(px(9.))
            .bg(c.soft)
            .shadow(c.rim())
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let step = match event.keystroke.key.as_str() {
                    "right" | "down" => 1,
                    "left" | "up" => count - 1,
                    _ => return,
                };
                cx.stop_propagation();
                let now = keys.iter().position(|focus| focus.is_focused(window));
                let next = (now.unwrap_or(chosen) + step) % count;
                choose(&next, window, cx);
                keys[next].focus(window, cx);
            })
            .child(Glide {
                id: ElementId::Name(format!("{}-light", self.id).into()),
                spots,
                chosen,
                color: c.sel,
                radius: 7.,
                shadow: c.rim_on(),
                moves: !window.last_input_was_keyboard() && !cx.reduce_motion(),
            })
            .children(buttons)
    }
}

/// Every switch is two buttons.
pub fn on_off(
    id: &'static str,
    label: impl Into<SharedString>,
    colors: &Colors,
    is_on: bool,
    choose: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Choice {
    let at = if is_on { 0 } else { 1 };
    choice(
        id,
        label,
        colors,
        ["On", "Off"],
        at,
        move |at, window, cx| {
            choose(&(*at == 0), window, cx);
        },
    )
}

/// What a slider goes over.
#[derive(Clone, Copy)]
pub struct Scale {
    pub least: i32,
    pub most: i32,
    pub step: i32,
    /// What the Page keys go.
    pub page: i32,
}

impl Scale {
    fn nearest(&self, value: f32) -> i32 {
        let steps = ((value - self.least as f32) / self.step as f32).round() as i32;
        (self.least + steps * self.step).clamp(self.least, self.most)
    }

    fn share(&self, value: i32) -> f32 {
        (value - self.least) as f32 / (self.most - self.least) as f32
    }
}

pub enum Slide {
    /// Every value on the way.
    To(i32),
    /// The mouse button or the key is let go.
    Done,
}

/// Only shows the value it is given.
#[derive(IntoElement)]
pub struct Slider {
    pub id: &'static str,
    pub label: SharedString,
    pub colors: Colors,
    pub value: i32,
    pub text: SharedString,
    pub scale: Scale,
    pub slide: OnSlide,
}

const CONTROL: f32 = 168.;
const KNOB: f32 = 16.;

/// Letters typed in a list go to the entry that starts with them.
#[derive(Default)]
pub struct Typed {
    text: String,
    last: Option<Instant>,
}

impl Typed {
    /// What belongs together is typed this fast.
    const PAUSE: Duration = Duration::from_millis(600);

    pub fn find(
        &mut self,
        event: &KeyDownEvent,
        names: &[String],
        lit: Option<usize>,
    ) -> Option<usize> {
        let key = &event.keystroke;
        if key.modifiers.control || key.modifiers.alt || key.modifiers.platform {
            return None;
        }
        let letter = key.key_char.as_ref()?.to_lowercase();
        if self.last.is_none_or(|last| last.elapsed() > Self::PAUSE) {
            self.text.clear();
        }
        self.last = Some(Instant::now());
        self.text.push_str(&letter);
        self.look(names, lit)
    }

    /// One letter, also again and again, goes from one to the next.
    fn look(&self, names: &[String], lit: Option<usize>) -> Option<usize> {
        let first = self.text.chars().next()?;
        let is_one = self.text.chars().all(|letter| letter == first);
        let (text, start) = match is_one {
            true => (first.to_string(), lit.map_or(0, |lit| lit + 1)),
            false => (self.text.clone(), lit.unwrap_or(0)),
        };
        let mut places = (0..names.len()).map(|i| (start + i) % names.len());
        places.find(|at| names[*at].to_lowercase().starts_with(&text))
    }
}

#[derive(Default)]
struct Sliding {
    is_held: bool,
    by_key: bool,
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (c, scale, value) = (self.colors, self.scale, self.value);
        let key = ElementId::Name(self.id.into());
        let (focus, state) = {
            let both = window.use_keyed_state(key, cx, |_, cx| {
                (
                    cx.focus_handle().tab_stop(true),
                    cx.new(|_| Sliding::default()),
                )
            });
            both.read(cx).clone()
        };
        let is_focused = focus.is_focused(window);
        let has_ring = is_focused && window.last_input_was_keyboard();
        // The focus went elsewhere before the key was let go.
        if state.read(cx).by_key && !is_focused {
            state.update(cx, |state, _| state.by_key = false);
            let slide = self.slide.clone();
            window.defer(cx, move |window, cx| slide(&Slide::Done, window, cx));
        }
        // The knob stays inside at both ends.
        let at = scale.share(value) * (CONTROL - KNOB);
        let spot = Spot::default();
        let to = {
            let (spot, slide) = (spot.clone(), self.slide.clone());
            move |x: Pixels, window: &mut Window, cx: &mut App| {
                let share = (x - spot.get().left() - px(KNOB / 2.)) / px(CONTROL - KNOB);
                let all = (scale.most - scale.least) as f32;
                let now = scale.nearest(scale.least as f32 + share.clamp(0., 1.) * all);
                if now != value {
                    slide(&Slide::To(now), window, cx);
                }
            }
        };
        let (down, held, handle) = (to.clone(), state.clone(), focus.clone());
        let control = div()
            .id(self.id)
            .relative()
            .w(px(CONTROL))
            .h(px(28.))
            .cursor_pointer()
            .track_focus(&focus)
            .role(Role::Slider)
            .aria_label(self.label)
            .aria_numeric_value(f64::from(value))
            .on_mouse_down(
                MouseButton::Left,
                move |event: &MouseDownEvent, window, cx| {
                    held.update(cx, |state, _| state.is_held = true);
                    handle.focus(window, cx);
                    down(event.position.x, window, cx);
                },
            )
            .on_key_down({
                let (slide, state) = (self.slide.clone(), state.clone());
                move |event: &KeyDownEvent, window, cx| {
                    let to = match event.keystroke.key.as_str() {
                        "right" | "up" => value + scale.step,
                        "left" | "down" => value - scale.step,
                        "pageup" => value + scale.page,
                        "pagedown" => value - scale.page,
                        "home" => scale.least,
                        "end" => scale.most,
                        _ => return,
                    };
                    cx.stop_propagation();
                    state.update(cx, |state, _| state.by_key = true);
                    let to = to.clamp(scale.least, scale.most);
                    if to != value {
                        slide(&Slide::To(to), window, cx);
                    }
                }
            })
            .on_key_up({
                let (slide, state) = (self.slide.clone(), state.clone());
                move |_, window, cx| {
                    let ended = state.update(cx, |state, _| std::mem::take(&mut state.by_key));
                    if ended {
                        slide(&Slide::Done, window, cx);
                    }
                }
            })
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left_0()
                    .w_full()
                    .h(px(4.))
                    .rounded(px(2.))
                    .bg(c.edge)
                    .shadow(c.thin_glow())
                    .child(
                        div()
                            .h_full()
                            .w(px(at + KNOB / 2.))
                            .rounded(px(2.))
                            .bg(c.mute),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(6.))
                    .left(px(at))
                    .size(px(KNOB))
                    .rounded_full()
                    .bg(c.fg)
                    .shadow(c.thin_glow())
                    .when(has_ring, |knob| {
                        knob.child(ring(c.fg, c.halo, KNOB / 2., false))
                    }),
            )
            .child(follow(spot, state, to, self.slide));
        div()
            .flex()
            .flex_none()
            .items_center()
            .child(control)
            .child(
                digits(div())
                    .w(px(54.))
                    .text_right()
                    .whitespace_nowrap()
                    .child(self.text),
            )
    }
}

/// While the knob is held it follows the pointer everywhere.
fn follow(
    spot: Spot,
    state: gpui::Entity<Sliding>,
    to: impl Fn(Pixels, &mut Window, &mut App) + 'static,
    slide: OnSlide,
) -> impl IntoElement {
    gpui::canvas(
        move |bounds, _, _| spot.set(bounds),
        move |_, (), window, _| {
            let (held, ended) = (state.clone(), slide.clone());
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != gpui::DispatchPhase::Capture || !held.read(cx).is_held {
                    return;
                }
                if event.pressed_button == Some(MouseButton::Left) {
                    return to(event.position.x, window, cx);
                }
                // It was let go where nobody noticed.
                held.update(cx, |state, _| state.is_held = false);
                ended(&Slide::Done, window, cx);
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture && state.read(cx).is_held {
                    state.update(cx, |state, _| state.is_held = false);
                    slide(&Slide::Done, window, cx);
                }
            });
        },
    )
    .absolute()
    .size_full()
    .top_0()
    .left_0()
}

/// What can be scrolled, with its scrollbar at the right edge. Its padding has
/// to leave 10 pixels for that.
pub fn scroll(
    id: &'static str,
    handle: &ScrollHandle,
    c: &Colors,
    moves: bool,
    content: Div,
) -> Div {
    let view = content
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .track_scroll(handle);
    bar(id, handle, c, moves, view)
}

/// The same around something that scrolls itself.
pub fn bar(
    id: &'static str,
    handle: impl Into<super::draw::Scroller>,
    c: &Colors,
    moves: bool,
    view: impl IntoElement,
) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .min_h_0()
        .child(view)
        .child(Bar {
            id: ElementId::Name(format!("{id}-bar").into()),
            scroll: handle.into(),
            color: c.edge,
            under_pointer: super::theme::mix(c.edge.into(), 0.5, c.mute.into()).into(),
            moves,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_stops_at_its_steps_and_its_ends() {
        let scale = Scale {
            least: 100,
            most: 550,
            step: 50,
            page: 100,
        };
        assert_eq!(scale.nearest(120.), 100);
        assert_eq!(scale.nearest(130.), 150);
        assert_eq!(scale.nearest(9000.), 550);
        assert_eq!(scale.nearest(-5.), 100);
        assert_eq!(scale.share(550), 1.);
    }

    #[test]
    fn letters_go_to_the_entry_that_starts_with_them() {
        let names = ["Details", "Hide window", "Rejoin server", "Restart"].map(String::from);
        let typed = |text: &str, lit| {
            let typed = Typed {
                text: text.into(),
                last: None,
            };
            typed.look(&names, lit)
        };
        assert_eq!(typed("h", None), Some(1));
        // The same letter again goes on, and around the end.
        assert_eq!([typed("r", None), typed("rr", Some(2))], [Some(2), Some(3)]);
        assert_eq!(typed("r", Some(3)), Some(2));
        // A word stays where it is as long as it fits.
        assert_eq!(
            [typed("re", Some(2)), typed("res", Some(2))],
            [Some(2), Some(3)]
        );
        assert_eq!([typed("x", Some(1)), typed("", None)], [None, None]);
    }
}
