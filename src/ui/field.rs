//! A text field with one line.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId,
    InspectorElementId, KeyBinding, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Role, ShapedLine, SharedString, Style,
    Subscription, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill, point,
    prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use super::theme::Colors;
use crate::platform::HAS_MENU_BAR;

actions!(
    field,
    [
        Backspace,
        BackspaceWord,
        Delete,
        DeleteWord,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectAll,
        SelectHome,
        SelectEnd,
        Home,
        End,
        Paste,
        Cut,
        Copy,
        Undo,
    ]
);

const FIELD: &str = "Field";

/// Call it once.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(keys(HAS_MENU_BAR));
}

/// macOS has Command where others have Ctrl, and Option for whole words.
fn keys(is_mac: bool) -> Vec<KeyBinding> {
    let on = Some(FIELD);
    let either = |mac: &'static str, other: &'static str| if is_mac { mac } else { other };
    let mut keys = vec![
        KeyBinding::new("backspace", Backspace, on),
        KeyBinding::new("shift-backspace", Backspace, on),
        KeyBinding::new(either("alt-backspace", "ctrl-backspace"), BackspaceWord, on),
        KeyBinding::new("delete", Delete, on),
        KeyBinding::new(either("alt-delete", "ctrl-delete"), DeleteWord, on),
        KeyBinding::new("left", Left, on),
        KeyBinding::new("right", Right, on),
        KeyBinding::new(either("alt-left", "ctrl-left"), WordLeft, on),
        KeyBinding::new(either("alt-right", "ctrl-right"), WordRight, on),
        KeyBinding::new("shift-left", SelectLeft, on),
        KeyBinding::new("shift-right", SelectRight, on),
        KeyBinding::new(
            either("alt-shift-left", "ctrl-shift-left"),
            SelectWordLeft,
            on,
        ),
        KeyBinding::new(
            either("alt-shift-right", "ctrl-shift-right"),
            SelectWordRight,
            on,
        ),
        KeyBinding::new(either("cmd-a", "ctrl-a"), SelectAll, on),
        KeyBinding::new("shift-home", SelectHome, on),
        KeyBinding::new("shift-end", SelectEnd, on),
        KeyBinding::new("home", Home, on),
        KeyBinding::new("up", Home, on),
        KeyBinding::new("end", End, on),
        KeyBinding::new("down", End, on),
        KeyBinding::new(either("cmd-v", "ctrl-v"), Paste, on),
        KeyBinding::new(either("cmd-x", "ctrl-x"), Cut, on),
        KeyBinding::new(either("cmd-c", "ctrl-c"), Copy, on),
        KeyBinding::new(either("cmd-z", "ctrl-z"), Undo, on),
    ];
    if is_mac {
        keys.extend([
            KeyBinding::new("cmd-left", Home, on),
            KeyBinding::new("cmd-right", End, on),
            KeyBinding::new("cmd-shift-left", SelectHome, on),
            KeyBinding::new("cmd-shift-right", SelectEnd, on),
        ]);
    } else {
        keys.extend([
            KeyBinding::new("shift-insert", Paste, on),
            KeyBinding::new("shift-delete", Cut, on),
            KeyBinding::new("ctrl-insert", Copy, on),
        ]);
    }
    keys
}

/// What the person did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Changed,
    Enter,
    /// The focus went elsewhere.
    Left,
}

pub struct Field {
    pub focus: FocusHandle,
    text: SharedString,
    placeholder: SharedString,
    label: SharedString,
    /// It can be read and copied, but not changed.
    pub is_locked: bool,
    pub colors: Colors,
    height: Pixels,
    selected: Range<usize>,
    is_reversed: bool,
    marked: Option<Range<usize>>,
    line: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    /// So far the text is moved to the left, so that the cursor can be seen.
    hidden: Pixels,
    is_selecting: bool,
    before: Vec<(SharedString, Range<usize>)>,
    _left: Option<Subscription>,
}

impl EventEmitter<Event> for Field {}

impl Field {
    pub fn new(
        label: &'static str,
        placeholder: &'static str,
        colors: Colors,
        cx: &mut App,
    ) -> Field {
        Field {
            focus: cx.focus_handle().tab_stop(true),
            text: SharedString::default(),
            placeholder: placeholder.into(),
            label: label.into(),
            is_locked: false,
            colors,
            height: px(38.),
            selected: 0..0,
            is_reversed: false,
            marked: None,
            line: None,
            bounds: None,
            hidden: px(0.),
            is_selecting: false,
            before: Vec::new(),
            _left: None,
        }
    }

