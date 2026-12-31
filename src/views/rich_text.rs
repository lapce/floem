use std::{any::Any, cell::RefCell, rc::Rc};

use floem_renderer::text::{Attrs, AttrsList, AttrsOwned};
use peniko::{Color, color::palette};
use smallvec::{SmallVec, smallvec};
use taffy::tree::NodeId;

use crate::{
    IntoView,
    context::UpdateCx,
    view::{IntoValue, LayoutNodeCx, View, ViewId},
};

use crate::style::{PropExtractorExt, TextBoxEdgeProp, TextCenterEdgeProp, TextOverflowProp};
use crate::text::TextLayoutState;

crate::prop_extractor! {
    RichTextProps {
        text_overflow: TextOverflowProp,
        text_box_edge: TextBoxEdgeProp,
        text_center_edge: TextCenterEdgeProp,
    }
}

/// Text whose parts look different, by an [`AttrsList`].
///
/// ```rust
/// use floem::prelude::*;
/// use floem::text::{Attrs, AttrsList, FontWeight};
///
/// fn greeting(name: RwSignal<String>) -> impl IntoView {
///     RichText::new(move || {
///         let text = format!("Hello {}", name.get());
///         let mut attrs = AttrsList::new(Attrs::new());
///         attrs.add_span(6..text.len(), Attrs::new().weight(FontWeight::BOLD));
///         (text, attrs)
///     })
/// }
/// ```
pub struct RichText {
    id: ViewId,
    /// Layout data containing text layouts and overflow handling logic
    layout_data: Rc<RefCell<TextLayoutState>>,
    props: RichTextProps,
    text_node: Option<NodeId>,
    layout_node: Option<NodeId>,
}

impl RichText {
    /// Shows a text with its attributes, or what a closure gives, which it follows.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<M>(text: impl IntoValue<(String, AttrsList), M>) -> Self {
        let id = ViewId::new();
        let (text, attrs_list) = text
            .into_value()
            .follow(move |new_text| id.update_state(new_text));

        let layout_data = Rc::new(RefCell::new(TextLayoutState::new(Some(id))));

        // Initialize the layout data with the text and attrs
        {
            let mut data = layout_data.borrow_mut();
            data.set_text(&text, attrs_list, None);
        }

        let mut rich_text = RichText {
            id,
            layout_data,
            props: RichTextProps::default(),
            text_node: None,
            layout_node: None,
        };

        rich_text.set_taffy_layout();
        rich_text
    }
}

/// Use [`RichText::new`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `RichText::new(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn rich_text(
    _text: String,
    _attrs_list: AttrsList,
    text_fn: impl Fn() -> (String, AttrsList) + 'static,
) -> RichText {
    RichText::new(text_fn)
}

impl RichText {
    fn mark_text_measure_dirty(&self) {
        if let Some(text_node) = self.text_node {
            let _ = self.id.taffy().borrow_mut().mark_dirty(text_node);
        }
        let _ = self.id.mark_view_layout_dirty();
    }

    fn set_taffy_layout(&mut self) {
        let taffy_node = self.id.taffy_node();
        let taffy = self.id.taffy();
        let mut taffy = taffy.borrow_mut();
        let text_node = taffy
            .new_leaf(taffy::Style {
                min_size: taffy::Size {
                    width: taffy::LengthPercentageAuto::length(0.0),
                    height: taffy::LengthPercentageAuto::auto(),
                },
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
                    baseline: None,
                }),
            )
            .unwrap();
        taffy.set_children(taffy_node, &[text_node]).unwrap();
    }
}

