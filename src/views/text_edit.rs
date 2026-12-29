//! What a view of an edited text does whether it shows one line or many: the pointer, the keys,
//! an input method, the focus and its caret, whose value wins, and painting.
//!
//! It neither scrolls nor lays out: the view around it does, and says where the text stands.

use std::any::Any;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::{Rc, Weak};

use floem_editor_core::editor::EditType;
use floem_reactive::{Emitter, RwSignal, SignalGet, SignalUpdate};
use floem_renderer::Renderer;
use peniko::color::palette;
use peniko::kurbo::{Point, Rect, Size};
use peniko::{Brush, Color};
use ui_events::keyboard::{Key, KeyState, KeyboardEvent, Modifiers, NamedKey};
use ui_events::pointer::{
    PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerType,
};

use crate::app::headless::now_here;
use crate::context::{EventCx, PaintCx, StyleCx, UpdateCx};
use crate::event::{
    AccessibilityAction, Event, EventPropagation, FocusEvent, ImeEvent, InteractionEvent, KeyEvent,
    Phases, RouteKind,
};
use crate::message::UpdateMessage;
use crate::platform::{Duration, Instant};
use crate::style::{
    FontFamily, FontProps, FontStyle, FontWeight, LineHeight, PropExtractorExt, SelectionStyle,
    Style, StyleClass, TextAlignProp, TextBoxEdgeProp, TextCenterEdgeProp, TextColor,
};
use crate::text::field::{Motion, Preedit, TextField};
use crate::text::keys::{KeyCommand, System, command};
use crate::text::lines::{Caret, LineStyle, TextLines};
use crate::text::{Affinity, Attrs, AttrsList, FamilyOwned, TextBoxEdge};
use crate::timer::Timer;
use crate::view::{ValueSource, ViewId};
use crate::{Clipboard, prop_extractor};

use super::PlaceholderTextClass;

prop_extractor! {
    Look {
        text_align: TextAlignProp,
        text_center_edge: TextCenterEdgeProp,
        text_box_edge: TextBoxEdgeProp,
        line_height: LineHeight,
    }
}

prop_extractor! {
    Ink {
        color: TextColor,
    }
}

prop_extractor! {
    PlaceholderLook {
        font_weight: FontWeight,
        font_style: FontStyle,
        font_family: FontFamily,
        text_align: TextAlignProp,
    }
}

const BLINK: Duration = Duration::from_millis(500);
const CARET_WIDTH: f64 = 1.5;
/// How far a pointer goes after a double click before it selects letter by letter.
const DRAG_DISTANCE: f64 = 4.0;
/// How far a finger that taps may slip.
const TAP_DISTANCE: f64 = 8.0;
/// How far below the baseline the line under a preedit is, by the size of the font. The feet of
/// Chinese letters are below the baseline too.
const PREEDIT_LINE: f64 = 0.12;
const TAB_WIDTH: usize = 8;

/// Where the text is in the view that has the focus.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    /// Where the first line's top left stands, with what is scrolled taken off.
    pub origin: Point,
    /// The height that Page Up and Page Down go by, in a text of many lines.
    pub page: Option<f64>,
}

enum Message {
    Value(String),
    Placeholder(String),
    Blink(Timer),
    /// Comes behind an event that tells of a change, and then behind what the app answered.
    Told {
        change: u64,
        answered: bool,
    },
}

/// What a [`TextFieldHandle`] changed, until the app has answered it.
struct Asked {
    change: u64,
    told: bool,
    /// The edits that came before the app was told, in their order.
    waits: Vec<Box<dyn Any>>,
}

/// A press that is held.
struct Drag {
    pointer: Option<PointerId>,
    from: Point,
    count: u8,
}

/// A finger that is down, or was lifted and may have tapped.
struct Finger {
    pointer: Option<PointerId>,
    from: Point,
    /// How many taps on end it makes, once it is lifted.
    lifted: Option<u8>,
}

