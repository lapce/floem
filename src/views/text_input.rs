#![deny(missing_docs)]
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
use peniko::kurbo::Point;
use ui_events::keyboard::{Key, KeyState, KeyboardEvent, Modifiers, NamedKey};

use super::Decorators;
use super::text_edit::{Place, TextEdit, TextFieldHandle};
use crate::context::{EventCx, PaintCx, StyleCx, UpdateCx};
use crate::event::{
    CustomEvent, Event, EventPropagation, KeyEvent, Phase, Phases, RouteKind, TextOverflowChanged,
};
use crate::text::keys::KeyCommand;
use crate::view::{IntoText, IntoValue, LayoutNodeCx, View};
use crate::{ViewId, custom_event, style_class};

style_class!(
    /// The style class that is applied to all `TextInput` views.
    pub TextInputClass
);
style_class!(
    /// The style class that is applied to the placeholder `TextInput` text.
    pub PlaceholderTextClass
);

/// Fired at a [`TextInput`] when the user changes its text, carrying the new text.
///
/// Not fired when the input follows a change in what its `value` closure reads.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TextInputChanged(String);

custom_event!(TextInputChanged for TextInput, String, |changed| &changed.0, allow_disabled = |_| true);

/// Fired at a [`TextInput`] when Enter is pressed in it, carrying its text. See
/// [`TextInput::on_enter`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TextInputEnter(String);

custom_event!(TextInputEnter for TextInput, String, |enter| &enter.0);

/// How far the caret is kept from the ends of what is shown of a text that does not fit.
const CARET_MARGIN: f64 = 10.0;

/// A line of text the user can edit.
///
/// ```rust
/// # use floem::prelude::*;
/// let name = RwSignal::new(String::new());
/// TextInput::new(move || name.get())
///     .placeholder("Your name")
///     .on_change(move |text| name.set(text))
///     .on_enter(|text| println!("{text}"));
/// // the same, with the signal written for you
/// TextInput::new_rw(name).placeholder("Your name");
/// ```
///
/// [`on_change`](TextInput::on_change) and [`on_enter`](TextInput::on_enter) are the short names
/// for listening for [`TextInputChanged`] and [`TextInputEnter`]; listen for those events with
/// [`Decorators::on_event`] when the handler needs the [`EventCx`].
///
/// ## Whose text it is
///
/// The input holds its text. When what `value` reads is set, the input asks for the value again,
/// and takes it over if it differs from the text. So an app that does nothing on a change leaves
/// what is typed in the input, one that sets another text has that shown, and one that refuses the
/// change sets its old text again. A `Memo` between the two hides such a refusal: its value stays
/// the same, so the input does not ask for it.
///
/// ```rust
/// # use floem::prelude::*;
/// // Only capitals.
/// let code = RwSignal::new(String::new());
/// TextInput::new(move || code.get()).on_change(move |text| code.set(text.to_uppercase()));
/// ```
///
/// A text that is set in answer to a change, before anything else happens, is undone in one step
/// with that change. Any other text that the app sets empties the history of undo.
///
/// The text has no line breaks: those at the ends of what is set, typed or pasted are dropped, and
/// each one between is a space. For a text of several lines there is
/// [`TextArea`](super::TextArea).
///
/// ## Looks
///
/// The input has [`TextInputClass`], and its placeholder is styled by [`PlaceholderTextClass`]
/// within the input's style.
///
/// ```rust
/// # use floem::prelude::*;
/// # use floem::prelude::palette::css;
/// # use floem::style::SelectionCornerRadius;
/// # let text = RwSignal::new(String::new());
/// TextInput::new_rw(text).placeholder("Search").style(|s| {
///     s.width(250.0)
///         .border(1.5)
///         .focus(|s| s.border_color(css::SKY_BLUE))
///         .set(SelectionCornerRadius, 4.0)
///         .class(PlaceholderTextClass, |s| s.color(css::SKY_BLUE))
/// });
/// ```
pub struct TextInput {
    id: ViewId,
    edit: Rc<RefCell<TextEdit>>,
    /// How far the text is scrolled to the left.
    scrolled: Cell<f64>,
    text_node: taffy::NodeId,
}

/// Creates a [TextInput] view that shows and writes a signal.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `TextInput::new_rw(buffer)` instead")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn text_input(buffer: RwSignal<String>) -> TextInput {
    TextInput::new_rw(buffer)
}

impl TextInput {
    /// Creates an input that shows `value`: a text, or a closure returning one, which the input
    /// follows. See [`IntoValue`].
    ///
    /// Each edit fires [`TextInputChanged`]; see [`on_change`](Self::on_change).
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<M>(value: impl IntoValue<String, M>) -> Self {
        let id = ViewId::new();
        let edit = TextEdit::new(id, true, value.into_value(), |text| {
            Event::new_custom(TextInputChanged(text))
        });
        let text_node = add_text_node(id, edit.clone());
        Self {
            id,
            edit,
            scrolled: Cell::new(0.0),
            text_node,
        }
        .class(TextInputClass)
    }

