//! Elements that change how others are drawn: smaller, thinner, elsewhere. The
//! others keep their place meanwhile.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Bounds, BoxShadow, CursorStyle, DispatchPhase, Element, ElementId,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId,
    ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollDelta, ScrollEvent, ScrollHandle, Style, Window, fill, point, prelude::*, px, relative,
    size,
};

use super::motion::Curve;

type Place = std::panic::Location<'static>;

/// Everything about an element that can move without its neighbors noticing.
pub struct Moved {
    child: AnyElement,
    opacity: f32,
    scale: f32,
    /// Where it gets smaller to, as shares of its size.
    origin: (f32, f32),
    by: Point<Pixels>,
    glow: Option<Option<Hsla>>,
    is_inert: bool,
}

pub fn moved(child: impl IntoElement) -> Moved {
    Moved {
        child: child.into_any_element(),
        opacity: 1.,
        scale: 1.,
        origin: (0.5, 0.5),
        by: Point::default(),
        glow: None,
        is_inert: false,
    }
}

impl Moved {
    pub fn opacity(self, opacity: f32) -> Moved {
        Moved { opacity, ..self }
    }

    pub fn scale(self, scale: f32) -> Moved {
        Moved { scale, ..self }
    }

    pub fn origin(self, x: f32, y: f32) -> Moved {
        Moved {
            origin: (x, y),
            ..self
        }
    }

    pub fn by(self, x: f32, y: f32) -> Moved {
        Moved {
            by: point(px(x), px(y)),
            ..self
        }
    }

    /// It can be seen, but not used: on its way out, or below something else.
    pub fn inert(self, is_inert: bool) -> Moved {
        Moved { is_inert, ..self }
    }

    /// What its text glows in, or that it doesn't.
    pub fn glow(self, glow: Option<Hsla>) -> Moved {
        Moved {
            glow: Some(glow),
            ..self
        }
    }
}

impl Element for Moved {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Place> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let child = &mut self.child;
        match self.is_inert {
            true => window.without_mouse(|window| child.prepaint(window, cx)),
            false => child.prepaint(window, cx),
        };
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.opacity <= 0. {
            return;
        }
        let at = bounds.origin
            + point(
                bounds.size.width * self.origin.0,
                bounds.size.height * self.origin.1,
            );
        let (scale, by, child) = (self.scale, self.by, &mut self.child);
        let mut draw = |window: &mut Window| {
            window.with_drawn(scale, at, by, |window| child.paint(window, cx));
        };
        let (opacity, is_inert) = (self.opacity, self.is_inert);
        let thin = |window: &mut Window| {
            window.with_opacity(opacity, |window| match is_inert {
                true => window.without_tab_stops(draw),
                false => draw(window),
            });
        };
        match self.glow {
            Some(glow) => window.with_glow(glow, thin),
            None => thin(window),
        }
    }
}

/// Where something is on the page, once it is drawn.
pub type Spot = Rc<Cell<Bounds<Pixels>>>;

/// Gets a little smaller while the mouse presses it.
pub struct Shrink {
    pub id: ElementId,
    pub child: AnyElement,
    pub is_on: bool,
    pub spot: Spot,
}

#[derive(Clone, Copy)]
struct Pressed {
    is_down: bool,
    from: f32,
    since: Instant,
}

const SMALL: f32 = 0.97;
const PRESS_MS: f32 = 160.;

impl Pressed {
    fn scale(&self) -> f32 {
        let to = if self.is_down { SMALL } else { 1. };
        let time = self.since.elapsed().as_secs_f32() * 1000. / PRESS_MS;
        self.from + (to - self.from) * Curve::Out.at(time)
    }

    fn change(&mut self, is_down: bool) {
        self.from = self.scale();
        self.since = Instant::now();
        self.is_down = is_down;
    }
}

