use crate::style::PropExtractorExt;
use std::{any::Any, cell::RefCell, fmt::Display, rc::Rc};

use crate::{
    Clipboard, ViewId,
    context::{EventCx, PaintCx, UpdateCx},
    event::{Event, EventPropagation, FocusEvent, Phase, listener},
    prop_extractor,
    style::{
        ContextValue, CustomStylable, CustomStyle, ExprStyle, FontProps, LineHeight, Selectable,
        SelectionColor, SelectionCornerRadius, SelectionStyle, Style, TextAlignProp, TextColor,
        TextOverflow, TextOverflowProp,
    },
    style_class,
    text::{
        Attrs, AttrsList, Cursor, FamilyOwned, TextLayout, TextLayoutState, TextSelection,
        WordBreakStrength,
    },
    view::{LayoutNodeCx, View},
};
use floem_reactive::UpdaterEffect;
use floem_renderer::Renderer;
use peniko::{
    Brush,
    color::palette::{self},
    kurbo::Point,
};
use ui_events::{
    keyboard::{Key, KeyState, KeyboardEvent},
    pointer::{PointerButtonEvent, PointerEvent},
};

use super::{Decorators, TextCommand};

prop_extractor! {
    LabelProps {
        color: TextColor,
        text_overflow: TextOverflowProp,
        line_height: LineHeight,
        text_selectable: Selectable,
        text_align: TextAlignProp,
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
/// # use floem::text::TextOverflowChanged;
/// Label::derived(|| "Some long text that might overflow")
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

/// A View that can display text from a [`String`]. See [`label`], [`text`], and [`static_label`].
pub struct Label {
    id: ViewId,
    label: String,
    /// Layout data containing text layouts and overflow handling logic
    layout_data: Rc<RefCell<TextLayoutState>>,
    selection_state: SelectionState,
    selection_style: SelectionStyle,
    font_props: FontProps,
    label_props: LabelProps,
    text_node: Option<taffy::NodeId>,
    layout_node: Option<taffy::NodeId>,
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
            text_node: None,
            layout_node: None,
            selection_state: SelectionState::None,
            selection_style: Default::default(),
            font_props: FontProps::default(),
            label_props: Default::default(),
            shaped: false,
        };
        label.set_taffy_layout();
        label.class(LabelClass)
    }

    /// Creates a new non-reactive label from any type that implements [`Display`].
    ///
    /// ## Example
    /// ```rust
    /// use floem::views::*;
    ///
    /// Label::new("Hello, world!");
    /// Label::new(42);
    /// ```
    pub fn new<S: Display>(label: S) -> Self {
        Self::new_internal(ViewId::new(), label.to_string())
    }

    /// Creates a new non-reactive label with a pre-existing [`ViewId`].
    ///
    /// This is useful for lazy view construction where the `ViewId` is created
    /// before the view itself.
    pub fn with_id<S: Display>(id: ViewId, label: S) -> Self {
        Self::new_internal(id, label.to_string())
    }

    /// Creates a derived label that automatically updates when its dependencies change.
    ///
    /// ## Example
    /// ```rust
    /// use floem::{reactive::*, views::*};
    ///
    /// let count = RwSignal::new(0);
    /// Label::derived(move || format!("Count: {}", count.get()));
    /// ```
    pub fn derived<S: Display + 'static>(label: impl Fn() -> S + 'static) -> Self {
        let id = ViewId::new();
        let initial_label = UpdaterEffect::new(
            move || label().to_string(),
            move |new_label| id.update_state(new_label),
        );
        Self::new_internal(id, initial_label).on_event_cont(listener::FocusLost, move |_, _| {
            id.request_layout();
        })
    }

    fn with_effective_text_layout<O>(&self, with: impl FnOnce(&TextLayout) -> O) -> O {
        self.layout_data.borrow().with_effective_text_layout(with)
    }
}

/// A non-reactive view that can display text from an item that implements [`Display`]. See also [`label`].
///
/// ## Example
/// ```rust
/// use floem::views::*;
///
/// stack((
///    text("non-reactive-text"),
///    text(505),
/// ));
/// ```
#[deprecated(since = "0.2.0", note = "Use Label::new() instead")]
pub fn text<S: Display>(text: S) -> Label {
    Label::new(text)
}

