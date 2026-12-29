#![deny(missing_docs)]
//! A text of several lines that is edited.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use floem_reactive::{SignalGet, SignalUpdate};
use peniko::kurbo::{Point, Rect, Size};
use ui_events::keyboard::{Key, KeyState, KeyboardEvent, Modifiers, NamedKey};

use crate::context::{EventCx, PaintCx, StyleCx, UpdateCx};
use crate::event::listener::{EventListenerTrait, UpdatePhaseLayout};
use crate::event::{Event, EventPropagation, RouteKind};
use crate::style::{ScrollbarWidth, Style};
use crate::text::keys::{KeyCommand, System, command};
use crate::view::{AvailableSpace, IntoText, IntoValue, IntoView, MeasureCx, View, ViewId};
use crate::views::scroll::{HideBars, VerticalInset};
use crate::views::text_edit::{Place, TextEdit, TextFieldHandle};
use crate::views::{Decorators, Scroll};
use crate::{custom_event, style_class};

style_class!(
    /// The style class that is applied to all `TextArea` views.
    pub TextAreaClass
);

/// The rows an area shows at least, if it is not told how many.
const ROWS: usize = 3;

/// What an area that nothing gives a width is as wide as.
const NO_WIDTH: &str = "00000000000000000000";

/// The room behind a row's last letter for the caret.
const CARET_ROOM: f64 = 2.0;

/// Fired at a [`TextArea`] when the user changes its text, carrying the text.
///
/// Not fired when the area follows a change in what its `value` closure reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextAreaChanged(String);

custom_event!(TextAreaChanged for TextArea, String, |changed| &changed.0, allow_disabled = |_| true);

/// Fired at a [`TextArea`] with [`on_enter`](TextArea::on_enter) when Enter is pressed in it,
/// carrying the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextAreaEnter(String);

custom_event!(TextAreaEnter for TextArea, String, |entered| &entered.0);

/// Says that the caret can be out of the area's view. Comes once all is laid out.
enum ShowCaret {
    /// By what the user did. The caret is to be in view in the scroll views around as well.
    User,
    /// By what the app did, which does not move the views around.
    App,
}

/// Says that the caret is in the area's view, and can be out of a scroll view's around it.
struct ShowCaretAround;

/// A text of several lines the user can edit, such as a message or a description.
///
/// ```rust
/// # use floem::prelude::*;
/// let message = RwSignal::new(String::new());
/// TextArea::new(move || message.get())
///     .on_change(move |text| message.set(text))
///     .placeholder("Message")
///     .rows(4);
/// // the same, with the signal written for you
/// TextArea::new_rw(message).placeholder("Message").rows(4);
/// ```
///
/// [`on_change`](TextArea::on_change) and [`on_enter`](TextArea::on_enter) are the short names for
/// listening for [`TextAreaChanged`] and [`TextAreaEnter`]; listen for those events with
/// [`Decorators::on_event`] when the handler needs the [`EventCx`].
///
/// # Whose text it is
///
/// The area holds the text it shows. What the user types is in it at once, and
/// [`TextAreaChanged`] tells of it. The value is asked for again when something it reads is set,
/// and takes the place of the text if it is another:
///
/// - An app that does nothing with a change leaves what was typed.
/// - An app that refuses a change sets its old value again: `value.set(old)`, although it is the
///   same.
/// - A `Memo` in between stops that, as it tells only of a value that is another than before. An
///   app that refuses changes gives the area the signal.
///
/// A text that is set in answer to a change, before anything else happens, is undone in one step
/// with that change. Any other text that the app sets empties the history of undo.
///
/// # Size
///
/// The text wraps to the area's width, and the area gets its width from its style or the views
/// around it, never from the text. It is at least [`rows`](TextArea::rows) high, grows with the
/// text up to the style's `max_height`, and scrolls from there on. The rows end at the scroll bar
/// while there is one.
///
/// # Keys
///
/// Enter breaks the line, or calls [`on_enter`](TextArea::on_enter) if there is one, and
/// Shift+Enter breaks the line then. Tab goes on to the next view, and Escape to the views around
/// the area, unless it ends what an input method composes.
///
/// For a single line there is [`TextInput`](super::TextInput), and for code there is `TextEditor`,
/// with line numbers, several carets and Vim's keys.
pub struct TextArea {
    id: ViewId,
    /// The view inside the scroll view, which shows the text.
    shown: ViewId,
    scroll: ViewId,
    edit: Rc<RefCell<TextEdit>>,
    rows: Rc<Cell<usize>>,
    bar: Rc<Cell<f64>>,
    showed: Rc<Cell<Rect>>,
    tells_enter: bool,
}

impl TextArea {
    /// Creates an area with the text that `value` says: a `String`, or a closure returning one,
    /// which the area follows. See [`IntoValue`].
    ///
    /// An edit fires [`TextAreaChanged`]; see [`TextArea::on_change`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<M>(value: impl IntoValue<String, M>) -> Self {
        let id = ViewId::new();
        let edit = TextEdit::new(id, false, value.into_value(), |text| {
            Event::new_custom(TextAreaChanged(text))
        });
        let rows = Rc::new(Cell::new(ROWS));
        let bar = Rc::new(Cell::new(0.0));
        let showed = Rc::new(Cell::new(Rect::ZERO));
        let shown = ViewId::new();
        let text = ShownText {
            id: shown,
            area: id,
            edit: edit.clone(),
            rows: rows.clone(),
            bar: bar.clone(),
            showed: showed.clone(),
        };
        id.register_listener(UpdatePhaseLayout::listener_key());
        let scroll = Scroll::new(text)
            .on_scroll({
                let showed = showed.clone();
                move |part| showed.set(part)
            })
            .style(|s| s.width_full().min_size(0.0, 0.0).flex_grow(1.0))
            .semantics(|node| node.set_hidden());
        let scroll_id = scroll.id();
        id.set_children_vec(vec![scroll.into_any()]);
        Self {
            id,
            shown,
            scroll: scroll_id,
            edit,
            rows,
            bar,
            showed,
            tells_enter: false,
        }
        .class(TextAreaClass)
    }

    /// Creates an area that shows `value` and writes it when the user changes the text.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_rw(value: impl SignalGet<String> + SignalUpdate<String> + Copy + 'static) -> Self {
        Self::new(move || value.get()).on_change(move |text| value.set(text))
    }

    /// Runs `on_change` with the text each time the user changes it, not when the app does.
    ///
    /// It is [`on_event_stop`](Decorators::on_event_stop) with [`TextAreaChanged`]. Each call adds
    /// a handler.
    pub fn on_change(self, on_change: impl Fn(String) + 'static) -> Self {
        self.on_event_stop(TextAreaChanged::listener(), move |_, text| {
            on_change(text.clone())
        })
    }

    /// Runs `on_enter` with the text each time Enter is pressed. Shift+Enter breaks the line then.
    ///
    /// The text stays, and an app that sends it sets the value to an empty one.
    ///
    /// It is [`on_event_stop`](Decorators::on_event_stop) with [`TextAreaEnter`], which is fired
    /// only at an area that has this. Each call adds a handler.
    ///
    /// ```rust
    /// # use floem::prelude::*;
    /// let message = RwSignal::new(String::new());
    /// TextArea::new_rw(message).on_enter(move |text| {
    ///     println!("{text}");
    ///     message.set(String::new());
    /// });
    /// ```
    pub fn on_enter(mut self, on_enter: impl Fn(String) + 'static) -> Self {
        self.tells_enter = true;
        self.on_event_stop(TextAreaEnter::listener(), move |_, text| {
            on_enter(text.clone())
        })
    }

    /// Shows `text` while the area has none: text, or a closure returning it, which it follows. See
    /// [`IntoText`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn placeholder<M>(self, text: impl IntoText<M>) -> Self {
        self.edit.borrow_mut().follow_placeholder(text.into_text());
        self
    }

    /// Makes the area at least as high as `rows` rows of its font. It is 3 if this is not said.
    pub fn rows(self, rows: usize) -> Self {
        self.rows.set(rows);
        self
    }

    /// Something to cut, copy, paste, select and undo with from outside, as from a menu. See
    /// [`TextFieldHandle`].
    pub fn handle(&self) -> TextFieldHandle {
        self.edit.borrow().handle()
    }

    /// Lays the area out for a change that the app made.
    fn lay_out_by_app(&self, showed_caret: bool) {
        self.lay_out();
        if showed_caret {
            self.id.update_state_deferred(ShowCaret::App);
        }
    }

    fn lay_out(&self) {
        let _ = self.shown.mark_view_layout_dirty();
        self.id.request_layout();
    }

    /// The part of the area that the text shows in.
    fn view_port(&self) -> Rect {
        let scroll = self.scroll.local_content_rect();
        scroll + self.scroll.layout_rect_in_parent().origin().to_vec2()
    }

    /// The height of the part of the text that shows, which the scroll views around cut as well.
    fn shown_height(&self) -> f64 {
        part_in_view(self.scroll).height()
    }

    /// Where the first line's top left stands.
    fn origin(&self) -> Point {
        self.view_port().origin() - self.scroll.child_translation()
    }

    /// An input method can ask for the place right after an edit, before a paint.
    fn place_input_window(&self) {
        let origin = self.origin();
        self.edit.borrow_mut().place_input_window(origin);
    }

    /// Has the rows end where the scroll bar begins, while there is one.
    ///
    /// A text can need the bar only since its rows end there. It keeps the bar then, or each layout
    /// would take back what the one before it did.
    fn leave_room_for_bar(&self) {
        let (view, text) = (self.scroll.local_content_rect(), self.shown.local_rect());
        let state = self.scroll.state();
        let style = &state.borrow().computed_style;
        let bar = if text.height() > view.height() + 1.0 && !style.get(HideBars) {
            style.get(ScrollbarWidth).0 + style.get(VerticalInset).0
        } else {
            0.0
        };
        if self.bar.replace(bar) != bar {
            self.lay_out();
        }
    }

    /// Does what Enter does, if `key` is that. It returns what `TextEdit::event` would.
    fn enter(&mut self, cx: &mut EventCx<'_>, key: &KeyboardEvent) -> Option<EventPropagation> {
        if key.state != KeyState::Down
            || self.edit.borrow().is_composing()
            || key.key != Key::Named(NamedKey::Enter)
            || key
                .modifiers
                .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META)
        {
            return None;
        }
        if self.tells_enter && !key.modifiers.contains(Modifiers::SHIFT) {
            let text = self.edit.borrow().text();
            self.id.route_event(
                Event::new_custom(TextAreaEnter(text)),
                RouteKind::target(self.id.element_id()),
            );
            return Some(EventPropagation::Stop);
        }
        self.edit.borrow_mut().insert_break(cx)
    }
}