impl Element for Shrink {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Place> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.spot.set(bounds);
        self.child.prepaint(window, cx);
        // After the child, which may keep the mouse from everything below it.
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let state = window.with_element_state(id, |state: Option<Rc<Cell<Option<Pressed>>>>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        });
        let mut scale = 1.;
        if let Some(pressed) = state.get() {
            scale = pressed.scale();
            let is_over = pressed.since.elapsed().as_secs_f32() * 1000. > PRESS_MS;
            if !is_over {
                window.request_animation_frame();
            } else if !pressed.is_down {
                state.set(None);
            }
        }
        window.with_drawn(scale, bounds.center(), Point::default(), |window| {
            self.child.paint(window, cx);
        });
        if self.is_on {
            let (hitbox, state) = (hitbox.clone(), state.clone());
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
                let is_it = event.button == MouseButton::Left && hitbox.is_hovered(window);
                if phase == DispatchPhase::Capture && is_it {
                    let mut pressed = state.get().unwrap_or(Pressed {
                        is_down: false,
                        from: 1.,
                        since: Instant::now(),
                    });
                    pressed.change(true);
                    state.set(Some(pressed));
                    window.refresh();
                }
            });
        }
        window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
            if phase != DispatchPhase::Capture {
                return;
            }
            if let Some(mut pressed) = state.get().filter(|pressed| pressed.is_down) {
                pressed.change(false);
                state.set(Some(pressed));
                window.refresh();
            }
        });
    }
}

/// Where the buttons of a group are, from left to right.
pub type Spots = Rc<RefCell<Vec<Bounds<Pixels>>>>;

/// One light for a whole group that glides to the chosen one. It goes below the
/// buttons, so it has to be the first child. The chosen one fills its place in
/// `spots` with `mark`.
pub struct Glide {
    pub id: ElementId,
    pub spots: Spots,
    pub chosen: usize,
    pub color: Hsla,
    pub radius: f32,
    pub shadow: Vec<BoxShadow>,
    /// Whether it may move at all.
    pub moves: bool,
}

#[derive(Clone)]
struct Glider {
    chosen: usize,
    from: Bounds<Pixels>,
    now: Bounds<Pixels>,
    since: Option<Instant>,
}

const GLIDE_MS: f32 = 200.;