/// A non-reactive view that can display text from an item that can be turned into a [`String`]. See also [`label`].
#[deprecated(since = "0.2.0", note = "Use Label::new() instead")]
pub fn static_label(label: impl Into<String>) -> Label {
    Label::new(label.into())
}

/// A view that can reactively display text from an item that implements [`Display`]. See also [`text`] for a non-reactive label.
///
/// ## Example
/// ```rust
/// use floem::{reactive::*, views::*};
///
/// let text = RwSignal::new("Reactive text to be displayed".to_string());
///
/// label(move || text.get());
/// ```
#[deprecated(since = "0.2.0", note = "Use Label::derived() instead")]
pub fn label<S: Display + 'static>(label: impl Fn() -> S + 'static) -> Label {
    Label::derived(label)
}

impl Label {
    fn mark_text_measure_dirty(&self) {
        if let Some(text_node) = self.text_node {
            let _ = self.id.taffy().borrow_mut().mark_dirty(text_node);
        }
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
            && word_break != WordBreakStrength::Normal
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
        layout_data.set_text(&self.label, attrs_list, align);
        drop(layout_data);
        self.shaped = true;

        self.mark_text_measure_dirty();
    }

    /// An aligned label's text node fills the content box, so its finalize hook aligns the text
    /// within the label's width; an unaligned one stays the text's size, so `justify_*` places it.
    fn set_text_node_growth(&self) {
        let Some(text_node) = self.text_node else {
            return;
        };
        let grow = if self.label_props.text_align().is_some() {
            1.0
        } else {
            0.0
        };
        let taffy = self.id.taffy();
        let mut taffy = taffy.borrow_mut();
        if taffy.style(text_node).is_ok_and(|s| s.flex_grow != grow) {
            let _ = taffy.set_style(
                text_node,
                taffy::Style {
                    flex_grow: grow,
                    ..taffy::Style::DEFAULT
                },
            );
        }
    }

    fn get_hit_point(&self, point: Point) -> Option<Cursor> {
        let (Some(parent_node), Some(text_node)) = (self.layout_node, self.text_node) else {
            return None;
        };

        let text_loc = self.get_text_origin(parent_node, text_node);
        self.with_effective_text_layout(|l| l.hit_test(point - text_loc.to_vec2()))
    }

