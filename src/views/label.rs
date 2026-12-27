use crate::event::KeyEvent;
use crate::style::PropExtractorExt;
use std::{any::Any, cell::RefCell, fmt::Display, rc::Rc};

use crate::{
    Clipboard, ViewId,
    context::{EventCx, PaintCx, UpdateCx},
    event::{Event, EventPropagation, FocusEvent, Phase, listener},
    prop_extractor,
    style::{
        ContextValue, CustomStylable, CustomStyle, ExprStyle, FontProps, LineHeight, Selectable,
        SelectionColor, SelectionCornerRadius, SelectionStyle, Style, TextAlignProp,
        TextBoxEdgeProp, TextCenterEdgeProp, TextColor, TextOverflow, TextOverflowProp,
    },
    style_class,
    text::{
        Attrs, AttrsList, ContentBounds, Cursor, FamilyOwned, TextLayout, TextLayoutState,
        TextSelection, WordBreak, content_bounds,
    },
    view::{BaselineFn, FinalizeFn, IntoText, LayoutNodeCx, MeasureFn, ValueSource, View},
};
use floem_renderer::Renderer;
use peniko::{
    Brush,
    color::palette::{self},
    kurbo::{Point, Rect, Vec2},
};
use ui_events::{
    keyboard::{KeyState, KeyboardEvent},
    pointer::{PointerButtonEvent, PointerEvent},
};

use super::Decorators;
use crate::text::keys::{KeyCommand, System, command};

prop_extractor! {
    LabelProps {
        color: TextColor,
        text_overflow: TextOverflowProp,
        line_height: LineHeight,
        text_selectable: Selectable,
        text_align: TextAlignProp,
        text_box_edge: TextBoxEdgeProp,
        text_center_edge: TextCenterEdgeProp,
    }
}

style_class!(
    /// The style class that is applied to labels.
    pub LabelClass
);

/// Event fired when a text view's overflow state changes.
///
/// This is fired when text transitions between fitting within its bounds and overflowing,
/// or vice versa. The overflow state depends on the `text_overflow` style property:
///
/// - `TextOverflow::NoWrap(NoWrapOverflow::Clip)`: Text is clipped at the boundary
/// - `TextOverflow::NoWrap(NoWrapOverflow::Ellipsis)`: Text is truncated with "..." when it overflows
/// - `TextOverflow::Wrap { .. }`: Text wraps to multiple lines (changes line count, not overflow state)
///
/// # Use Cases
///
/// - Show/hide a "more" button when text is truncated
/// - Toggle between single-line and multi-line display modes
/// - Display tooltips with full text when content is clipped
/// - Update UI indicators when text fits or overflows
///
/// # Example
///
/// ```rust
/// # use floem::event::EventPropagation;
/// # use floem::prelude::*;
/// # use floem::style::{NoWrapOverflow, TextOverflow};
/// # use floem::event::TextOverflowChanged;
/// Label::new("Some long text that might overflow")
///     .style(|s| s.text_overflow(TextOverflow::NoWrap(NoWrapOverflow::Ellipsis)))
///     .on_event(TextOverflowChanged::listener(), |_cx, event| {
///         if event.is_overflowing {
///             println!("Text is now overflowing and truncated");
///         } else {
///             println!("Text fits completely");
///         }
///         EventPropagation::Continue
///     });
/// ```
#[derive(Debug, Clone, PartialEq)]
enum SelectionState {
    None,
    Ready {
        origin: Point,
        selection: TextSelection,
    },
    Selecting(TextSelection),
    Selected(TextSelection),
}

/// A layout's content box: where it starts inside the border box, and its size.
struct ContentBox {
    origin: Vec2,
    size: taffy::Size<f32>,
}

fn content_box(layout: &taffy::Layout) -> ContentBox {
    ContentBox {
        origin: Vec2::new(
            (layout.border.left + layout.padding.left) as f64,
            (layout.border.top + layout.padding.top) as f64,
        ),
        size: taffy::Size {
            width: layout.content_box_width(),
            height: layout.content_box_height(),
        },
    }
}

/// A View that can display text from a [`String`]. See [`Label::new`].
pub struct Label {
    id: ViewId,
    label: String,
    /// Layout data containing text layouts and overflow handling logic
    layout_data: Rc<RefCell<TextLayoutState>>,
    selection_state: SelectionState,
    selection_style: SelectionStyle,
    font_props: FontProps,
    label_props: LabelProps,
    /// False until the first style pass shapes the text with the styled font.
    shaped: bool,
}

impl Label {
    fn new_internal(id: ViewId, label: String) -> Self {
        let layout_data = Rc::new(RefCell::new(TextLayoutState::new(Some(id))));
        let mut label = Label {
            id,
            label,
            layout_data,
            selection_state: SelectionState::None,
            selection_style: Default::default(),
            font_props: FontProps::default(),
            label_props: Default::default(),
            shaped: false,
        };
        label.set_taffy_layout();
        label.class(LabelClass)
    }

    /// Creates a label showing `label`: anything that implements [`Display`], or a closure
    /// returning anything that does, which the label follows. See [`IntoText`].
    ///
    /// ## Example
    /// ```rust
    /// use floem::{reactive::*, views::*};
    ///
    /// let count = RwSignal::new(0);
    ///
    /// Label::new("Hello, world!");
    /// Label::new(42);
    /// Label::new(move || format!("Count: {}", count.get()));
    /// ```
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<M>(label: impl IntoText<M>) -> Self {
        let id = ViewId::new();
        match label.into_text() {
            ValueSource::Static(label) => Self::new_internal(id, label),
            reactive => {
                let initial_label = reactive.follow(move |new_label| id.update_state(new_label));
                Self::new_internal(id, initial_label).on_event_cont(
                    listener::FocusLost,
                    move |_, _| {
                        id.request_layout();
                    },
                )
            }
        }
    }

    /// Styles what is the label's own: whether its text can be selected, and the look of the
    /// selection.
    ///
    /// ```rust
    /// # use floem::prelude::*;
    /// Label::new("A title").label_style(|s| s.selectable(false));
    /// ```
    pub fn label_style(
        self,
        style: impl Fn(LabelCustomStyle) -> LabelCustomStyle + 'static,
    ) -> Self {
        self.custom_style(style)
    }

    fn with_effective_text_layout<O>(&self, with: impl FnOnce(&TextLayout) -> O) -> O {
        self.layout_data.borrow().with_effective_text_layout(with)
    }
}

/// A non-reactive view that can display text from an item that implements [`Display`]. Use [`Label::new`].
///
/// ## Example
/// ```rust
/// # use floem::ParentView;
/// use floem::views::*;
///
/// Stack::new().children((
///    Label::new("non-reactive-text"),
///    Label::new(505),
/// ));
/// ```
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "Use Label::new() instead")]
pub fn text<S: Display>(text: S) -> Label {
    Label::new(text)
}

/// A non-reactive view that can display text from an item that can be turned into a [`String`]. Use [`Label::new`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "Use Label::new() instead")]
pub fn static_label(label: impl Into<String>) -> Label {
    Label::new(label.into())
}