    /// Creates an input that shows `value` and writes it when the user edits the text.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_rw(value: impl SignalGet<String> + SignalUpdate<String> + Copy + 'static) -> Self {
        Self::new(move || value.get())
            .on_event_stop(TextInputChanged::listener(), move |_cx, text| {
                value.set(text.clone())
            })
    }

    /// Shows `text` while the input is empty: text, or a closure returning it, which the
    /// placeholder follows. See [`IntoText`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn placeholder<M>(self, text: impl IntoText<M>) -> Self {
        self.edit.borrow_mut().follow_placeholder(text.into_text());
        self.lay_out_again();
        self
    }

    /// Runs `on_change` with the text each time the user edits it, not when the app does.
    ///
    /// It is [`on_event_stop`](Decorators::on_event_stop) with [`TextInputChanged`]. Each call
    /// adds a handler.
    pub fn on_change(self, on_change: impl Fn(String) + 'static) -> Self {
        self.on_event_stop(TextInputChanged::listener(), move |_cx, text| {
            on_change(text.clone())
        })
    }

    /// Runs `on_enter` with the text each time Enter is pressed in the input. Enter with Shift or
    /// another key held goes on to the views around it, as Enter does in an input without this.
    ///
    /// It is [`on_event_stop`](Decorators::on_event_stop) with [`TextInputEnter`]. Each call adds
    /// a handler.
    ///
    /// ```rust
    /// # use floem::prelude::*;
    /// TextInput::new("").on_enter(|text| println!("{text}"));
    /// ```
    pub fn on_enter(self, on_enter: impl Fn(String) + 'static) -> Self {
        self.on_event_stop(TextInputEnter::listener(), move |_cx, text| {
            on_enter(text.clone())
        })
    }

    /// Something to cut, copy, paste, select and undo with from outside, as from a menu. See
    /// [`TextFieldHandle`].
    pub fn handle(&self) -> TextFieldHandle {
        self.edit.borrow().handle()
    }

    /// Whether something listens for the input's Enter.
    fn tells_enter(&self) -> bool {
        let state = self.id.state();
        let listeners = &state.borrow().event_listeners;
        listeners.contains_key(&<TextInputEnter as CustomEvent>::listener_key())
    }

    fn lay_out_again(&self) {
        let _ = self.id.taffy().borrow_mut().mark_dirty(self.text_node);
        let _ = self.id.mark_view_layout_dirty();
        self.id.request_layout();
        self.id.request_paint();
    }

    fn text_width(&self) -> f64 {
        self.edit.borrow().lines().size().width
    }

    fn scroll_to(&self, scrolled: f64) {
        let most = self.text_width() - self.id.local_content_rect().width();
        self.scrolled.set(scrolled.min(most).max(0.0));
    }

    fn scroll_to_caret(&self) {
        let (caret, margin) = {
            let edit = self.edit.borrow();
            // The letter under a pointer that is down stays there.
            let margin = if edit.is_dragging() {
                0.0
            } else {
                CARET_MARGIN
            };
            (edit.caret_rect(Point::ZERO).x0, margin)
        };
        let width = self.id.local_content_rect().width();
        let scrolled = self.scrolled.get();
        self.scroll_to(if caret < scrolled + margin {
            caret - margin
        } else if caret > scrolled + width - margin {
            caret - width + margin
        } else {
            scrolled
        });
    }

    /// Where the text stands: the box that the text box edge gives is centred in the content box.
    fn origin(&self) -> Point {
        // The box may have grown since.
        self.scroll_to(self.scrolled.get());
        let content = self.id.local_content_rect();
        let edit = self.edit.borrow();
        let (top, height) = edit.lines().text_box_at(edit.text_box_edge());
        let above = ((content.height() - f64::from(height)) * 0.5).max(0.0);
        Point::new(
            content.x0 - self.scrolled.get(),
            content.y0 + above - f64::from(top),
        )
    }

    /// After a change of the text or its look, or a move of the caret.
    fn refresh(&self) {
        fit(
            &mut self.edit.borrow_mut(),
            self.id.local_content_rect().width() as f32,
        );
        self.lay_out_again();
    }

    fn show_caret(&self) {
        self.scroll_to_caret();
        let origin = self.origin();
        self.edit.borrow_mut().place_input_window(origin);
    }
}

/// The caret of an input with the focus may have left its view. Comes once all is laid out.
struct CaretMoved;

impl CaretMoved {
    fn tell(edit: &TextEdit, id: ViewId) {
        if edit.is_focused() {
            id.update_state_deferred(Self);
        }
    }
}

/// Aligns the text within `width` if it fits, and has it in one row if not. Returns whether it
/// fits.
fn fit(edit: &mut TextEdit, width: f32) -> bool {
    edit.set_width(None);
    let fits = edit.lines().size().width as f32 <= width;
    if fits && edit.is_aligned() {
        edit.set_width(Some(width));
    }
    fits
}

/// What a field that nothing gives a width is as wide as.
const NO_WIDTH: &str = "WWWWWWWWWW";

fn add_text_node(id: ViewId, edit: Rc<RefCell<TextEdit>>) -> taffy::NodeId {
    let measured = edit.clone();
    let overflows = Cell::new(None);
    let width = Cell::new(0.0);
    let context = LayoutNodeCx::Custom {
        measure: Box::new(move |known, _available, node, _style, cx| {
            cx.needs_finalization(node);
            let mut edit = measured.borrow_mut();
            edit.set_width(None);
            let text = edit.lines().size();
            let width = known
                .width
                .unwrap_or_else(|| edit.lines().width_of(NO_WIDTH) as f32);
            taffy::Size {
                // Room for the caret behind the text.
                width: width + 1.0,
                height: known.height.unwrap_or(text.height as f32),
            }
        }),
        finalize: Some(Box::new(move |_node, layout| {
            let content = layout.content_box_width();
            if width.replace(content) != content {
                CaretMoved::tell(&edit.borrow(), id);
            }
            let overflow = !fit(&mut edit.borrow_mut(), content);
            if overflows.replace(Some(overflow)) != Some(overflow) {
                id.route_event(
                    Event::new_custom(TextOverflowChanged {
                        is_overflowing: overflow,
                    }),
                    RouteKind::Directed {
                        target: id.element_id(),
                        phases: Phases::TARGET,
                    },
                );
            }
        })),
        baseline: None,
    };

    let (view_node, taffy) = (id.taffy_node(), id.taffy());
    let mut taffy = taffy.borrow_mut();
    let text_node = taffy
        .new_leaf(taffy::Style {
            min_size: taffy::Size {
                width: taffy::LengthPercentageAuto::length(0.0),
                height: taffy::LengthPercentageAuto::auto(),
            },
            size: taffy::Size {
                width: taffy::Dimension::percent(1.0),
                height: taffy::Dimension::percent(1.0),
            },
            display: taffy::Display::Block,
            ..taffy::Style::DEFAULT
        })
        .unwrap();
    taffy.set_node_context(text_node, Some(context)).unwrap();
    taffy.set_children(view_node, &[text_node]).unwrap();
    text_node
}

impl View for TextInput {
    fn id(&self) -> ViewId {
        self.id
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::TextInput);
        self.edit.borrow().semantics(node);
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        format!("TextInput: {:?}", self.edit.borrow().text()).into()
    }

    fn update(&mut self, cx: &mut UpdateCx, state: Box<dyn Any>) {
        let Some(state) = self.edit.borrow_mut().in_turn(state) else {
            return;
        };
        if state.is::<CaretMoved>() {
            self.show_caret();
            self.id.request_paint();
            return;
        }
        if let Some(command) = state.downcast_ref::<KeyCommand>() {
            if self.edit.borrow_mut().run_command(cx, command.clone()) {
                self.refresh();
                self.show_caret();
            }
            return;
        }
        let updated = self.edit.borrow_mut().update(cx, state);
        match updated {
            Ok(true) => {
                self.refresh();
                CaretMoved::tell(&self.edit.borrow(), self.id);
            }
            Ok(false) => {}
            Err(_) => eprintln!("downcast failed"),
        }
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        if cx.phase != Phase::Target {
            return EventPropagation::Continue;
        }
        if let Event::Key(KeyEvent {
            event:
                KeyboardEvent {
                    state: KeyState::Down,
                    key: Key::Named(NamedKey::Enter),
                    modifiers,
                    ..
                },
            ..
        }) = &cx.event
            && !modifiers.intersects(
                Modifiers::SHIFT | Modifiers::CONTROL | Modifiers::ALT | Modifiers::META,
            )
            && self.tells_enter()
            && cx.window_state.is_focused(self.id)
            && !self.edit.borrow().is_composing()
        {
            self.id.route_event_with_caused_by(
                Event::new_custom(TextInputEnter(self.edit.borrow().text())),
                RouteKind::target(self.id.element_id()),
                Some(cx.window_event().clone()),
            );
            return EventPropagation::Stop;
        }

        let place = Place {
            origin: self.origin(),
            page: None,
        };
        let Some(propagation) = self.edit.borrow_mut().event(cx, &place) else {
            return EventPropagation::Continue;
        };
        self.refresh();
        self.show_caret();
        propagation
    }

    fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
        let reshaped = self.edit.borrow_mut().read_style(cx);
        if reshaped {
            self.refresh();
            CaretMoved::tell(&self.edit.borrow(), self.id);
        }
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let origin = self.origin();
        let content = self.id.local_content_rect();
        let mut clip = self.id.local_rect();
        clip.x0 = content.x0;
        clip.x1 = content.x1;
        cx.clip(&clip);
        let mut edit = self.edit.borrow_mut();
        edit.paint(cx, origin, 0.0..f64::INFINITY);
        cx.clear_clip();
        edit.paint_caret(cx, origin);
    }
}