impl View for TextArea {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "TextArea".into()
    }

    fn view_style(&self) -> Option<Style> {
        Some(Style::new().flex_col())
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::MultilineTextInput);
        self.edit.borrow().semantics(node);
    }

    fn update(&mut self, cx: &mut UpdateCx, state: Box<dyn Any>) {
        let Some(state) = self.edit.borrow_mut().in_turn(state) else {
            return;
        };
        if let Some(by) = state.downcast_ref::<ShowCaret>() {
            let caret = self.edit.borrow().caret_rect(Point::ZERO);
            self.shown.scroll_to(Some(caret));
            if matches!(by, ShowCaret::User) {
                self.id.update_state_deferred(ShowCaretAround);
            }
        } else if state.is::<ShowCaretAround>() {
            let caret = self.edit.borrow().caret_rect(self.origin());
            self.id.scroll_to(Some(caret));
        } else if let Some(command) = state.downcast_ref::<KeyCommand>() {
            if self.edit.borrow_mut().run_command(cx, command.clone()) {
                self.lay_out();
                self.place_input_window();
                if *command != KeyCommand::Copy {
                    self.id.update_state_deferred(ShowCaret::User);
                }
            }
        } else {
            let mut edit = self.edit.borrow_mut();
            let showed_caret = edit.is_focused() && shows_caret(&edit, self.showed.get());
            if let Ok(true) = edit.update(cx, state) {
                self.lay_out_by_app(showed_caret);
            }
        }
    }

    fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
        let mut edit = self.edit.borrow_mut();
        let showed_caret = edit.is_focused() && shows_caret(&edit, self.showed.get());
        if edit.read_style(cx) {
            self.lay_out_by_app(showed_caret);
        }
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        if UpdatePhaseLayout::extract(&cx.event).is_some() {
            self.leave_room_for_bar();
            return EventPropagation::Stop;
        }
        let key = match &cx.event {
            Event::Key(key) => Some(key.event.clone()),
            _ => None,
        };
        let place = Place {
            origin: self.origin(),
            page: Some(self.shown_height()),
        };
        let asked = key
            .as_ref()
            .and_then(|key| command(System::HERE, key, place.page));
        // A pointer that gives the focus is at the caret's new place, or about to scroll.
        let scrolls = match &cx.event {
            Event::Focus(focus) => focus.is_gained() && cx.window_state.keyboard_navigation,
            _ => asked != Some(KeyCommand::Copy),
        };
        let done = key.as_ref().and_then(|key| self.enter(cx, key));
        let done = done.or_else(|| self.edit.borrow_mut().event(cx, &place));
        // A caret that can go no further can still be out of view.
        let done = done.or_else(|| {
            let goes = matches!(asked, Some(KeyCommand::Go { .. }));
            (goes && !shows_caret(&self.edit.borrow(), self.showed.get()))
                .then_some(EventPropagation::Stop)
        });
        if done.is_some() {
            self.lay_out();
            self.place_input_window();
            if scrolls {
                self.id.update_state_deferred(ShowCaret::User);
            }
        }
        done.unwrap_or(EventPropagation::Continue)
    }

    fn paint(&mut self, _cx: &mut PaintCx) {
        // The text can have moved by a scroll or another size.
        self.place_input_window();
    }
}

/// The text inside of an area's scroll view: it has the size of the text, and paints what shows.
struct ShownText {
    id: ViewId,
    area: ViewId,
    edit: Rc<RefCell<TextEdit>>,
    rows: Rc<Cell<usize>>,
    /// The room that the scroll bar takes.
    bar: Rc<Cell<f64>>,
    /// The part of the text that showed when all was laid out last.
    showed: Rc<Cell<Rect>>,
}

impl View for ShownText {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "TextArea's text".into()
    }

    fn view_style(&self) -> Option<Style> {
        Some(Style::new().width_full())
    }

    fn measure(&mut self, cx: &mut MeasureCx) -> Option<Size> {
        let mut edit = self.edit.borrow_mut();
        let width = match (cx.width(), cx.available_width()) {
            (Some(width), _) | (None, AvailableSpace::Definite(width)) => width,
            _ => edit.lines().width_of(NO_WIDTH) + CARET_ROOM,
        };
        let taken = CARET_ROOM + self.bar.get();
        // Layout asks for the least height as well, in no width, for each layout. A long text is
        // not to be wrapped to that and back.
        if cx.available_width() != AvailableSpace::MinContent && width > taken {
            let width = Some((width - taken) as f32);
            if edit.lines().width() != width {
                #[cfg(test)]
                tests::WRAPS.with(|wraps| wraps.set(wraps.get() + 1));
                let showed_caret = edit.is_focused() && shows_caret(&edit, self.showed.get());
                edit.set_width(width);
                if showed_caret {
                    self.area.update_state_deferred(ShowCaret::App);
                }
            }
        }
        let least = edit.lines().row_height() * self.rows.get() as f64;
        Some(Size::new(width, edit.lines().size().height.max(least)))
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let shown = part_in_view(self.id);
        let mut edit = self.edit.borrow_mut();
        edit.paint(cx, Point::ZERO, shown.y0..shown.y1);
        edit.paint_caret(cx, Point::ZERO);
    }
}

/// Whether the caret is in this part of the text.
fn shows_caret(edit: &TextEdit, part: Rect) -> bool {
    let caret = edit.caret_rect(Point::ZERO);
    part.inflate(1.0, 1.0).contains_rect(caret)
}