/// A view that can reactively display text from an item that implements [`Display`]. Use
/// [`Label::new`] with a closure.
///
/// ## Example
/// ```rust
/// use floem::{reactive::*, views::*};
///
/// let text = RwSignal::new("Reactive text to be displayed".to_string());
///
/// Label::new(move || text.get());
/// ```
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Label::new(..)` with a closure")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn label<S: Display + 'static>(label: impl Fn() -> S + 'static) -> Label {
    Label::new(label)
}

impl Label {
    fn mark_text_measure_dirty(&self) {
        let _ = self
            .id
            .taffy()
            .borrow_mut()
            .mark_dirty(self.id.taffy_node());
        let _ = self.id.mark_view_layout_dirty();
    }

    fn get_attrs_list(&self) -> AttrsList {
        let mut attrs = Attrs::new().color(self.label_props.color().unwrap_or(palette::css::BLACK));
        let font_size = self.font_props.size();
        attrs = attrs.font_size(font_size as f32);

        if let Some(font_style) = self.font_props.style() {
            attrs = attrs.font_style(font_style);
        }
        let font_family = self.font_props.family().as_ref().map(|font_family| {
            let family: Vec<FamilyOwned> = FamilyOwned::parse_list(font_family).collect();
            family
        });
        if let Some(font_family) = font_family.as_ref() {
            attrs = attrs.family(font_family);
        }
        if let Some(font_weight) = self.font_props.weight() {
            attrs = attrs.weight(font_weight);
        }
        attrs = attrs.line_height(self.label_props.line_height());
        if let TextOverflow::Wrap { word_break, .. } = self.label_props.text_overflow()
            && word_break != WordBreak::Normal
        {
            attrs = attrs.word_break(word_break);
        }
        AttrsList::new(attrs)
    }

    fn set_text_layout(&mut self) {
        let attrs_list = self.get_attrs_list();
        let align = self.label_props.text_align();
        let text_overflow = self.label_props.text_overflow();

        let mut layout_data = self.layout_data.borrow_mut();
        // Overflow first: set_text_overflow reshapes text that is already set.
        layout_data.set_text_overflow(text_overflow);
        layout_data.set_text_box_edge(self.label_props.text_box_edge());
        layout_data.set_text_center_edge(self.label_props.text_center_edge());
        layout_data.set_text(&self.label, attrs_list, align);
        drop(layout_data);
        self.shaped = true;

        self.mark_text_measure_dirty();
    }

    fn get_hit_point(&self, point: Point) -> Option<Cursor> {
        let text_loc = self.get_text_origin();
        self.with_effective_text_layout(|l| l.hit_test(point - text_loc.to_vec2()))
    }

    /// Where the text is drawn from, relative to the label.
    fn get_text_origin(&self) -> Point {
        let text_rect = {
            let taffy = self.id.taffy();
            let taffy = taffy.borrow();
            let node = self.id.taffy_node();
            match (taffy.layout(node), taffy.style(node)) {
                (Ok(layout), Ok(style)) => {
                    let content = content_box(layout);
                    self.layout_data.borrow_mut().place(style, content.size) + content.origin
                }
                _ => Rect::ZERO,
            }
        };
        self.layout_data.borrow().centered_text_origin(text_rect)
    }

    fn end_drag_selection(&mut self, cx: &mut EventCx) {
        self.selection_state = match self.selection_state {
            SelectionState::Selecting(selection) if !selection.is_collapsed() => {
                SelectionState::Selected(selection)
            }
            _ => SelectionState::None,
        };
        cx.window_state.request_paint(self.id);
    }

    fn update_drag_selection(&mut self, focus_point: Point) {
        let Some(focus) = self.get_hit_point(focus_point) else {
            return;
        };

        match self.selection_state {
            SelectionState::Ready { selection, .. } => {
                let next_selection = self
                    .layout_data
                    .borrow()
                    .get_effective_text_layout()
                    .map(|layout| layout.begin_selection(selection.anchor(), focus))
                    .expect("label text layout should be available while selecting");
                self.selection_state = SelectionState::Selecting(next_selection);
            }
            SelectionState::Selecting(selection) | SelectionState::Selected(selection) => {
                let selection = self
                    .layout_data
                    .borrow()
                    .get_effective_text_layout()
                    .map(|layout| layout.selection(selection.anchor(), focus))
                    .expect("label text layout should be available while selecting");
                self.selection_state = SelectionState::Selecting(selection);
            }
            SelectionState::None => {}
        }
    }

    fn selection(&self) -> Option<TextSelection> {
        match self.selection_state {
            SelectionState::Selecting(selection) | SelectionState::Selected(selection)
                if !selection.is_collapsed() =>
            {
                Some(selection)
            }
            SelectionState::Ready { .. } | SelectionState::None => None,
            SelectionState::Selecting(_) | SelectionState::Selected(_) => None,
        }
    }

    /// Copies what is selected if `event` asks for that. Returns whether it does.
    fn handle_key_down(&mut self, event: &KeyboardEvent) -> bool {
        if command(System::HERE, event, None) != Some(KeyCommand::Copy) {
            return false;
        }
        if let Some(selection) = self.selection() {
            let layout_data = self.layout_data.borrow();
            if let Some(text_layout) = layout_data.get_effective_text_layout() {
                let range = text_layout.selection_text_range(&selection);
                let _ = Clipboard::set_contents(self.label[range].into());
            }
        }
        true
    }

    fn paint_selection(&self, text_loc: Point, paint_cx: &mut PaintCx) {
        if let Some(selection) = self.selection() {
            let selection_color = self.selection_style.selection_color();
            let radius = self.selection_style.corner_radius();
            self.layout_data
                .borrow()
                .selection_rects_for_selection(&selection, text_loc, |rect| {
                    paint_cx.fill(&rect.to_rounded_rect(radius), &selection_color, 0.0);
                });
        }
    }

    fn set_taffy_layout(&mut self) {
        let taffy_node = self.id.taffy_node();
        let finalize_data = self.layout_data.clone();
        let id = self.id;
        let finalize: Box<FinalizeFn> = Box::new(move |node, layout| {
            let taffy = id.taffy();
            let taffy = taffy.borrow();
            let Ok(style) = taffy.style(node) else {
                return;
            };
            let mut data = finalize_data.borrow_mut();
            let text_width = data.place(style, content_box(layout).size).width();
            data.finalize_for_width(text_width as f32);
        });
        let measure_data = self.layout_data.clone();
        let measure: Box<MeasureFn> = Box::new(move |known, available, node, style, measure_cx| {
            measure_cx.needs_finalization(node);
            let bounds = measure_cx.leaf_input.map_or(
                ContentBounds {
                    known,
                    ..ContentBounds::default()
                },
                |inputs| content_bounds(style, &inputs),
            );
            measure_data
                .borrow_mut()
                .content_size(style, bounds, available)
        });
        let baseline_data = self.layout_data.clone();
        let baseline: Box<BaselineFn> = Box::new(move |style, content| {
            baseline_data.borrow_mut().place(style, content).y1 as f32
        });
        let _ = self.id.taffy().borrow_mut().set_node_context(
            taffy_node,
            Some(LayoutNodeCx::Custom {
                measure,
                finalize: Some(finalize),
                baseline: Some(baseline),
            }),
        );
    }
}

impl View for Label {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<Style> {
        None
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Label);
        node.set_value(self.label.as_str());
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        format!("Label: {:?}", self.label).into()
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        match &cx.event {
            Event::Focus(FocusEvent::Lost) => {
                self.selection_state = SelectionState::None;
                cx.window_state.request_paint(self.id);
                return EventPropagation::Continue;
            }
            Event::Pointer(PointerEvent::Down(PointerButtonEvent {
                state,
                pointer,
                button,
            })) if self.label_props.text_selectable()
                && *button == Some(ui_events::pointer::PointerButton::Primary) =>
            {
                self.selection_state = self
                    .get_hit_point(state.logical_point())
                    .map(|cursor| SelectionState::Ready {
                        origin: state.logical_point(),
                        selection: self
                            .layout_data
                            .borrow()
                            .get_effective_text_layout()
                            .map(|layout| layout.collapsed_selection(cursor))
                            .expect("label text layout should be available on pointer down"),
                    })
                    .unwrap_or(SelectionState::None);
                if let Some(pointer_id) = pointer.pointer_id {
                    cx.window_state.set_pointer_capture(pointer_id, self.id);
                }
                cx.window_state.request_paint(self.id);
            }
            Event::Pointer(PointerEvent::Move(pu)) => {
                if !self.label_props.text_selectable() {
                    if self.selection_state != SelectionState::None {
                        self.selection_state = SelectionState::None;
                        cx.window_state.request_paint(self.id);
                    }
                } else {
                    match self.selection_state {
                        SelectionState::Ready { origin, .. } => {
                            // This check prevents text selection from eating tiny pointer moves.
                            if origin.distance(pu.current.logical_point()).abs() > 2. {
                                self.update_drag_selection(pu.current.logical_point());
                                cx.window_state.request_paint(self.id);
                                self.id.request_focus();
                            }
                        }
                        SelectionState::Selecting(_) => {
                            self.update_drag_selection(pu.current.logical_point());
                            cx.window_state.request_paint(self.id);
                        }
                        SelectionState::Selected(_) => return EventPropagation::Continue,
                        SelectionState::None => return EventPropagation::Continue,
                    }
                }
            }
            Event::Pointer(PointerEvent::Up { .. }) => self.end_drag_selection(cx),
            // A release that is disabled ends the press by this alone.
            Event::PointerCapture(crate::event::PointerCaptureEvent::Lost(_))
                if !matches!(self.selection_state, SelectionState::Selected(_)) =>
            {
                self.end_drag_selection(cx);
            }
            Event::Key(KeyEvent {
                event:
                    ke @ KeyboardEvent {
                        state: KeyState::Down,
                        ..
                    },
                ..
            }) => {
                if cx.phase != Phase::Target || !cx.window_state.is_focused(self.id) {
                    return EventPropagation::Continue;
                }
                if self.handle_key_down(ke) {
                    return EventPropagation::Stop;
                }
            }
            _ => {}
        }
        EventPropagation::Continue
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        if (self.font_props.read(cx) | self.label_props.read(cx)) || !self.shaped {
            self.layout_data.borrow_mut().clear_overflow_state();
            self.set_text_layout();
            self.id.request_layout();
            self.id.request_paint();
        }
        if self.selection_style.read(cx) {
            cx.window_state.request_paint(self.id);
        }
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
        if state.is::<String>()
            && let Ok(state) = state.downcast::<String>()
        {
            self.label = *state;
            if !self.shaped {
                return;
            }
            self.layout_data.borrow_mut().clear_overflow_state();
            self.set_text_layout();
            self.id.request_layout();
            self.id.request_paint();
        }
    }

    fn paint(&mut self, cx: &mut crate::context::PaintCx) {
        if self.label.is_empty() {
            return;
        }

        let text_loc = self.get_text_origin();

        self.with_effective_text_layout(|l| {
            if cx.window_state.is_focused(self.id) {
                self.paint_selection(text_loc, cx);
            }
            l.draw(cx, text_loc);
        });
    }
}

/// Represents a custom style for a `Label`.
#[derive(Debug, Clone)]
pub struct LabelCustomStyle(Style);
impl From<LabelCustomStyle> for Style {
    fn from(value: LabelCustomStyle) -> Self {
        value.0
    }
}
impl From<Style> for LabelCustomStyle {
    fn from(value: Style) -> Self {
        Self(value)
    }
}
impl CustomStyle for LabelCustomStyle {
    type StyleClass = LabelClass;
}

impl CustomStylable<LabelCustomStyle> for Label {
    type DV = Self;
}

impl LabelCustomStyle {
    pub fn new() -> Self {
        Self(Style::new())
    }

    pub fn selectable(mut self, selectable: impl Into<bool>) -> Self {
        self = Self(self.0.set(Selectable, selectable));
        self
    }

    pub fn selection_corner_radius(mut self, corner_radius: impl Into<f64>) -> Self {
        self = Self(self.0.set(SelectionCornerRadius, corner_radius));
        self
    }

    pub fn selection_color(mut self, color: impl Into<Brush>) -> Self {
        self = Self(self.0.set(SelectionColor, color.into()));
        self
    }
}
impl Default for LabelCustomStyle {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Default)]
pub struct LabelCustomExprStyle(Style);
impl From<LabelCustomExprStyle> for Style {
    fn from(value: LabelCustomExprStyle) -> Self {
        value.0
    }
}
impl From<Style> for LabelCustomExprStyle {
    fn from(value: Style) -> Self {
        Self(value)
    }
}
impl LabelCustomExprStyle {
    pub fn new() -> Self {
        Self(Style::new())
    }

    pub fn selectable<T>(mut self, selectable: ContextValue<T>) -> Self
    where
        T: Into<bool> + 'static,
    {
        self = Self(
            ExprStyle::from(self.0)
                .set_context(Selectable, selectable.map(Into::into))
                .into(),
        );
        self
    }

    pub fn selection_corner_radius<T>(mut self, corner_radius: ContextValue<T>) -> Self
    where
        T: Into<f64> + 'static,
    {
        self = Self(
            ExprStyle::from(self.0)
                .set_context(SelectionCornerRadius, corner_radius.map(Into::into))
                .into(),
        );
        self
    }

    pub fn selection_color<T>(mut self, color: ContextValue<T>) -> Self
    where
        T: Into<Brush> + 'static,
    {
        self = Self(
            ExprStyle::from(self.0)
                .set_context(SelectionColor, color.map(Into::into))
                .into(),
        );
        self
    }
}

#[cfg(test)]
mod tests {
    use crate::view::ParentView;
    use std::cell::RefCell;
    use std::rc::Rc;

    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

    use crate::text::TextLayoutState;

    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::unit::UnitExt;
    use crate::views::{Button, Decorators, Label, Scroll, Stack};
    use crate::{HasViewId, IntoView};

    // Text measure reports one pixel more than the text's width (`create_taffy_layout_fn`).
    const MEASURE_SLACK: f64 = 1.0;

    #[test]
    fn a_selection_ends_with_a_release_and_stays_also_when_it_is_disabled() {
        use crate::event::listener::PointerUp;
        use crate::paint::PaintEntry;
        use crate::style::Selectable;

        let mut made = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let disabled = RwSignal::new(false);
                let label = Label::new("some words to select")
                    .disable_default_event(PointerUp, move || disabled.get())
                    .style(|s| s.set(Selectable, true));
                made = Some((disabled, label.view_id()));
                Stack::new().children(label)
            },
            (300.0, 100.0),
        );
        let (disabled, id) = made.unwrap();
        harness.settle().unwrap();
        let selected = |harness: &mut HeadlessHarness| {
            let record = harness.paint_record();
            let fills = record.draws_of(id).filter_map(|draw| match draw {
                PaintEntry::Fill { path, .. } => Some(path.to_svg()),
                _ => None,
            });
            fills.collect::<Vec<_>>()
        };
        for off in [false, true] {
            harness.pointer_down(5.0, 5.0);
            harness.pointer_move(40.0, 5.0);
            harness.pointer_move(60.0, 5.0);
            let before = selected(&mut harness);
            assert!(!before.is_empty(), "something is selected");
            disabled.set(off);
            harness.settle().unwrap();
            harness.pointer_up(60.0, 5.0);
            disabled.set(false);
            harness.settle().unwrap();
            harness.pointer_move(90.0, 5.0);
            assert_eq!(selected(&mut harness), before, "disabled: {off}");
        }

        // As after a press that moved the window, whose release the system keeps.
        use winit::event::{ElementState::Pressed, MouseButton};
        harness.mouse_button(290.0, 90.0, Pressed, MouseButton::Left);
        harness.mouse_button(5.0, 5.0, Pressed, MouseButton::Right);
        harness.pointer_move(40.0, 5.0);
        harness.pointer_move(60.0, 5.0);
        assert_eq!(selected(&mut harness), [""; 0], "with the right button");
    }

    #[test]
    fn a_derived_label_repaints_in_the_turn_its_text_changes() {
        // DejaVu Serif's digits share one advance; a platform's default font need not.
        const DEJAVU_SERIF: &[u8] = include_bytes!("../../examples/webgpu/fonts/DejaVuSerif.ttf");
        crate::text::FONT_CONTEXT
            .lock()
            .collection
            .register_fonts(DEJAVU_SERIF.to_vec().into(), None);
        let text = RwSignal::new(String::from("8"));
        let root = TestRoot::new();
        let label =
            Label::new(move || text.get()).style(|s| s.font_family("DejaVu Serif".to_string()));
        let label_id = label.view_id();
        let view = Stack::vertical()
            .children((label,))
            .style(|s| s.size(400.0, 200.0).items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
        harness.rebuild();
        harness.paint();
        harness.clear_paint_request();

        let before = harness.layout_rect_in_parent(label_id).width();
        text.set("9".into());
        harness.process_update_no_paint();
        assert_eq!(
            harness.layout_rect_in_parent(label_id).width(),
            before,
            "same width"
        );
        assert!(harness.paint_requested(), "the new text requested no paint");
    }

    #[test]
    fn a_label_whose_text_grows_is_laid_out_and_repainted_in_that_turn() {
        let text = RwSignal::new(String::from("8"));
        let root = TestRoot::new();
        let label = Label::new(move || text.get());
        let label_id = label.view_id();
        let view = Stack::vertical()
            .children((label,))
            .style(|s| s.size(400.0, 200.0).items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
        harness.rebuild();
        harness.paint();
        harness.clear_paint_request();

        let before = harness.layout_rect_in_parent(label_id).width();
        text.set("123456".into());
        harness.process_update_no_paint();
        let after = harness.layout_rect_in_parent(label_id).width();
        assert!(after > before, "still {after} wide, was {before}");
        assert!(harness.paint_requested(), "the new text requested no paint");
    }

    #[test]
    fn labels_do_not_listen_for_their_layout() {
        let root = TestRoot::new();
        let labels: Vec<_> = (0..20)
            .map(|i| Label::new(format!("row {i}")).style(|s| s.size(80.0, 20.0)))
            .collect();
        let ids: Vec<_> = labels.iter().map(|l| l.view_id()).collect();
        let column = Stack::vertical().children(labels);
        let view = Scroll::new(column).style(|s| s.size(100.0, 100.0));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.rebuild();
        harness.process_update_no_paint();
        for (i, id) in ids.iter().enumerate() {
            let layout = id.state().borrow().layout;
            assert_eq!(
                layout, None,
                "label {i} asks for its layout at every commit"
            );
        }
    }

    #[test]
    fn a_label_rewraps_in_the_frame_its_width_changes() {
        let width = RwSignal::new(60.0);
        let root = TestRoot::new();
        let label = Label::new("one two three four five six seven eight")
            .style(|s| s.text_wrap().width_full());
        let label_id = label.view_id();
        let view = Stack::vertical()
            .children((label,))
            .style(move |s| s.width(width.get()).items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        let narrow = harness.layout_rect_in_parent(label_id).height();
        width.set(400.0);
        harness.process_update_no_paint();
        let wide = harness.layout_rect_in_parent(label_id).height();
        assert!(
            narrow > wide,
            "the new label wrapped at its first width: {narrow} vs {wide}"
        );
        width.set(60.0);
        harness.process_update_no_paint();
        assert_eq!(
            harness.layout_rect_in_parent(label_id).height(),
            narrow,
            "narrowed again in one frame"
        );
    }

    #[test]
    fn an_ellipsized_label_follows_its_width_in_the_frame_it_changes() {
        let width = RwSignal::new(60.0);
        let root = TestRoot::new();
        let label = Label::new("one two three four five six seven eight")
            .style(|s| s.text_ellipsis().width_full());
        let data = label.layout_data.clone();
        let view = Stack::vertical()
            .children((label,))
            .style(move |s| s.width(width.get()).items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        let shown = || {
            data.borrow()
                .get_effective_text_layout()
                .expect("a text layout")
                .size()
                .width
        };
        let full = data
            .borrow()
            .get_text_layout()
            .expect("a text layout")
            .size()
            .width;
        let cut_at_60 = {
            let mut reference = data.borrow().clone();
            reference.clear_overflow_state();
            reference.finalize_for_width(60.0);
            reference
                .get_effective_text_layout()
                .expect("a text layout")
                .size()
                .width
        };
        let first = shown();
        assert!(first < full, "cut at its first width: {first} of {full}");
        assert_eq!(first, cut_at_60, "cut where the same text cuts at 60 wide");
        assert!(first <= 60.0, "cut to {first} wide, past 60");
        width.set(400.0);
        harness.process_update_no_paint();
        assert_eq!(shown(), full, "shown in full once wide");
        width.set(60.0);
        harness.process_update_no_paint();
        assert_eq!(shown(), first, "cut again once narrowed");
    }

    /// A "hi" label styled by `style`, built and laid out, and a probe that paints the harness and
    /// reads where the label drew its first glyph relative to itself: the drawn text origin plus
    /// the glyph's x in the text layout.
    fn hi_label(
        style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> (HeadlessHarness, impl Fn(&mut HeadlessHarness) -> f64) {
        use crate::text::Affinity;
        let root = TestRoot::new();
        let label = Label::new("hi").style(style);
        let probe = probe(&label);
        let view = Stack::vertical()
            .children((label,))
            .style(|s| s.items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        let drawn = move |harness: &mut HeadlessHarness| {
            let origin_x = probe.drawn(harness).x;
            let glyph_x = probe
                .data
                .borrow()
                .get_effective_text_layout()
                .expect("a text layout")
                .cursor_point(0, Affinity::Downstream)
                .x;
            origin_x + glyph_x
        };
        (harness, drawn)
    }

    /// Where a "hi" label styled by `style` draws its first glyph at each of `widths` in turn.
    fn drawn_first_glyph_x(
        style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
        widths: &[f64],
    ) -> Vec<f64> {
        let width = RwSignal::new(widths[0]);
        let (mut harness, drawn) = hi_label(move |s| style(s.width(width.get())));
        let mut seen = vec![drawn(&mut harness)];
        for w in &widths[1..] {
            width.set(*w);
            harness.process_update_no_paint();
            seen.push(drawn(&mut harness));
        }
        seen
    }

    #[test]
    fn a_centred_label_wider_than_its_text_draws_it_centred() {
        let x = drawn_first_glyph_x(|s| s.text_align(crate::text::Alignment::Center), &[200.0]);
        assert!(
            x[0] > 80.0 && x[0] < 100.0,
            "a centred label 200 wide draws its first glyph at {}",
            x[0]
        );
    }

    #[test]
    fn an_end_aligned_label_wider_than_its_text_draws_it_at_the_end() {
        let x = drawn_first_glyph_x(|s| s.text_align(crate::text::Alignment::End), &[200.0]);
        assert!(
            x[0] > 170.0,
            "an end-aligned label 200 wide draws its first glyph at {}",
            x[0]
        );
    }

    #[test]
    fn a_justified_label_wider_than_its_text_draws_it_centred() {
        let x = drawn_first_glyph_x(|s| s.justify_center(), &[200.0]);
        assert!(
            x[0] > 80.0 && x[0] < 100.0,
            "a justify-centred label 200 wide draws its first glyph at {}",
            x[0]
        );
    }

    #[test]
    fn a_centred_label_stays_centred_when_its_width_changes() {
        let x = drawn_first_glyph_x(
            |s| s.text_align(crate::text::Alignment::Center),
            &[200.0, 300.0, 200.0],
        );
        assert!(
            x[0] > 80.0 && x[0] < 100.0 && x[1] > 130.0 && x[1] < 150.0 && x[2] == x[0],
            "a centred label 200, 300 then 200 wide draws its first glyph at {x:?}"
        );
    }

    #[test]
    fn a_left_padded_label_draws_its_text_after_its_padding() {
        let x = drawn_first_glyph_x(|s| s.padding_left(20.0), &[200.0]);
        assert!(
            x[0] >= 20.0 && x[0] < 22.0,
            "a label 200 wide with 20 px of left padding draws its first glyph at {}",
            x[0]
        );
    }

    #[test]
    fn a_centred_label_whose_text_keeps_its_own_width_draws_it_centred() {
        // Aligned text measures as wide as the space it is given.
        let x = drawn_first_glyph_x(
            |s| {
                s.flex_col()
                    .items_start()
                    .text_align(crate::text::Alignment::Center)
            },
            &[200.0],
        );
        assert!(
            x[0] > 80.0 && x[0] < 100.0,
            "a centred flex_col items_start label 200 wide draws its first glyph at {}",
            x[0]
        );
    }

    #[test]
    fn a_justified_and_centred_label_is_centred_once() {
        let x = drawn_first_glyph_x(
            |s| {
                s.justify_center()
                    .text_align(crate::text::Alignment::Center)
            },
            &[200.0],
        );
        assert!(
            x[0] > 80.0 && x[0] < 100.0,
            "a justify-centred, text-centred label 200 wide draws its first glyph at {}",
            x[0]
        );
    }

    #[test]
    fn a_text_alignment_set_then_cleared_hands_placement_back_to_justify() {
        use crate::text::Alignment;
        let align = RwSignal::new(None::<Alignment>);
        let (mut harness, drawn) = hi_label(move |s| {
            let s = s.width(200.0).justify_center();
            match align.get() {
                Some(a) => s.text_align(a),
                None => s,
            }
        });
        let mut seen = vec![drawn(&mut harness)];
        align.set(Some(Alignment::End));
        harness.process_update_no_paint();
        seen.push(drawn(&mut harness));
        align.set(None);
        harness.process_update_no_paint();
        seen.push(drawn(&mut harness));
        assert!(
            seen[0] > 80.0 && seen[0] < 100.0 && seen[1] > 170.0 && seen[2] == seen[0],
            "a justify-centred label, then end-aligned, then not, draws its first glyph at {seen:?}"
        );
    }

    /// What a test reads from a built label: its view and its text-layout state.
    struct Probe {
        id: crate::ViewId,
        data: Rc<RefCell<TextLayoutState>>,
    }

    fn probe(label: &Label) -> Probe {
        Probe {
            id: label.view_id(),
            data: label.layout_data.clone(),
        }
    }

    impl Probe {
        /// Where a frame painted now draws the label's text from, relative to the label: its
        /// first recorded glyph less that glyph's place in the text layout.
        fn drawn(&self, harness: &mut HeadlessHarness) -> peniko::kurbo::Point {
            let record = harness.paint_record();
            let data = self.data.borrow();
            let layout = data.get_effective_text_layout().expect("a text layout");
            crate::paint::record::tests::drawn_text_origin(&record, self.id, layout)
        }
    }

    /// A 200 by 100 "hi" label styled by `style`, in a column that leaves its size to it, laid
    /// out.
    fn box_label(
        style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> (HeadlessHarness, Probe) {
        let root = TestRoot::new();
        let label = Label::new("hi").style(move |s| style(s.size(200.0, 100.0)));
        let probe = probe(&label);
        let view = Stack::vertical()
            .children((label,))
            .style(|s| s.items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        (harness, probe)
    }

    #[test]
    fn a_label_is_one_layout_node() {
        let (_harness, probe) = box_label(|s| s);
        let taffy = probe.id.taffy();
        assert_eq!(
            taffy
                .borrow()
                .children(probe.id.taffy_node())
                .map(|c| c.len())
                .ok(),
            Some(0),
            "layout children under the label's own node"
        );
    }

    #[test]
    fn a_label_taller_than_its_text_places_it_vertically_as_its_style_says() {
        type StyleFn = fn(crate::style::Style) -> crate::style::Style;
        let cases: [(&str, StyleFn, f64); 6] = [
            ("default", |s| s, 41.6),
            ("items_start", |s| s.items_start(), 0.0),
            ("items_center", |s| s.items_center(), 41.6),
            ("items_end", |s| s.items_end(), 83.2),
            ("flex_col justify_end", |s| s.flex_col().justify_end(), 83.2),
            (
                "padding_top 10, items_start",
                |s| s.padding_top(10.0).items_start(),
                10.0,
            ),
        ];
        let drawn_y = |style: StyleFn| {
            let (mut harness, probe) = box_label(style);
            probe.drawn(&mut harness).y
        };
        // The glyphs' own offset inside the 16.8-high line box cancels against items_start.
        let top = drawn_y(|s| s.items_start());
        for (what, style, y) in cases {
            let line_box_y = drawn_y(style) - top;
            assert!(
                (line_box_y - y).abs() < 0.01,
                "{what}: a 100-high label puts its 14 px line box at y {line_box_y}, not {y}"
            );
        }
    }

    /// Where a label holding `text`, styled by `style` at its natural size with no padding, drew
    /// its text relative to its content top, and its first line's baseline in its layout.
    fn natural_label_drawn(
        text: &str,
        style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> (f64, f64, usize) {
        use crate::text::Affinity;
        let root = TestRoot::new();
        let label = Label::new(text).style(move |s| style(s.padding(0.0)));
        let probe = probe(&label);
        let view = Stack::vertical()
            .children((label,))
            .style(|s| s.items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        let content_top = probe.id.local_content_rect().y0;
        let drawn = probe.drawn(&mut harness).y - content_top;
        let data = probe.data.borrow();
        let layout = data.get_effective_text_layout().expect("a text layout");
        let baseline = layout
            .line_metrics_at(0, Affinity::Downstream)
            .expect("a first line")
            .baseline as f64;
        (drawn, baseline, layout.visual_line_count())
    }

    #[test]
    fn a_label_at_its_natural_size_draws_its_text_at_its_content_top() {
        let (single, _, lines) = natural_label_drawn("hi", |s| s.items_start());
        assert_eq!(lines, 1);
        assert!(single.abs() < 0.01, "one line drawn at y {single}, not 0");
        let (wrapped, _, lines) = natural_label_drawn("one two three four five six", |s| {
            s.items_start().text_wrap().width(40.0)
        });
        assert!(lines > 1, "the text wraps");
        assert!(
            wrapped.abs() < 0.01,
            "{lines} lines drawn at y {wrapped}, not 0"
        );
    }

    #[test]
    fn a_wrapped_labels_line_metrics_are_its_fonts_and_its_drawn_lines() {
        use crate::paint::PaintEntry;
        use crate::text::{Affinity, FONT_CONTEXT, LineHeightValue};
        // Fira Sans Medium at 16 px: ascent 935 and descent 265 of 1000 units, rounded. A 20 px
        // line's leading splits 0 above and 1 below, so its top is the content top; a 24 px
        // line's splits 2 above and 3 below.
        const FIRA_SANS: &[u8] = include_bytes!("../../examples/webgpu/fonts/FiraSans-Medium.ttf");
        FONT_CONTEXT
            .lock()
            .collection
            .register_fonts(FIRA_SANS.to_vec().into(), None);
        for line_height in [20.0, 24.0] {
            let root = TestRoot::new();
            let label = Label::new("one two three four five six").style(move |s| {
                s.font_family("Fira Sans".to_string())
                    .font_size(16.0)
                    .line_height(LineHeightValue::Pt(line_height))
                    .padding(0.0)
                    .text_wrap()
                    .width(70.0)
            });
            let probe = probe(&label);
            let view = Stack::vertical()
                .children((label,))
                .style(|s| s.items_start().padding(11.0))
                .into_view();
            let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
            harness.rebuild();
            let origin = probe.id.visual_rect().origin() + probe.drawn(&mut harness).to_vec2();
            let mut drawn_baselines: Vec<f64> = Vec::new();
            for entry in harness.paint_record().draws_of(probe.id) {
                if let PaintEntry::Glyphs { glyphs, .. } = entry {
                    for glyph in glyphs {
                        if drawn_baselines.last() != Some(&glyph.baseline.y) {
                            drawn_baselines.push(glyph.baseline.y);
                        }
                    }
                }
            }
            assert!(drawn_baselines.len() >= 3, "lines {drawn_baselines:?}");

            let data = probe.data.borrow();
            let layout = data.get_effective_text_layout().expect("a text layout");
            for (n, drawn) in drawn_baselines.iter().enumerate() {
                let m = layout
                    .visual_line_metrics(n)
                    .unwrap_or_else(|| panic!("line {n} has metrics"));
                assert_eq!(
                    (m.ascent, m.descent),
                    (15.0, 4.0),
                    "{line_height} px lines: line {n}'s ascent and descent"
                );
                assert_eq!(
                    f64::from(m.baseline),
                    drawn - origin.y,
                    "line {n}'s baseline"
                );
                assert_eq!(m.bottom - m.top, line_height, "line {n}'s line box height");
            }
            assert_eq!(
                layout.visual_line_metrics(drawn_baselines.len()),
                None,
                "past the last line"
            );
            assert_eq!(
                layout.line_metrics_at(0, Affinity::Downstream),
                layout.visual_line_metrics(0),
                "the first character's line"
            );
            let last = "one two three four five six".len() - 1;
            assert_eq!(
                layout.line_metrics_at(last, Affinity::Downstream),
                layout.visual_line_metrics(drawn_baselines.len() - 1),
                "the last character's line"
            );
        }
    }

    #[test]
    fn a_labels_drawn_baseline_is_its_content_top_plus_its_layouts_baseline() {
        let (drawn, baseline, _) = natural_label_drawn("hi", |s| s.items_start());
        let drawn_baseline = drawn + baseline;
        assert!(
            (drawn_baseline - baseline).abs() < 0.01,
            "the first baseline is drawn {drawn_baseline} below the content top, a plain layout \
             drawn there puts it at {baseline}"
        );
    }

    /// The y of each view in a baseline-aligned row of `views`.
    fn baseline_row_ys(build: impl FnOnce() -> Vec<crate::AnyView>) -> Vec<f64> {
        let root = TestRoot::new();
        let views = build();
        let ids: Vec<_> = views.iter().map(|v| v.view_id()).collect();
        let view = Stack::horizontal()
            .children(views)
            .style(|s| s.items_baseline())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        ids.iter()
            .map(|id| harness.layout_rect_in_parent(*id).y0)
            .collect()
    }

    #[test]
    fn a_label_s_baseline_is_the_bottom_of_its_text_below_its_top_padding() {
        let ys = baseline_row_ys(|| {
            vec![
                Label::new("hi").into_any(),
                Label::new("hi")
                    .style(|s| s.padding_bottom(20.0))
                    .into_any(),
                Label::new("hi").style(|s| s.padding_top(20.0)).into_any(),
            ]
        });
        let expected = [20.0, 20.0, 0.0];
        assert!(
            ys.iter().zip(expected).all(|(y, e)| (y - e).abs() < 0.01),
            "plain, bottom-padded and top-padded labels sit at {ys:?}, not {expected:?}"
        );
    }

    #[test]
    fn a_label_s_baseline_lines_up_with_boxes_and_larger_text() {
        use crate::views::Empty;
        let ys = baseline_row_ys(|| {
            vec![
                Label::new("hi").style(|s| s.font_size(14.0)).into_any(),
                Empty::new().style(|s| s.size(30.0, 30.0)).into_any(),
                Label::new("hi").style(|s| s.font_size(30.0)).into_any(),
            ]
        });
        let expected = [19.2, 6.0, 0.0];
        assert!(
            ys.iter().zip(expected).all(|(y, e)| (y - e).abs() < 0.01),
            "a 14 px label, a 30 by 30 box and a 30 px label sit at {ys:?}, not {expected:?}"
        );
    }

    #[test]
    fn a_clipped_long_label_is_as_wide_as_its_text_unless_stretched() {
        let words = vec!["word"; 200].join(" ");
        let width_in = |arrange: &dyn Fn(Label) -> crate::AnyView| {
            let root = TestRoot::new();
            let label = Label::new(words.clone()).style(|s| s.text_clip());
            let probe = probe(&label);
            let view = arrange(label);
            let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
            harness.rebuild();
            let natural = probe
                .data
                .borrow()
                .get_text_layout()
                .expect("a text layout")
                .size()
                .width;
            (harness.layout_rect_in_parent(probe.id).width(), natural)
        };
        let (row, natural) = width_in(&|l| {
            Stack::horizontal()
                .children((l,))
                .style(|s| s.width(400.0))
                .into_any()
        });
        assert!(natural > 400.0, "the text is {natural} wide");
        assert!(
            (row - (natural + MEASURE_SLACK)).abs() < 0.01,
            "{row} wide in a 400-wide row, the text {natural}"
        );
        let (column, _) = width_in(&|l| {
            Stack::vertical()
                .children((l,))
                .style(|s| s.width(400.0))
                .into_any()
        });
        assert!(
            (column - 400.0).abs() < 0.01,
            "{column} wide in a 400-wide column"
        );
        let (absolute, _) = width_in(&|l| {
            Stack::vertical()
                .children((l.style(|s| s.absolute()),))
                .style(|s| s.size(400.0, 400.0))
                .into_any()
        });
        assert!(
            (absolute - (natural + MEASURE_SLACK)).abs() < 0.01,
            "{absolute} wide as an auto-width absolute box in a 400-wide parent, the text {natural}"
        );
    }

    /// A primary-button press at (x, y), with the button among the pressed ones as a window
    /// reports it.
    fn primary_press(x: f64, y: f64) -> crate::event::Event {
        use ui_events::pointer::{
            PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerState,
            PointerType,
        };
        crate::event::Event::Pointer(PointerEvent::Down(PointerButtonEvent {
            state: PointerState {
                position: dpi::PhysicalPosition::new(x, y),
                count: 1,
                buttons: PointerButton::Primary.into(),
                ..Default::default()
            },
            button: Some(PointerButton::Primary),
            pointer: PointerInfo {
                pointer_id: Some(PointerId::PRIMARY),
                persistent_device_id: None,
                pointer_type: PointerType::Mouse,
            },
        }))
    }

    type Styled = fn(crate::style::Style) -> crate::style::Style;

    /// The width of a label and the lines it has, in a view that `around` puts around it.
    fn placed(
        text: &str,
        own: Styled,
        around: impl FnOnce(Label) -> crate::AnyView,
    ) -> (f64, usize) {
        let root = TestRoot::new();
        let label = Label::new(text.to_string()).style(own);
        let probe = probe(&label);
        let view = Stack::vertical()
            .children(around(label))
            .style(|s| s.items_start());
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        let rect = harness.layout_rect_in_parent(probe.id);
        let lines = probe
            .data
            .borrow()
            .with_effective_text_layout(|text| text.visual_line_count());
        (rect.width(), lines)
    }

    #[test]
    fn a_label_that_is_given_less_width_than_its_text_breaks_it() {
        let cases: [(&str, Styled, Styled); 6] = [
            ("a width", |s| s, |s| s.width(60.0)),
            ("a max width", |s| s, |s| s.max_width(60.0)),
            ("a part", |s| s.width(120.0), |s| s.width(50.pct())),
            ("stretched", |s| s.flex_col().width(60.0), |s| s),
            ("shrunk", |s| s.width(60.0), |s| s.min_width(0.0)),
            ("in a button", |s| s, |s| s.width(60.0)),
        ];
        for (what, parent, own) in cases {
            for text in ["one two three four", "Donaudampfschifffahrt"] {
                let (width, lines) = placed(text, own, |label| match what {
                    "in a button" => Button::new().children(label).into_any(),
                    _ => Stack::new().children(label).style(parent).into_any(),
                });
                assert_eq!(width, 60.0, "{what}: {text}");
                assert!(lines > 1, "{what}: {text}");
            }
        }
    }

    #[test]
    fn a_label_that_is_not_given_a_width_stays_in_one_line_however_little_room_there_is() {
        let text = "one two three four";
        let (natural, _) = placed(text, |s| s, |label| label.into_any());
        let row = |label: Label, style: Styled| Stack::new().children(label).style(style);
        let cases: [(&str, &dyn Fn(Label) -> crate::AnyView); 7] = [
            ("a row", &|l| row(l, |s| s.width(60.0)).into_any()),
            ("beside a label", &|l| {
                Stack::horizontal()
                    .children((l, Label::new("five six")))
                    .style(|s| s.width(60.0))
                    .into_any()
            }),
            ("a row in a column", &|l| {
                Stack::vertical()
                    .children(row(l, |s| s))
                    .style(|s| s.width(60.0))
                    .into_any()
            }),
            ("a container in a row", &|l| {
                Stack::new()
                    .children(row(l, |s| s.padding(5.0)))
                    .style(|s| s.width(60.0))
                    .into_any()
            }),
            ("at the start of a column", &|l| {
                row(l, |s| s.flex_col().items_start().width(60.0)).into_any()
            }),
            ("a scroll view", &|l| {
                Scroll::new(l).style(|s| s.size(60.0, 60.0)).into_any()
            }),
            ("a button", &|l| {
                Button::new()
                    .children(l)
                    .style(|s| s.width(60.0))
                    .into_any()
            }),
        ];
        for (what, around) in cases {
            let (width, lines) = placed(text, |s| s, around);
            // A width goes through layout's `f32`.
            assert!((width - natural).abs() < 0.01, "{what}: {width}");
            assert_eq!(lines, 1, "{what}");
        }
    }

    #[test]
    fn a_label_with_an_ellipsis_gives_way_in_a_tight_row() {
        let row = |l| Stack::new().children(l).style(|s| s.width(60.0)).into_any();
        let found = placed("one two three four", |s| s.text_ellipsis(), row);
        assert_eq!(found, (60.0, 1));
    }

    #[test]
    fn a_clipped_label_reports_overflow_against_its_text_s_own_width() {
        use crate::event::EventPropagation;
        use crate::event::TextOverflowChanged;
        use crate::style::{NoWrapOverflow, TextOverflow};
        let overflowing = Rc::new(std::cell::Cell::new(None));
        let heard = overflowing.clone();
        let root = TestRoot::new();
        let label = Label::new(vec!["word"; 200].join(" "))
            .style(|s| s.text_overflow(TextOverflow::NoWrap(NoWrapOverflow::Clip)))
            .on_event(TextOverflowChanged::listener(), move |_cx, event| {
                heard.set(Some(event.is_overflowing));
                EventPropagation::Continue
            });
        let view = Stack::vertical()
            .children((label,))
            .style(|s| s.width(400.0))
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        harness.process_update_no_paint();
        assert_eq!(
            overflowing.get(),
            Some(false),
            "a clipped label cut to a 400-wide column, its text as wide as itself"
        );
    }

    /// A 40-word wrapping label styled by `style`, alone in a 400 by 400 column, or in a block
    /// when `in_block`: its size, and its text's size when wrapped at a given width, from a
    /// fresh layout of the same text and attributes.
    fn wrapping_label_size(
        in_block: bool,
        style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> ((f64, f64), impl Fn(f64) -> (f64, f64)) {
        use crate::style::TextOverflow;
        use crate::text::{OverflowWrap, WordBreak};
        let root = TestRoot::new();
        let label = Label::new(vec!["word"; 40].join(" ")).style(move |s| {
            style(s.text_overflow(TextOverflow::Wrap {
                overflow_wrap: OverflowWrap::Normal,
                word_break: WordBreak::Normal,
            }))
        });
        let probe = probe(&label);
        let view = Stack::vertical()
            .children((label,))
            .style(move |s| {
                let s = s.size(400.0, 400.0).items_start();
                if in_block {
                    s.display(taffy::Display::Block)
                } else {
                    s
                }
            })
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        let rect = harness.layout_rect_in_parent(probe.id);
        let text = probe
            .data
            .borrow()
            .fresh_base_layout()
            .expect("a text layout");
        let wrapped_at = move |width: f64| {
            let mut text = text.clone();
            text.set_size(width as f32, f32::MAX);
            let size = text.size();
            (size.width, size.height)
        };
        ((rect.width(), rect.height()), wrapped_at)
    }

    #[test]
    fn labels_sized_by_their_text_keep_their_sizes() {
        // Each label is as wide as its box allows, or as its text when that sets the width, and
        // as tall as its text wrapped at its content width, plus its padding.
        fn check(
            what: &str,
            ((w, h), wrapped_at): ((f64, f64), impl Fn(f64) -> (f64, f64)),
            width: Option<f64>,
            content_width: f64,
            padding: f64,
        ) {
            let (text_w, text_h) = wrapped_at(content_width);
            let ew = width.unwrap_or(text_w + MEASURE_SLACK);
            let eh = text_h + 2.0 * padding;
            assert!(
                (w - ew).abs() < 0.01 && (h - eh).abs() < 0.01,
                "{what}: {w} by {h}, not {ew} by {eh}"
            );
        }
        check(
            "in a block",
            wrapping_label_size(true, |s| s),
            Some(400.0),
            400.0,
            0.0,
        );
        check(
            "max width 300",
            wrapping_label_size(false, |s| s.max_width(300.0)),
            Some(300.0),
            300.0,
            0.0,
        );
        check(
            "max width 300, 10 padding",
            wrapping_label_size(false, |s| s.max_width(300.0).padding(10.0)),
            Some(300.0),
            280.0,
            10.0,
        );
        check(
            "absolute block, left inset 10",
            wrapping_label_size(false, |s| {
                s.display(taffy::Display::Block).absolute().inset_left(10.0)
            }),
            None,
            390.0,
            0.0,
        );
        check(
            "absolute grid, left inset 10",
            wrapping_label_size(false, |s| s.grid().absolute().inset_left(10.0)),
            Some(390.0),
            390.0,
            0.0,
        );
        check(
            "absolute flex column, left inset 10",
            wrapping_label_size(false, |s| s.flex_col().absolute().inset_left(10.0)),
            None,
            390.0,
            0.0,
        );
        check(
            "150 wide, 7 padding",
            wrapping_label_size(false, |s| s.width(150.0).padding(7.0)),
            Some(150.0),
            136.0,
            7.0,
        );
        check(
            "block, 150 wide, 7 padding",
            wrapping_label_size(false, |s| {
                s.display(taffy::Display::Block).width(150.0).padding(7.0)
            }),
            Some(150.0),
            136.0,
            7.0,
        );
    }

    #[test]
    fn a_trimmed_labels_painted_selection_spans_its_line_box_about_its_drawn_baseline() {
        use crate::paint::PaintEntry;
        use crate::text::{FONT_CONTEXT, LineHeightValue, TextBoxEdge};
        use peniko::kurbo::Shape;
        // Fira Sans Medium at 16 px on a 20 px line: the line box reaches 15 above the
        // baseline and 5 below it.
        const FIRA_SANS: &[u8] = include_bytes!("../../examples/webgpu/fonts/FiraSans-Medium.ttf");
        FONT_CONTEXT
            .lock()
            .collection
            .register_fonts(FIRA_SANS.to_vec().into(), None);
        for edge in [TextBoxEdge::LineBox, TextBoxEdge::Cap] {
            let root = TestRoot::new();
            let label = Label::new("Hello world").style(move |s| {
                s.font_family("Fira Sans".to_string())
                    .font_size(16.0)
                    .line_height(LineHeightValue::Pt(20.0))
                    .padding(0.0)
                    .text_box_edge(edge)
            });
            let probe = probe(&label);
            let view = Stack::vertical()
                .children((label,))
                .style(|s| s.items_start().padding(11.0))
                .into_view();
            let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
            harness.rebuild();
            let baseline = harness
                .paint_record()
                .draws_of(probe.id)
                .find_map(|entry| match entry {
                    PaintEntry::Glyphs { glyphs, .. } => glyphs.first().map(|g| g.baseline.y),
                    _ => None,
                })
                .expect("glyphs");
            let x = probe.id.visual_rect().x0;
            harness.dispatch_event(primary_press(x + 2.0, baseline - 4.0));
            harness.pointer_move(x + 150.0, baseline - 4.0);
            harness.rebuild();
            let selection = harness
                .paint_record()
                .draws_of(probe.id)
                .find_map(|entry| match entry {
                    PaintEntry::Fill { path, .. } => Some(path.bounding_box()),
                    _ => None,
                })
                .expect("a painted selection");
            // The corners' curves leave a rounding error in the box.
            let from_baseline = |y: f64| ((y - baseline) * 1000.0).round() / 1000.0;
            assert_eq!(
                (from_baseline(selection.y0), from_baseline(selection.y1)),
                (-15.0, 5.0),
                "{edge:?}: the selection about the drawn baseline"
            );
        }
    }

    #[test]
    fn a_labels_selection_is_painted_behind_its_text() {
        use crate::paint::record::tests::{
            HIGHLIGHT, big_text, draw_kinds, text_shows_in_highlight,
        };
        let root = TestRoot::new();
        let label = Label::new("HHHH").style(|s| {
            big_text(s)
                .custom(|s: super::LabelCustomStyle| s.selection_color(HIGHLIGHT).selectable(true))
        });
        let id = label.view_id();
        let other = crate::views::Empty::new().style(|s| s.size(20.0, 20.0).focusable());
        let other_id = other.view_id();
        let view = Stack::vertical()
            .children((label.into_any(), other.into_any()))
            .style(|s| s.items_start());
        let mut harness = HeadlessHarness::new_with_size(root, view.into_view(), 300.0, 200.0);
        harness.rebuild();
        assert_eq!(
            draw_kinds(&mut harness, id),
            ["glyphs"],
            "with no selection"
        );

        let rect = id.visual_rect();
        let y = rect.center().y;
        harness.dispatch_event(primary_press(rect.x0 + 1.0, y));
        harness.pointer_move(rect.x0 + rect.width() * 0.6, y);
        harness.rebuild();
        assert_eq!(
            draw_kinds(&mut harness, id),
            ["highlight", "glyphs"],
            "selected"
        );
        assert!(text_shows_in_highlight(&mut harness, id), "selected");

        harness.pointer_up(rect.x0 + rect.width() * 0.6, y);
        other_id.request_focus();
        harness.rebuild();
        assert_eq!(draw_kinds(&mut harness, id), ["glyphs"], "out of focus");
    }

    /// A label of `width` whose text is all selected, with corners of `radius` if there is one.
    fn selected_label(
        text: &str,
        width: f64,
        radius: impl Fn() -> Option<f64> + 'static,
    ) -> (HeadlessHarness, crate::ViewId) {
        use crate::paint::record::tests::{HIGHLIGHT, big_text};
        let root = TestRoot::new();
        let label = Label::new(text).style(move |s| {
            let radius = radius();
            big_text(s)
                .width(width)
                .text_overflow(super::TextOverflow::Wrap {
                    overflow_wrap: Default::default(),
                    word_break: Default::default(),
                })
                .custom(move |s: super::LabelCustomStyle| {
                    let s = s.selection_color(HIGHLIGHT).selectable(true);
                    match radius {
                        Some(radius) => s.selection_corner_radius(radius),
                        None => s,
                    }
                })
        });
        let id = label.view_id();
        let view = Stack::vertical()
            .children((label.into_any(),))
            .style(|s| s.background(peniko::color::palette::css::WHITE));
        let mut harness = HeadlessHarness::new_with_size(root, view.into_view(), 300.0, 200.0);
        harness.rebuild();
        let rect = id.visual_rect();
        harness.dispatch_event(primary_press(rect.x0 + 1.0, rect.y0 + 5.0));
        harness.pointer_move(rect.x1 - 1.0, rect.y1 - 5.0);
        harness.rebuild();
        (harness, id)
    }

    #[test]
    fn a_labels_selection_has_corners_of_the_radius_set() {
        use crate::paint::record::tests::{HIGHLIGHT, highlight_corner, highlight_radii};
        for (radius, drawn) in [(None, 1.0), (Some(4.0), 4.0), (Some(0.0), 0.0)] {
            let (mut harness, id) = selected_label("HHHH", 250.0, move || radius);
            assert_eq!(highlight_radii(&mut harness, id), [drawn], "{radius:?}");
            let (mut harness, id) = selected_label("HHHH HHHH HHHH", 130.0, move || radius);
            assert_eq!(highlight_radii(&mut harness, id), [drawn; 3], "{radius:?}");
        }
        let highlight = HIGHLIGHT.to_rgba8();
        let highlight = [highlight.r, highlight.g, highlight.b];
        let (mut harness, id) = selected_label("HHHH", 250.0, || Some(0.0));
        assert_eq!(highlight_corner(&mut harness, id), highlight);
        let (mut harness, id) = selected_label("HHHH", 250.0, || Some(4.0));
        assert_eq!(highlight_corner(&mut harness, id), [255; 3]);
    }

    #[test]
    fn a_labels_selection_is_painted_again_when_its_radius_changes() {
        use crate::paint::record::tests::highlight_radii;
        use crate::reactive::{RwSignal, SignalGet, SignalUpdate};
        let radius = RwSignal::new(4.0);
        let (mut harness, id) = selected_label("HHHH", 250.0, move || Some(radius.get()));
        harness.counts();
        radius.set(8.0);
        harness.rebuild();
        assert_eq!(harness.counts().paints, 1);
        assert_eq!(highlight_radii(&mut harness, id), [8.0]);
    }

    #[test]
    fn a_press_and_drag_on_a_placed_label_selects_from_the_glyph_under_the_press() {
        use crate::paint::PaintEntry;
        use crate::text::Affinity;
        use peniko::kurbo::Shape;
        type StyleFn = fn(crate::style::Style) -> crate::style::Style;
        let cases: [(&str, StyleFn); 4] = [
            ("justify_center", |s| s.justify_center()),
            ("justify_end", |s| s.justify_end()),
            ("items_center", |s| s.items_center()),
            ("items_end", |s| s.items_end()),
        ];
        for (what, style) in cases {
            let (mut harness, probe) = box_label(style);
            let drawn = probe.drawn(&mut harness);
            let (i_start, i_end) = {
                let data = probe.data.borrow();
                let layout = data.get_effective_text_layout().expect("a text layout");
                (
                    layout.cursor_point(1, Affinity::Downstream).x,
                    layout.cursor_point(2, Affinity::Downstream).x,
                )
            };
            let label = probe.id.visual_rect().origin();
            let x = label.x + drawn.x + i_start + (i_end - i_start) * 0.25;
            let y = label.y + drawn.y + 8.0;
            harness.dispatch_event(primary_press(x, y));
            harness.pointer_move(label.x + 300.0, y);
            harness.rebuild();
            let record = harness.paint_record();
            let selection_x = record
                .draws_of(probe.id)
                .filter_map(|entry| match entry {
                    PaintEntry::Fill { path, .. } => Some(path.bounding_box().x0),
                    _ => None,
                })
                .fold(f64::INFINITY, f64::min);
            let i_x = label.x + drawn.x + i_start;
            assert!(
                (selection_x - i_x).abs() < 0.01,
                "{what}: a press a quarter into the drawn 'i' at ({x}, {y}) and a drag right \
                 select from x {selection_x}, not from the 'i' at {i_x}"
            );
        }
    }

    /// A label's name, its view and its shared text-layout state.
    type ShapedLabel = (&'static str, crate::ViewId, Rc<RefCell<TextLayoutState>>);

    /// Labels with the theme's props, with every prop at its default, with a custom font, wrapped
    /// and ellipsized, plus a derived label whose text changes before its first style pass, each
    /// with its shared text-layout state.
    fn shaped_labels() -> (HeadlessHarness, Vec<ShapedLabel>) {
        let text = RwSignal::new(String::from("before"));
        let root = TestRoot::new();
        let long = "one two three four five six seven eight";
        let labels = [
            ("default", Label::new("plain text")),
            (
                "all props at their defaults",
                Label::new("plain text").style(|s| {
                    use crate::style::{
                        FontFamily, FontSize, FontStyle, FontWeight, LineHeight, Selectable,
                        StyleValue::Unset, TextAlignProp, TextColor, TextOverflowProp,
                    };
                    s.set_style_value(TextColor, Unset)
                        .set_style_value(TextOverflowProp, Unset)
                        .set_style_value(LineHeight, Unset)
                        .set_style_value(Selectable, Unset)
                        .set_style_value(TextAlignProp, Unset)
                        .set_style_value(FontSize, Unset)
                        .set_style_value(FontFamily, Unset)
                        .set_style_value(FontWeight, Unset)
                        .set_style_value(FontStyle, Unset)
                }),
            ),
            (
                "custom font",
                Label::new("plain text").style(|s| s.font_size(20.0).font_family("monospace")),
            ),
            (
                "wrapped",
                Label::new(long).style(|s| s.text_wrap().width(60.0)),
            ),
            (
                "ellipsized",
                Label::new(long).style(|s| s.text_ellipsis().width(60.0)),
            ),
            ("updated first", Label::new(move || text.get())),
        ];
        let entries = labels
            .iter()
            .map(|(name, l)| (*name, l.view_id(), l.layout_data.clone()))
            .collect();
        let view = Stack::vertical()
            .children(labels.into_iter().map(|(_, l)| l))
            .style(|s| s.size(400.0, 400.0).items_start());
        text.set("after the update".into());
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        (harness, entries)
    }

    #[test]
    fn each_label_shapes_its_text_once_by_the_first_frame() {
        let (_harness, labels) = shaped_labels();
        let counts: Vec<_> = labels
            .iter()
            .map(|(name, _, data)| (*name, data.borrow().base_shapings))
            .collect();
        let once: Vec<_> = labels.iter().map(|(name, _, _)| (*name, 1)).collect();
        assert_eq!(counts, once, "text shapings per label by the first frame");
    }

    #[test]
    fn labels_measure_and_show_their_styled_text_after_the_first_frame() {
        let (harness, labels) = shaped_labels();
        let mut seen = std::collections::HashMap::new();
        for (name, id, data) in &labels {
            let data = data.borrow();
            let base = data.get_text_layout().expect("a shaped text");
            let fresh = data.fresh_base_layout().expect("a shaped text");
            assert_eq!(
                (base.size(), base.visual_line_count()),
                (fresh.size(), fresh.visual_line_count()),
                "the {name} label holds a layout its final style would not shape"
            );
            let shown = data.get_effective_text_layout().expect("a text layout");
            let rect = harness.layout_rect_in_parent(*id);
            seen.insert(
                *name,
                (
                    data.text().map(str::to_owned),
                    rect.size(),
                    shown.visual_line_count(),
                    shown.size().width,
                ),
            );
        }
        let (_, default, _, _) = &seen["default"];
        let (_, custom, _, _) = &seen["custom font"];
        assert!(
            custom.width > default.width && custom.height > default.height,
            "the custom font is not bigger: {custom:?} vs {default:?}"
        );
        let (_, wrapped, lines, _) = &seen["wrapped"];
        assert!(
            *lines > 1 && wrapped.height > default.height * 2.0,
            "the wrapped label is on {lines} lines, {wrapped:?}"
        );
        let (_, _, lines, shown) = &seen["ellipsized"];
        let cut_at_60 = {
            let (_, _, data) = labels
                .iter()
                .find(|(name, ..)| *name == "ellipsized")
                .expect("the ellipsized label");
            let mut reference = data.borrow().clone();
            reference.clear_overflow_state();
            reference.finalize_for_width(60.0);
            reference
                .get_effective_text_layout()
                .expect("a text layout")
                .size()
                .width
        };
        assert!(
            *lines == 1 && *shown == cut_at_60 && *shown <= 60.0,
            "the ellipsized label shows {lines} lines {shown} wide, where the same text cuts \
             at 60 wide to {cut_at_60}, and nothing may pass 60"
        );
        let (text, _, _, _) = &seen["updated first"];
        assert_eq!(text.as_deref(), Some("after the update"));
    }

    /// How many lines "aaaaaaaaaaaa", one word, wraps to in a 40 px wide wrapping label with
    /// `word_break`.
    fn one_word_lines(word_break: crate::text::WordBreak) -> usize {
        use crate::style::TextOverflow;
        use crate::text::OverflowWrap;
        let root = TestRoot::new();
        let label = Label::new("aaaaaaaaaaaa").style(move |s| {
            s.width(40.0).text_overflow(TextOverflow::Wrap {
                overflow_wrap: OverflowWrap::Normal,
                word_break,
            })
        });
        let data = label.layout_data.clone();
        let view = Stack::vertical()
            .children((label,))
            .style(|s| s.size(400.0, 400.0).items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        data.borrow()
            .get_effective_text_layout()
            .expect("a text layout")
            .visual_line_count()
    }

    #[test]
    fn a_wrapping_label_with_break_all_breaks_inside_a_word_wider_than_it() {
        use crate::text::WordBreak;
        assert!(
            one_word_lines(WordBreak::BreakAll) > 1,
            "BreakAll: one line"
        );
        assert_eq!(one_word_lines(WordBreak::Normal), 1, "Normal");
    }
}
