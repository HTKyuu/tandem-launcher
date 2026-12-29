//! What other systems draw around a window by themselves: its edges to pull at, its
//! round corners, and the question before it quits. Only for `DRAWS_FRAME` and
//! `ASKS_IN_WINDOW`.

use gpui::{
    AnyElement, App, Context, CursorStyle, Decorations, Div, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, PromptButton, PromptHandle, PromptLevel, PromptResponse, Render,
    RenderablePromptHandle, ResizeEdge, Role, SharedString, Tiling, Window, div, prelude::*, px,
};

use super::FONT;
use super::parts::{BOLD, Pressed, plain_button};
use super::theme::{Colors, Look};
use crate::platform::DRAWS_FRAME;

const ROUND: f32 = 10.;
/// How far from the edge the window can still be pulled at.
const EDGE: f32 = 5.;
const CORNER: f32 = 12.;

/// The sides at which the window has an end of its own. None if something else draws
/// the frame, or nothing does.
fn free_sides(window: &Window) -> Option<Tiling> {
    let is_whole = window.is_maximized() || window.is_fullscreen();
    match window.window_decorations() {
        Decorations::Client { tiling } if DRAWS_FRAME && !is_whole => Some(tiling),
        _ => None,
    }
}

/// Whether the window needs buttons of its own.
pub fn has_own_buttons(window: &Window) -> bool {
    !DRAWS_FRAME || matches!(window.window_decorations(), Decorations::Client { .. })
}

/// Gives the ground of the window its corners and a fine line around it.
pub fn framed<E: Styled>(ground: E, window: &Window, c: &Colors) -> E {
    match free_sides(window) {
        Some(_) => rounded(ground.border_1().border_color(c.edge), window),
        None => ground,
    }
}

/// The corners alone, for what covers all of the window.
fn rounded<E: Styled>(cover: E, window: &Window) -> E {
    let Some(at) = free_sides(window) else {
        return cover;
    };
    let round = |is_free: bool| px(if is_free { ROUND } else { 0. });
    cover
        .rounded_tl(round(!at.top && !at.left))
        .rounded_tr(round(!at.top && !at.right))
        .rounded_bl(round(!at.bottom && !at.left))
        .rounded_br(round(!at.bottom && !at.right))
}

/// Where the window can be pulled larger. They lie above everything else.
pub fn edges(window: &Window) -> Vec<AnyElement> {
    let Some(at) = free_sides(window) else {
        return Vec::new();
    };
    use ResizeEdge::{Bottom, BottomLeft, BottomRight, Left, Right, Top, TopLeft, TopRight};
    let (thin, corner) = (px(EDGE), px(CORNER));
    let all = [
        (Top, !at.top, CursorStyle::ResizeUpDown),
        (Bottom, !at.bottom, CursorStyle::ResizeUpDown),
        (Left, !at.left, CursorStyle::ResizeLeftRight),
        (Right, !at.right, CursorStyle::ResizeLeftRight),
        // Above the sides.
        (
            TopLeft,
            !at.top && !at.left,
            CursorStyle::ResizeUpLeftDownRight,
        ),
        (
            BottomRight,
            !at.bottom && !at.right,
            CursorStyle::ResizeUpLeftDownRight,
        ),
        (
            TopRight,
            !at.top && !at.right,
            CursorStyle::ResizeUpRightDownLeft,
        ),
        (
            BottomLeft,
            !at.bottom && !at.left,
            CursorStyle::ResizeUpRightDownLeft,
        ),
    ];
    let place = |edge: ResizeEdge| -> Div {
        let spot = div().absolute();
        match edge {
            Top => spot.top_0().left_0().w_full().h(thin),
            Bottom => spot.bottom_0().left_0().w_full().h(thin),
            Left => spot.top_0().left_0().h_full().w(thin),
            Right => spot.top_0().right_0().h_full().w(thin),
            TopLeft => spot.top_0().left_0().size(corner),
            TopRight => spot.top_0().right_0().size(corner),
            BottomLeft => spot.bottom_0().left_0().size(corner),
            BottomRight => spot.bottom_0().right_0().size(corner),
        }
    };
    let free = all.into_iter().filter(|(_, is_free, _)| *is_free);
    free.map(|(edge, _, cursor)| {
        place(edge)
            .occlude()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            })
            .into_any_element()
    })
    .collect()
}

/// A question in the middle of the window, over all of it.
struct Question {
    text: SharedString,
    more: Option<SharedString>,
    answers: Vec<PromptButton>,
    /// One for each answer.
    focus: Vec<FocusHandle>,
}

/// The one for `App::set_prompt_builder`.
pub fn ask(
    _: PromptLevel,
    text: &str,
    more: Option<&str>,
    answers: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let question = cx.new(|cx| Question {
        text: text.to_owned().into(),
        more: more.map(|more| more.to_owned().into()),
        answers: answers.to_vec(),
        focus: answers.iter().map(|_| cx.focus_handle()).collect(),
    });
    handle.with_view(question, window, cx)
}

impl Question {
    /// The one that changes nothing.
    fn harmless(&self) -> usize {
        self.answers
            .iter()
            .position(PromptButton::is_cancel)
            .unwrap_or(0)
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Question>) {
        let count = self.focus.len().max(1);
        let now = self.focus.iter().position(|one| one.is_focused(window));
        let step = match &*event.keystroke.key {
            "escape" => {
                cx.stop_propagation();
                return cx.emit(PromptResponse(self.harmless()));
            }
            "tab" if event.keystroke.modifiers.shift => count - 1,
            "left" | "up" => count - 1,
            "tab" | "right" | "down" => 1,
            _ => return,
        };
        // The focus never leaves the question.
        cx.stop_propagation();
        if let Some(next) = self.focus.get((now.unwrap_or(0) + step) % count) {
            window.focus(next, cx);
        }
    }
}

impl EventEmitter<PromptResponse> for Question {}

impl Focusable for Question {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus[self.harmless()].clone()
    }
}

impl Render for Question {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Question>) -> impl IntoElement {
        let c = cx.global::<Look>().solid;
        let answers = self.answers.iter().zip(&self.focus).enumerate();
        let answers: Vec<_> = answers
            .map(|(at, (answer, focus))| {
                plain_button(("answer", at), &c, answer.label().clone())
                    .focus(focus)
                    .on_press(cx.listener(move |_, _: &Pressed, _, cx| {
                        cx.emit(PromptResponse(at));
                    }))
            })
            .collect();
        let card = div()
            .w(px(340.))
            .p(px(18.))
            .rounded(px(14.))
            .bg(c.over)
            .border_1()
            .border_color(c.edge)
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(BOLD)
                    .child(self.text.clone()),
            )
            .children(
                self.more
                    .clone()
                    .map(|more| div().mt(px(4.)).text_color(c.mute).child(more)),
            )
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .children(answers),
            );
        rounded(div(), window)
            .id("question")
            .role(Role::AlertDialog)
            .aria_label(self.text.clone())
            .on_key_down(cx.listener(Question::key))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.35))
            .text_color(c.fg)
            .font_family(FONT)
            .text_size(px(13.))
            .child(card)
    }
}