/// The part of a view that no clip of a view around it cuts, in the view's own places.
fn part_in_view(view: ViewId) -> Rect {
    let to_view = view.visual_transform().inverse();
    to_view.transform_rect_bbox(view.visual_rect())
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use floem_reactive::{Memo, RwSignal, SignalGet, SignalUpdate};
    use peniko::kurbo::{Point, Rect, Shape};
    use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

    use super::{HideBars, Style, TextArea, TextEdit, VerticalInset};
    use crate::event::{Event, ImeEvent};
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::paint::PaintEntry;
    use crate::view::{IntoView, View, ViewId};
    use crate::views::scroll::ScrollClass;
    use crate::views::{Decorators, Empty, Scroll, Stack};
    use crate::{HasViewId, ParentView};

    use crate::views::TextFieldHandle;

    const WIDTH: f64 = 300.0;
    const NONE: Modifiers = Modifiers::empty();
    /// What is held with the Z that undoes.
    const UNDO: Modifiers = match cfg!(target_os = "macos") {
        true => Modifiers::META,
        false => Modifiers::CONTROL,
    };

    thread_local! {
        /// How often the lines were wrapped to another width.
        pub(super) static WRAPS: Cell<usize> = const { Cell::new(0) };
    }

    struct Area {
        harness: HeadlessHarness,
        id: ViewId,
        scroll: ViewId,
        edit: Rc<RefCell<TextEdit>>,
        bar: Rc<Cell<f64>>,
        text: RwSignal<String>,
    }

    /// An area at the top of a column that is `WIDTH` wide.
    fn area(text: &str, with: impl FnOnce(TextArea) -> TextArea) -> Area {
        area_in(text, with, |area| {
            Stack::vertical()
                .children([area])
                .style(|s| s.width(WIDTH))
                .into_any()
        })
    }

    fn area_in(
        text: &str,
        with: impl FnOnce(TextArea) -> TextArea,
        around: impl FnOnce(TextArea) -> Box<dyn View>,
    ) -> Area {
        let root = TestRoot::new();
        let text = RwSignal::new(text.to_string());
        let area = with(TextArea::new_rw(text));
        let (id, scroll) = (area.view_id(), area.scroll);
        let (edit, bar) = (area.edit.clone(), area.bar.clone());
        let mut harness = HeadlessHarness::new_with_size(root, around(area), 400.0, 600.0);
        harness.rebuild();
        Area {
            harness,
            id,
            scroll,
            edit,
            bar,
            text,
        }
    }

    fn lines(count: usize) -> String {
        let lines: Vec<_> = (0..count).map(|n| format!("line {n}")).collect();
        lines.join("\n")
    }

    impl Area {
        fn rect(&self) -> Rect {
            self.id.visual_rect_no_clip()
        }

        fn height(&self) -> f64 {
            self.rect().height()
        }

        fn row(&self) -> f64 {
            self.edit.borrow().lines().row_height()
        }

        /// What the padding and the border take of the height.
        fn frame(&self) -> f64 {
            self.height() - self.view().height()
        }

        /// The part of the window that the text shows in.
        fn view(&self) -> Rect {
            self.scroll.visual_rect_no_clip()
        }

        fn scrolled(&self) -> f64 {
            self.scroll.child_translation().y
        }

        /// Where the caret is in the window.
        fn caret(&self) -> Rect {
            let origin = self.view().origin() - self.scroll.child_translation();
            self.edit.borrow().caret_rect(origin)
        }

        #[track_caller]
        fn assert_caret_in_view(&self, when: &str) {
            let (caret, view) = (self.caret(), self.view());
            let inside = view.inflate(0.5, 0.5).contains_rect(caret);
            assert!(inside, "{when}: the caret at {caret:?} in {view:?}");
        }

        fn selected(&self) -> std::ops::Range<usize> {
            self.edit.borrow().field().selected().range()
        }

        fn shown_text(&self) -> String {
            self.edit.borrow().text()
        }

        fn key(&mut self, key: NamedKey) {
            self.key_with(key, NONE);
        }

        fn key_with(&mut self, key: NamedKey, held: Modifiers) {
            self.harness
                .key_press(Key::Named(key), Code::Unidentified, held);
        }

        fn focus(&mut self) -> &mut Self {
            let at = self.view().origin() + (3.0, 3.0);
            self.harness.click(at.x, at.y);
            assert!(self.harness.is_focused(self.id));
            self
        }

        fn go_to_end(&mut self) -> &mut Self {
            let len = self.shown_text().len();
            while self.selected() != (len..len) {
                self.key(NamedKey::PageDown);
                self.key(NamedKey::End);
            }
            self
        }

        /// A key that is handled before the views are updated for the one before it.
        fn queue(&mut self, key: Key, held: Modifiers) {
            self.harness.queue_events(true);
            self.harness.key_down(key.clone(), Code::Unidentified, held);
            self.harness.key_up(key, Code::Unidentified, held);
            self.harness.queue_events(false);
        }

        fn preedit(&mut self, text: &str) {
            self.harness.dispatch_event(Event::Ime(ImeEvent::Preedit {
                text: text.to_string(),
                cursor: Some((text.len(), text.len())),
            }));
        }
    }

    #[track_caller]
    fn assert_near(a: f64, b: f64, what: &str) {
        assert!((a - b).abs() < 1.1, "{what}: {a} and {b}");
    }

    #[test]
    fn an_area_is_three_rows_high_or_as_many_as_it_is_told_and_grows() {
        let mut a = area("", |area| area);
        let (row, frame) = (a.row(), a.frame());
        assert!(row > 10.0 && frame > 2.0, "{row} {frame}");
        assert_near(a.height(), 3.0 * row + frame, "empty");
        for count in [1, 3, 4, 9, 2] {
            a.text.set(lines(count));
            a.harness.rebuild();
            let rows = count.max(3) as f64;
            assert_near(a.height(), rows * row + frame, "lines");
            assert_eq!(a.scrolled(), 0.0);
        }
        for rows in [1, 6] {
            let a = area("", |area| area.rows(rows));
            assert_near(a.height(), rows as f64 * row + frame, "told");
        }
    }

    #[test]
    fn an_area_grows_to_its_greatest_height_and_scrolls_then() {
        let mut a = area("", |area| area.style(|s| s.max_height(100.0)));
        a.focus();
        for _ in 0..12 {
            a.key(NamedKey::Enter);
            a.assert_caret_in_view("after a break");
        }
        assert_eq!(a.height(), 100.0);
        let hidden = 13.0 * a.row() - a.view().height();
        assert_near(a.scrolled(), hidden, "at the end");
    }

    /// The room of a break at the end is there before a letter is.
    #[test]
    fn a_break_at_the_end_has_a_row() {
        let mut a = area("a\nb\nc", |area| area);
        let before = a.height();
        a.focus().go_to_end();
        a.key(NamedKey::Enter);
        assert_eq!(a.text.get_untracked(), "a\nb\nc\n");
        assert_near(a.height(), before + a.row(), "one row more");
        a.assert_caret_in_view("in the empty row");
    }

    #[test]
    fn an_area_that_nothing_gives_a_width_is_20_digits_wide_whatever_its_text() {
        let in_a_row = |area: TextArea| {
            Stack::horizontal()
                .children([area])
                .style(|s| s.items_start())
                .into_any()
        };
        let width = |text: &str| area_in(text, |area| area, in_a_row).rect().width();
        let empty = width("");
        let a = area_in("", |area| area, in_a_row);
        let digits = a.edit.borrow().lines().width_of(&"0".repeat(20));
        let around = a.rect().width() - a.view().width();
        assert_near(empty, digits + super::CARET_ROOM + around, "20 digits");
        assert_eq!(width("a"), empty);
        assert_eq!(width(&"some words ".repeat(40)), empty);
    }

    #[test]
    fn the_text_wraps_to_the_width_and_the_caret_shows_at_the_end_of_a_full_row() {
        let mut a = area("", |area| area.style(|s| s.max_height(100.0)));
        a.focus();
        for n in 0..200 {
            a.harness.type_text("m");
            assert_eq!(a.rect().width(), WIDTH);
            a.assert_caret_in_view(&format!("{n} letters"));
        }
        assert!(a.edit.borrow().lines().row_count() > 4);
    }

    #[test]
    fn a_change_is_told_and_the_value_wins_when_it_is_set() {
        // An app that does nothing.
        let told = Rc::new(RefCell::new(Vec::new()));
        let root = TestRoot::new();
        let value = RwSignal::new("a".to_string());
        let make = |area: TextArea| {
            let edit = area.edit.clone();
            let mut harness =
                HeadlessHarness::new_with_size(root, area.style(|s| s.width(WIDTH)), 400.0, 300.0);
            harness.rebuild();
            harness.click(WIDTH - 20.0, 10.0);
            (harness, edit)
        };
        let area = TextArea::new(move || value.get()).on_change({
            let told = told.clone();
            move |text| {
                told.borrow_mut().push(text.clone());
                if text.contains('x') {
                    // An app that refuses.
                    value.set(value.get_untracked());
                }
            }
        });
        let (mut harness, edit) = make(area);
        harness.type_text("b");
        assert_eq!(*told.borrow(), ["ab"], "a click is at the end of the row");
        assert_eq!(edit.borrow().text(), "ab");
        harness.type_text("x");
        assert_eq!(*told.borrow(), ["ab", "abx"]);
        assert_eq!(edit.borrow().text(), "a", "the old value, set again");
        value.set("c".to_string());
        harness.rebuild();
        assert_eq!(edit.borrow().text(), "c");
        assert_eq!(told.borrow().len(), 2, "the app's own change is not told");
    }

    /// The window hands on all keys that wait, and updates the views then.
    #[test]
    fn keys_that_wait_for_one_update_do_what_they_do_one_by_one() {
        type App = fn(&str, String) -> String;
        let apps: [(&str, App); 3] = [
            ("takes all", |_, new| new),
            ("refuses", |old, new| {
                let is_fine = new.chars().all(|c| c.is_ascii_digit() || c == '\n');
                if is_fine { new } else { old.to_string() }
            }),
            ("changes", |_, new| new.replace('a', "aa").to_uppercase()),
        ];
        let named = |key| (Key::Named(key), NONE);
        let letter = |key: &str| (Key::Character(key.into()), NONE);
        let keys = [
            letter("4"),
            letter("a"),
            letter("5"),
            named(NamedKey::ArrowLeft),
            letter("6"),
            letter("b"),
            named(NamedKey::Enter),
            letter("7"),
            named(NamedKey::Backspace),
            letter("8"),
            named(NamedKey::End),
            letter("9"),
        ];
        for (what, app) in apps {
            let run = |updates: bool| {
                let value = RwSignal::new("12".to_string());
                let mut a = area_in(
                    "",
                    |_| {
                        TextArea::new(move || value.get())
                            .on_change(move |new| value.set(app(&value.get_untracked(), new)))
                    },
                    |area| area.into_any(),
                );
                a.focus().key(NamedKey::End);
                let mut seen = Vec::new();
                for (key, held) in keys.iter().cloned() {
                    a.queue(key, held);
                    if updates {
                        a.harness.rebuild();
                    }
                }
                a.harness.rebuild();
                seen.push((a.shown_text(), a.selected(), value.get_untracked()));
                for _ in 0..12 {
                    a.queue(Key::Character("z".into()), UNDO);
                    a.harness.rebuild();
                    seen.push((a.shown_text(), a.selected(), value.get_untracked()));
                }
                seen
            };
            assert_eq!(run(false), run(true), "an app that {what}");
        }
    }

    #[test]
    fn a_message_that_enter_sends_leaves_the_area_to_the_keys_that_wait() {
        let run = |updates: bool| {
            let sent = Rc::new(RefCell::new(Vec::new()));
            let text = Rc::new(Cell::new(None));
            let mut a = area("", |area| {
                let (sent, text) = (sent.clone(), text.clone());
                area.on_enter(move |message| {
                    sent.borrow_mut().push(message);
                    let text: RwSignal<String> = text.get().unwrap();
                    text.set(String::new());
                })
            });
            text.set(Some(a.text));
            a.focus();
            for letter in "one\ntwo\nx".chars() {
                let key = match letter {
                    '\n' => Key::Named(NamedKey::Enter),
                    _ => Key::Character(letter.to_string()),
                };
                a.queue(key, NONE);
                if updates {
                    a.harness.rebuild();
                }
            }
            a.harness.rebuild();
            let mut seen = vec![(a.shown_text(), a.selected(), a.text.get_untracked())];
            for _ in 0..3 {
                a.queue(Key::Character("z".into()), UNDO);
                a.harness.rebuild();
                seen.push((a.shown_text(), a.selected(), a.text.get_untracked()));
            }
            (sent.take(), seen)
        };
        let (sent, seen) = run(false);
        assert_eq!(sent, ["one", "two"]);
        let shown: Vec<_> = seen.iter().map(|(text, ..)| text.as_str()).collect();
        assert_eq!(shown, ["x", "", "", ""], "what was sent does not come back");
        assert_eq!((sent, seen), run(true));
    }

    #[test]
    fn a_memo_between_does_not_tell_of_the_same_value() {
        let root = TestRoot::new();
        let value = RwSignal::new("a".to_string());
        let memo = Memo::new(move |_| value.get());
        let area = TextArea::new(move || memo.get())
            .on_change(move |_| value.set("a".to_string()))
            .style(|s| s.width(WIDTH));
        let edit = area.edit.clone();
        let mut harness = HeadlessHarness::new_with_size(root, area, 400.0, 300.0);
        harness.rebuild();
        harness.click(WIDTH - 20.0, 10.0);
        harness.type_text("b");
        assert_eq!(edit.borrow().text(), "ab");
    }

    #[test]
    fn enter_breaks_the_line_or_is_told_and_shift_enter_breaks_it_then() {
        let mut a = area("a", |area| area);
        a.focus().go_to_end();
        a.key(NamedKey::Enter);
        assert_eq!(a.text.get_untracked(), "a\n");

        let entered = Rc::new(RefCell::new(Vec::new()));
        let mut a = area("a", |area| {
            let entered = entered.clone();
            area.on_enter(move |text| entered.borrow_mut().push(text))
        });
        a.focus().go_to_end();
        a.key(NamedKey::Enter);
        assert_eq!(*entered.borrow(), ["a"]);
        assert_eq!(a.text.get_untracked(), "a");
        a.key_with(NamedKey::Enter, Modifiers::SHIFT);
        assert_eq!(a.text.get_untracked(), "a\n");
        assert_eq!(entered.borrow().len(), 1);
    }

    #[test]
    fn enter_with_another_key_held_goes_on() {
        let seen = Rc::new(Cell::new(0));
        let entered = Rc::new(Cell::new(0));
        let mut a = area_in(
            "a",
            |area| {
                let entered = entered.clone();
                area.on_enter(move |_| entered.set(entered.get() + 1))
            },
            |area| {
                let seen = seen.clone();
                Stack::vertical()
                    .children([area])
                    .on_event_cont(crate::event::listener::KeyDown, move |_, event| {
                        if event.key == Key::Named(NamedKey::Enter) {
                            seen.set(seen.get() + 1);
                        }
                    })
                    .into_any()
            },
        );
        a.focus();
        for (n, held) in [Modifiers::CONTROL, Modifiers::ALT, Modifiers::META]
            .into_iter()
            .enumerate()
        {
            a.key_with(NamedKey::Enter, held);
            assert_eq!((seen.get(), entered.get()), (n + 1, 0), "{held:?}");
        }
        assert_eq!(a.text.get_untracked(), "a");
        a.key(NamedKey::Enter);
        assert_eq!(
            (seen.get(), entered.get()),
            (3, 1),
            "Enter alone is used up"
        );
    }

    /// Enter takes what an input method offers.
    #[test]
    fn enter_is_the_input_methods_while_it_shows_text() {
        let entered = Rc::new(Cell::new(0));
        let mut a = area("", |area| {
            let entered = entered.clone();
            area.on_enter(move |_| entered.set(entered.get() + 1))
        });
        a.focus();
        a.preedit("ni");
        a.key(NamedKey::Enter);
        assert_eq!(entered.get(), 0);
        a.harness
            .dispatch_event(Event::Ime(ImeEvent::Commit("你".to_string())));
        assert_eq!(a.text.get_untracked(), "你");
        a.key(NamedKey::Enter);
        assert_eq!(entered.get(), 1);
    }

    #[test]
    fn tab_moves_the_focus_through_one_stop_and_selects_nothing() {
        let ids = Rc::new(RefCell::new(Vec::new()));
        let mut a = area_in(
            "some text",
            |area| area,
            |area| {
                let stop = || Empty::new().style(|s| s.size(10.0, 10.0).keyboard_navigable());
                let (before, after) = (stop(), stop());
                *ids.borrow_mut() = vec![before.view_id(), area.view_id(), after.view_id()];
                Stack::vertical()
                    .children([before.into_any(), area.into_any(), after.into_any()])
                    .into_any()
            },
        );
        for id in ids.take() {
            a.key(NamedKey::Tab);
            assert!(a.harness.is_focused(id));
        }
        a.key_with(NamedKey::Tab, Modifiers::SHIFT);
        assert!(a.harness.is_focused(a.id));
        assert!(a.selected().is_empty());
        assert_eq!(a.text.get_untracked(), "some text");
    }

    #[test]
    fn home_end_and_the_page_keys_move_the_caret_and_it_stays_in_view() {
        let text = lines(60);
        let mut a = area(&text, |area| area.style(|s| s.max_height(150.0)));
        a.focus();
        let page = (a.view().height() / a.row()) as usize;
        a.key(NamedKey::End);
        assert_eq!(a.selected(), 6..6);
        assert_eq!(a.scrolled(), 0.0, "End is not the scroll view's");
        let row = |a: &Area| text[..a.selected().start].matches('\n').count();
        let mut before = row(&a);
        a.key(NamedKey::PageDown);
        assert!(
            (page - 1..=page).contains(&(row(&a) - before)),
            "{}",
            row(&a)
        );
        while row(&a) < 59 {
            before = row(&a);
            a.key(NamedKey::PageDown);
            assert!(row(&a) > before);
            a.assert_caret_in_view("a page down");
        }
        a.key(NamedKey::Home);
        assert_eq!(a.selected().start, text.rfind('\n').unwrap() + 1);
        a.key(NamedKey::PageUp);
        a.assert_caret_in_view("a page up");
        for _ in 0..60 {
            a.key(NamedKey::ArrowUp);
            a.assert_caret_in_view("a row up");
        }
        assert_eq!((row(&a), a.scrolled()), (0, 0.0));
    }

    #[test]
    fn a_key_brings_a_caret_back_that_can_go_no_further() {
        let mut a = area(&lines(60), |area| area.style(|s| s.max_height(150.0)));
        a.focus().go_to_end();
        for key in [NamedKey::End, NamedKey::PageDown, NamedKey::ArrowDown] {
            a.harness.scroll_up(50.0, 50.0, 5000.0);
            assert_eq!(a.scrolled(), 0.0);
            a.key(key);
            a.assert_caret_in_view(&format!("{key:?}"));
        }
    }

    /// At the edge the text fits in rows of the whole width, and in those that end at the bar not.
    #[test]
    fn the_rows_end_at_the_scroll_bar_while_there_is_one() {
        let max = 100.0;
        let mut a = area("", |area| area.style(move |s| s.max_height(max)));
        let digits = |a: &Area, count: usize| a.edit.borrow().lines().width_of(&"1".repeat(count));
        let in_a_row = (1..)
            .take_while(|count| digits(&a, *count) <= a.view().width() - super::CARET_ROOM)
            .last()
            .unwrap();
        let fit = ((max - a.frame()) / a.row()) as usize;
        let mut set = |lines: usize| {
            a.text.set(vec!["1".repeat(in_a_row); lines].join("\n"));
            a.harness.rebuild();
            let state = (a.edit.borrow().lines().row_count(), a.bar.get() > 0.0);
            let right = a.view().x1 - a.bar.get();
            for _ in 0..3 {
                a.harness.rebuild();
                let rows = a.edit.borrow().lines().row_count();
                assert_eq!((rows, a.bar.get() > 0.0), state, "it stays");
            }
            let line = a.edit.borrow().lines().size().width;
            assert!(a.view().x0 + line <= right, "{line} up to {right}");
            state
        };
        assert_eq!(set(fit), (fit, false));
        assert_eq!(set(fit + 1), (2 * (fit + 1), true));
        assert_eq!(set(fit), (2 * fit, true), "the rows need it now");
        assert_eq!(set(1), (1, false));
        assert_eq!(set(fit), (fit, false));

        let inset = |inset: f64| {
            let look = move |s: Style| {
                s.max_height(max)
                    .class(ScrollClass, |s| s.set(VerticalInset, inset))
            };
            area(&lines(20), |area| area.style(look)).bar.get()
        };
        assert_near(inset(9.0), inset(0.0) + 9.0, "moved in from the edge");

        let hidden = move |s: Style| {
            s.max_height(max)
                .class(ScrollClass, |s| s.set(HideBars, true))
        };
        let a = area(&lines(20), |area| area.style(hidden));
        assert_eq!(a.bar.get(), 0.0);
    }

    /// The area has no greatest height, and the scroll view around it is what scrolls.
    #[test]
    fn the_caret_is_in_view_in_a_scroll_view_around_the_area() {
        let outer = Rc::new(Cell::new(None));
        let mut a = area_in(
            &lines(60),
            |area| area.style(|s| s.flex_shrink(0.0)),
            |area| {
                let content = Stack::vertical().children([area]).style(|s| s.width(WIDTH));
                let scroll = Scroll::new(content).style(|s| s.size(WIDTH, 200.0));
                outer.set(Some(scroll.view_id()));
                scroll.into_any()
            },
        );
        let view = outer.get().unwrap().visual_rect_no_clip();
        assert!(a.height() > 800.0);
        a.focus();
        for key in [NamedKey::ArrowDown, NamedKey::ArrowUp] {
            for _ in 0..59 {
                a.key(key);
                let caret = a.caret();
                assert!(
                    view.inflate(0.5, 0.5).contains_rect(caret),
                    "{key:?}: {caret:?} in {view:?}"
                );
            }
        }
    }

    /// An area of `lines` with no greatest height in a scroll view that is 200 high, with a button
    /// far below it.
    fn area_in_a_scroll_view(
        count: usize,
        look: impl Fn(Style) -> Style + 'static,
    ) -> (Area, ViewId) {
        let outer = Rc::new(Cell::new(None));
        let a = area_in(
            &lines(count),
            |area| area.style(look),
            |area| {
                let button =
                    Empty::new().style(|s| s.size(WIDTH, 2000.0).flex_shrink(0.0).focusable());
                let content = Stack::vertical()
                    .children([area.into_any(), button.into_any()])
                    .style(|s| s.width(WIDTH));
                let scroll = Scroll::new(content).style(|s| s.size(WIDTH, 200.0));
                outer.set(Some(scroll.view_id()));
                scroll.into_any()
            },
        );
        (a, outer.get().unwrap())
    }

    #[test]
    fn losing_the_focus_scrolls_nothing() {
        let (mut a, outer) = area_in_a_scroll_view(3, |s| s.flex_shrink(0.0));
        a.focus();
        a.harness.scroll_down(50.0, 50.0, 1000.0);
        assert_eq!(outer.child_translation().y, 1000.0);
        a.harness.click(50.0, 100.0);
        assert!(!a.harness.is_focused(a.id));
        assert_eq!(outer.child_translation().y, 1000.0);

        let mut a = area(&lines(60), |area| area.style(|s| s.max_height(100.0)));
        a.focus().go_to_end();
        a.preedit("ni");
        a.harness.scroll_up(50.0, 50.0, 5000.0);
        a.id.clear_focus();
        a.harness.rebuild();
        assert!(!a.harness.is_focused(a.id));
        assert!(a.shown_text().ends_with("59ni"), "it is laid out");
        assert_eq!(a.scrolled(), 0.0);
    }

    #[test]
    fn a_finger_on_a_scrolled_area_leaves_it_where_it_is() {
        let mut a = area(&lines(60), |area| area.style(|s| s.max_height(150.0)));
        a.harness.scroll_down(50.0, 50.0, 300.0);
        let at = a.view().origin() + (100.0, 5.5 * a.row());
        a.harness.touch_down(at.x, at.y);
        assert!(a.harness.is_focused(a.id));
        assert_eq!(a.scrolled(), 300.0);
        a.harness.touch_up(at.x, at.y);
        let row = ((300.0 + 5.5 * a.row()) / a.row()) as usize;
        let before = a.shown_text()[..a.selected().start].matches('\n').count();
        assert_eq!((before, a.scrolled()), (row, 300.0));

        let (mut a, outer) = area_in_a_scroll_view(60, |s| s.flex_shrink(0.0));
        a.harness.scroll_down(50.0, 50.0, 300.0);
        a.harness.touch_down(50.0, 100.0);
        assert!(a.harness.is_focused(a.id));
        assert_eq!(outer.child_translation().y, 300.0);
    }

    #[test]
    fn the_focus_by_tab_shows_the_caret() {
        let mut a = area(&lines(60), |area| area.style(|s| s.max_height(150.0)));
        a.harness.scroll_down(50.0, 50.0, 300.0);
        a.key(NamedKey::Tab);
        assert!(a.harness.is_focused(a.id));
        a.assert_caret_in_view("the focus came by a key");
    }

    #[test]
    fn the_caret_stays_in_view_when_the_app_changes_the_text_its_look_or_the_width() {
        let (width, size) = (RwSignal::new(WIDTH), RwSignal::new(14.0));
        let set_up = |a: &mut Area| {
            width.set(WIDTH);
            size.set(14.0);
            a.text.set("some words ".repeat(20));
            a.harness.rebuild();
            a.focus().go_to_end();
            a.assert_caret_in_view("before");
        };
        let mut a = area("", |area| {
            area.style(move |s| s.max_height(80.0).width(width.get()).font_size(size.get()))
        });
        let change = |a: &Area, what| match what {
            "a longer text" => {
                let longer = "more ".repeat(100) + &a.shown_text();
                a.text.set(longer);
            }
            "another width" => width.set(120.0),
            _ => size.set(28.0),
        };
        for what in ["a longer text", "another width", "a larger font"] {
            set_up(&mut a);
            change(&a, what);
            a.harness.rebuild();
            a.assert_caret_in_view(what);

            // Without the focus the view stays.
            set_up(&mut a);
            a.id.clear_focus();
            a.harness.rebuild();
            a.assert_caret_in_view("without the focus");
            let before = a.scrolled();
            change(&a, what);
            a.harness.rebuild();
            assert_near(a.scrolled(), before, what);
        }
    }

    #[test]
    fn a_change_of_the_app_leaves_the_views_around_where_they_are() {
        let (width, size) = (RwSignal::new(WIDTH), RwSignal::new(14.0));
        let look = move |s: Style| s.flex_shrink(0.0).width(width.get()).font_size(size.get());
        let (mut a, outer) = area_in_a_scroll_view(3, look);
        a.focus();
        a.harness.scroll_down(50.0, 50.0, 1000.0);
        let mut stays = |what: &str, change: &dyn Fn(&mut Area)| {
            change(&mut a);
            a.harness.rebuild();
            assert_eq!(outer.child_translation().y, 1000.0, "{what}");
        };
        stays("a text", &|a| a.text.set("another".to_string()));
        stays("a font", &|_| size.set(28.0));
        stays("a width", &|_| width.set(120.0));
        stays("a window", &|a| {
            a.harness.set_size(350.0, 500.0);
        });
    }

    #[test]
    fn an_area_that_the_user_scrolled_away_from_the_caret_stays_there() {
        let (beside, size) = (RwSignal::new(10.0), RwSignal::new(14.0));
        let mut a = area_in(
            &lines(60),
            |area| {
                area.style(move |s| {
                    s.max_height(100.0)
                        .flex_grow(1.0)
                        .flex_basis(0.0)
                        .font_size(size.get())
                })
            },
            |area| {
                let label = Empty::new().style(move |s| s.width(beside.get()).height(10.0));
                Stack::horizontal()
                    .children([label.into_any(), area.into_any()])
                    .style(|s| s.width(WIDTH))
                    .into_any()
            },
        );
        a.focus().go_to_end();
        a.harness.scroll_up(100.0, 50.0, 5000.0);
        let before = a.rect().width();
        let mut stays = |what: &str, change: &dyn Fn(&Area)| {
            change(&a);
            a.harness.rebuild();
            assert_eq!(a.scrolled(), 0.0, "{what}");
        };
        stays("a width", &|_| beside.set(10.4));
        stays("a font", &|_| size.set(15.0));
        stays("a text", &|a| a.text.set(lines(61)));
        assert!(a.rect().width() < before);
    }

    #[test]
    fn a_drag_of_the_bar_scrolls_and_leaves_the_caret_and_the_focus() {
        let mut a = area(&lines(60), |area| area.style(|s| s.max_height(150.0)));
        a.focus().key(NamedKey::Home);
        let (view, caret) = (a.view(), a.selected());
        a.harness.pointer_down(view.x1 - 3.0, view.y0 + 5.0);
        a.harness.pointer_move(view.x1 - 3.0, view.y0 + 60.0);
        a.harness.pointer_up(view.x1 - 3.0, view.y0 + 60.0);
        assert!(a.scrolled() > 100.0, "{}", a.scrolled());
        assert!(a.harness.is_focused(a.id));
        assert_eq!(a.selected(), caret);
    }

    #[test]
    fn a_key_that_moves_nothing_goes_on_while_the_caret_is_in_view() {
        let seen = Rc::new(Cell::new(0));
        let mut a = area_in(
            "one",
            |area| area,
            |area| {
                let seen = seen.clone();
                Stack::vertical()
                    .children([area])
                    .on_event_cont(crate::event::listener::KeyDown, move |_, _| {
                        seen.set(seen.get() + 1)
                    })
                    .into_any()
            },
        );
        a.focus().key(NamedKey::Home);
        let before = seen.get();
        a.key(NamedKey::ArrowRight);
        assert_eq!(seen.get(), before);
        a.key(NamedKey::Home);
        assert_eq!(seen.get(), before);
        a.key(NamedKey::ArrowUp);
        assert_eq!(seen.get(), before + 1);
    }

    #[test]
    fn an_area_shows_its_text_in_all_of_a_height_that_it_is_given() {
        let a = area("a", |area| area.style(|s| s.height(300.0)));
        assert_eq!(a.height(), 300.0);
        assert!(a.view().height() > 280.0, "{:?}", a.view());
    }

    #[test]
    fn the_caret_is_painted_and_the_input_methods_window_is_at_it() {
        use crate::window::MockWindow;
        use crate::window::handle::WindowHandle;
        use peniko::kurbo::Size;

        let mut a = area("one", |area| area);
        let carets = |a: &mut Area| {
            let size = a.caret().size();
            let record = a.harness.paint_record();
            let is_caret = |entry: &&PaintEntry| match entry {
                PaintEntry::Fill { path, .. } => path.bounding_box().size() == size,
                _ => false,
            };
            record.entries().iter().filter(is_caret).count()
        };
        assert_eq!(carets(&mut a), 0);
        a.focus();
        assert_eq!(carets(&mut a), 1);

        let root = ViewId::new_root();
        crate::window::current::set_current_root(root);
        let area = TextArea::new_rw(RwSignal::new(lines(3)));
        let (id, scroll, edit) = (area.view_id(), area.scroll, area.edit.clone());
        let mut handle = WindowHandle::new_headless(root, area, Size::new(200.0, 100.0), 1.0);
        let window = std::sync::Arc::new(MockWindow::with_ime_cursor_area_refused());
        handle.window = window.clone();
        id.request_focus();
        handle.process_update();
        handle.paint_headless_frame();
        handle.process_update();
        let caret = edit
            .borrow()
            .caret_rect(scroll.visual_rect_no_clip().origin());
        let told = window.take_told();
        let told: Vec<_> = told
            .iter()
            .filter(|told| told.contains("cursor_area: Some"))
            .collect();
        let place = (format!(" x: {:?}", caret.x0), format!(" y: {:?}", caret.y0));
        assert!(
            told.len() == 1 && told[0].contains(&place.0) && told[0].contains(&place.1),
            "{told:?} for {place:?}"
        );
    }

    #[test]
    fn the_input_methods_window_is_at_the_caret_before_the_edit_is_painted() {
        use crate::window::{MockWindow, handle::WindowHandle};
        use peniko::kurbo::Size;
        let root = ViewId::new_root();
        crate::window::current::set_current_root(root);
        let area = TextArea::new_rw(RwSignal::new(lines(3)));
        let (id, scroll) = (area.view_id(), area.scroll);
        let (edit, by_app) = (area.edit.clone(), area.handle());
        let mut handle = WindowHandle::new_headless(root, area, Size::new(200.0, 100.0), 1.0);
        let window = std::sync::Arc::new(MockWindow::with_ime_cursor_area_refused());
        handle.window = window.clone();
        id.request_focus();
        by_app.select_all();
        handle.process_update();
        handle.paint_headless_frame();
        handle.process_update();
        let caret = || {
            let origin = scroll.visual_rect_no_clip().origin();
            edit.borrow().caret_rect(origin)
        };
        let row = caret().height();
        assert!(caret().y0 > 2.0 * row, "at the end of three rows");
        window.take_told();

        // What the letter replaces takes the caret two rows up.
        handle.event(Event::Ime(ImeEvent::Preedit {
            text: "ni".into(),
            cursor: Some((2, 2)),
        }));
        handle.process_update();
        assert!(caret().y0 < row);
        let told = window.take_told();
        let mut places = told.iter().rev();
        let last = places.find(|told| told.contains("cursor_area: Some"));
        let last = last.expect("a place without a paint");
        let y = format!(" y: {:?}", caret().y0);
        assert!(last.contains(&y), "{last} for {y}");
    }

    #[test]
    fn a_caret_that_moves_within_what_is_shown_scrolls_nothing() {
        let mut a = area(&lines(60), |area| area.style(|s| s.max_height(150.0)));
        a.focus();
        a.harness.scroll_down(50.0, 50.0, 300.0);
        let at = a.view().origin() + (100.0, 0.5 * a.row() + 5.0);
        a.harness.click(at.x, at.y);
        let place = a.scrolled();
        let shown = (a.view().height() / a.row()) as usize - 2;
        for key in [NamedKey::ArrowDown, NamedKey::ArrowUp] {
            for _ in 0..shown {
                a.key(key);
                assert_eq!(a.scrolled(), place, "{key:?}");
            }
        }
    }

    #[test]
    fn a_copy_scrolls_nothing() {
        let mut a = area(&lines(60), |area| area.style(|s| s.max_height(150.0)));
        a.focus().go_to_end();
        a.harness.scroll_up(50.0, 50.0, 5000.0);
        let held = match cfg!(target_os = "macos") {
            true => Modifiers::META,
            false => Modifiers::CONTROL,
        };
        let copy = Key::Character("c".into());
        a.harness.key_press(copy, Code::KeyC, held);
        assert_eq!(a.scrolled(), 0.0);
    }

    #[test]
    fn a_page_is_the_part_of_the_area_that_shows() {
        let (mut a, _) = area_in_a_scroll_view(60, |s| s.flex_shrink(0.0));
        a.focus();
        let page = (200.0 / a.row()) as usize;
        let row = |a: &Area| a.shown_text()[..a.selected().start].matches('\n').count();
        a.key(NamedKey::PageDown);
        assert!(
            (page - 1..=page + 1).contains(&row(&a)),
            "{} of {page}",
            row(&a)
        );
        a.key(NamedKey::PageUp);
        assert_eq!(row(&a), 0);
    }

    #[test]
    fn a_tap_places_the_caret_and_a_finger_that_moves_does_not() {
        let mut a = area(&lines(60), |area| area.style(|s| s.max_height(150.0)));
        let at = a.view().origin() + (100.0, 2.5 * a.row());
        a.harness.tap(at.x, at.y);
        assert!(a.harness.is_focused(a.id));
        assert_eq!(a.selected(), 20..20, "the end of the third line");
        a.harness.touch_down(at.x, at.y + 60.0);
        for n in 1..=6 {
            a.harness
                .touch_move(at.x - 95.0 / 6.0 * n as f64, at.y + 60.0 - 10.0 * n as f64);
        }
        a.harness.touch_up(at.x - 95.0, at.y);
        assert_eq!(a.selected(), 20..20);
    }

    #[test]
    fn a_drag_selects_and_scrolls_beyond_the_edge() {
        let mut a = area(&lines(60), |area| area.style(|s| s.max_height(150.0)));
        let view = a.view();
        a.harness.pointer_down(view.x0 + 1.0, view.y0 + 2.0);
        a.harness.pointer_move(view.x0 + 200.0, view.y0 + 2.0);
        assert_eq!(a.selected(), 0..6);
        for n in 0..20 {
            a.harness
                .pointer_move(view.x0 + 200.0, view.y1 + 20.0 + n as f64);
        }
        assert!(a.scrolled() > 5.0 * a.row(), "{}", a.scrolled());
        assert!(a.selected().end > 60);
        a.harness.pointer_up(view.x0 + 200.0, view.y1 + 40.0);
        let (selected, scrolled) = (a.selected(), a.scrolled());
        a.harness.pointer_move(view.x0, view.y0);
        assert_eq!((a.selected(), a.scrolled()), (selected, scrolled));
    }

    /// A press where only a part of the row shows moves the text, and must not select by that.
    #[test]
    fn a_press_at_the_edge_selects_nothing_when_the_pointer_shakes() {
        let mut a = area(&lines(60), |area| area.style(|s| s.max_height(150.0)));
        let view = a.view();
        for y in [view.y1 - 1.0, view.y0 + 1.0] {
            a.harness.scroll_down(view.x0 + 5.0, view.y0 + 5.0, 7.0);
            a.harness.pointer_down(view.x0 + 20.0, y);
            a.harness.pointer_move(view.x0 + 20.0, y);
            assert!(a.selected().is_empty(), "{:?} at {y}", a.selected());
            a.harness.pointer_up(view.x0 + 20.0, y);
        }
    }

    #[test]
    fn a_wheel_goes_on_to_the_view_around_at_the_end() {
        let outer = Rc::new(Cell::new(None));
        let mut a = area_in(
            &lines(20),
            |area| area.style(|s| s.max_height(100.0).flex_shrink(0.0)),
            |area| {
                let below = Empty::new().style(|s| s.height(1000.0).flex_shrink(0.0));
                let content = Stack::vertical()
                    .children([area.into_any(), below.into_any()])
                    .style(|s| s.width(WIDTH));
                let scroll = Scroll::new(content).style(|s| s.size(WIDTH, 200.0));
                outer.set(Some(scroll.view_id()));
                scroll.into_any()
            },
        );
        let outer = outer.get().unwrap();
        a.harness.scroll_down(50.0, 50.0, 1000.0);
        assert!(a.scrolled() > 100.0);
        assert_eq!(outer.child_translation().y, 0.0);
        a.harness.scroll_down(50.0, 50.0, 30.0);
        assert_eq!(outer.child_translation().y, 30.0);
    }

    #[test]
    fn a_disabled_area_takes_nothing() {
        let mut a = area("a", |area| area.style(|s| s.set_disabled(true)));
        a.harness.click(20.0, 10.0);
        assert!(!a.harness.is_focused(a.id));
        a.harness.type_text("b");
        a.key(NamedKey::Tab);
        assert!(!a.harness.is_focused(a.id));
        assert_eq!(a.text.get_untracked(), "a");
    }

    /// The input method's window can be up on Enter and Escape: both are its keys then.
    #[test]
    fn enter_and_escape_in_a_preedit_reach_no_other_view() {
        let keys = Rc::new(RefCell::new(Vec::new()));
        let mut a = area_in(
            "one",
            |area| area,
            |area| {
                let keys = keys.clone();
                Stack::vertical()
                    .children([area])
                    .on_event_cont(crate::event::listener::KeyDown, move |_, event| {
                        keys.borrow_mut().push(event.key.clone())
                    })
                    .into_any()
            },
        );
        a.focus();
        a.preedit("ni");
        a.key(NamedKey::Enter);
        assert!(a.edit.borrow().is_composing());
        assert_eq!(a.text.get_untracked(), "one", "no break");
        a.key(NamedKey::Escape);
        assert!(!a.edit.borrow().is_composing());
        assert!(a.harness.is_focused(a.id));
        assert_eq!(*keys.borrow(), []);
        // With nothing composed it is no key of the area's.
        a.key(NamedKey::Escape);
        assert_eq!(*keys.borrow(), [Key::Named(NamedKey::Escape)]);
        assert!(a.harness.is_focused(a.id));
    }

    /// A row keeps the spaces it is wrapped after, however many they are.
    #[test]
    fn the_caret_behind_spaces_at_a_rows_end_stays_in_the_area() {
        let mut a = area("", |area| area);
        a.focus();
        a.harness.type_text("word");
        for n in 0..200 {
            a.harness.type_text(" ");
            a.assert_caret_in_view(&format!("{n} spaces"));
            let sideways = a.scroll.child_translation().x;
            assert_eq!(sideways, 0.0, "{n} spaces");
        }
        assert!(a.caret().x0 > a.view().x1 - 10.0);

        // They reach out on the left in a line from right to left.
        let mut a = area("", |area| area);
        a.focus();
        a.harness.type_text("ש");
        for n in 0..200 {
            a.harness.type_text(" ");
            a.assert_caret_in_view(&format!("{n} spaces after ש"));
        }
        assert!(a.caret().x0 < a.view().x0 + 10.0);
    }

    #[test]
    fn a_placeholder_shows_till_there_is_text() {
        let mut a = area("", |area| area.placeholder("Message"));
        let shows = |a: &Area| a.edit.borrow().shows_placeholder();
        assert!(shows(&a));
        a.focus();
        assert!(shows(&a), "the caret is before it");
        a.harness.type_text("b");
        assert!(!shows(&a));
        a.key(NamedKey::Backspace);
        assert!(shows(&a));
    }

    #[test]
    fn a_view_of_many_lines_paints_those_that_show() {
        let draws = |count| {
            let mut a = area(&lines(count), |area| area.style(|s| s.max_height(150.0)));
            let record = a.harness.paint_record();
            record.entries().len()
        };
        assert_eq!(draws(2000), draws(100));

        let draws = |count| {
            let around = |area| Scroll::new(area).style(|s| s.size(WIDTH, 150.0)).into_any();
            let mut a = area_in(&lines(count), |area| area, around);
            a.harness.paint_record().entries().len()
        };
        assert_eq!(draws(2000), draws(100), "in a scroll view");
    }

    /// Layout asks for sizes in other widths than the one that counts.
    #[test]
    fn a_layout_wraps_the_lines_once() {
        let mut a = area(&lines(20), |area| area);
        a.focus();
        WRAPS.set(0);
        a.harness.type_text("x");
        a.key(NamedKey::Enter);
        a.key(NamedKey::ArrowDown);
        assert_eq!(WRAPS.get(), 0);
    }

    /// The model is a plain string and the two ends of a selection.
    #[test]
    fn an_area_does_at_random_what_a_plain_text_does() {
        let steps = std::env::var("FLOEM_AREA_STEPS").map_or(1500, |n| n.parse().unwrap());
        for seed in 1..4u64 {
            let mut state = seed;
            let mut below = move |n: usize| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((state >> 33) as usize) % n
            };
            let width = RwSignal::new(WIDTH);
            let mut a = area("", |area| {
                area.style(move |s| s.max_height(120.0).width(width.get()))
            });
            a.focus();
            let mut text = String::new();
            let mut at = 0..0;
            for step in 0..steps {
                let replace = |text: &mut String, at: &mut std::ops::Range<usize>, with: &str| {
                    text.replace_range(at.clone(), with);
                    *at = at.start + with.len()..at.start + with.len();
                };
                let mut shows_caret = true;
                let showed_caret = a.view().inflate(0.5, 0.5).contains_rect(a.caret());
                // The views are not updated between some of the keys.
                let waits = below(3) > 0;
                let press = |a: &mut Area, key: NamedKey, held| match waits {
                    true => a.queue(Key::Named(key), held),
                    false => a.key_with(key, held),
                };
                let did = match below(12) {
                    0..4 => {
                        let typed = ["a", "word ", "é", "你", "ש"][below(5)];
                        match waits {
                            true => a.queue(Key::Character(typed.into()), NONE),
                            false => {
                                a.harness.type_text(typed);
                            }
                        }
                        replace(&mut text, &mut at, typed);
                        format!("type {typed}")
                    }
                    4 => {
                        press(&mut a, NamedKey::Enter, NONE);
                        replace(&mut text, &mut at, "\n");
                        "break".to_string()
                    }
                    5 => {
                        press(&mut a, NamedKey::Backspace, NONE);
                        shows_caret = at != (0..0);
                        if at.is_empty() {
                            at.start = text[..at.start]
                                .char_indices()
                                .last()
                                .map_or(0, |(start, _)| start);
                        }
                        replace(&mut text, &mut at, "");
                        "backspace".to_string()
                    }
                    6 => {
                        let keys = [
                            NamedKey::ArrowLeft,
                            NamedKey::ArrowRight,
                            NamedKey::ArrowUp,
                            NamedKey::ArrowDown,
                            NamedKey::PageUp,
                            NamedKey::PageDown,
                            NamedKey::Home,
                            NamedKey::End,
                        ];
                        let key = keys[below(8)];
                        let held = [NONE, Modifiers::SHIFT][below(2)];
                        press(&mut a, key, held);
                        at = a.selected();
                        format!("{key:?} with {held:?}")
                    }
                    7 | 8 => {
                        // The keys that waited may have changed the height.
                        a.harness.rebuild();
                        let view = a.view();
                        let mut point = || {
                            // Not on the scroll bar.
                            let (x, y) = (
                                below(view.width() as usize - 12),
                                below(view.height() as usize),
                            );
                            Point::new(view.x0 + x as f64, view.y0 + y as f64)
                        };
                        let (from, to) = (point(), point());
                        a.harness.pointer_down(from.x, from.y);
                        a.harness.pointer_move(to.x, to.y);
                        a.harness.pointer_up(to.x, to.y);
                        at = a.selected();
                        format!("drag from {from:?} to {to:?}")
                    }
                    9 => {
                        text = lines(below(30));
                        a.text.set(text.clone());
                        a.harness.rebuild();
                        at = a.selected();
                        shows_caret = showed_caret;
                        "a value".to_string()
                    }
                    10 => {
                        width.set([80.0, 150.0, WIDTH][below(3)]);
                        a.harness.rebuild();
                        shows_caret = showed_caret;
                        "a width".to_string()
                    }
                    _ => {
                        a.preedit("ni");
                        assert_eq!(a.shown_text(), {
                            let mut text = text.clone();
                            text.replace_range(at.clone(), "");
                            text
                        });
                        a.harness
                            .dispatch_event(Event::Ime(ImeEvent::Commit("你".to_string())));
                        replace(&mut text, &mut at, "你");
                        "an input method".to_string()
                    }
                };
                let when = format!("seed {seed}, step {step}, {did}");
                assert_eq!(a.shown_text(), text, "{when}");
                assert_eq!(a.text.get_untracked(), text, "{when}");
                assert_eq!(a.selected(), at, "{when}");
                assert!(text.is_char_boundary(at.start) && text.is_char_boundary(at.end));
                if waits && step + 1 < steps {
                    continue;
                }
                a.harness.rebuild();
                assert_eq!(a.shown_text(), text, "{when}, updated");
                assert_eq!(a.selected(), at, "{when}, updated");
                if shows_caret {
                    a.assert_caret_in_view(&when);
                }
                let rows = a.edit.borrow().lines().size().height;
                let content = rows.max(3.0 * a.row()) + a.frame();
                assert_near(a.height(), content.min(120.0), &when);
            }
        }
    }

    #[test]
    fn a_right_click_leaves_the_selection_it_is_in_and_else_puts_the_caret_there() {
        let mut a = area("one two\nthree", |area| area);
        a.focus();
        let caret_at = |a: &Area, offset| {
            let edit = a.edit.borrow();
            let caret = edit
                .lines()
                .caret(offset, crate::text::Affinity::Downstream);
            a.view().origin() + (caret.x, (caret.top + caret.bottom) / 2.0)
        };
        let word = caret_at(&a, 5);
        a.harness.double_click(word.x, word.y);
        assert_eq!(a.selected(), 4..7);
        a.harness.secondary_click(word.x + 2.0, word.y);
        assert_eq!(a.selected(), 4..7, "in it");
        let below = caret_at(&a, 10);
        a.harness.secondary_click(below.x, below.y);
        assert_eq!(a.selected(), 10..10, "outside of it");

        let mut a = area("one two", |area| area);
        a.harness.secondary_click(word.x, word.y);
        assert_eq!(a.selected(), 5..5);
        assert!(a.harness.is_focused(a.id));
    }

    #[test]
    fn a_handle_does_what_the_keys_do_and_tells_of_it() {
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        use crate::Clipboard;
        let told = Rc::new(RefCell::new(Vec::new()));
        let mut handle = None;
        let mut a = area("one two", |area| {
            handle = Some(area.handle());
            let told = told.clone();
            area.on_change(move |text| told.borrow_mut().push(text))
        });
        let handle = handle.unwrap();
        a.focus();
        let selected = |a: &mut Area| {
            a.harness.rebuild();
            a.selected()
        };
        handle.select_all();
        assert_eq!(selected(&mut a), 0..7);
        handle.copy();
        a.harness.rebuild();
        assert_eq!(Clipboard::get_contents().unwrap(), "one two");
        assert_eq!(*told.borrow(), [""; 0], "nothing is changed yet");
        handle.cut();
        a.harness.rebuild();
        assert_eq!(a.text.get_untracked(), "");
        handle.paste();
        handle.paste();
        a.harness.rebuild();
        assert_eq!(a.text.get_untracked(), "one twoone two");
        handle.undo();
        a.harness.rebuild();
        assert_eq!(a.text.get_untracked(), "one two");
        handle.redo();
        a.harness.rebuild();
        assert_eq!(a.text.get_untracked(), "one twoone two");
        assert_eq!(
            *told.borrow(),
            ["", "one two", "one twoone two", "one two", "one twoone two"]
        );
    }

    /// As the key does, though the value it is answered with is set in another way.
    #[test]
    fn what_a_handle_pastes_and_the_app_changes_is_undone_in_one() {
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        let mut handle = None;
        let text = Rc::new(Cell::new(None));
        let mut a = area("", |area| {
            handle = Some(area.handle());
            let text = text.clone();
            area.on_change(move |typed| {
                let signal: RwSignal<String> = text.get().unwrap();
                signal.set(typed.to_uppercase());
            })
        });
        text.set(Some(a.text));
        a.focus();
        crate::Clipboard::set_contents("ab".to_string()).unwrap();
        handle.unwrap().paste();
        a.harness.rebuild();
        assert_eq!(a.shown_text(), "AB");
        handle.unwrap().undo();
        a.harness.rebuild();
        assert_eq!(a.shown_text(), "");
    }

    #[test]
    fn a_handle_brings_the_caret_into_view() {
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        let mut handle = None;
        let mut a = area(&lines(40), |area| {
            handle = Some(area.handle());
            area.style(|s| s.max_height(100.0))
        });
        a.focus();
        crate::Clipboard::set_contents(lines(20)).unwrap();
        handle.unwrap().paste();
        a.harness.rebuild();
        a.assert_caret_in_view("pasted");
        assert!(a.scrolled() > 0.0);
    }

    #[test]
    fn a_handle_moves_the_caret_to_the_end() {
        let told = Rc::new(Cell::new(0));
        let mut handle = None;
        let disabled = RwSignal::new(false);
        let mut a = area(&lines(40), |area| {
            handle = Some(area.handle());
            let told = told.clone();
            area.style(move |s| s.max_height(100.0).set_disabled(disabled.get()))
                .on_change(move |_| told.set(told.get() + 1))
        });
        let handle = handle.unwrap();
        let end = |a: &Area| a.text.get_untracked().len();
        a.focus();
        for what in ["from the start", "with all selected"] {
            handle.move_to_end();
            a.harness.rebuild();
            assert_eq!(a.selected(), end(&a)..end(&a), "{what}");
            a.assert_caret_in_view(what);
            handle.select_all();
        }
        a.text.set("set beside it".to_string());
        handle.move_to_end();
        a.harness.rebuild();
        assert_eq!(a.selected(), 13..13);
        disabled.set(true);
        a.text.set(lines(30));
        handle.select_all();
        a.harness.rebuild();
        assert_eq!(a.selected(), 0..end(&a));
        handle.move_to_end();
        a.harness.rebuild();
        assert_eq!(a.selected(), end(&a)..end(&a), "disabled");
        assert_eq!(told.get(), 0, "it changes nothing");
    }

    #[test]
    fn a_handle_tells_and_sets_what_is_selected() {
        use crate::reactive::Effect;
        let told = Rc::new(Cell::new(0));
        let mut handle = None;
        let disabled = RwSignal::new(false);
        let mut a = area("one two", |area| {
            handle = Some(area.handle());
            let told = told.clone();
            area.style(move |s| s.set_disabled(disabled.get()))
                .on_change(move |_| told.set(told.get() + 1))
        });
        let handle = handle.unwrap();
        assert_eq!(handle.selection(), 0..0);
        let select = |a: &mut Area, range: std::ops::Range<usize>| {
            handle.select(range);
            a.harness.rebuild();
            assert_eq!(handle.selection(), a.selected());
            handle.selection()
        };
        assert_eq!(select(&mut a, 4..7), 4..7, "without the focus");
        a.focus();
        assert_eq!(select(&mut a, 0..3), 0..3);
        a.key_with(NamedKey::ArrowRight, Modifiers::SHIFT);
        a.harness.rebuild();
        assert_eq!(handle.selection(), 0..4, "the caret was at its end");
        assert_eq!(select(&mut a, 2..2), 2..2);
        assert_eq!(select(&mut a, 4..100), 4..7);
        assert_eq!(select(&mut a, 100..200), 7..7);
        assert_eq!(told.get(), 0, "it changes nothing");

        // A flag is one letter of eight bytes, and the accent joins the letter before it.
        a.text.set("e\u{301}\u{1f1e9}\u{1f1ea}x".to_string());
        a.harness.rebuild();
        for (asked, selected) in [
            (0..3, 0..3),
            (1..1, 0..0),
            (2..2, 0..0),
            (1..2, 0..3),
            (3..4, 3..11),
            (7..12, 3..12),
            (11..12, 11..12),
            (std::ops::Range { start: 12, end: 3 }, 3..3),
        ] {
            assert_eq!(select(&mut a, asked.clone()), selected, "{asked:?}");
        }

        Effect::batch(|| {
            a.text.set("**one** two".to_string());
            handle.select(2..5);
        });
        a.harness.rebuild();
        assert_eq!(handle.selection(), 2..5, "in the text set beside it");
        disabled.set(true);
        a.harness.rebuild();
        assert_eq!(select(&mut a, 8..11), 8..11, "disabled");
    }

    #[test]
    fn a_handle_counts_in_the_text_that_it_gives() {
        use crate::views::TextInput;
        let own = "\r\n\u{e9}t\u{e9}\r\rtwo\n";
        for (is_area, range, held, expected) in [
            (
                true,
                1..6,
                "\n\u{e9}t\u{e9}\n\ntwo\n",
                "\n**\u{e9}t\u{e9}**\n\ntwo\n",
            ),
            (false, 0..5, "\u{e9}t\u{e9}  two", "**\u{e9}t\u{e9}**  two"),
        ] {
            let root = TestRoot::new();
            let value = RwSignal::new(own.to_string());
            let (view, handle) = match is_area {
                true => {
                    let area = TextArea::new_rw(value);
                    let handle = area.handle();
                    (area.into_any(), handle)
                }
                false => {
                    let input = TextInput::new_rw(value);
                    let handle = input.handle();
                    (input.into_any(), handle)
                }
            };
            let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
            harness.rebuild();
            assert_eq!(handle.text(), held);
            assert_eq!(value.get_untracked(), own, "nothing is edited");
            handle.select(range);
            harness.rebuild();
            // As in the example of `select`.
            let selected = handle.selection();
            let mut text = handle.text();
            text.insert_str(selected.end, "**");
            text.insert_str(selected.start, "**");
            value.set(text);
            handle.select(selected.start + 2..selected.end + 2);
            harness.rebuild();
            assert_eq!(value.get_untracked(), expected);
            assert_eq!(handle.text(), expected);
            assert_eq!(&handle.text()[handle.selection()], "\u{e9}t\u{e9}");
        }
    }

    #[test]
    fn a_handle_that_selects_has_the_end_in_view() {
        let mut handle = None;
        let mut a = area(&lines(40), |area| {
            handle = Some(area.handle());
            area.style(|s| s.max_height(100.0))
        });
        let handle = handle.unwrap();
        a.focus();
        let end = a.text.get_untracked().len();
        handle.select(3..end);
        a.harness.rebuild();
        a.assert_caret_in_view("the end");
        let down = a.scrolled();
        assert!(down > 0.0);
        handle.select(0..3);
        a.harness.rebuild();
        a.assert_caret_in_view("the start");
        assert!(a.scrolled() < down);

        a.harness.scroll_down(10.0, 10.0, 5000.0);
        a.harness.settle().unwrap();
        assert!(a.scrolled() > 0.0);
        handle.select(0..3);
        a.harness.rebuild();
        a.assert_caret_in_view("selected already");
    }

    #[test]
    fn a_handle_that_selects_takes_what_is_composed() {
        let mut handle = None;
        let mut a = area("one ", |area| {
            handle = Some(area.handle());
            area
        });
        let handle = handle.unwrap();
        a.focus();
        a.preedit("ni");
        assert_eq!(handle.selection(), 0..0);
        handle.select(0..3);
        a.harness.rebuild();
        assert!(!a.edit.borrow().is_composing());
        assert_eq!(a.text.get_untracked(), "nione ");
        assert_eq!(handle.selection(), 2..5);
        handle.undo();
        a.harness.rebuild();
        assert_eq!(a.text.get_untracked(), "one ");
    }

    #[test]
    fn a_handle_selects_in_the_text_that_has_nothing_composed() {
        for (asked, selected) in [
            (8..13, "three"),
            (0..3, "one"),
            (4..7, "two"),
            (0..4, "one "),
            (0..7, "one nitwo"),
            (0..100, "one nitwo three"),
        ] {
            let mut handle = None;
            let mut a = area("one two three", |area| {
                handle = Some(area.handle());
                area
            });
            let handle = handle.unwrap();
            a.focus();
            handle.select(4..4);
            a.harness.rebuild();
            a.preedit("ni");
            assert_eq!(handle.text(), "one two three");
            handle.select(asked.clone());
            a.harness.rebuild();
            assert_eq!(handle.text(), "one nitwo three");
            assert_eq!(&handle.text()[handle.selection()], selected, "{asked:?}");
        }

        for (asked, caret) in [(0, 0), (4, 6), (7, 9), (100, 15)] {
            let mut handle = None;
            let mut a = area("one two three", |area| {
                handle = Some(area.handle());
                area
            });
            let handle = handle.unwrap();
            a.focus();
            handle.select(4..4);
            a.harness.rebuild();
            a.preedit("ni");
            handle.select(asked..asked);
            a.harness.rebuild();
            assert_eq!(handle.selection(), caret..caret, "{asked}");
        }
    }

    #[test]
    fn a_listener_of_a_change_can_ask_what_is_selected() {
        let seen = Rc::new(Cell::new(None));
        let mut a = area("one", |area| {
            let (handle, seen) = (area.handle(), seen.clone());
            area.on_change(move |_| seen.set(Some(handle.selection())))
        });
        a.focus().go_to_end();
        a.queue(Key::Character("x".into()), NONE);
        a.harness.rebuild();
        assert_eq!(seen.take(), Some(4..4));
    }

    #[test]
    fn a_handle_shows_the_end_where_the_caret_is_already() {
        let mut handle = None;
        let mut a = area(&lines(40), |area| {
            handle = Some(area.handle());
            area.style(|s| s.max_height(100.0))
        });
        a.focus().go_to_end();
        a.harness.scroll_down(10.0, 10.0, -5000.0);
        a.harness.settle().unwrap();
        assert_eq!(a.scrolled(), 0.0);
        handle.unwrap().move_to_end();
        a.harness.rebuild();
        a.assert_caret_in_view("moved to the end");
    }

    #[test]
    fn a_handle_that_moves_the_caret_is_no_step_of_undo_and_takes_what_is_composed() {
        let mut handle = None;
        let mut a = area("one ", |area| {
            handle = Some(area.handle());
            area
        });
        let handle = handle.unwrap();
        a.focus();
        a.preedit("ni");
        handle.move_to_end();
        a.harness.rebuild();
        assert!(!a.edit.borrow().is_composing());
        assert_eq!(a.text.get_untracked(), "nione ");
        assert_eq!(a.selected(), 6..6);
        handle.undo();
        a.harness.rebuild();
        assert_eq!(a.text.get_untracked(), "one ");
    }

    #[test]
    fn a_handle_only_selects_and_copies_in_a_disabled_area() {
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        let disabled = RwSignal::new(true);
        let mut handle = None;
        let mut a = area("one", |area| {
            handle = Some(area.handle());
            area.style(move |s| s.set_disabled(disabled.get()))
        });
        let handle = handle.unwrap();
        handle.select_all();
        handle.cut();
        a.harness.rebuild();
        assert_eq!(a.shown_text(), "one");
        handle.copy();
        a.harness.rebuild();
        assert_eq!(crate::Clipboard::get_contents().unwrap(), "one");
        handle.paste();
        a.harness.rebuild();
        assert_eq!(a.shown_text(), "one");
        disabled.set(false);
        a.harness.rebuild();
        handle.select_all();
        handle.cut();
        a.harness.rebuild();
        assert_eq!(a.text.get_untracked(), "");
    }

    #[test]
    fn an_area_that_is_disabled_ends_what_is_composed_and_tells_of_it() {
        let disabled = RwSignal::new(false);
        let mut a = area("one ", |area| {
            area.style(move |s| s.set_disabled(disabled.get()))
        });
        a.focus().go_to_end();
        a.preedit("ni");
        a.harness.rebuild();
        assert_eq!(a.text.get_untracked(), "one ");
        disabled.set(true);
        a.harness.rebuild();
        assert!(!a.edit.borrow().is_composing());
        assert_eq!(a.shown_text(), "one ni");
        assert_eq!(a.text.get_untracked(), "one ni", "the app is told");
    }

    #[test]
    fn a_value_set_after_an_edit_by_a_handle_leaves_the_app_and_the_area_with_one_text() {
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        let value = RwSignal::new("12".to_string());
        let mut handle = None;
        let mut a = area_in(
            "",
            |_| {
                let area = TextArea::new_rw(value);
                handle = Some(area.handle());
                area
            },
            |area| area.into_any(),
        );
        a.focus();
        crate::Clipboard::set_contents("ab".to_string()).unwrap();
        crate::reactive::Effect::batch(|| {
            handle.unwrap().paste();
            value.set("set".to_string());
        });
        a.harness.rebuild();
        assert_eq!(a.shown_text(), value.get_untracked());
    }

    #[test]
    fn what_a_handle_does_in_one_go_is_undone_as_what_it_does_one_by_one() {
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        crate::Clipboard::set_contents("ab".to_string()).unwrap();
        type App = fn(String) -> String;
        let apps: [(&str, App); 3] = [
            ("takes all", |new| new),
            ("changes", |new| new.replace('a', "aa").to_uppercase()),
            ("cuts", |new| new.chars().take(5).collect()),
        ];
        type Act = fn(&TextFieldHandle);
        let acts: [&[Act]; 5] = [
            &[
                TextFieldHandle::paste,
                TextFieldHandle::paste,
                TextFieldHandle::paste,
            ],
            &[
                TextFieldHandle::select_all,
                TextFieldHandle::cut,
                TextFieldHandle::paste,
            ],
            &[
                TextFieldHandle::select_all,
                TextFieldHandle::paste,
                TextFieldHandle::paste,
            ],
            &[
                TextFieldHandle::paste,
                TextFieldHandle::undo,
                TextFieldHandle::paste,
            ],
            &[
                TextFieldHandle::paste,
                TextFieldHandle::select_all,
                TextFieldHandle::cut,
            ],
        ];
        for (n, ((what, app), acts)) in apps
            .iter()
            .flat_map(|app| acts.iter().map(move |acts| (app, acts)))
            .enumerate()
        {
            let app = *app;
            let run = |one_go: bool| {
                let value = RwSignal::new("12".to_string());
                let mut handle = None;
                let mut a = area_in(
                    "",
                    |_| {
                        let area = TextArea::new(move || value.get())
                            .on_change(move |new| value.set(app(new)));
                        handle = Some(area.handle());
                        area
                    },
                    |area| area.into_any(),
                );
                let handle = handle.unwrap();
                a.focus().key(NamedKey::End);
                crate::Clipboard::set_contents("ab".to_string()).unwrap();
                for act in *acts {
                    act(&handle);
                    if !one_go {
                        a.harness.rebuild();
                    }
                }
                a.harness.rebuild();
                let mut seen = vec![(a.shown_text(), value.get_untracked())];
                for _ in 0..4 {
                    handle.undo();
                    a.harness.rebuild();
                    seen.push((a.shown_text(), value.get_untracked()));
                }
                seen
            };
            assert_eq!(run(true), run(false), "an app that {what}, {n}");
        }
    }

    /// The app answers the first change with edits of its own. They come before the edits that wait
    /// for the answer, and those are not lost.
    #[test]
    fn what_an_app_does_by_the_handle_in_answer_comes_before_the_edits_that_wait() {
        use crate::reactive::Effect;
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        type Act = fn(&TextFieldHandle);
        const PASTE: Act = TextFieldHandle::paste;
        const UNDO: Act = TextFieldHandle::undo;
        const ALL: Act = TextFieldHandle::select_all;
        const CUT: Act = TextFieldHandle::cut;
        let cases: [(&str, &[Act], &[Act], &str); 4] = [
            ("paste, paste; paste", &[PASTE, PASTE], &[PASTE], "12ababab"),
            (
                "paste, paste; all, cut",
                &[PASTE, PASTE],
                &[ALL, CUT],
                "12ab",
            ),
            ("paste, undo; paste", &[PASTE, UNDO], &[PASTE], "12ab"),
            ("paste, undo; all, cut", &[PASTE, UNDO], &[ALL, CUT], "12ab"),
        ];
        for (what, acts, answers, expected) in cases {
            for (one_go, by_effect) in [(false, false), (true, false), (false, true), (true, true)]
            {
                let value = RwSignal::new("12".to_string());
                let mut handle = None;
                let mut a = area_in(
                    "",
                    |_| {
                        let area = TextArea::new_rw(value);
                        let by = area.handle();
                        handle = Some(by);
                        let answered = Cell::new(false);
                        let answer = move || {
                            if !answered.replace(true) {
                                answers.iter().for_each(|act| act(&by));
                            }
                        };
                        if by_effect {
                            Effect::new(move |_| {
                                if value.get() != "12" {
                                    answer();
                                }
                            });
                            return area;
                        }
                        area.on_change(move |_| answer())
                    },
                    |area| area.into_any(),
                );
                let handle = handle.unwrap();
                a.focus().key(NamedKey::End);
                crate::Clipboard::set_contents("ab".to_string()).unwrap();
                for act in acts {
                    act(&handle);
                    if !one_go {
                        a.harness.rebuild();
                    }
                }
                a.harness.rebuild();
                assert_eq!(
                    a.shown_text(),
                    expected,
                    "{what}, in one go: {one_go}, by an effect: {by_effect}"
                );
                assert_eq!(
                    value.get_untracked(),
                    expected,
                    "{what}, {one_go}, {by_effect}"
                );
            }
        }
    }

    #[test]
    fn a_handle_of_an_area_that_is_gone_does_nothing() {
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        let root = TestRoot::new();
        let shows = RwSignal::new(true);
        let text = RwSignal::new("one".to_string());
        let area = TextArea::new_rw(text);
        let handle = area.handle();
        let area = RefCell::new(Some(area));
        let view = Stack::new().children(move || {
            let area = shows.get().then(|| area.borrow_mut().take().unwrap());
            area.into_iter().collect::<Vec<_>>()
        });
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 600.0);
        harness.rebuild();
        shows.set(false);
        harness.rebuild();
        handle.select_all();
        handle.cut();
        handle.undo();
        harness.rebuild();
        assert_eq!(text.get_untracked(), "one");
    }

    /// What an app does for a shortcut that is not its own is done to what is behind the area.
    #[test]
    fn the_clipboards_and_undos_keys_go_no_further_with_nothing_to_do() {
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        let went_on = Rc::new(RefCell::new(Vec::new()));
        let mut a = area_in(
            "",
            |area| area,
            |area| {
                let went_on = went_on.clone();
                Stack::vertical()
                    .children([area])
                    .on_event_cont(crate::event::listener::KeyDown, move |_, event| {
                        went_on.borrow_mut().push(event.key.clone())
                    })
                    .into_any()
            },
        );
        a.focus();
        for (key, held) in [
            ("z", UNDO),
            ("z", UNDO | Modifiers::SHIFT),
            ("x", UNDO),
            ("c", UNDO),
            ("v", UNDO),
            ("a", UNDO),
        ] {
            let key = Key::Character(key.into());
            a.harness.key_press(key, Code::Unidentified, held);
        }
        assert_eq!(*went_on.borrow(), []);
        a.key(NamedKey::ArrowUp);
        assert_eq!(*went_on.borrow(), [Key::Named(NamedKey::ArrowUp)]);
    }
}