    fn get_text_origin(&self, parent_node: taffy::NodeId, text_node: taffy::NodeId) -> Point {
        let content_rect = self
            .id
            .get_content_rect_relative(text_node, parent_node)
            .unwrap_or_default();
        self.layout_data.borrow().centered_text_origin(content_rect)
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

    fn handle_modifier_cmd(&mut self, command: &TextCommand) -> bool {
        match command {
            TextCommand::Copy => {
                if let Some(selection) = self.selection() {
                    let layout_data = self.layout_data.borrow();
                    if let Some(text_layout) = layout_data.get_effective_text_layout() {
                        let range = text_layout.selection_text_range(&selection);
                        let selection_txt = self.label[range].into();
                        let _ = Clipboard::set_contents(selection_txt);
                    }
                }
                true
            }
            _ => false,
        }
    }
    fn handle_key_down(&mut self, event: &KeyboardEvent) -> bool {
        if event.modifiers.is_empty() {
            return false;
        }
        if !matches!(event.key, Key::Character(_)) {
            return false;
        }

        self.handle_modifier_cmd(&event.into())
    }

    fn paint_selection(&self, text_loc: Point, paint_cx: &mut PaintCx) {
        if let Some(selection) = self.selection() {
            let selection_color = self.selection_style.selection_color();
            self.layout_data
                .borrow()
                .selection_rects_for_selection(&selection, text_loc, |rect| {
                    paint_cx.fill(&rect, &selection_color, 0.0);
                });
        }
    }

    fn set_taffy_layout(&mut self) {
        let taffy_node = self.id.taffy_node();
        let taffy = self.id.taffy();
        let mut taffy = taffy.borrow_mut();
        let text_node = taffy
            .new_leaf(taffy::Style {
                ..taffy::Style::DEFAULT
            })
            .unwrap();

        let layout_fn = TextLayoutState::create_taffy_layout_fn(self.layout_data.clone());
        let finalize_fn = TextLayoutState::create_finalize_fn(self.layout_data.clone());
        self.text_node = Some(text_node);
        self.layout_node = Some(taffy_node);

        taffy
            .set_node_context(
                text_node,
                Some(LayoutNodeCx::Custom {
                    measure: layout_fn,
                    finalize: Some(finalize_fn),
                }),
            )
            .unwrap();
        taffy.set_children(taffy_node, &[text_node]).unwrap();
    }
}

impl View for Label {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<Style> {
        None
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
            Event::Pointer(PointerEvent::Down(PointerButtonEvent { state, pointer, .. }))
                if self.label_props.text_selectable()
                    && state
                        .buttons
                        .contains(ui_events::pointer::PointerButton::Primary) =>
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
            Event::Pointer(PointerEvent::Up { .. }) => {
                self.selection_state = match self.selection_state {
                    SelectionState::Selecting(selection) if !selection.is_collapsed() => {
                        SelectionState::Selected(selection)
                    }
                    _ => SelectionState::None,
                };
                cx.window_state.request_paint(self.id);
            }
            Event::Key(
                ke @ KeyboardEvent {
                    state: KeyState::Down,
                    ..
                },
            ) => {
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
            self.set_text_node_growth();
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

        let (Some(this_node), Some(text_node)) = (self.layout_node, self.text_node) else {
            return;
        };

        let text_loc = self.get_text_origin(this_node, text_node);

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
    use std::cell::RefCell;
    use std::rc::Rc;

    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

    use crate::text::TextLayoutState;

    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::views::{Decorators, Label, Stack};
    use crate::{HasViewId, IntoView};

    // The ellipsis cut keeps a glyph that only partly fits: 0.7 px past the width with macOS
    // and Windows fonts. A whole extra glyph is wider than this.
    const ELLIPSIS_OVERSHOOT: f64 = 1.0;

    #[test]
    fn a_derived_label_repaints_in_the_turn_its_text_changes() {
        let text = RwSignal::new(String::from("8"));
        let root = TestRoot::new();
        let label = Label::derived(move || text.get());
        let label_id = label.view_id();
        let view = Stack::vertical((label,))
            .style(|s| s.size(400.0, 200.0).items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
        harness.rebuild();
        harness.paint();
        harness.clear_paint_request();

        let before = harness.get_layout_rect(label_id).width();
        text.set("9".into());
        harness.process_update_no_paint();
        assert_eq!(
            harness.get_layout_rect(label_id).width(),
            before,
            "same width"
        );
        assert!(harness.paint_requested(), "the new text requested no paint");
    }

    #[test]
    fn a_label_whose_text_grows_is_laid_out_and_repainted_in_that_turn() {
        let text = RwSignal::new(String::from("8"));
        let root = TestRoot::new();
        let label = Label::derived(move || text.get());
        let label_id = label.view_id();
        let view = Stack::vertical((label,))
            .style(|s| s.size(400.0, 200.0).items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
        harness.rebuild();
        harness.paint();
        harness.clear_paint_request();

        let before = harness.get_layout_rect(label_id).width();
        text.set("123456".into());
        harness.process_update_no_paint();
        let after = harness.get_layout_rect(label_id).width();
        assert!(after > before, "still {after} wide, was {before}");
        assert!(harness.paint_requested(), "the new text requested no paint");
    }

    #[test]
    fn a_scroll_routes_no_layout_notification_to_labels() {
        use crate::views::Scroll;
        let root = TestRoot::new();
        let labels: Vec<_> = (0..20)
            .map(|i| Label::new(format!("row {i}")).style(|s| s.size(80.0, 20.0)))
            .collect();
        let ids: Vec<_> = labels.iter().map(|l| l.view_id()).collect();
        let column = Stack::vertical_from_iter(labels);
        let view = Scroll::new(column).style(|s| s.size(100.0, 100.0));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.rebuild();
        harness.process_update_no_paint();
        let notified = || -> Vec<_> { ids.iter().map(|id| id.state().borrow().layout).collect() };
        let before = notified();
        harness.scroll_down(50.0, 50.0, 40.0);
        harness.process_update_no_paint();
        for (i, (b, a)) in before.iter().zip(notified()).enumerate() {
            assert_eq!(
                b.map(|b| b.new_window_origin),
                a.map(|a| a.new_window_origin),
                "label {i} got a layout notification for the scroll"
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
        let view = Stack::vertical((label,))
            .style(move |s| s.width(width.get()).items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        let narrow = harness.get_layout_rect(label_id).height();
        width.set(400.0);
        harness.process_update_no_paint();
        let wide = harness.get_layout_rect(label_id).height();
        assert!(
            narrow > wide,
            "the new label wrapped at its first width: {narrow} vs {wide}"
        );
        width.set(60.0);
        harness.process_update_no_paint();
        assert_eq!(
            harness.get_layout_rect(label_id).height(),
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
        let view = Stack::vertical((label,))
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
        assert!(
            first <= 60.0 + ELLIPSIS_OVERSHOOT,
            "cut to {first} wide, past 60 by more than a partly fitting glyph"
        );
        width.set(400.0);
        harness.process_update_no_paint();
        assert_eq!(shown(), full, "shown in full once wide");
        width.set(60.0);
        harness.process_update_no_paint();
        assert_eq!(shown(), first, "cut again once narrowed");
    }

    #[test]
    fn a_layout_listener_still_hears_a_scroll() {
        use std::cell::Cell;
        use std::rc::Rc;

        use crate::context::LayoutChanged;
        use crate::views::{Empty, Scroll};

        let heard = Rc::new(Cell::new(0));
        let count = heard.clone();
        let root = TestRoot::new();
        let watched = Empty::new()
            .style(|s| s.size(80.0, 20.0))
            .on_event_cont(LayoutChanged::listener(), move |_, _| {
                count.set(count.get() + 1)
            });
        let column = Stack::vertical((watched, Empty::new().style(|s| s.size(80.0, 400.0))));
        let view = Scroll::new(column).style(|s| s.size(100.0, 100.0));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.rebuild();
        harness.process_update_no_paint();
        let before = heard.get();
        harness.scroll_down(50.0, 50.0, 40.0);
        harness.process_update_no_paint();
        assert!(
            heard.get() > before,
            "a scroll moved its window origin, unheard"
        );
    }

    /// A "hi" label styled by `style`, built and laid out, and where it draws its first glyph
    /// relative to the label: the text node's x plus the glyph's x in the text layout.
    fn hi_label(
        style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> (HeadlessHarness, impl Fn() -> f64) {
        use crate::text::Affinity;
        let root = TestRoot::new();
        let label = Label::new("hi").style(style);
        let id = label.view_id();
        let data = label.layout_data.clone();
        let view = Stack::vertical((label,))
            .style(|s| s.items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        let drawn = move || {
            let node_x = {
                let taffy = id.taffy();
                let taffy = taffy.borrow();
                let text_node = taffy.children(id.taffy_node()).unwrap()[0];
                taffy.layout(text_node).unwrap().location.x as f64
            };
            let glyph_x = data
                .borrow()
                .get_effective_text_layout()
                .expect("a text layout")
                .cursor_point(0, Affinity::Downstream)
                .x;
            node_x + glyph_x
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
        let mut seen = vec![drawn()];
        for w in &widths[1..] {
            width.set(*w);
            harness.process_update_no_paint();
            seen.push(drawn());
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
        let mut seen = vec![drawn()];
        align.set(Some(Alignment::End));
        harness.process_update_no_paint();
        seen.push(drawn());
        align.set(None);
        harness.process_update_no_paint();
        seen.push(drawn());
        assert!(
            seen[0] > 80.0 && seen[0] < 100.0 && seen[1] > 170.0 && seen[2] == seen[0],
            "a justify-centred label, then end-aligned, then not, draws its first glyph at {seen:?}"
        );
    }

    /// Labels with the theme's props, with every prop at its default, with a custom font, wrapped
    /// and ellipsized, plus a derived label whose text changes before its first style pass, each
    /// with its shared text-layout state.
    fn shaped_labels() -> (
        HeadlessHarness,
        Vec<(&'static str, crate::ViewId, Rc<RefCell<TextLayoutState>>)>,
    ) {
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
            ("updated first", Label::derived(move || text.get())),
        ];
        let entries = labels
            .iter()
            .map(|(name, l)| (*name, l.view_id(), l.layout_data.clone()))
            .collect();
        let view = Stack::vertical_from_iter(labels.into_iter().map(|(_, l)| l))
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
            let rect = harness.get_layout_rect(*id);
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
            *lines == 1 && *shown == cut_at_60 && *shown <= 60.0 + ELLIPSIS_OVERSHOOT,
            "the ellipsized label shows {lines} lines {shown} wide, where the same text cuts \
             at 60 wide to {cut_at_60}, and no more than a partly fitting glyph may pass 60"
        );
        let (text, _, _, _) = &seen["updated first"];
        assert_eq!(text.as_deref(), Some("after the update"));
    }
}