#[cfg(test)]
mod tests {
    use crate::view::ParentView;
    use std::cell::RefCell;
    use std::rc::Rc;

    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
    use peniko::kurbo::{Point, Rect};

    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::views::{Decorators, Stack, TextInput};
    use crate::{HasViewId, IntoView};

    #[test]
    fn a_double_click_selects_a_word_or_what_is_between_two() {
        for (text, letters, selected) in [
            ("  select  ", vec![0, 1], 0..2),
            ("  select  ", vec![2, 6], 2..8),
            ("  select  ", vec![8, 9], 8..10),
            ("select   select", vec![6, 7, 8], 6..9),
            ("     s", vec![5], 5..6),
            ("s", vec![0], 0..1),
            (" s  s  ", vec![1], 1..2),
            (" s  s  ", vec![4], 4..5),
            ("123testtesttest123", vec![0, 5, 17], 0..18),
            ("  word1  word2 ", vec![2, 6], 2..7),
            ("       ", vec![2, 6], 0..7),
        ] {
            for letter in letters {
                let (mut harness, probe, buffer) = placed_input(text, |s| {
                    s.padding(0.0).border(0.0).width(200.0).height(60.0)
                });
                let (left, right) = probe.with_layout(|layout| {
                    let x = |at| layout.cursor_point(at, crate::text::Affinity::Downstream).x;
                    (x(letter), x(letter + 1))
                });
                harness.double_click(left + (right - left) / 4.0, 30.0);
                harness.type_text("X");
                let mut expected = text.to_string();
                expected.replace_range(selected.clone(), "X");
                assert_eq!(buffer.get_untracked(), expected, "{text:?} at {letter}");
            }
        }
    }

    #[test]
    fn a_field_that_nothing_gives_a_width_has_room_for_ten_letters_whatever_its_text() {
        type Styled = fn(crate::style::Style) -> crate::style::Style;
        let width = |text: &str, around: Styled, own: Styled| {
            let root = TestRoot::new();
            let input = TextInput::new(text.to_string())
                .style(move |s| own(s.padding(0.0).border(0.0).flex_shrink(1.0)));
            let id = input.view_id();
            let edit = input.edit.clone();
            let view = Stack::new()
                .children(input)
                .style(move |s| around(s.width(400.0)));
            let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
            harness.rebuild();
            let ten = edit.borrow().lines().width_of("W") * 10.0;
            (harness.layout_rect_in_parent(id).width(), ten)
        };
        let long = "some words ".repeat(20);
        for text in ["", "a", &long] {
            let row: Styled = |s| s.items_start();
            let column: Styled = |s| s.flex_col().items_start();
            for around in [row, column] {
                let (given, ten) = width(text, around, |s| s);
                assert!((ten..ten * 1.05).contains(&given), "{given}, not {ten}");
            }
            let given = |around, own| width(text, around, own).0;
            assert_eq!(given(row, |s| s.width(50.0)), 50.0, "its own width");
            assert_eq!(given(row, |s| s.flex_grow(1.0)), 400.0, "grown");
            assert_eq!(given(|s| s.flex_col(), |s| s), 400.0, "stretched");
            let shrunk = given(|s| s.width(60.0), |s| s.min_width(0.0));
            assert_eq!(shrunk, 60.0, "shrunk");
        }
    }

    #[test]
    fn a_double_click_beside_the_text_selects_its_last_word() {
        for (text, expected) in [("     ", "X"), ("one two", "one X"), ("", "X")] {
            let (mut harness, _, buffer) = placed_input(text, |s| s.width(200.0).height(60.0));
            harness.double_click(190.0, 30.0);
            harness.type_text("X");
            assert_eq!(buffer.get_untracked(), expected, "{text:?}");
        }
    }

    #[test]
    fn a_text_input_set_from_outside_repaints_in_that_turn() {
        let buffer = RwSignal::new(String::from("abc"));
        let root = TestRoot::new();
        let view = TextInput::new_rw(buffer)
            .style(|s| s.width(200.0).height(30.0))
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
        harness.rebuild();
        harness.paint();
        harness.clear_paint_request();

        buffer.set("abcd".into());
        harness.process_update_no_paint();
        assert!(harness.paint_requested(), "the new text requested no paint");
    }

    #[test]
    fn focusing_a_text_input_when_the_platform_refuses_ime_does_not_panic() {
        let root = TestRoot::new();
        let input =
            TextInput::new_rw(RwSignal::new(String::new())).style(|s| s.width(200.0).height(30.0));
        let input_id = input.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, input, 400.0, 200.0);
        harness.rebuild();