impl View for RichText {
    fn id(&self) -> ViewId {
        self.id
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Label);
        if let Some(text) = self.layout_data.borrow().text() {
            node.set_value(text);
        }
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        self.layout_data
            .borrow()
            .get_text_layout()
            .map(|_| {
                let data = self.layout_data.borrow();
                format!(
                    "RichText: {:?}",
                    crate::text::paragraph_ranges(data.text().unwrap_or_default())
                        .map(|r| data.text().unwrap_or_default()[r].to_string())
                        .collect::<Vec<_>>()
                )
            })
            .unwrap_or_else(|| "RichText: <empty>".to_string())
            .into()
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        if self.props.read(cx) {
            let mut layout_data = self.layout_data.borrow_mut();
            layout_data.set_text_overflow(self.props.text_overflow());
            layout_data.set_text_box_edge(self.props.text_box_edge());
            layout_data.set_text_center_edge(self.props.text_center_edge());
            drop(layout_data);
            self.mark_text_measure_dirty();
            self.id.request_layout();
            self.id.request_paint();
        }
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
        if let Ok(state) = state.downcast::<(String, AttrsList)>() {
            let (text, attrs_list) = *state;

            let mut data = self.layout_data.borrow_mut();
            data.set_text(&text, attrs_list, None);
            drop(data);

            self.mark_text_measure_dirty();
            self.id.request_layout();
            self.id.request_paint();
        }
    }

    fn paint(&mut self, cx: &mut crate::context::PaintCx) {
        let (Some(parent_node), Some(text_node)) = (self.layout_node, self.text_node) else {
            return;
        };

        let text_loc = self
            .id
            .content_rect_relative(text_node, parent_node)
            .unwrap_or_default()
            .origin();

        self.layout_data
            .borrow()
            .with_effective_text_layout(|layout| {
                layout.draw(cx, text_loc);
            });
    }
}

#[derive(Clone, Debug)]
pub struct RichSpan<'a> {
    text: &'a str,
    attrs: Attrs<'a>,
}
#[allow(clippy::wrong_self_convention)]
impl<'a> RichSpan<'a> {
    fn to_owned(self) -> RichSpanOwned {
        let len = self.text.len();
        RichSpanOwned {
            text: self.text.to_string(),
            spans: smallvec::smallvec![(0..len, AttrsOwned::new(self.attrs))],
        }
    }
    pub fn color(mut self, color: Color) -> Self {
        self.attrs = self.attrs.color(color);
        self
    }

    pub fn family(mut self, family: &'a [floem_renderer::text::FamilyOwned]) -> RichSpan<'a> {
        self.attrs = self.attrs.family(family);
        self
    }

    pub fn font_width(mut self, stretch: floem_renderer::text::FontWidth) -> RichSpan<'a> {
        self.attrs = self.attrs.font_width(stretch);
        self
    }

    pub fn text_style(mut self, style: floem_renderer::text::FontStyle) -> RichSpan<'a> {
        self.attrs = self.attrs.font_style(style);
        self
    }

    pub fn weight(mut self, weight: floem_renderer::text::FontWeight) -> RichSpan<'a> {
        self.attrs = self.attrs.weight(weight);
        self
    }

    pub fn line_height(
        mut self,
        line_height: floem_renderer::text::LineHeightValue,
    ) -> RichSpan<'a> {
        self.attrs = self.attrs.line_height(line_height);
        self
    }

    pub fn font_size(mut self, font_size: f32) -> RichSpan<'a> {
        self.attrs = self.attrs.font_size(font_size);
        self
    }

    pub fn raw_weight(mut self, weight: u16) -> RichSpan<'a> {
        self.attrs = self.attrs.raw_weight(weight);
        self
    }
}
#[derive(Clone, Debug)]
pub struct RichSpanOwned {
    text: String,
    spans: SmallVec<[(std::ops::Range<usize>, AttrsOwned); 3]>,
}
impl IntoView for RichSpanOwned {
    type V = RichText;
    type Intermediate = RichText;

    fn into_intermediate(self) -> Self::Intermediate {
        let mut attrs_list = AttrsList::new(Attrs::new().color(palette::css::BLACK));
        for span in self.spans {
            attrs_list.add_span(span.0, span.1.as_attrs());
        }
        RichText::new((self.text, attrs_list))
    }
}
impl<'a> IntoView for RichSpan<'a> {
    type V = RichText;
    type Intermediate = RichText;