/// Edits a [`TextInput`](super::TextInput) or a [`TextArea`](super::TextArea) from outside of it,
/// such as from a menu or a button, and tells its text and what is selected in it.
///
/// It comes from the field's `handle`, before the field goes into the views, and can be copied.
///
/// ```rust
/// # use floem::prelude::*;
/// use floem::menu::Menu;
///
/// let name = RwSignal::new(String::new());
/// let input = TextInput::new_rw(name);
/// let handle = input.handle();
/// input.context_menu(move || {
///     Menu::new()
///         .item("Cut", |item| item.action(move || handle.cut()))
///         .item("Copy", |item| item.action(move || handle.copy()))
///         .item("Paste", |item| item.action(move || handle.paste()))
///         .separator()
///         .item("Select All", |item| item.action(move || handle.select_all()))
/// });
/// ```
///
/// A right click leaves the selection if it is in it, and else puts the caret where it is.
///
/// [`text`](Self::text) and [`selection`](Self::selection) tell what is there now. What is asked of
/// the field is done once the window handles it, soon after the call, and in the order of the
/// calls: a read of the clipboard right after [`copy`](Self::copy) has what was there before. Where
/// there is a key for it, it does what the key does, and tells of a change as that does.
///
/// The field need not have the focus, and does not get it. One that is disabled only selects,
/// copies and moves its caret, and with one that is gone nothing happens.
#[derive(Clone, Copy, Debug)]
pub struct TextFieldHandle {
    field: ViewId,
    /// Comes to the field as a value does that is set beside it: in the order of the calls.
    asks: Emitter<KeyCommand>,
    edit: RwSignal<Weak<RefCell<TextEdit>>>,
}

impl TextFieldHandle {
    /// Puts the selected text on the clipboard and takes it out of the field.
    pub fn cut(&self) {
        self.ask(KeyCommand::Cut);
    }

    /// Puts the selected text on the clipboard.
    pub fn copy(&self) {
        self.ask(KeyCommand::Copy);
    }

    /// Puts the clipboard's text in, in place of the selected text.
    pub fn paste(&self) {
        self.ask(KeyCommand::Paste);
    }

    /// Selects the whole text.
    pub fn select_all(&self) {
        self.ask(KeyCommand::SelectAll);
    }

    /// The text as the field holds it, which can be other than the value it was given.
    ///
    /// Each `"\r\n"` and each `"\r"` is a `"\n"` in it. In a text input the breaks of lines at
    /// both ends are left out, and each one within is a space. What an input method has not
    /// committed is not in it, and neither is a value that was set just before. It is empty once
    /// the field is gone.
    ///
    /// An effect that reads it does not run again when it changes.
    pub fn text(&self) -> String {
        self.with_field(|field| field.text())
    }

    /// Selects the text in `range`, which counts in bytes of [`text`](Self::text), and puts the
    /// caret at its end and into view. An empty range puts the caret there alone.
    ///
    /// A range that reaches beyond the text ends with it, and one that begins or ends inside a
    /// letter takes the whole letter in. An empty one inside a letter goes to its start, and one
    /// that starts behind its end is an empty one at that end. What an input method has not
    /// committed becomes part of the text, and `range` selects what it would without that.
    ///
    /// Set beside a new value, it selects in that:
    ///
    /// ```rust
    /// # use floem::prelude::*;
    /// let comment = RwSignal::new(String::new());
    /// let area = TextArea::new_rw(comment);
    /// let handle = area.handle();
    /// let bold = Button::new().children("Bold").on_click(move |_| {
    ///     let selected = handle.selection();
    ///     let mut text = handle.text();
    ///     text.insert_str(selected.end, "**");
    ///     text.insert_str(selected.start, "**");
    ///     comment.set(text);
    ///     handle.select(selected.start + 2..selected.end + 2);
    /// });
    /// ```
    pub fn select(&self, range: Range<usize>) {
        self.ask(KeyCommand::Select(range));
    }

    /// The part of [`text`](Self::text) that is selected, in bytes, or an empty range where the
    /// caret is. The app's own value can be another text, which these bytes do not count in.
    ///
    /// It does not tell at which end the caret is. What was asked for just before is not in it
    /// yet, and it is empty at 0 once the field is gone.
    ///
    /// An effect that reads it does not run again when it changes.
    pub fn selection(&self) -> Range<usize> {
        self.with_field(|field| field.selected().range())
    }

    fn with_field<T: Default>(&self, read: impl FnOnce(&TextField) -> T) -> T {
        let edit = self
            .edit
            .try_get_untracked()
            .and_then(|edit| edit.upgrade());
        edit.map_or_else(T::default, |edit| read(&edit.borrow().field))
    }

    /// Puts the caret at the end of the text.
    pub fn move_to_end(&self) {
        self.select(usize::MAX..usize::MAX);
    }

    /// Takes back the last step of what was edited.
    pub fn undo(&self) {
        self.ask(KeyCommand::Undo);
    }

    /// Does again what was undone last.
    pub fn redo(&self) {
        self.ask(KeyCommand::Redo);
    }