    /// As low as a line with small buttons.
    pub fn low(self) -> Field {
        let height = px(30.);
        Field { height, ..self }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Not told as an event: nobody typed it.
    pub fn set(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.selected = self.text.len()..self.text.len();
        self.is_reversed = false;
        self.marked = None;
        self.before.clear();
        cx.notify();
    }

    pub fn mark_all(&mut self, cx: &mut Context<Self>) {
        self.selected = 0..self.text.len();
        self.is_reversed = false;
        cx.notify();
    }

    fn cursor(&self) -> usize {
        match self.is_reversed {
            true => self.selected.start,
            false => self.selected.end,
        }
    }

    fn go(&mut self, to: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected = to..to;
        self.is_reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn select(&mut self, to: usize, window: &Window, cx: &mut Context<Self>) {
        let other_end = match self.is_reversed {
            true => self.selected.end,
            false => self.selected.start,
        };
        self.is_reversed = to < other_end;
        self.selected = to.min(other_end)..to.max(other_end);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn at(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (self.bounds.as_ref(), self.line.as_ref()) else {
            return 0;
        };
        if self.text.is_empty() {
            return 0;
        }
        let at = line.closest_index_for_x(position.x - bounds.left() + self.hidden);
        inside(&self.text, at)
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let to = match self.selected.is_empty() {
            true => before(&self.text, self.cursor()),
            false => self.selected.start,
        };
        self.go(to, window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let to = match self.selected.is_empty() {
            true => after(&self.text, self.cursor()),
            false => self.selected.end,
        };
        self.go(to, window, cx);
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.go(word_before(&self.text, self.cursor()), window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.go(word_after(&self.text, self.cursor()), window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select(before(&self.text, self.cursor()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select(after(&self.text, self.cursor()), window, cx);
    }

    fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(word_before(&self.text, self.cursor()), window, cx);
    }

    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(word_after(&self.text, self.cursor()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.mark_all(cx);
        window.notify_text_selection_changed(&self.focus);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select(0, window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select(self.text.len(), window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.go(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.go(self.text.len(), window, cx);
    }

    /// Deletes what is selected, or everything up to `to`.
    fn erase(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select(to, window, cx);
        }
        if !self.selected.is_empty() {
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.erase(before(&self.text, self.cursor()), window, cx);
    }

    fn backspace_word(&mut self, _: &BackspaceWord, window: &mut Window, cx: &mut Context<Self>) {
        self.erase(word_before(&self.text, self.cursor()), window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.erase(after(&self.text, self.cursor()), window, cx);
    }

    fn delete_word(&mut self, _: &DeleteWord, window: &mut Window, cx: &mut Context<Self>) {
        self.erase(word_after(&self.text, self.cursor()), window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let one_line = text.replace(['\r', '\n'], "");
            self.replace_text_in_range(None, &one_line, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            let text = self.text[self.selected.clone()].to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, window, cx);
        if !self.selected.is_empty() {
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_locked {
            return;
        }
        if let Some((text, selected)) = self.before.pop() {
            self.text = text;
            self.selected = selected;
            self.is_reversed = false;
            self.marked = None;
            window.notify_text_input_changed(&self.focus);
            cx.emit(Event::Changed);
            cx.notify();
        }
    }

    /// Not an action, because those don't tell whether the key is only still held.
    fn enter(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "enter" || event.keystroke.modifiers.modified() {
            return;
        }
        cx.stop_propagation();
        if !event.is_held {
            cx.emit(Event::Enter);
        }
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let at = self.at(event.position);
        match event.click_count {
            1 if event.modifiers.shift => self.select(at, window, cx),
            1 => self.go(at, window, cx),
            2 => {
                self.go(word_before(&self.text, after(&self.text, at)), window, cx);
                self.select(word_after(&self.text, at), window, cx);
                return;
            }
            _ => return self.select_all(&SelectAll, window, cx),
        }
        self.is_selecting = true;
    }

    fn change(&mut self, range: Option<Range<usize>>, new: &str) -> Range<usize> {
        let range = range
            .map(|range| self.in_bytes(&range))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        self.text = [&self.text[..range.start], new, &self.text[range.end..]]
            .concat()
            .into();
        range
    }

    fn index(&self, utf16: usize) -> usize {
        let mut passed = 0;
        for (at, char) in self.text.char_indices() {
            if passed >= utf16 {
                return at;
            }
            passed += char.len_utf16();
        }
        self.text.len()
    }

    fn utf16(&self, index: usize) -> usize {
        self.text[..index].encode_utf16().count()
    }

    fn in_bytes(&self, range: &Range<usize>) -> Range<usize> {
        self.index(range.start)..self.index(range.end)
    }

    fn to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16(range.start)..self.utf16(range.end)
    }
}

fn before(text: &str, at: usize) -> usize {
    let mut starts = text.grapheme_indices(true).rev();
    starts.find_map(|(i, _)| (i < at).then_some(i)).unwrap_or(0)
}

fn after(text: &str, at: usize) -> usize {
    let mut starts = text.grapheme_indices(true);
    let next = starts.find_map(|(i, _)| (i > at).then_some(i));
    next.unwrap_or(text.len())
}

fn word_before(text: &str, at: usize) -> usize {
    let mut words = text.unicode_word_indices().rev();
    words.find_map(|(i, _)| (i < at).then_some(i)).unwrap_or(0)
}

fn word_after(text: &str, at: usize) -> usize {
    let mut words = text.unicode_word_indices();
    let end = words.find_map(|(i, word)| (i + word.len() > at).then_some(i + word.len()));
    end.unwrap_or(text.len())
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.in_bytes(&range);
        actual.replace(self.to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.to_utf16(&self.selected),
            reversed: self.is_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = self.in_bytes(&range);
        self.is_reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.utf16(self.text.len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_locked {
            return;
        }
        let old = (self.text.clone(), self.selected.clone());
        let range = self.change(range, new);
        if old.0 != self.text {
            self.before.push(old);
        }
        let end = range.start + new.len();
        self.selected = end..end;
        self.is_reversed = false;
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(Event::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_locked {
            return;
        }
        let start = self.change(range, new).start;
        let end = start + new.len();
        self.marked = (!new.is_empty()).then_some(start..end);
        let first = self.utf16(start);
        let count = new.encode_utf16().count();
        self.selected = selected.map_or(end..end, |selected| {
            let [from, to] = [selected.start, selected.end].map(|at| first + at.min(count));
            self.in_bytes(&(from..to))
        });
        self.is_reversed = false;
        window.notify_text_input_changed(&self.focus);
        cx.emit(Event::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line.as_ref().filter(|line| line.text == self.text)?;
        let range = self.in_bytes(&range);
        let x = |at: usize| bounds.left() + line.x_for_index(at) - self.hidden;
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        let bounds = self.bounds_for_range(range, bounds, window, cx);
        bounds.into_iter().collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.line.as_ref().filter(|line| line.text == self.text)?;
        Some(self.utf16(self.at(point)))
    }
}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The nearest place in the text that isn't behind it or in the middle of a letter.
/// A click can come before the changed text is drawn, and so belong to the old one.
fn inside(text: &str, at: usize) -> usize {
    let at = at.min(text.len());
    (0..=at)
        .rev()
        .find(|at| text.is_char_boundary(*at))
        .unwrap_or(0)
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._left.is_none() {
            let left = cx.on_blur(&self.focus, window, |field, _, cx| {
                field.is_selecting = false;
                cx.emit(Event::Left);
                cx.notify();
            });
            self._left = Some(left);
        }
        let c = self.colors;
        let is_focused = self.focus.is_focused(window);
        div()
            .id("field")
            .role(Role::TextInput)
            .aria_label(self.label.clone())
            .key_context(FIELD)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::backspace_word))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::undo))
            .on_key_down(cx.listener(Self::enter))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .flex()
            .items_center()
            .w_full()
            .min_w_0()
            .h(self.height)
            .px(px(11.))
            .rounded(px(10.))
            .border_1()
            .border_color(if is_focused { c.lit } else { c.line })
            .bg(c.glass)
            .text_color(c.fg)
            .text_size(px(13.5))
            .when(is_focused, |field| field.shadow(shine(&c)))
            .when(!is_focused, |field| {
                field.hover(|style| style.border_color(c.edge))
            })
            .child(Text { field: cx.entity() })
    }
}

/// The soft glow around what has the focus.
pub fn shine(c: &Colors) -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow {
        color: c.shine,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(3.),
        inset: false,
    }]
}

struct Text {
    field: Entity<Field>,
}

struct Shaped {
    line: ShapedLine,
    hidden: Pixels,
    cursor: PaintQuad,
    selection: Option<PaintQuad>,
}

impl Element for Text {
    type RequestLayoutState = ();
    type PrepaintState = Shaped;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Shaped {
        let field = self.field.read(cx);
        let style = window.text_style();
        let (text, color) = match field.text.is_empty() {
            true => (field.placeholder.clone(), field.colors.mute),
            false => (field.text.clone(), style.color),
        };
        let run = |len: usize, is_marked: bool| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline: is_marked.then_some(UnderlineStyle {
                color: Some(color),
                thickness: px(1.),
                wavy: false,
            }),
            strikethrough: None,
        };
        let marked = field.marked.clone().unwrap_or(0..0);
        let runs = [
            run(marked.start, false),
            run(marked.len(), true),
            run(text.len() - marked.end, false),
        ];
        let runs: Vec<TextRun> = runs.into_iter().filter(|run| run.len > 0).collect();
        let size_now = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(text, size_now, &runs, None);

        let is_empty = field.text.is_empty();
        let x = |at: usize| {
            if is_empty {
                px(0.)
            } else {
                line.x_for_index(at)
            }
        };
        let cursor = x(field.cursor());
        let wide = if is_empty { px(0.) } else { line.width() };
        let room = bounds.size.width - px(1.);
        let hidden = field
            .hidden
            .min(cursor)
            .max(cursor - room)
            .clamp(px(0.), (wide - room).max(px(0.)));
        let left = bounds.left() - hidden;
        let tall = px(17.);
        let top = bounds.center().y - tall / 2.;
        let selection = (!field.selected.is_empty()).then(|| {
            let [from, to] = [field.selected.start, field.selected.end].map(|at| left + x(at));
            let area = Bounds::from_corners(point(from, top), point(to, top + tall));
            fill(area, field.colors.fg.opacity(0.25))
        });
        let line_of_cursor = Bounds::new(point(left + cursor, top), size(px(1.), tall));
        Shaped {
            line,
            hidden,
            cursor: fill(line_of_cursor, field.colors.fg),
            selection,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        shaped: &mut Shaped,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.field.read(cx).focus.clone();
        let handler = ElementInputHandler::new(bounds, self.field.clone());
        window.handle_input(&focus, handler, cx);
        let is_focused = focus.is_focused(window);
        // The cursor at the end stands beside the text, and letters stick out.
        let mask = gpui::ContentMask {
            bounds: Bounds::new(
                bounds.origin - point(px(1.), px(6.)),
                bounds.size + size(px(3.), px(12.)),
            ),
        };
        window.with_content_mask(Some(mask), |window| {
            if let Some(selection) = shaped.selection.take().filter(|_| is_focused) {
                window.paint_quad(selection);
            }
            let origin = point(bounds.left() - shaped.hidden, bounds.top());
            let height = window.line_height();
            let align = gpui::TextAlign::Left;
            // Without a line there would be nothing to see, but nothing breaks.
            let _ = shaped.line.paint(origin, height, align, None, window, cx);
            if is_focused && window.is_window_active() {
                window.paint_quad(shaped.cursor.clone());
            }
        });

        let field = self.field.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == gpui::DispatchPhase::Capture && field.read(cx).is_selecting {
                field.update(cx, |field, cx| {
                    let at = field.at(event.position);
                    field.select(at, window, cx);
                });
            }
        });
        let field = self.field.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            if phase == gpui::DispatchPhase::Capture && field.read(cx).is_selecting {
                field.update(cx, |field, _| field.is_selecting = false);
            }
        });
        self.field.update(cx, |field, _| {
            field.line = Some(shaped.line.clone());
            field.bounds = Some(bounds);
            field.hidden = shaped.hidden;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_has_its_own_keys() {
        let has = |is_mac, key: &'static str| {
            let wanted = gpui::Keystroke::parse(key).unwrap();
            keys(is_mac).iter().any(|one| {
                let keys = one.keystrokes();
                keys.len() == 1
                    && keys[0].key() == wanted.key
                    && *keys[0].modifiers() == wanted.modifiers
            })
        };
        for key in ["ctrl-c", "ctrl-v", "ctrl-left", "shift-insert", "ctrl-z"] {
            assert!(has(false, key) && !has(true, key), "{key}");
        }
        for key in ["cmd-c", "cmd-v", "alt-left", "cmd-left", "cmd-shift-right"] {
            assert!(has(true, key) && !has(false, key), "{key}");
        }
    }

    #[test]
    fn a_place_in_the_old_text_is_one_in_the_new_text() {
        assert_eq!([0, 2, 3, 9].map(|at| inside("abc", at)), [0, 2, 3, 3]);
        // In the middle of a letter with two bytes, and behind the text.
        assert_eq!([1, 2, 3, 7].map(|at| inside("aéb", at)), [1, 1, 3, 4]);
        assert_eq!(inside("", 5), 0);
    }

    #[test]
    fn steps_go_over_whole_letters_and_words() {
        let text = "a👨‍👩‍👧b cd";
        let family = text.find('b').unwrap();
        assert_eq!((after(text, 0), after(text, 1)), (1, family));
        assert_eq!((before(text, family), before(text, 0)), (1, 0));
        assert_eq!(after(text, text.len()), text.len());
        let link = "roblox.com games";
        assert_eq!(word_after(link, 0), "roblox.com".len());
        assert_eq!(word_before(link, link.len()), "roblox.com ".len());
        assert_eq!(word_before(link, 0), 0);
    }
}