    fn into_intermediate(self) -> Self::Intermediate {
        self.to_owned().into_intermediate()
    }
}
impl<'a, S> std::ops::Add<S> for RichSpan<'a>
where
    RichSpan<'a>: From<S>,
{
    type Output = RichSpanOwned;

    fn add(self, rhs: S) -> Self::Output {
        let self_len = self.text.len();
        let rhs: RichSpan = rhs.into();
        let rhs_len = rhs.text.len();
        RichSpanOwned {
            text: self.text.to_string() + rhs.text,
            spans: smallvec![
                (0..self_len, AttrsOwned::new(self.attrs)),
                (self_len..self_len + rhs_len, AttrsOwned::new(rhs.attrs)),
            ],
        }
    }
}
impl<'a> std::ops::Add<&'a str> for RichSpan<'a> {
    type Output = RichSpanOwned;

    fn add(self, rhs: &'a str) -> Self::Output {
        let self_len = self.text.len();
        let rhs_len = rhs.len();
        RichSpanOwned {
            text: self.text.to_string() + rhs,
            spans: smallvec![
                (0..self_len, AttrsOwned::new(self.attrs)),
                (
                    self_len..self_len + rhs_len,
                    AttrsOwned::new(Attrs::new().color(palette::css::BLACK))
                ),
            ],
        }
    }
}
impl std::ops::Add<String> for RichSpan<'_> {
    type Output = RichSpanOwned;

    fn add(self, rhs: String) -> Self::Output {
        let self_len = self.text.len();
        let rhs_len = rhs.len();
        RichSpanOwned {
            text: self.text.to_string() + &rhs,
            spans: smallvec![
                (0..self_len, AttrsOwned::new(self.attrs)),
                (
                    self_len..self_len + rhs_len,
                    AttrsOwned::new(Attrs::new().color(palette::css::BLACK))
                ),
            ],
        }
    }
}
impl<'a, S> std::ops::Add<S> for RichSpanOwned
where
    RichSpan<'a>: From<S>,
{
    type Output = Self;

    fn add(mut self, rhs: S) -> Self::Output {
        let rhs: RichSpan = rhs.into();
        let self_len = self.text.len();
        let new_text = self.text + rhs.text;
        self.spans
            .push((self_len..new_text.len(), AttrsOwned::new(rhs.attrs)));
        Self {
            text: new_text,
            spans: self.spans,
        }
    }
}
impl std::ops::Add<&str> for RichSpanOwned {
    type Output = RichSpanOwned;

    fn add(mut self, rhs: &str) -> Self::Output {
        let self_len = self.text.len();
        let new_text = self.text + rhs;
        self.spans.push((
            self_len..new_text.len(),
            AttrsOwned::new(Attrs::new().color(palette::css::BLACK)),
        ));
        Self {
            text: new_text,
            spans: self.spans,
        }
    }
}
impl std::ops::Add<String> for RichSpanOwned {
    type Output = RichSpanOwned;

    fn add(mut self, rhs: String) -> Self::Output {
        let self_len = self.text.len();
        let new_text = self.text + &rhs;
        self.spans.push((
            self_len..new_text.len(),
            AttrsOwned::new(Attrs::new().color(palette::css::BLACK)),
        ));
        Self {
            text: new_text,
            spans: self.spans,
        }
    }
}
impl std::ops::Add for RichSpanOwned {
    type Output = Self;

    fn add(mut self, rhs: Self) -> Self::Output {
        let self_len = self.text.len();
        self.spans.extend(
            rhs.spans
                .into_iter()
                .map(|span| ((span.0.start + self_len)..(span.0.end + self_len), span.1)),
        );
        Self {
            text: self.text + &rhs.text,
            spans: self.spans,
        }
    }
}