/// Notes where the element is it is put into.
pub fn mark(spots: &Spots, at: usize) -> impl IntoElement {
    let spots = spots.clone();
    gpui::canvas(
        move |bounds, _, _| {
            let mut spots = spots.borrow_mut();
            if spots.len() <= at {
                spots.resize(at + 1, Bounds::default());
            }
            spots[at] = bounds;
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
    .top_0()
    .left_0()
}

impl Element for Glide {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Place> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(everywhere(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        let Some(mut to) = self.spots.borrow().get(self.chosen).copied() else {
            return;
        };
        // The page may scroll meanwhile.
        to.origin -= bounds.origin;
        let Some(id) = id else { return };
        let now = window.with_element_state(id, |state: Option<Glider>, window| {
            let mut glider = state.unwrap_or(Glider {
                chosen: self.chosen,
                from: to,
                now: to,
                since: None,
            });
            if glider.chosen != self.chosen {
                glider.chosen = self.chosen;
                glider.from = glider.now;
                glider.since = self.moves.then(Instant::now);
            }
            let time = glider
                .since
                .map_or(1., |since| since.elapsed().as_secs_f32() * 1000. / GLIDE_MS);
            if time >= 1. {
                glider.since = None;
                glider.now = to;
            } else {
                let done = Curve::Out.at(time);
                glider.now = between(glider.from, to, done);
                window.request_animation_frame();
            }
            (glider.now, glider)
        });
        let now = Bounds {
            origin: now.origin + bounds.origin,
            size: now.size,
        };
        let corners = gpui::Corners::all(px(self.radius));
        window.paint_drop_shadows(now, corners, &self.shadow);
        window.paint_quad(fill(now, self.color).corner_radii(corners));
        window.paint_inset_shadows(now, corners, &self.shadow);
    }
}

fn between(from: Bounds<Pixels>, to: Bounds<Pixels>, done: f32) -> Bounds<Pixels> {
    let part = |a: Pixels, b: Pixels| a + (b - a) * done;
    Bounds {
        origin: point(
            part(from.origin.x, to.origin.x),
            part(from.origin.y, to.origin.y),
        ),
        size: size(
            part(from.size.width, to.size.width),
            part(from.size.height, to.size.height),
        ),
    }
}

/// As big as what it is in, without taking a place in it.
pub fn everywhere() -> Style {
    let mut style = Style {
        position: gpui::Position::Absolute,
        ..Style::default()
    };
    style.inset = gpui::Edges::all(px(0.).into());
    style.size = size(relative(1.).into(), relative(1.).into());
    style
}

/// Something that scrolls: a page, or a long list that only draws what is seen.
#[derive(Clone)]
pub enum Scroller {
    Page(ScrollHandle),
    List(ListState),
}

impl From<&ScrollHandle> for Scroller {
    fn from(handle: &ScrollHandle) -> Scroller {
        Scroller::Page(handle.clone())
    }
}

impl From<&ListState> for Scroller {
    fn from(list: &ListState) -> Scroller {
        Scroller::List(list.clone())
    }
}

impl Scroller {
    /// 0 at the top, and less further down.
    fn at(&self) -> Pixels {
        match self {
            Scroller::Page(page) => page.offset().y,
            Scroller::List(list) => list.scroll_px_offset_for_scrollbar().y,
        }
    }

    /// So far it can go down.
    fn most(&self) -> Pixels {
        match self {
            Scroller::Page(page) => page.max_offset().y,
            Scroller::List(list) => list.max_offset_for_scrollbar().y,
        }
    }

    fn go(&self, y: Pixels) {
        let y = y.clamp(-self.most(), px(0.));
        match self {
            Scroller::Page(page) => page.set_offset(point(page.offset().x, y)),
            Scroller::List(list) => list.set_offset_from_scrollbar(point(px(0.), y)),
        }
    }
}

/// The scrollbar of `scroll`: a thin line without a track, at the right edge of
/// what it is in. It also makes the wheel go smoothly.
pub struct Bar {
    pub id: ElementId,
    pub scroll: Scroller,
    pub color: Hsla,
    pub under_pointer: Hsla,
    pub moves: bool,
}

const WIDE: Pixels = px(10.);
const THUMB: Pixels = px(4.);
const SMALLEST: Pixels = px(32.);
/// One notch of the wheel, and how long the page takes for it.
const NOTCH: f32 = 100.;
const WHEEL_MS: f32 = 160.;

#[derive(Default)]
struct Scrolling {
    /// From where to where, and since when.
    way: Option<(Pixels, Pixels, Instant)>,
    /// The pointer holds the thumb so far below its top.
    held: Option<Pixels>,
}

/// The thumb, for a page that is `whole` high and seen through `seen`.
fn thumb(seen: Bounds<Pixels>, most: Pixels, offset: Pixels) -> Option<Bounds<Pixels>> {
    if most < px(1.) {
        return None;
    }
    let high = seen.size.height;
    let long = (high * (high / (high + most))).max(SMALLEST).min(high);
    let down = (high - long) * (-offset / most).clamp(0., 1.);
    let left = seen.right() - WIDE;
    Some(Bounds::new(
        point(left, seen.top() + down),
        size(WIDE, long),
    ))
}

impl Element for Bar {
    type RequestLayoutState = ();
    type PrepaintState = (Hitbox, Option<(Bounds<Pixels>, Hitbox)>);

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Place> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(everywhere(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        let all = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let thumb = thumb(bounds, self.scroll.most(), self.scroll.at()).map(|thumb| {
            let hitbox = window.insert_hitbox(thumb, HitboxBehavior::BlockMouseExceptScroll);
            (thumb, hitbox)
        });
        (all, thumb)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        (all, thumb): &mut Self::PrepaintState,
        window: &mut Window,
        _: &mut App,
    ) {
        let Some(id) = id else { return };
        let state = window.with_element_state(id, |state: Option<Rc<RefCell<Scrolling>>>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        });

        // The next frame shows where it is by then.
        let mut now = state.borrow_mut();
        if let Some((from, to, since)) = now.way {
            let time = since.elapsed().as_secs_f32() * 1000. / WHEEL_MS;
            self.scroll.go(from + (to - from) * Curve::Out.at(time));
            if time >= 1. {
                now.way = None;
            }
            window.request_animation_frame();
        }
        let is_held = now.held.is_some();
        drop(now);

        if let Some((thumb, hitbox)) = thumb.as_ref() {
            let color = match is_held || hitbox.is_hovered(window) {
                true => self.under_pointer,
                false => self.color,
            };
            let line = Bounds::new(
                thumb.origin + point(px(3.), px(3.)),
                size(THUMB, thumb.size.height - px(6.)),
            );
            window.paint_quad(fill(line, color).corner_radii(px(2.)));
            window.set_cursor_style(CursorStyle::Arrow, hitbox);

            let was_over = hitbox.is_hovered(window);
            let (hovers, view) = (hitbox.clone(), window.current_view());
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && hovers.is_hovered(window) != was_over {
                    cx.notify(view);
                }
            });
            let (held, hitbox, top) = (state.clone(), hitbox.clone(), thumb.top());
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                let is_it = event.button == MouseButton::Left && hitbox.is_hovered(window);
                if phase == DispatchPhase::Capture && is_it {
                    let mut state = held.borrow_mut();
                    state.held = Some(event.position.y - top);
                    state.way = None;
                    cx.stop_propagation();
                }
            });
        }
        if is_held {
            let (scroll, held) = (self.scroll.clone(), state.clone());
            let long = thumb
                .as_ref()
                .map_or(SMALLEST, |(thumb, _)| thumb.size.height);
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                let Some(grip) = held.borrow().held else {
                    return;
                };
                if phase != DispatchPhase::Capture {
                    return;
                }
                let share = (event.position.y - grip - bounds.top())
                    / (bounds.size.height - long).max(px(1.));
                scroll.go(-scroll.most() * share.clamp(0., 1.));
                cx.stop_propagation();
                window.refresh();
            });
        }
        let held = state.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
            if phase == DispatchPhase::Capture && held.borrow_mut().held.take().is_some() {
                window.refresh();
            }
        });

        // A touchpad says itself where the page is at each moment.
        let (scroll, moves, all) = (self.scroll.clone(), self.moves, all.clone());
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            let ScrollDelta::Lines(lines) = event.delta else {
                return;
            };
            if phase != DispatchPhase::Capture || !all.should_handle_scroll(window) {
                return;
            }
            // Windows says three lines for each notch.
            let by = px(lines.y / 3. * NOTCH);
            let (here, most) = (scroll.at(), scroll.most());
            let mut state = state.borrow_mut();
            let goal = state.way.map_or(here, |(_, to, _)| to) + by;
            let goal = goal.clamp(-most, px(0.));
            if goal != here {
                state.way = Some((here, goal, Instant::now()));
                if !moves {
                    state.way = None;
                    scroll.go(goal);
                }
                window.refresh();
            }
            cx.stop_propagation();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thumb_shows_how_much_is_seen_and_where() {
        let seen = Bounds::new(point(px(0.), px(100.)), size(px(200.), px(300.)));
        assert_eq!(thumb(seen, px(0.), px(0.)), None);
        let top = thumb(seen, px(300.), px(0.)).unwrap();
        assert_eq!((top.top(), top.size.height), (px(100.), px(150.)));
        assert_eq!(top.right(), px(200.));
        let bottom = thumb(seen, px(300.), px(-300.)).unwrap();
        assert_eq!(bottom.bottom(), px(400.));
        let long_page = thumb(seen, px(90000.), px(0.)).unwrap();
        assert_eq!(long_page.size.height, SMALLEST);
    }
}