        harness.click(10.0, 10.0);
        harness.process_update_no_paint();
        assert!(harness.is_focused(input_id), "the click focused the input");
    }

    /// A focused input holding "HHHH", whose caret shows, with another view to focus.
    fn input_to_highlight(
        style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> (HeadlessHarness, crate::ViewId, crate::ViewId) {
        use crate::paint::record::tests::{HIGHLIGHT, big_text};
        let root = TestRoot::new();
        let input = TextInput::new_rw(RwSignal::new(String::from("HHHH"))).style(move |s| {
            style(big_text(s)).width(250.0).height(60.0).set(
                crate::style::SelectionColor,
                peniko::Brush::Solid(HIGHLIGHT),
            )
        });
        let id = input.view_id();
        let other = crate::views::Empty::new().style(|s| s.size(20.0, 20.0).focusable());
        let other_id = other.view_id();
        let view = Stack::vertical().children((input.into_any(), other.into_any()));
        let mut harness = HeadlessHarness::new_with_size(root, view.into_view(), 300.0, 200.0);
        harness.rebuild();
        harness.click(5.0, 30.0);
        harness.rebuild();
        (harness, id, other_id)
    }

    /// What the input draws from its text's clip on, after its box.
    fn text_draws(harness: &mut HeadlessHarness, id: crate::ViewId) -> Vec<&'static str> {
        let mut kinds = crate::paint::record::tests::draw_kinds(harness, id);
        let clip = kinds.iter().position(|kind| *kind == "clip");
        kinds.split_off(clip.expect("a clip"))
    }

    #[test]
    fn a_text_inputs_selection_is_painted_behind_its_text() {
        use crate::paint::record::tests::text_shows_in_highlight;
        let (mut harness, id, other) = input_to_highlight(|s| s);
        assert_eq!(
            text_draws(&mut harness, id),
            ["clip", "glyphs", "clear clip", "fill"],
            "with no selection, the caret last"
        );

        harness.double_click(20.0, 30.0);
        harness.rebuild();
        assert_eq!(
            text_draws(&mut harness, id),
            ["clip", "highlight", "glyphs", "clear clip"],
            "selected"
        );
        assert!(text_shows_in_highlight(&mut harness, id), "selected");

        other.request_focus();
        harness.rebuild();
        assert_eq!(
            text_draws(&mut harness, id),
            ["clip", "glyphs", "clear clip"],
            "out of focus"
        );
    }

    #[test]
    fn a_preedits_selection_is_painted_behind_the_text_and_its_underline_over_it() {
        use crate::event::{Event, ImeEvent};
        use crate::paint::record::tests::text_shows_in_highlight;
        let (mut harness, id, _) = input_to_highlight(|s| s);
        let preedit = |cursor| {
            Event::Ime(ImeEvent::Preedit {
                text: "HH".into(),
                cursor: Some(cursor),
            })
        };
        harness.dispatch_event(preedit((2, 2)));
        harness.rebuild();
        assert_eq!(
            text_draws(&mut harness, id),
            ["clip", "glyphs", "fill", "clear clip", "fill"],
            "with no selection: the underline, then the caret"
        );

        harness.dispatch_event(preedit((0, 2)));
        harness.rebuild();
        assert_eq!(
            text_draws(&mut harness, id),
            ["clip", "highlight", "glyphs", "fill", "clear clip"],
            "selected"
        );
        assert!(text_shows_in_highlight(&mut harness, id), "selected");
    }

    #[test]
    fn a_text_inputs_selection_has_corners_of_the_radius_set() {
        use crate::event::{Event, ImeEvent};
        use crate::paint::record::tests::highlight_radii;
        for (radius, drawn) in [(None, 1.0), (Some(4.0), 4.0), (Some(0.0), 0.0)] {
            let style = move |s: crate::style::Style| match radius {
                Some(radius) => s.set(crate::style::SelectionCornerRadius, radius),
                None => s,
            };
            let (mut harness, id, _) = input_to_highlight(style);
            harness.double_click(20.0, 30.0);
            harness.rebuild();
            assert_eq!(highlight_radii(&mut harness, id), [drawn], "{radius:?}");

            let (mut harness, id, _) = input_to_highlight(style);
            harness.dispatch_event(Event::Ime(ImeEvent::Preedit {
                text: "HH".into(),
                cursor: Some((0, 2)),
            }));
            harness.rebuild();
            assert_eq!(
                highlight_radii(&mut harness, id),
                [drawn],
                "{radius:?}, a preedit"
            );
        }
    }

    #[test]
    fn a_transition_of_the_selection_radius_moves_it_in_steps() {
        use crate::paint::record::tests::highlight_radii;
        use crate::style::{SelectionCornerRadius, Transition};
        use std::time::Duration;
        let radius = RwSignal::new(4.0);
        let (mut harness, id, _) = input_to_highlight(move |s| {
            s.set(SelectionCornerRadius, radius.get())
                .transition_selection_corner_radius(Transition::linear(Duration::from_millis(100)))
        });
        harness.double_click(20.0, 30.0);
        harness.rebuild();
        radius.set(8.0);
        harness.rebuild();
        harness.advance_clock(Duration::from_millis(50));
        harness.rebuild();
        let half = highlight_radii(&mut harness, id)[0];
        assert!(half > 4.0 && half < 8.0, "half way: {half}");
        harness.advance_clock(Duration::from_millis(100));
        harness.rebuild();
        assert_eq!(highlight_radii(&mut harness, id), [8.0]);
    }

    #[test]
    fn a_text_inputs_selection_is_painted_again_when_its_look_changes() {
        use crate::paint::record::tests::highlight_radii;
        let radius = RwSignal::new(4.0);
        let (mut harness, id, _) =
            input_to_highlight(move |s| s.set(crate::style::SelectionCornerRadius, radius.get()));
        harness.double_click(20.0, 30.0);
        harness.rebuild();
        harness.counts();
        radius.set(8.0);
        harness.rebuild();
        assert_eq!(harness.counts().paints, 1);
        assert_eq!(highlight_radii(&mut harness, id), [8.0]);
    }

    /// What a test reads from a built input: its view and its text.
    struct Probe {
        id: crate::ViewId,
        edit: Rc<RefCell<crate::views::text_edit::TextEdit>>,
        text_node: taffy::NodeId,
    }

    impl Probe {
        fn with_layout<O>(&self, with: impl FnOnce(&crate::text::TextLayout) -> O) -> O {
            self.edit.borrow().lines().with_layout(0, with)
        }

        /// Where a frame painted now draws the input's text from, relative to the input.
        fn drawn(&self, harness: &mut HeadlessHarness) -> Point {
            let record = harness.paint_record();
            self.with_layout(|layout| {
                crate::paint::record::tests::drawn_text_origin(&record, self.id, layout)
            })
        }
    }

    /// A text input holding `text`, styled by `style`, alone at the window's top left, laid out.
    fn placed_input(
        text: &str,
        style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> (HeadlessHarness, Probe, RwSignal<String>) {
        let root = TestRoot::new();
        let buffer = RwSignal::new(text.to_string());
        let input = TextInput::new_rw(buffer).style(style);
        let probe = Probe {
            id: input.view_id(),
            edit: input.edit.clone(),
            text_node: input.text_node,
        };
        let view = Stack::vertical()
            .children((input,))
            .style(|s| s.items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        (harness, probe, buffer)
    }

    fn layout_height(probe: &Probe) -> f64 {
        probe.with_layout(|layout| layout.size().height)
    }

    #[test]
    fn a_text_input_taller_than_its_text_centres_its_line_box() {
        let (mut harness, probe, _) = placed_input("hi", |s| {
            s.padding(0.0).border(0.0).width(200.0).height(60.0)
        });
        let content = probe.id.local_content_rect();
        let drawn = probe.drawn(&mut harness).y;
        let expected = content.y0 + (content.height() - layout_height(&probe)) / 2.0;
        assert!(
            (drawn - expected).abs() < 0.01,
            "a 60-high input draws its line box at y {drawn}, not {expected}"
        );
    }

    #[test]
    fn a_text_input_draws_its_text_from_its_content_left() {
        let (mut harness, probe, _) = placed_input("hi", |s| {
            s.padding(0.0)
                .padding_left(9.0)
                .border(0.0)
                .width(200.0)
                .height(60.0)
        });
        let content = probe.id.local_content_rect();
        let drawn = probe.drawn(&mut harness).x;
        assert!(
            (drawn - content.x0).abs() < 0.01,
            "an input draws its text from x {drawn}, not its content left {}",
            content.x0
        );
    }

    #[test]
    fn a_text_input_shorter_than_its_text_draws_its_line_box_at_its_content_top() {
        let (mut harness, probe, _) = placed_input("hi", |s| {
            s.padding(0.0).border(0.0).width(200.0).height(6.0)
        });
        let content = probe.id.local_content_rect();
        assert!(
            layout_height(&probe) > content.height(),
            "the text is taller"
        );
        let drawn = probe.drawn(&mut harness).y;
        assert!(
            (drawn - content.y0).abs() < 0.01,
            "a 6-high input draws its line box at y {drawn}, not its content top {}",
            content.y0
        );
    }

    #[test]
    fn a_text_inputs_caret_top_is_its_drawn_line_box_top() {
        use crate::paint::{PaintEntry, PaintRecord};
        use peniko::Brush;
        use peniko::kurbo::Shape;
        const CARET: peniko::Color = peniko::Color::from_rgb8(0x12, 0x34, 0x56);
        let (mut harness, probe, _) = placed_input("hi", |s| {
            s.padding(0.0)
                .border(0.0)
                .width(200.0)
                .height(60.0)
                .cursor_color(Brush::Solid(CARET))
        });
        let carets = |record: &PaintRecord| -> Vec<Rect> {
            record
                .draws_of(probe.id)
                .filter_map(|entry| match entry {
                    PaintEntry::Fill { path, brush, .. } if *brush == Brush::Solid(CARET) => {
                        Some(path.bounding_box())
                    }
                    _ => None,
                })
                .collect()
        };
        assert_eq!(carets(&harness.paint_record()), [], "no caret before focus");
        probe.id.request_focus();
        harness.rebuild();
        let drawn = probe.drawn(&mut harness).y;
        let caret = match carets(&harness.paint_record())[..] {
            [caret] => caret,
            ref carets => panic!("the focused input drew {carets:?}, not one caret"),
        } - probe.id.visual_rect().origin().to_vec2();
        assert!(
            (caret.y0 - drawn).abs() < 0.01,
            "the caret's top {} and the line box top {drawn}",
            caret.y0
        );
    }

    #[test]
    fn a_click_on_a_glyph_puts_the_cursor_at_that_glyph() {
        let (mut harness, probe, buffer) = placed_input("abc", |s| {
            s.padding(0.0).border(0.0).width(200.0).height(60.0)
        });
        let origin = probe.drawn(&mut harness);
        let (left, right) = probe.with_layout(|layout| {
            (
                layout.cursor_point(1, crate::text::Affinity::Downstream).x,
                layout.cursor_point(2, crate::text::Affinity::Downstream).x,
            )
        });
        // A quarter into "b": the cursor goes before it.
        let x = origin.x + left + (right - left) / 4.0;
        harness.click(x, origin.y + layout_height(&probe) / 2.0);
        harness.process_update_no_paint();
        harness.type_text("X");
        assert_eq!(buffer.get_untracked(), "aXbc");
    }

    /// The size taffy gave the input's text node.
    fn text_node_size(probe: &Probe) -> (f64, f64) {
        let layout = probe.id.taffy_layout(probe.text_node).expect("laid out");
        (layout.size.width.into(), layout.size.height.into())
    }

    fn assert_text_node_fills_content_box(probe: &Probe, which: &str) {
        let content = probe.id.local_content_rect();
        let (width, height) = text_node_size(probe);
        assert!(
            (width - content.width()).abs() < 0.01 && (height - content.height()).abs() < 0.01,
            "{which}: the text node is {width} x {height}, not the content box {} x {}",
            content.width(),
            content.height()
        );
    }

    #[test]
    fn a_text_input_of_a_fixed_size_lays_its_text_node_out_in_its_content_box() {
        let (_harness, probe, _) = placed_input("hi", |s| {
            s.padding(4.0).border(1.0).width(200.0).height(30.0)
        });
        assert_text_node_fills_content_box(&probe, "a 200 x 30 input");
    }

    #[test]
    fn a_text_input_of_auto_height_lays_its_text_node_out_in_its_content_box() {
        let (_harness, probe, _) = placed_input("hi", |s| s.padding(4.0).border(1.0).width(200.0));
        assert_text_node_fills_content_box(&probe, "an input of auto height");
    }

    #[test]
    fn a_text_input_does_not_overflow_its_own_box() {
        let (_harness, probe, _) = placed_input("hi", |s| {
            s.padding(4.0).border(1.0).width(200.0).height(30.0)
        });
        let layout = probe
            .id
            .taffy_layout(probe.id.taffy_node())
            .expect("laid out");
        let (scroll_width, scroll_height) = (layout.scroll_width(), layout.scroll_height());
        assert!(
            scroll_width == 0.0 && scroll_height == 0.0,
            "a 200 x 30 input scrolls by {scroll_width} x {scroll_height}, not 0 x 0 \
             (scrollable overflow {:?})",
            layout.scrollable_overflow_rect
        );
    }

    #[test]
    fn the_caret_blinks_while_the_input_has_the_focus() {
        use crate::paint::PaintEntry;
        use std::time::Duration;
        const CARET: peniko::Color = peniko::Color::from_rgb8(1, 2, 3);
        let (mut harness, id, other) = input_to_highlight(|s| s.cursor_color(CARET));
        let drawn = |harness: &mut HeadlessHarness| {
            let record = harness.paint_record();
            let mut draws = record.draws_of(id);
            draws.any(
                |draw| matches!(draw, PaintEntry::Fill { brush, .. } if *brush == CARET.into()),
            )
        };
        let half = Duration::from_millis(250);
        assert!(drawn(&mut harness));
        for shown in [false, true, false] {
            harness.advance_clock(half);
            harness.settle().unwrap();
            assert_eq!(drawn(&mut harness), !shown, "half an interval early");
            harness.counts();
            harness.advance_clock(half);
            harness.settle().unwrap();
            assert_eq!(harness.counts().paints, 1, "the blink paints");
            assert_eq!(drawn(&mut harness), shown);
        }
        other.request_focus();
        harness.settle().unwrap();
        assert!(!drawn(&mut harness));
        harness.counts();
        harness.advance_clock(half * 6);
        harness.settle().unwrap();
        assert_eq!(
            harness.counts().paints,
            0,
            "nothing blinks without the focus"
        );
    }

    #[test]
    fn an_input_methods_window_is_at_the_caret() {
        use crate::event::{Event, ImeEvent};
        use crate::window::MockWindow;
        use crate::window::handle::WindowHandle;
        use peniko::kurbo::Size;

        let root = crate::ViewId::new_root();
        crate::window::current::set_current_root(root);
        let (text, size) = (RwSignal::new(String::new()), RwSignal::new(20.0));
        let input = TextInput::new_rw(text).style(move |s| {
            s.size(200.0, 40.0)
                .padding_left(7.0)
                .border(0.0)
                .font_size(size.get())
        });
        let id = input.view_id();
        let mut handle = WindowHandle::new_headless(root, input, Size::new(200.0, 40.0), 1.0);
        let window = std::sync::Arc::new(MockWindow::with_ime_cursor_area_refused());
        handle.window = window.clone();
        // Each place the input asks for, by its x and its width.
        let places = || -> Vec<(f64, f64)> {
            let number = |told: &str, name: &str| -> f64 {
                let (_, rest) = told.split_once(name).expect(name);
                let end = rest.find([',', ' ', '}']).unwrap();
                rest[..end].parse().unwrap()
            };
            let told = window.take_told();
            let areas = told
                .iter()
                .filter(|told| told.contains("cursor_area: Some"));
            areas
                .map(|told| (number(told, " x: "), number(told, "width: ")))
                .collect()
        };
        let ime = |event| Event::Ime(event);

        id.request_focus();
        handle.process_update();
        assert_eq!(places(), [(7.0, 0.0)]);

        handle.event(ime(ImeEvent::Preedit {
            text: "ni".into(),
            cursor: None,
        }));
        handle.process_update();
        let [(x, width)] = places()[..] else {
            panic!("one place for a preedit")
        };
        assert!(width > 4.0, "{width}");
        assert_eq!(x, 7.0 + width);

        handle.event(ime(ImeEvent::Commit("x".into())));
        handle.process_update();
        let [last] = places()[..] else {
            panic!("one place for a text")
        };
        assert!(last.0 > 7.0 && last.1 == 0.0, "{last:?}");

        // As wide behind another letter.
        for (text, place) in [("ni", (last.0 + width, width)), ("", last)] {
            handle.event(ime(ImeEvent::Preedit {
                text: text.into(),
                cursor: None,
            }));
            handle.process_update();
            let [found] = places()[..] else {
                panic!("one place for {text:?}")
            };
            assert!((found.0 - place.0).abs() < 1.0 && (found.1 - place.1).abs() < 1.0);
        }

        id.clear_focus();
        handle.process_update();
        id.request_focus();
        handle.process_update();
        assert_eq!(places(), [last], "asked again with the focus");

        // The app sets a text, and then a look, that moves the caret.
        text.set("wx".into());
        handle.process_update();
        let [longer] = places()[..] else {
            panic!("one place for the text set")
        };
        assert!(longer.0 > last.0, "{longer:?}");
        size.set(40.0);
        handle.process_update();
        let [larger] = places()[..] else {
            panic!("one place for the larger font")
        };
        assert!(larger.0 > longer.0, "{larger:?}");
        crate::Window::current().set_scale(1.5);
        handle.process_update();
        let [scaled] = places()[..] else {
            panic!("one place for the larger scale")
        };
        assert!((scaled.0 - larger.0 * 1.5).abs() < 1.0, "{scaled:?}");
    }

    #[test]
    fn an_input_that_is_disabled_ends_what_is_composed_and_tells_of_it() {
        use crate::event::{Event, ImeEvent};
        use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
        let root = TestRoot::new();
        let disabled = RwSignal::new(false);
        let text = RwSignal::new("one ".to_string());
        let input = TextInput::new_rw(text).style(move |s| s.set_disabled(disabled.get()));
        let id = input.view_id();
        let edit = input.edit.clone();
        let mut harness = HeadlessHarness::new_with_size(root, input, 300.0, 100.0);
        harness.rebuild();
        id.request_focus();
        harness.rebuild();
        harness.key_down(Key::Named(NamedKey::End), Code::End, Modifiers::empty());
        harness.dispatch_event(Event::Ime(ImeEvent::Preedit {
            text: "ni".into(),
            cursor: None,
        }));
        harness.rebuild();
        assert_eq!(text.get_untracked(), "one ");
        disabled.set(true);
        harness.rebuild();
        assert!(!edit.borrow().is_composing());
        assert_eq!(text.get_untracked(), "one ni", "the app is told");
    }

    #[test]
    fn an_input_method_drops_what_a_key_or_a_press_committed() {
        use crate::event::{Event, ImeEvent};
        use crate::window::MockWindow;
        use ui_events::keyboard::{Code, Key, Modifiers};
        let type_x = |harness: &mut HeadlessHarness| {
            harness.key_press(Key::Character("x".into()), Code::KeyX, Modifiers::empty());
        };
        for acts in [type_x, |harness: &mut HeadlessHarness| {
            harness.click(1.0, 30.0);
        }] {
            let (mut harness, _, _) = input_to_highlight(|s| s);
            let window = std::sync::Arc::new(MockWindow::with_ime_cursor_area_refused());
            harness.with_window(|handle| handle.window = window.clone());
            let mut disabled = |text: &str| {
                harness.dispatch_event(Event::Ime(ImeEvent::Preedit {
                    text: text.into(),
                    cursor: None,
                }));
                harness.process_update_no_paint();
                window.take_told();
                acts(&mut harness);
                harness.process_update_no_paint();
                window.take_told().contains(&"Disable".to_string())
            };
            assert!(!disabled(""), "nothing composed");
            assert!(disabled("ni"));
        }
    }

    #[test]
    fn a_text_input_follows_its_line_height() {
        use crate::text::LineHeightValue;
        let height = RwSignal::new(20.0);
        for text in ["hi", ""] {
            let (mut harness, probe, _) = {
                let root = TestRoot::new();
                let buffer = RwSignal::new(text.to_string());
                let input = TextInput::new_rw(buffer)
                    .placeholder("Name")
                    .style(move |s| {
                        s.padding(0.0)
                            .border(0.0)
                            .width(200.0)
                            .line_height(LineHeightValue::Pt(height.get()))
                    });
                let probe = Probe {
                    id: input.view_id(),
                    edit: input.edit.clone(),
                    text_node: input.text_node,
                };
                let view = Stack::vertical().children((input,)).into_view();
                (
                    HeadlessHarness::new_with_size(root, view, 400.0, 400.0),
                    probe,
                    buffer,
                )
            };
            for pt in [20.0, 44.0] {
                height.set(pt);
                harness.rebuild();
                let what = format!("{text:?} at {pt}");
                assert_eq!(probe.id.local_rect().height(), f64::from(pt), "{what}");
                let caret = probe.edit.borrow().caret_rect(Point::ZERO);
                assert_eq!(caret.height(), f64::from(pt), "the caret of {what}");
            }
        }
    }

    #[test]
    fn a_menu_of_an_input_cuts_by_its_handle() {
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        let root = TestRoot::new();
        let text = RwSignal::new("one two".to_string());
        let input = TextInput::new_rw(text).style(|s| s.width(200.0).height(30.0));
        let handle = input.handle();
        let mut harness = HeadlessHarness::new_with_size(root, input.into_view(), 400.0, 200.0);
        harness.rebuild();
        harness.double_click(5.0, 15.0);
        harness.secondary_click(5.0, 15.0);
        handle.cut();
        harness.rebuild();
        assert_eq!(text.get_untracked(), " two");
        assert_eq!(crate::Clipboard::get_contents().unwrap(), "one");
        harness.secondary_click(190.0, 15.0);
        handle.paste();
        harness.rebuild();
        assert_eq!(text.get_untracked(), " twoone");
    }

    #[test]
    fn what_a_handle_pastes_leaves_the_caret_in_view() {
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        let (mut harness, probe, _) = placed_input("one", |s| s.width(60.0).height(30.0));
        let handle = probe.edit.borrow().handle();
        harness.click(30.0, 15.0);
        harness.rebuild();
        let text_from = probe.drawn(&mut harness).x;
        crate::Clipboard::set_contents("longer than the input is".into()).unwrap();
        handle.paste();
        harness.rebuild();
        let caret = {
            let from = probe.drawn(&mut harness);
            probe.edit.borrow().caret_rect(Point::new(from.x, 0.0))
        };
        let content = probe.id.local_content_rect();
        assert!(probe.drawn(&mut harness).x < text_from - 30.0, "scrolled");
        assert!(
            (content.x0..=content.x1).contains(&caret.x0),
            "{caret:?} in {content:?}"
        );
    }

    #[test]
    fn a_right_press_is_heard_around_the_input_and_only_it_and_the_first_move_the_caret() {
        use crate::event::listener::PointerDown;
        use ui_events::pointer::PointerButton;
        use winit::event::{ElementState, MouseButton};
        let root = TestRoot::new();
        let heard = RwSignal::new(Vec::new());
        let input = TextInput::new("one two").style(|s| s.width(200.0).height(30.0));
        let edit = input.edit.clone();
        let view = Stack::new()
            .children((input,))
            .on_event_cont(PointerDown, move |_, press| {
                heard.update(|heard| heard.push(press.button))
            })
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
        harness.rebuild();
        let mut caret_after = |button| {
            for state in [ElementState::Pressed, ElementState::Released] {
                harness.mouse_button(190.0, 15.0, state, button);
            }
            harness.rebuild();
            edit.borrow().field().selected().range()
        };
        assert_eq!(caret_after(MouseButton::Middle), 0..0);
        assert_eq!(caret_after(MouseButton::Right), 7..7);
        let both = [PointerButton::Auxiliary, PointerButton::Secondary].map(Some);
        assert_eq!(heard.get_untracked(), both);
    }

    #[test]
    fn up_and_down_leave_a_selection_at_its_start_and_end_and_go_on() {
        use crate::event::listener;
        use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
        for (key, expected) in [(NamedKey::ArrowUp, 2), (NamedKey::ArrowDown, 5)] {
            let root = TestRoot::new();
            let input = TextInput::new_rw(RwSignal::new("a word b".to_string()));
            let edit = input.edit.clone();
            let went_on = Rc::new(RefCell::new(Vec::new()));
            let view = Stack::new()
                .children([input])
                .on_event_cont(listener::KeyDown, {
                    let went_on = went_on.clone();
                    move |_, key| went_on.borrow_mut().push(key.key.clone())
                });
            let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
            harness.rebuild();
            harness.click(5.0, 10.0);
            for (key, held) in [
                (NamedKey::Home, Modifiers::empty()),
                (NamedKey::ArrowRight, Modifiers::empty()),
                (NamedKey::ArrowRight, Modifiers::empty()),
                (NamedKey::ArrowRight, Modifiers::SHIFT),
                (NamedKey::ArrowRight, Modifiers::SHIFT),
                (NamedKey::ArrowRight, Modifiers::SHIFT),
            ] {
                harness.key_press(Key::Named(key), Code::Unidentified, held);
            }
            assert_eq!(edit.borrow().field().selected().range(), 2..5);
            went_on.borrow_mut().clear();
            harness.key_press(Key::Named(key), Code::Unidentified, Modifiers::empty());
            let caret = edit.borrow().field().selected().range();
            assert_eq!(caret, expected..expected, "{key:?}");
            harness.key_press(Key::Named(key), Code::Unidentified, Modifiers::empty());
            assert_eq!(edit.borrow().field().selected().range(), caret, "and stays");
            assert_eq!(*went_on.borrow(), [Key::Named(key), Key::Named(key)]);
        }
    }

    #[test]
    fn a_handle_and_a_value_set_in_one_handler_go_in_the_order_of_the_calls() {
        use crate::Clipboard;
        use crate::event::{Event, ImeEvent, listener};
        use crate::views::{Empty, TextArea};
        let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
        for one_line in [true, false] {
            let root = TestRoot::new();
            let text = RwSignal::new("foo".to_string());
            let (field, handle) = if one_line {
                let input = TextInput::new_rw(text);
                let handle = input.handle();
                (input.into_any(), handle)
            } else {
                let area = TextArea::new_rw(text);
                let handle = area.handle();
                (area.into_any(), handle)
            };
            let id = field.view_id();
            let ask = RwSignal::new(0);
            let view = Stack::vertical()
                .children((
                    Empty::new().style(|s| s.size(200.0, 30.0)).on_event_stop(
                        listener::Click,
                        move |_, _| match ask.get_untracked() {
                            0 => {
                                text.set("foobar".to_string());
                                handle.select_all();
                                id.request_focus();
                            }
                            1 => {
                                handle.select_all();
                                handle.copy();
                                text.set(String::new());
                            }
                            _ => {
                                text.set("two".to_string());
                                handle.select_all();
                                handle.copy();
                            }
                        },
                    ),
                    field.style(|s| s.width(200.0)),
                ))
                .into_view();
            let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
            harness.rebuild();
            harness.click(10.0, 10.0);
            harness.rebuild();
            harness.dispatch_event(Event::Ime(ImeEvent::Commit("one".to_string())));
            harness.rebuild();
            assert_eq!(text.get_untracked(), "one", "set, select, type: {one_line}");
            for (what, copied, left) in [(1, "one", ""), (2, "two", "two")] {
                ask.set(what);
                harness.click(10.0, 10.0);
                harness.rebuild();
                assert_eq!(Clipboard::get_contents().unwrap(), copied, "{one_line}");
                assert_eq!(text.get_untracked(), left, "{one_line}");
            }
        }
    }

    #[test]
    fn enter_is_told_where_somebody_listens_and_goes_on_else() {
        use crate::event::listener::KeyDown;
        use crate::views::TextInputEnter;
        use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
        const NONE: Modifiers = Modifiers::empty();
        const HELD: [Modifiers; 4] = [
            Modifiers::SHIFT,
            Modifiers::CONTROL,
            Modifiers::ALT,
            Modifiers::META,
        ];
        for listens in ["by on_enter", "by the event", "not"] {
            let root = TestRoot::new();
            let (told, went_on) = (RwSignal::new(0), RwSignal::new(Vec::new()));
            let tell = move || told.update(|told| *told += 1);
            let input = TextInput::new("one").style(|s| s.width(200.0).height(30.0));
            let input = match listens {
                "by on_enter" => input.on_enter(move |_| tell()),
                "by the event" => {
                    input.on_event_stop(TextInputEnter::listener(), move |_, _| tell())
                }
                _ => input,
            };
            let view = Stack::new()
                .children((input,))
                .on_event_cont(KeyDown, move |_, event| {
                    went_on.update(|all| all.push(event.modifiers))
                })
                .into_view();
            let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
            harness.rebuild();
            harness.click(10.0, 10.0);
            let mut press = |held| {
                let enter = Key::Named(NamedKey::Enter);
                harness.key_press(enter, Code::Enter, held);
            };
            press(NONE);
            let expected = if listens == "not" { vec![NONE] } else { vec![] };
            assert_eq!(went_on.get_untracked(), expected, "{listens}");
            assert_eq!(told.get_untracked(), 1 - expected.len(), "{listens}");
            HELD.into_iter().for_each(&mut press);
            assert_eq!(went_on.get_untracked()[expected.len()..], HELD, "{listens}");
            assert_eq!(told.get_untracked(), 1 - expected.len(), "{listens}");
        }
    }

    #[test]
    fn tab_into_an_input_selects_its_text_and_a_focus_by_the_app_does_not() {
        use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
        let root = TestRoot::new();
        let inputs = ["one", "two"].map(|text| {
            TextInput::new(text).style(|s| s.width(200.0).height(30.0).keyboard_navigable())
        });
        let edits = inputs.each_ref().map(|input| input.edit.clone());
        let [first, second] = inputs.each_ref().map(|input| input.view_id());
        let selected = |n: usize| edits[n].borrow().field().selected().range();
        let handle = inputs[1].handle();
        let view = Stack::vertical().children(inputs).into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
        harness.rebuild();
        harness.click(5.0, 10.0);
        harness.key_press(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::empty());
        harness.rebuild();
        assert!(harness.is_focused(second));
        assert_eq!(selected(1), 0..3, "by Tab");

        first.request_focus();
        harness.rebuild();
        assert!(harness.is_focused(first));
        assert!(selected(0).is_empty(), "by the app: {:?}", selected(0));

        // As a shortcut that goes to a search does.
        harness.click(5.0, 40.0);
        first.request_focus();
        harness.rebuild();
        assert!(selected(1).is_empty(), "by a click");
        handle.select_all();
        second.request_focus();
        harness.rebuild();
        assert!(harness.is_focused(second));
        assert_eq!(selected(1), 0..3, "asked for with the focus");
    }

    #[test]
    fn a_handle_moves_the_caret_of_an_input_to_the_end() {
        let root = TestRoot::new();
        let value = RwSignal::new("one".to_string());
        let input = TextInput::new_rw(value).style(|s| s.width(200.0).height(30.0));
        let (edit, handle) = (input.edit.clone(), input.handle());
        let selected = || edit.borrow().field().selected().range();
        let mut harness = HeadlessHarness::new_with_size(root, input, 400.0, 200.0);
        harness.rebuild();
        for _ in 0..2 {
            handle.move_to_end();
            harness.rebuild();
            assert_eq!(selected(), 3..3);
            handle.select_all();
        }
        value.set("another".to_string());
        handle.move_to_end();
        harness.rebuild();
        assert_eq!(selected(), 7..7);
    }

    #[test]
    fn a_handle_tells_and_sets_what_is_selected_in_an_input() {
        let root = TestRoot::new();
        let value = RwSignal::new("one two".to_string());
        let input = TextInput::new_rw(value).style(|s| s.width(60.0).height(30.0));
        let (edit, handle, id) = (input.edit.clone(), input.handle(), input.view_id());
        let shows = RwSignal::new(true);
        let view = Stack::new().children_from(move || shows.get(), {
            let input = std::cell::Cell::new(Some(input));
            move |shows: bool| Vec::from_iter(shows.then(|| input.take().unwrap()))
        });
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
        harness.rebuild();
        handle.select(4..7);
        harness.rebuild();
        assert_eq!(edit.borrow().field().selected().range(), 4..7);
        assert_eq!(handle.selection(), 4..7);
        value.set("one two three four five six".to_string());
        handle.select(24..100);
        harness.rebuild();
        assert_eq!(handle.selection(), 24..27);
        assert!(id.is_valid());
        drop(edit);
        shows.set(false);
        harness.rebuild();
        handle.select(1..2);
        harness.rebuild();
        assert_eq!(handle.selection(), 0..0, "it is gone");
        assert_eq!(handle.text(), "");
    }

    #[test]
    fn a_dialog_that_closes_gives_an_input_the_focus_and_selects_nothing() {
        use crate::style::FocusScope;
        use crate::views::Empty;
        use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
        let root = TestRoot::new();
        let is_open = RwSignal::new(false);
        let input =
            TextInput::new("one").style(|s| s.width(200.0).height(30.0).keyboard_navigable());
        let (edit, id) = (input.edit.clone(), input.view_id());
        let dialog = Stack::new().children_from(
            move || is_open.get(),
            move |is_open| {
                let buttons = [(); 2]
                    .map(|()| Empty::new().style(|s| s.size(50.0, 20.0).keyboard_navigable()));
                if !is_open {
                    return vec![];
                }
                buttons[0].view_id().request_focus();
                let scope = FocusScope::new().restore_focus(true).contain(true);
                let dialog = Stack::new().children(buttons);
                vec![dialog.style(move |s| s.focus_scope(scope))]
            },
        );
        let view = Stack::vertical()
            .children((input.into_any(), dialog.into_any()))
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
        harness.rebuild();
        let press = |harness: &mut HeadlessHarness, key| {
            harness.key_press(Key::Named(key), Code::Unidentified, Modifiers::empty());
            harness.rebuild();
        };
        for by_tab in [true, false] {
            if by_tab {
                press(&mut harness, NamedKey::Tab);
                press(&mut harness, NamedKey::End);
            } else {
                harness.click(190.0, 15.0);
            }
            assert!(harness.is_focused(id));
            is_open.set(true);
            harness.rebuild();
            assert!(!harness.is_focused(id), "the dialog has it");
            press(&mut harness, NamedKey::Tab);
            is_open.set(false);
            harness.rebuild();
            assert!(harness.is_focused(id), "by tab: {by_tab}");
            let selected = edit.borrow().field().selected().range();
            assert_eq!(selected, 3..3, "by tab: {by_tab}");
        }
    }
}