pub trait RichTextExt<'a>
where
    Self: Sized,
    RichSpan<'a>: From<Self>,
{
    fn color(self, color: Color) -> RichSpan<'a> {
        let span: RichSpan = self.into();
        span.color(color)
    }
    fn red(self) -> RichSpan<'a> {
        self.color(palette::css::RED)
    }
    fn blue(self) -> RichSpan<'a> {
        self.color(palette::css::BLUE)
    }

    fn green(self) -> RichSpan<'a> {
        self.color(palette::css::GREEN)
    }

    fn yellow(self) -> RichSpan<'a> {
        self.color(palette::css::YELLOW)
    }

    fn black(self) -> RichSpan<'a> {
        self.color(palette::css::BLACK)
    }

    fn white(self) -> RichSpan<'a> {
        self.color(palette::css::WHITE)
    }

    fn gray(self) -> RichSpan<'a> {
        self.color(palette::css::GRAY)
    }

    fn cyan(self) -> RichSpan<'a> {
        self.color(palette::css::CYAN)
    }

    fn magenta(self) -> RichSpan<'a> {
        self.color(palette::css::MAGENTA)
    }

    fn orange(self) -> RichSpan<'a> {
        self.color(palette::css::ORANGE)
    }

    fn purple(self) -> RichSpan<'a> {
        self.color(palette::css::PURPLE)
    }

    fn pink(self) -> RichSpan<'a> {
        self.color(palette::css::PINK)
    }

    fn family(self, family: &'a [crate::text::FamilyOwned]) -> RichSpan<'a> {
        let span: RichSpan = self.into();
        span.family(family)
    }
    fn stretch(self, stretch: crate::text::FontWidth) -> RichSpan<'a> {
        let span: RichSpan = self.into();
        span.font_width(stretch)
    }
    fn text_style(self, style: crate::text::FontStyle) -> RichSpan<'a> {
        let span: RichSpan = self.into();
        span.text_style(style)
    }
    fn italic(self) -> RichSpan<'a> {
        self.text_style(crate::text::FontStyle::Italic)
    }
    fn oblique(self) -> RichSpan<'a> {
        self.text_style(crate::text::FontStyle::Oblique(None))
    }

    fn weight(self, weight: crate::text::FontWeight) -> RichSpan<'a> {
        let span: RichSpan = self.into();
        span.weight(weight)
    }
    fn thin(self) -> RichSpan<'a> {
        self.weight(crate::text::FontWeight::THIN)
    }
    fn extra_light(self) -> RichSpan<'a> {
        self.weight(crate::text::FontWeight::EXTRA_LIGHT)
    }
    fn light(self) -> RichSpan<'a> {
        self.weight(crate::text::FontWeight::LIGHT)
    }
    fn medium(self) -> RichSpan<'a> {
        self.weight(crate::text::FontWeight::MEDIUM)
    }
    fn semibold(self) -> RichSpan<'a> {
        self.weight(crate::text::FontWeight::SEMI_BOLD)
    }
    fn bold(self) -> RichSpan<'a> {
        self.weight(crate::text::FontWeight::BOLD)
    }
    fn extra_bold(self) -> RichSpan<'a> {
        self.weight(crate::text::FontWeight::EXTRA_BOLD)
    }

    fn raw_weight(self, weight: u16) -> RichSpan<'a> {
        let span: RichSpan = self.into();
        span.raw_weight(weight)
    }
    fn font_size(self, font_size: f32) -> RichSpan<'a> {
        let span: RichSpan = self.into();
        span.font_size(font_size)
    }

    fn line_height(self, line_height: crate::text::LineHeightValue) -> RichSpan<'a> {
        let span: RichSpan = self.into();
        span.line_height(line_height)
    }
}

impl<'a, S> RichTextExt<'a> for S
where
    S: AsRef<str>,
    RichSpan<'a>: From<S>,
{
}
impl<'a, S: AsRef<str> + 'a> From<&'a S> for RichSpan<'a> {
    fn from(value: &'a S) -> Self {
        RichSpan {
            text: value.as_ref(),
            attrs: Attrs::new().color(palette::css::BLACK),
        }
    }
}
impl<'a> RichTextExt<'a> for RichSpan<'a> {}

#[cfg(test)]
mod tests {
    use crate::view::ParentView;
    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
    use floem_renderer::text::{Attrs, AttrsList, FamilyOwned};
    use peniko::color::palette;

    use super::RichText;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::style::Style;
    use crate::views::{Decorators, Scroll, Stack};
    use crate::{AnyView, HasViewId, IntoView};
    use peniko::kurbo::Size;