    fn ask(&self, command: KeyCommand) {
        if self.field.is_valid() {
            self.asks.emit(command);
        }
    }
}

pub(crate) struct TextEdit {
    /// The view that has the focus.
    id: ViewId,
    handle: TextFieldHandle,
    field: TextField,
    one_line: bool,
    /// The event that tells of a change, with the text.
    changed_event: fn(String) -> Event,
    /// Set while an event is handled that changes the text.
    changed: bool,
    /// The window's turn in which a change was last told: a value that comes in it answers that
    /// change.
    told: Option<u64>,
    /// How many changes a handle has made.
    changes: u64,
    asked: Option<Asked>,
    placeholder: Option<(String, TextLines)>,
    width: Option<f32>,

    font: FontProps,
    look: Look,
    ink: Ink,
    placeholder_look: PlaceholderLook,
    placeholder_ink: Ink,
    selection: SelectionStyle,

    focused: bool,
    drag: Option<Drag>,
    finger: Option<Finger>,
    acted_at: Instant,
    blink: Option<Timer>,
    input_window: Option<(Point, Size)>,
}

impl TextEdit {
    /// An edited text in the view `id`, which holds `value` and takes it over each time it is set.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(
        id: ViewId,
        one_line: bool,
        value: ValueSource<String>,
        changed_event: fn(String) -> Event,
    ) -> Rc<RefCell<Self>> {
        id.state().borrow_mut().edits_text = true;
        let text = value.follow(move |value| id.update_state(Message::Value(value)));
        let asks = Emitter::new();
        asks.on(move |command: &KeyCommand| id.update_state(command.clone()));
        let style = LineStyle {
            attrs: AttrsList::new(Attrs::new()),
            align: None,
            tab_width: TAB_WIDTH,
            center_edge: TextBoxEdge::default(),
        };
        let mut edit = Self {
            id,
            handle: TextFieldHandle {
                field: id,
                asks,
                edit: RwSignal::new(Weak::new()),
            },
            field: TextField::new(&text, one_line, style, None),
            one_line,
            changed_event,
            changed: false,
            told: None,
            changes: 0,
            asked: None,
            placeholder: None,
            width: None,
            font: FontProps::default(),
            look: Look::default(),
            ink: Ink::default(),
            placeholder_look: PlaceholderLook::default(),
            placeholder_ink: Ink::default(),
            selection: SelectionStyle::default(),
            focused: false,
            drag: None,
            finger: None,
            acted_at: now_here(),
            blink: None,
            input_window: None,
        };
        // `read_style` sets it only once a property is not at its default.
        edit.field.set_style(edit.text_style());
        let handle = edit.handle;
        let edit = Rc::new(RefCell::new(edit));
        handle.edit.set(Rc::downgrade(&edit));
        edit
    }

    pub fn handle(&self) -> TextFieldHandle {
        self.handle
    }

    pub fn text(&self) -> String {
        self.field.text()
    }

    #[cfg(test)]
    pub fn field(&self) -> &TextField {
        &self.field
    }

    /// Shows `text` while there is no text of its own.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn follow_placeholder(&mut self, text: ValueSource<String>) {
        let id = self.id;
        let text = text.follow(move |text| id.update_state(Message::Placeholder(text)));
        self.set_placeholder(text);
    }

    fn set_placeholder(&mut self, text: String) {
        let lines = TextLines::new(&text.as_str().into(), self.placeholder_style(), self.width);
        self.placeholder = Some((text, lines));
        self.id.request_semantics();
    }

    /// Whether an input method shows text here that it has not committed. Enter is its key then,
    /// and the view gives it to [`event`](Self::event) as any other.
    pub fn is_composing(&self) -> bool {
        self.field.preedit().is_some()
    }

    /// Whether a pointer is down that selects. A view that scrolls for more than to have the
    /// caret in view takes the letter from under it.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    // -- What is shown --

    /// The lines that are shown: the placeholder's while there is no text.
    pub fn lines(&self) -> &TextLines {
        match &self.placeholder {
            Some((_, lines)) if self.shows_placeholder() => lines,
            _ => self.field.lines(),
        }
    }

    pub fn shows_placeholder(&self) -> bool {
        self.placeholder.is_some() && self.field.is_empty() && self.field.preedit().is_none()
    }

    /// The width that the lines are wrapped to and aligned in.
    pub fn set_width(&mut self, width: Option<f32>) {
        if self.width == width {
            return;
        }
        self.width = width;
        self.field.set_width(width);
        if let Some((_, lines)) = &mut self.placeholder {
            lines.set_width(width);
        }
    }

    pub fn is_aligned(&self) -> bool {
        if self.shows_placeholder() {
            self.placeholder_look.text_align().is_some()
        } else {
            self.look.text_align().is_some()
        }
    }

    pub fn text_box_edge(&self) -> TextBoxEdge {
        self.look.text_box_edge()
    }

    fn caret(&self) -> Caret {
        if self.shows_placeholder() {
            self.lines().caret(0, Affinity::Upstream)
        } else {
            self.field.caret()
        }
    }

    /// Where the caret is drawn in the view that `origin` is a place in.
    pub fn caret_rect(&self, origin: Point) -> Rect {
        let caret = self.caret();
        // The spaces that a row is wrapped after reach beyond its width, on the left if the text
        // goes from right to left.
        let x = match self.width {
            Some(width) if !self.one_line => caret.x.clamp(0.0, width.into()),
            _ => caret.x,
        };
        Rect::new(x, caret.top, x + CARET_WIDTH, caret.bottom) + origin.to_vec2()
    }

    /// Puts the input method's window at the caret.
    pub fn place_input_window(&mut self, origin: Point) {
        if !self.focused {
            return;
        }
        let caret = self.caret_rect(origin);
        let width = self.field.preedit_range().map_or(0.0, |range| {
            let start = self.field.lines().caret(range.start, Affinity::Upstream);
            let end = self.field.lines().caret(range.end, Affinity::Upstream);
            if start.row == end.row {
                (end.x - start.x).abs()
            } else {
                0.0
            }
        });
        let at = self.id.visual_origin() + caret.origin().to_vec2();
        let window = (at, Size::new(width, caret.height()));
        if self.input_window != Some(window) {
            self.id.window().set_ime_cursor_area(window.0, window.1);
            self.input_window = Some(window);
        }
    }

    // -- The view's passes --

    /// Has an edit by a handle wait while the app has still to answer the one before it, as it
    /// answers a key before the next one comes. Returns any other message.
    pub fn in_turn(&mut self, state: Box<dyn Any>) -> Option<Box<dyn Any>> {
        let message = state.downcast_ref::<Message>();
        let waits = state.is::<KeyCommand>();
        let told = match message {
            Some(&Message::Told { change, answered }) => Some((change, answered)),
            _ => None,
        };
        let asked = self.asked.as_mut();
        match (told, asked) {
            (None, Some(asked)) if waits && !asked.told => asked.waits.push(state),
            (None, _) => return Some(state),
            (Some((change, answered)), Some(asked)) if asked.change == change => {
                asked.told = true;
                if answered {
                    for state in self.asked.take().into_iter().flat_map(|asked| asked.waits) {
                        let id = self.id;
                        id.add_update_message(UpdateMessage::State { id, state });
                    }
                } else {
                    let answered = true;
                    self.id.update_state(Message::Told { change, answered });
                }
            }
            (Some(_), _) => {}
        }
        None
    }

    /// Takes a message to the view. Returns whether the text is to be laid out again, or the
    /// message if it is another's.
    pub fn update(
        &mut self,
        cx: &mut UpdateCx<'_>,
        state: Box<dyn Any>,
    ) -> Result<bool, Box<dyn Any>> {
        match *state.downcast::<Message>()? {
            Message::Value(value) => {
                let differs = self
                    .field
                    .set_value(&value, self.told == Some(cx.window_state.turn));
                if differs {
                    self.id.request_semantics();
                }
                return Ok(differs);
            }
            Message::Placeholder(text) => {
                self.set_placeholder(text);
                return Ok(true);
            }
            Message::Blink(timer) if self.blink == Some(timer) => self.blink = None,
            Message::Blink(_) | Message::Told { .. } => {}
        }
        Ok(false)
    }

    /// Reads the view's style. Returns whether the text is to be laid out again.
    pub fn read_style(&mut self, cx: &mut StyleCx<'_>) -> bool {
        // What the input method commits does not come to a view that is disabled.
        if self.is_composing() && self.id.is_disabled() {
            self.commit_preedit();
            self.tell(cx.window_state.turn, || None);
        }
        let style = cx.style();
        let placeholder =
            cx.resolve_nested_maps(Style::new(), &[PlaceholderTextClass::class_ref()], self.id);

        let font = self.font.read(cx);
        let look = self.look.read(cx) || font;
        let placeholder_look = self.placeholder_look.read_style(cx, &placeholder) || look;
        if look {
            self.field.set_style(self.text_style());
        }
        if placeholder_look {
            let style = self.placeholder_style();
            if let Some((_, lines)) = &mut self.placeholder {
                lines.set_style(style);
            }
        }

        // Each is read, so no `||`.
        let ink = self.ink.read(cx)
            | self.placeholder_ink.read_style(cx, &placeholder)
            | self.selection.read_style(cx, &style);
        if ink {
            cx.window_state.request_paint(self.id);
        }
        look || placeholder_look
    }

    fn text_style(&self) -> LineStyle {
        LineStyle {
            attrs: self.attrs(None),
            align: self.look.text_align(),
            tab_width: TAB_WIDTH,
            center_edge: self.look.text_center_edge(),
        }
    }

    fn placeholder_style(&self) -> LineStyle {
        LineStyle {
            attrs: self.attrs(Some(&self.placeholder_look)),
            align: self.placeholder_look.text_align(),
            tab_width: TAB_WIDTH,
            center_edge: self.look.text_center_edge(),
        }
    }

    /// What the text is written in, where the placeholder's own look does not say otherwise.
    fn attrs(&self, placeholder: Option<&PlaceholderLook>) -> AttrsList {
        let mut attrs = Attrs::new()
            .font_size(self.font.size() as f32)
            .line_height(self.look.line_height());
        let style = placeholder.and_then(|look| look.font_style());
        if let Some(style) = style.or(self.font.style()) {
            attrs = attrs.font_style(style);
        }
        let weight = placeholder.and_then(|look| look.font_weight());
        if let Some(weight) = weight.or(self.font.weight()) {
            attrs = attrs.weight(weight);
        }
        let family = placeholder.and_then(|look| look.font_family().clone());
        let family: Option<Vec<FamilyOwned>> = family
            .or(self.font.family().clone())
            .map(|family| FamilyOwned::parse_list(&family).collect());
        if let Some(family) = &family {
            attrs = attrs.family(family);
        }
        AttrsList::new(attrs)
    }

    /// Paints what is in the heights `shown` of the text, with its top left at `origin`.
    pub fn paint(&mut self, cx: &mut PaintCx<'_>, origin: Point, shown: Range<f64>) {
        let focused = cx.window_state.is_focused(self.id);
        let selects = match self.field.preedit() {
            Some(preedit) => preedit.cursor.is_some_and(|(start, end)| start != end),
            None => !self.field.selected().is_caret(),
        };
        let at = origin.to_vec2();
        if focused && selects {
            let color = self.selection.selection_color();
            let radius = self.selection.corner_radius();
            self.field.selection_boxes(shown.clone(), |rect| {
                cx.fill(&(rect + at).to_rounded_rect(radius), &color, 0.0);
            });
        }

        let color = self.ink.color().unwrap_or(palette::css::BLACK);
        let shown_color: Color = if self.shows_placeholder() {
            self.placeholder_ink.color().unwrap_or(palette::css::BLACK)
        } else {
            color
        };
        self.lines().draw(cx, origin, shown.clone(), shown_color);

        if let Some(preedit) = self.field.preedit_range() {
            let caret = self
                .field
                .lines()
                .caret(preedit.start, Affinity::Downstream);
            let feet = caret.baseline + (self.font.size() * PREEDIT_LINE).ceil();
            // A view may be no taller than its text, and a row's height is rounded up.
            let bottom = caret.bottom.min(self.field.lines().size().height);
            let below = feet.min(bottom - 1.0) - caret.top;
            self.field.lines().selection_boxes(preedit, shown, |rect| {
                let y = rect.y0 + below;
                let line = Rect::new(rect.x0, y, rect.x1, y + 1.0) + at;
                cx.fill(&line, &Brush::Solid(color), 0.0);
            });
        }
    }

    /// Paints the caret, and paints again when it is to go or to come back.
    pub fn paint_caret(&mut self, cx: &mut PaintCx<'_>, origin: Point) {
        let selects = match self.field.preedit() {
            Some(preedit) => preedit.cursor.is_some_and(|(start, end)| start != end),
            None => !self.field.selected().is_caret(),
        };
        if selects || !cx.window_state.is_focused(self.id) {
            return;
        }
        let since = now_here().saturating_duration_since(self.acted_at);
        if (since.as_millis() / BLINK.as_millis()).is_multiple_of(2) {
            let state = self.id.state();
            let color = state.borrow().combined_style.builtin().cursor_color();
            cx.fill(&self.caret_rect(origin), &color, 0.0);
        }
        if self.blink.is_none() {
            let id = self.id;
            self.blink = Some(Timer::after_with_itself(BLINK, move |timer| {
                id.update_state(Message::Blink(timer));
                id.request_paint();
            }));
        }
    }

    pub fn semantics(&self, node: &mut accesskit::Node) {
        node.set_value(self.text());
        if let Some((placeholder, _)) = &self.placeholder {
            node.set_placeholder(placeholder.as_str());
        }
        node.add_action(accesskit::Action::SetValue);
        node.add_action(accesskit::Action::ReplaceSelectedText);
    }

    // -- Events --

    /// Handles an event of the view that has the focus. Enter is that view's own, unless
    /// something is [composed](Self::is_composing).
    ///
    /// Returns `None` where the event does nothing here. Else the text, the caret or the
    /// selection may have changed: the view lays out, brings the caret into view and calls
    /// [`place_input_window`](Self::place_input_window), and then returns what this returns.
    pub fn event(&mut self, cx: &mut EventCx<'_>, place: &Place) -> Option<EventPropagation> {
        self.act(cx, |edit, cx| edit.answer(cx, place))
    }

    /// Puts in a line break, as [`event`](Self::event) would.
    pub fn insert_break(&mut self, cx: &mut EventCx<'_>) -> Option<EventPropagation> {
        self.act(cx, |edit, _| {
            edit.commit_preedit();
            edit.changed |= edit.field.insert_break();
            Some(EventPropagation::Stop)
        })
    }

    /// Runs `handle`, and tells of the text if that changed it.
    fn act(
        &mut self,
        cx: &mut EventCx<'_>,
        handle: impl FnOnce(&mut Self, &mut EventCx<'_>) -> Option<EventPropagation>,
    ) -> Option<EventPropagation> {
        let mut done = handle(self, cx);
        if self.tell(cx.window_state.turn, || Some(cx.window_event().clone())) {
            done = done.or(Some(EventPropagation::Stop));
        }
        if done.is_some() {
            self.acted_at = now_here();
        }
        done
    }

    /// Tells of the text if it was changed. Returns whether it was.
    fn tell(&mut self, turn: u64, caused_by: impl FnOnce() -> Option<Event>) -> bool {
        let changed = std::mem::take(&mut self.changed);
        if changed {
            self.id.route_event_with_caused_by(
                (self.changed_event)(self.text()),
                RouteKind::Directed {
                    target: self.id.element_id(),
                    phases: Phases::TARGET,
                },
                caused_by(),
            );
            self.told = Some(turn);
            self.id.request_semantics();
        }
        changed
    }

    /// Does what a [`TextFieldHandle`] asks. Returns whether the view does after it what it does
    /// after an [`event`](Self::event).
    pub fn run_command(&mut self, cx: &mut UpdateCx<'_>, command: KeyCommand) -> bool {
        let goes = matches!(command, KeyCommand::Select(_));
        let edits = !goes && !matches!(command, KeyCommand::Copy | KeyCommand::SelectAll);
        if edits && self.id.is_disabled() {
            return false;
        }
        // A caret that is there already can be out of view.
        let ran = self.run(command) || goes;
        let told = self.tell(cx.window_state.turn, || None);
        if told {
            self.changes += 1;
            let change = self.changes;
            let waits = self.asked.take().map_or(Vec::new(), |asked| asked.waits);
            self.asked = Some(Asked {
                change,
                told: false,
                waits,
            });
            let answered = false;
            self.id.update_state(Message::Told { change, answered });
        }
        let done = told || ran;
        if done {
            self.acted_at = now_here();
        }
        done
    }

    fn answer(&mut self, cx: &mut EventCx<'_>, place: &Place) -> Option<EventPropagation> {
        if let Some(action) = AccessibilityAction::extract(&cx.event) {
            return self.perform(&action.request);
        }
        let in_text = |point: Point| point - place.origin.to_vec2();
        match &cx.event {
            // A finger may be about to scroll, so its press counts once it is a tap.
            Event::Pointer(PointerEvent::Down(PointerButtonEvent { state, pointer, .. }))
                if pointer.pointer_type == PointerType::Touch =>
            {
                self.finger = Some(Finger {
                    pointer: pointer.pointer_id,
                    from: state.logical_point(),
                    lifted: None,
                });
                None
            }
            Event::Pointer(PointerEvent::Down(PointerButtonEvent {
                button: Some(PointerButton::Primary),
                state,
                pointer,
                ..
            })) => {
                if let Some(pointer) = pointer.pointer_id {
                    cx.window_state.set_pointer_capture(pointer, self.id);
                }
                let point = state.logical_point();
                self.drag = Some(Drag {
                    pointer: pointer.pointer_id,
                    from: point,
                    count: state.count,
                });
                let select = state.modifiers.contains(Modifiers::SHIFT);
                self.press(in_text(point), state.count, select);
                Some(EventPropagation::Stop)
            }
            // A menu may open for what is selected.
            Event::Pointer(PointerEvent::Down(PointerButtonEvent {
                button: Some(PointerButton::Secondary),
                state,
                ..
            })) => {
                let point = in_text(state.logical_point());
                if self.field.selects_at(point) {
                    return None;
                }
                self.press(point, 1, false);
                Some(EventPropagation::Continue)
            }
            Event::Pointer(PointerEvent::Move(moved)) => {
                self.finger.take_if(|finger| {
                    let to = moved.current.logical_point();
                    finger.pointer == moved.pointer.pointer_id
                        && finger.from.distance(to) > TAP_DISTANCE
                });
                let drag = self.drag.as_mut()?;
                if moved.pointer.pointer_id != drag.pointer || !cx.window_state.has_capture(self.id)
                {
                    return None;
                }
                let point = moved.current.logical_point();
                if drag.count > 1 {
                    if drag.from.distance(point) < DRAG_DISTANCE {
                        return None;
                    }
                    drag.count = 1;
                }
                let before = (self.field.selected(), self.caret());
                self.commit_preedit();
                self.field.drag(in_text(point));
                (before != (self.field.selected(), self.caret()))
                    .then_some(EventPropagation::Continue)
            }
            Event::Pointer(PointerEvent::Up(PointerButtonEvent { state, pointer, .. }))
                if pointer.pointer_type == PointerType::Touch =>
            {
                if let Some(finger) = &mut self.finger
                    && finger.pointer == pointer.pointer_id
                {
                    finger.lifted = Some(state.count);
                }
                None
            }
            Event::Pointer(PointerEvent::Up(PointerButtonEvent {
                button: Some(PointerButton::Primary),
                pointer,
                ..
            })) => {
                self.release(pointer);
                None
            }
            Event::Pointer(PointerEvent::Cancel(pointer)) => {
                self.finger
                    .take_if(|finger| finger.pointer == pointer.pointer_id);
                self.release(pointer);
                None
            }
            Event::Interaction(InteractionEvent::Click) => {
                let finger = self.finger.take_if(|finger| finger.lifted.is_some())?;
                self.press(in_text(finger.from), finger.lifted?, false);
                Some(EventPropagation::Continue)
            }
            Event::Key(KeyEvent {
                event:
                    event @ KeyboardEvent {
                        state: KeyState::Down,
                        ..
                    },
                ..
            }) => {
                if !cx.window_state.is_focused(self.id) {
                    return None;
                }
                if self.is_composing() && event.key == Key::Named(NamedKey::Enter) {
                    return Some(EventPropagation::Stop);
                }
                if self.is_composing() && event.key == Key::Named(NamedKey::Escape) {
                    self.field.set_preedit(None);
                    self.flush_input_method();
                    return Some(EventPropagation::Stop);
                }
                if place.page.is_none() && self.leaves_selection_up_or_down(event) {
                    return Some(EventPropagation::Continue);
                }
                let command = command(System::HERE, event, place.page)?;
                self.run(command).then_some(EventPropagation::Stop)
            }
            Event::Ime(event) if self.focused => self.compose(event),
            Event::Focus(event) => {
                self.input_window = None;
                match event {
                    FocusEvent::Gained(by_keyboard) => {
                        self.id.window().set_ime_allowed(true);
                        self.focused = true;
                        // For what is typed next to take its place.
                        if *by_keyboard && self.one_line {
                            self.field.select_all();
                        }
                    }
                    FocusEvent::Lost => {
                        self.id.window().set_ime_allowed(false);
                        self.focused = false;
                        self.commit_preedit();
                        self.field.end_undo_step();
                        self.drag = None;
                        if let Some(timer) = self.blink.take() {
                            timer.cancel();
                        }
                    }
                }
                Some(EventPropagation::Stop)
            }
            _ => None,
        }
    }

    /// Has Up and Down leave a selection in a line at its start and end. The key goes on to the
    /// app, which may move in a list by it.
    fn leaves_selection_up_or_down(&mut self, event: &KeyboardEvent) -> bool {
        let motion = match command(System::HERE, event, Some(0.0)) {
            Some(KeyCommand::Go {
                motion: Motion::Up,
                select: false,
            }) => Motion::Left,
            Some(KeyCommand::Go {
                motion: Motion::Down,
                select: false,
            }) => Motion::Right,
            _ => return false,
        };
        let leaves = !self.field.selected().is_caret();
        if leaves {
            self.field.go(motion, false);
        }
        leaves
    }

    fn press(&mut self, point: Point, count: u8, select: bool) {
        self.commit_preedit();
        self.field.press(point, count, select);
    }

    fn release(&mut self, pointer: &PointerInfo) {
        self.drag.take_if(|drag| drag.pointer == pointer.pointer_id);
    }

    /// Does what a key asks. Returns whether the key is used up. One of the clipboard or of undo is
    /// also with nothing to do, or the app would do it to something else.
    fn run(&mut self, command: KeyCommand) -> bool {
        let command = match command {
            // It counts in the text from before the commit.
            KeyCommand::Select(range) => KeyCommand::Select(self.field.with_preedit(range)),
            command => command,
        };
        self.commit_preedit();
        match command {
            KeyCommand::Go { motion, select } => {
                let before = (self.field.selected(), self.caret());
                self.field.go(motion, select);
                return before != (self.field.selected(), self.caret());
            }
            KeyCommand::Select(range) => self.field.select(range),
            KeyCommand::SelectAll => self.field.select_all(),
            KeyCommand::Copy => self.copy(),
            KeyCommand::Cut => {
                self.copy();
                self.changed |= self.field.delete_selected(EditType::Cut);
            }
            KeyCommand::Paste => {
                if let Ok(text) = Clipboard::get_contents() {
                    self.edit(|field| !text.is_empty() && field.paste(&text));
                }
            }
            KeyCommand::Type(text) => return self.edit(|field| field.type_text(&text)),
            KeyCommand::Delete(motion) => return self.edit(|field| field.delete(motion)),
            KeyCommand::Undo => {
                self.edit(TextField::undo);
            }
            KeyCommand::Redo => {
                self.edit(TextField::redo);
            }
        }
        true
    }

    fn edit(&mut self, edit: impl FnOnce(&mut TextField) -> bool) -> bool {
        let changed = edit(&mut self.field);
        self.changed |= changed;
        changed
    }

    fn copy(&self) {
        if !self.field.selected().is_caret() {
            let _ = Clipboard::set_contents(self.field.selected_text());
        }
    }

    fn compose(&mut self, event: &ImeEvent) -> Option<EventPropagation> {
        match event {
            ImeEvent::Preedit { text, cursor } => {
                let had = self.field.preedit().is_some();
                let preedit = Preedit {
                    text: text.clone(),
                    cursor: *cursor,
                };
                self.changed |= self.field.set_preedit(Some(preedit));
                if !had && self.field.preedit().is_none() {
                    return None;
                }
            }
            ImeEvent::Commit(text) => self.changed |= self.field.commit(text),
            ImeEvent::DeleteSurrounding {
                before_bytes,
                after_bytes,
            } => self.changed |= self.field.delete_around(*before_bytes, *after_bytes),
            _ => return None,
        }
        Some(EventPropagation::Stop)
    }

    /// Makes what an input method shows part of the text, before something else than the input
    /// method changes it.
    fn commit_preedit(&mut self) {
        if self.field.preedit().is_none() {
            return;
        }
        self.changed |= self.field.commit_preedit();
        self.flush_input_method();
    }

    /// Has the input method drop what it still shows.
    fn flush_input_method(&self) {
        if self.focused {
            self.id.window().set_ime_allowed(false);
            self.id.window().set_ime_allowed(true);
        }
    }

    fn perform(&mut self, request: &accesskit::ActionRequest) -> Option<EventPropagation> {
        let Some(accesskit::ActionData::Value(text)) = &request.data else {
            return None;
        };
        if !matches!(
            request.action,
            accesskit::Action::SetValue | accesskit::Action::ReplaceSelectedText
        ) {
            return None;
        }
        self.commit_preedit();
        self.changed |= if request.action == accesskit::Action::SetValue {
            self.field.replace_all(text)
        } else if text.is_empty() {
            self.field.delete_selected(EditType::Delete)
        } else {
            self.field.paste(text)
        };
        Some(EventPropagation::Stop)
    }
}