    #[test]
    fn a_rich_text_repaints_in_the_turn_its_text_changes() {
        // DejaVu Serif's digits share one advance; a platform's default font need not.
        const DEJAVU_SERIF: &[u8] = include_bytes!("../../examples/webgpu/fonts/DejaVuSerif.ttf");
        crate::text::FONT_CONTEXT
            .lock()
            .collection
            .register_fonts(DEJAVU_SERIF.to_vec().into(), None);
        let family = [FamilyOwned::Name("DejaVu Serif".to_string())];
        let text = RwSignal::new(String::from("8"));
        let attrs = move || AttrsList::new(Attrs::new().family(&family).color(palette::css::BLACK));
        let root = TestRoot::new();
        let rich = RichText::new(move || (text.get(), attrs()));
        let rich_id = rich.view_id();
        let view = Stack::vertical()
            .children((rich,))
            .style(|s| s.size(400.0, 200.0).items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
        harness.rebuild();
        harness.paint();
        harness.clear_paint_request();

        let before = harness.layout_rect_in_parent(rich_id).size();
        text.set("9".into());
        harness.process_update_no_paint();
        assert_eq!(
            harness.layout_rect_in_parent(rich_id).size(),
            before,
            "same size"
        );
        assert!(harness.paint_requested(), "the new text requested no paint");
    }

    const WORDS: &str = "one two three four";

    /// The size of a rich text styled `own` in what `around` makes of it, in a window of 400.
    fn size(text: &str, own: fn(Style) -> Style, around: impl FnOnce(RichText) -> AnyView) -> Size {
        let root = TestRoot::new();
        let rich = RichText::new((text.to_string(), AttrsList::new(Attrs::new())));
        let id = rich.view_id();
        let view = Stack::vertical()
            .children(around(rich.style(own)))
            .style(|s| s.size(400.0, 400.0).items_start());
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        harness.layout_rect_in_parent(id).size()
    }

    #[test]
    fn a_rich_text_that_is_given_less_width_than_its_text_breaks_it() {
        type Styled = fn(Style) -> Style;
        let cases: [(&str, Styled, Styled); 4] = [
            ("a width", |s| s, |s| s.width(60.0)),
            ("a max width", |s| s, |s| s.max_width(60.0)),
            ("stretched", |s| s.flex_col().width(60.0), |s| s),
            ("shrunk", |s| s.width(60.0), |s| s.min_width(0.0)),
        ];
        for text in [WORDS, "Donaudampfschifffahrt"] {
            let line = size(text, |s| s, |rich| rich.into_any()).height;
            for (what, parent, own) in cases {
                let around = |rich| Stack::new().children(rich).style(parent).into_any();
                let size = size(text, own, around);
                assert_eq!(size.width, 60.0, "{what}: {text}");
                assert!(size.height > line * 1.5, "{what}: {text}");
            }
        }
    }

    #[test]
    fn a_rich_text_can_clip_or_ellipsize_instead_of_wrapping() {
        let shown = |overflow: fn(Style) -> Style| {
            let root = TestRoot::new();
            let rich = RichText::new((WORDS.to_string(), AttrsList::new(Attrs::new())))
                .style(move |s| overflow(s.width(60.0)));
            let data = rich.layout_data.clone();
            let view = Stack::vertical().children(rich).style(|s| s.items_start());
            let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
            harness.rebuild();
            data.borrow().with_effective_text_layout(|layout| {
                (layout.visual_line_count(), layout.text().to_string())
            })
        };

        let (lines, clipped) = shown(Style::text_clip);
        assert_eq!(lines, 1);
        assert_eq!(clipped, WORDS);
        let (lines, ellipsized) = shown(Style::text_ellipsis);
        assert_eq!(lines, 1);
        assert!(ellipsized.ends_with("..."));
    }

    #[test]
    fn a_rich_text_that_is_not_given_a_width_stays_in_one_line_however_little_room_there_is() {
        let natural = size(WORDS, |s| s, |rich| rich.into_any());
        let row = |rich: RichText| Stack::new().children(rich).style(|s| s.width(60.0));
        let scroll = |rich| Scroll::new(rich).style(|s| s.size(60.0, 60.0));
        assert_eq!(size(WORDS, |s| s, |rich| row(rich).into_any()), natural);
        assert_eq!(size(WORDS, |s| s, |rich| scroll(rich).into_any()), natural);
    }
}
