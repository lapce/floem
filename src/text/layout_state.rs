use std::{cell::RefCell, rc::Rc};

use peniko::kurbo::{Point, Rect};

use crate::{
    ViewId,
    event::{Event, Phases, TextOverflowChanged},
    style::{NoWrapOverflow, TextOverflow},
    view::{FinalizeFn, MeasureFn},
};

use super::{
    Alignment, Attrs, AttrsList, OverflowWrap, TextBoxEdge, TextLayout, TextSelection,
    TextWrapMode, WordBreak,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AvailableLayoutKind {
    Aligned,
    Wrapped,
    Ellipsis,
}

/// How many recent widths a text layout state keeps the size of.
const MEASURED_WIDTHS: usize = 4;

/// The size of the base text laid out at `width` with `overflow`.
#[derive(Clone, Copy, Debug)]
struct MeasuredSize {
    width: f32,
    overflow: TextOverflow,
    size: peniko::kurbo::Size,
}

/// Shared text layout state used by text-based views.
///
/// This type owns the base layout plus any derived overflow layout used for
/// wrapping, alignment, or ellipsis handling. It is intended to be shared by
/// text-oriented views such as labels, rich text, and text inputs.
#[derive(Clone)]
pub struct TextLayoutState {
    text_layout: Option<TextLayout>,
    available_width: Option<f32>,
    available_text_layout: Option<TextLayout>,
    available_layout_kind: Option<AvailableLayoutKind>,
    attrs_list: AttrsList,
    text_align: Option<Alignment>,
    text_overflow: TextOverflow,
    text_box_edge: TextBoxEdge,
    text_center_edge: TextBoxEdge,
    last_overflow_state: Option<bool>,
    view_id: Option<ViewId>,
    /// Sizes of the base text laid out at recent widths, most recent first.
    measured: [Option<MeasuredSize>; MEASURED_WIDTHS],
    /// Times the base text was shaped.
    #[cfg(test)]
    pub(crate) base_shapings: usize,
    /// Layouts run to size the text under a width constraint.
    #[cfg(test)]
    pub(crate) width_layouts: usize,
}

impl TextLayoutState {
    /// Creates empty shared text-layout state.
    pub fn new(view_id: Option<ViewId>) -> Self {
        Self {
            text_layout: None,
            available_width: None,
            available_text_layout: None,
            available_layout_kind: None,
            attrs_list: AttrsList::new(Attrs::new()),
            text_align: None,
            text_overflow: TextOverflow::Wrap {
                overflow_wrap: OverflowWrap::BreakWord,
                word_break: WordBreak::Normal,
            },
            text_box_edge: TextBoxEdge::LineBox,
            text_center_edge: TextBoxEdge::LineBox,
            last_overflow_state: None,
            view_id,
            measured: [None; MEASURED_WIDTHS],
            #[cfg(test)]
            base_shapings: 0,
            #[cfg(test)]
            width_layouts: 0,
        }
    }

    /// Replaces the base text, attributes, and alignment for this state.
    pub fn set_text(&mut self, text: &str, attrs_list: AttrsList, text_align: Option<Alignment>) {
        self.attrs_list = attrs_list.clone();
        self.text_align = text_align;

        let mut text_layout = TextLayout::new();
        self.apply_layout_settings(&mut text_layout);
        text_layout.set_text(text, attrs_list, text_align);
        #[cfg(test)]
        {
            self.base_shapings += 1;
        }
        self.text_layout = Some(text_layout);
        self.measured = [None; MEASURED_WIDTHS];
        self.clear_overflow_state();
    }

    /// Sets the overflow behavior used when finalizing constrained layouts.
    pub fn set_text_overflow(&mut self, text_overflow: TextOverflow) {
        if self.text_overflow != text_overflow {
            self.text_overflow = text_overflow;
            if let Some(current_text) = self.text().map(str::to_owned) {
                let mut text_layout = TextLayout::new();
                self.apply_layout_settings(&mut text_layout);
                text_layout.set_text(&current_text, self.attrs_list.clone(), self.text_align);
                #[cfg(test)]
                {
                    self.base_shapings += 1;
                }
                self.text_layout = Some(text_layout);
            }
            self.measured = [None; MEASURED_WIDTHS];
            self.clear_overflow_state();
        }
    }

    /// Sets the box edge of every layout this state holds or builds.
    pub fn set_text_box_edge(&mut self, edge: TextBoxEdge) {
        if self.text_box_edge != edge {
            self.text_box_edge = edge;
            for layout in [&mut self.text_layout, &mut self.available_text_layout]
                .into_iter()
                .flatten()
            {
                layout.set_text_box_edge(edge);
            }
            self.measured = [None; MEASURED_WIDTHS];
        }
    }

    /// Sets the centre edge of every layout this state holds or builds.
    pub fn set_text_center_edge(&mut self, edge: TextBoxEdge) {
        if self.text_center_edge != edge {
            self.text_center_edge = edge;
            for layout in [&mut self.text_layout, &mut self.available_text_layout]
                .into_iter()
                .flatten()
            {
                layout.set_text_center_edge(edge);
            }
        }
    }

    /// Returns the current base text, if any.
    pub fn text(&self) -> Option<&str> {
        self.text_layout.as_ref().map(TextLayout::text)
    }

    /// Returns the layout that should currently be painted.
    ///
    /// This prefers a derived overflow/alignment layout when one is active.
    pub fn get_effective_text_layout(&self) -> Option<&TextLayout> {
        self.available_text_layout
            .as_ref()
            .or(self.text_layout.as_ref())
    }

    /// Runs `with` on the effective layout, falling back to an empty layout.
    pub fn with_effective_text_layout<O>(&self, with: impl FnOnce(&TextLayout) -> O) -> O {
        if let Some(layout) = self.available_text_layout.as_ref() {
            with(layout)
        } else if let Some(layout) = self.text_layout.as_ref() {
            with(layout)
        } else {
            let layout = TextLayout::new();
            with(&layout)
        }
    }

    /// The base layout shaped afresh from the stored text, attributes, alignment and overflow.
    #[cfg(test)]
    pub(crate) fn fresh_base_layout(&self) -> Option<TextLayout> {
        self.text().map(|text| self.build_layout(text))
    }

    fn build_layout(&self, text: &str) -> TextLayout {
        let mut layout = TextLayout::new();
        self.apply_layout_settings(&mut layout);
        layout.set_text(text, self.attrs_list.clone(), self.text_align);
        layout
    }

    fn apply_layout_settings(&self, layout: &mut TextLayout) {
        layout.set_text_box_edge(self.text_box_edge);
        layout.set_text_center_edge(self.text_center_edge);
        match self.text_overflow {
            TextOverflow::NoWrap(_) => layout.set_text_wrap_mode(TextWrapMode::NoWrap),
            TextOverflow::Wrap { overflow_wrap, .. } => {
                layout.set_text_wrap_mode(TextWrapMode::Wrap);
                layout.set_overflow_wrap(overflow_wrap);
            }
        }
    }

    fn ellipsis_layout(&self) -> TextLayout {
        self.build_layout("...")
    }

    /// What `text_layout` shows under an ellipsis cut to `width`: its longest run of whole
    /// clusters that fits with "..." after it, "..." alone where that fits and no cluster does,
    /// and nothing where not even "..." fits, as CSS's `text-overflow: ellipsis` cuts.
    fn ellipsis_cut(&self, text_layout: &TextLayout, width: f32) -> TextLayout {
        let text = text_layout.text();
        let ends = cluster_ends(text_layout);
        let cut = |n: usize| self.build_layout(&format!("{}...", &text[..ends[n - 1]]));
        let fits = |layout: &TextLayout| layout.size().width as f32 <= width;
        let dots = self.ellipsis_layout();
        let guess = text_layout
            .hit_test(Point::new(f64::from(width) - dots.size().width, 0.0))
            .map_or(0, |cursor| text_layout.cursor_to_byte_index(&cursor));
        let mut kept = ends.partition_point(|&end| end <= guess);
        let mut shown = None;
        let mut stepped_down = false;
        while kept > 0 {
            let layout = cut(kept);
            if fits(&layout) {
                shown = Some(layout);
                break;
            }
            kept -= 1;
            stepped_down = true;
        }
        while !stepped_down && kept < ends.len() {
            let longer = cut(kept + 1);
            if !fits(&longer) {
                break;
            }
            kept += 1;
            shown = Some(longer);
        }
        match shown {
            Some(layout) => layout,
            None if fits(&dots) => dots,
            None => self.build_layout(""),
        }
    }

    /// Iterates selection rectangles for a Parley selection in view coordinates.
    pub fn selection_rects_for_selection(
        &self,
        selection: &TextSelection,
        text_origin: Point,
        mut f: impl FnMut(Rect),
    ) {
        self.with_effective_text_layout(|layout| {
            layout.selection_geometry_with_line_metrics(selection, |x0, y0, x1, y1| {
                let rect = Rect::new(
                    x0 + text_origin.x,
                    y0 + text_origin.y,
                    x1 + text_origin.x,
                    y1 + text_origin.y,
                );
                if rect.width() > 0.0 && rect.height() > 0.0 {
                    f(rect);
                }
            });
        });
    }

    /// Iterates selection rectangles for a byte range in view coordinates.
    pub fn selection_rects_for_byte_range(
        &self,
        start: usize,
        end: usize,
        text_origin: Point,
        mut f: impl FnMut(Rect),
    ) {
        self.with_effective_text_layout(|layout| {
            let selection = layout.selection_from_byte_range(start, end);
            layout.selection_geometry_with_line_metrics(&selection, |x0, y0, x1, y1| {
                let rect = Rect::new(
                    x0 + text_origin.x,
                    y0 + text_origin.y,
                    x1 + text_origin.x,
                    y1 + text_origin.y,
                );
                if rect.width() > 0.0 && rect.height() > 0.0 {
                    f(rect);
                }
            });
        });
    }

    /// Returns the origin that vertically centres the effective layout's line box, its full
    /// height, in `content_rect`. A layout taller than `content_rect` starts at its top.
    pub fn centered_text_origin(&self, content_rect: Rect) -> Point {
        let mut origin = content_rect.origin();
        self.with_effective_text_layout(|layout| {
            origin.y += ((content_rect.height() - layout.size().height) * 0.5).max(0.0);
        });
        origin
    }

    /// Clears any cached derived overflow/alignment layout.
    pub fn clear_overflow_state(&mut self) {
        self.available_width = None;
        self.available_text_layout = None;
        self.available_layout_kind = None;
    }

    /// Returns the base text layout before overflow-specific derivation.
    pub fn get_text_layout(&self) -> Option<&TextLayout> {
        self.text_layout.as_ref()
    }

    /// Computes the size the text would occupy under the given width constraint.
    ///
    /// This does not mutate the currently visible effective layout.
    pub fn compute_overflow_size(
        &mut self,
        width_constraint: Option<f32>,
        text_overflow: TextOverflow,
    ) -> peniko::kurbo::Size {
        let Some(text_layout) = self.text_layout.as_ref() else {
            return peniko::kurbo::Size::new(0.0, 14.0);
        };

        let Some(available_width) = width_constraint else {
            return text_layout.size();
        };

        if let Some(i) = self.measured.iter().position(|m| {
            m.is_some_and(|m| m.width == available_width && m.overflow == text_overflow)
        }) {
            self.measured[..=i].rotate_right(1);
            return self.measured[0].map(|m| m.size).unwrap_or_default();
        }

        let size = match text_overflow {
            TextOverflow::NoWrap(NoWrapOverflow::Ellipsis) => {
                #[cfg(test)]
                {
                    self.width_layouts += 1;
                }
                if text_layout.size().width as f32 <= available_width {
                    text_layout.size()
                } else {
                    self.ellipsis_cut(text_layout, available_width).size()
                }
            }
            TextOverflow::Wrap { .. } => {
                #[cfg(test)]
                {
                    self.width_layouts += 1;
                }
                let mut layout = text_layout.clone();
                layout.set_size(available_width, f32::MAX);
                layout.size()
            }
            TextOverflow::NoWrap(NoWrapOverflow::Clip) => {
                return peniko::kurbo::Size::new(available_width as f64, text_layout.size().height);
            }
        };
        self.measured.rotate_right(1);
        self.measured[0] = Some(MeasuredSize {
            width: available_width,
            overflow: text_overflow,
            size,
        });
        size
    }

    /// Finalizes the effective layout for the given width.
    ///
    /// This updates the cached derived layout used for painting and emits a
    /// [`TextOverflowChanged`] event when the overflowing state changes.
    pub fn finalize_for_width(&mut self, final_width: f32) {
        let Some(text_layout) = self.text_layout.as_ref() else {
            return;
        };

        let natural_width = text_layout.size().width as f32;
        let overflows = natural_width > final_width;
        let overflow_changed = self.last_overflow_state != Some(overflows);
        self.last_overflow_state = Some(overflows);

        if !overflows {
            if self.text_align.is_some() {
                let needs_rebuild = self.available_width != Some(final_width)
                    || self.available_text_layout.is_none()
                    || self.available_layout_kind != Some(AvailableLayoutKind::Aligned);
                if needs_rebuild {
                    let mut layout = text_layout.clone();
                    layout.set_size(final_width, f32::MAX);
                    self.available_text_layout = Some(layout);
                    self.available_layout_kind = Some(AvailableLayoutKind::Aligned);
                    self.available_width = Some(final_width);
                }
            } else {
                self.clear_overflow_state();
            }
        } else {
            if self.available_width == Some(final_width) {
                return;
            }

            match self.text_overflow {
                TextOverflow::NoWrap(NoWrapOverflow::Ellipsis) => {
                    self.available_text_layout = Some(self.ellipsis_cut(text_layout, final_width));
                    self.available_layout_kind = Some(AvailableLayoutKind::Ellipsis);
                    self.available_width = Some(final_width);
                }
                TextOverflow::Wrap { .. } => {
                    let mut layout = text_layout.clone();
                    layout.set_size(final_width, f32::MAX);
                    self.available_text_layout = Some(layout);
                    self.available_layout_kind = Some(AvailableLayoutKind::Wrapped);
                    self.available_width = Some(final_width);
                }
                _ => {
                    self.clear_overflow_state();
                }
            }
        }

        if overflow_changed && let Some(id) = self.view_id {
            id.route_event(
                Event::new_custom(TextOverflowChanged {
                    is_overflowing: overflows,
                }),
                crate::event::RouteKind::Directed {
                    target: id.element_id(),
                    phases: Phases::TARGET,
                },
            );
        }
    }

    /// The text's size as a taffy leaf measure gives it: one pixel wider than the text, and a
    /// known width or height kept as given.
    pub(crate) fn measure(
        &mut self,
        known_dimensions: taffy::Size<Option<f32>>,
        available_space: taffy::Size<taffy::AvailableSpace>,
    ) -> taffy::Size<f32> {
        use taffy::*;

        if self.text_layout.is_none() {
            return Size {
                width: known_dimensions.width.unwrap_or(0.0),
                height: known_dimensions.height.unwrap_or(14.0),
            };
        }
        let text_overflow = self.text_overflow;

        let width_constraint: Option<f32> =
            known_dimensions.width.or(match available_space.width {
                AvailableSpace::Definite(w) => Some(w),
                AvailableSpace::MinContent => match text_overflow {
                    TextOverflow::Wrap { .. } => Some(5.),
                    TextOverflow::NoWrap(NoWrapOverflow::Ellipsis) => Some(5.),
                    TextOverflow::NoWrap(NoWrapOverflow::Clip) => None,
                },
                AvailableSpace::MaxContent => None,
            });

        let text_size = self.compute_overflow_size(width_constraint, text_overflow);

        Size {
            width: known_dimensions.width.unwrap_or(text_size.width as f32) + 1.,
            height: known_dimensions.height.unwrap_or(text_size.height as f32),
        }
    }

    /// Where the text sits in a content box of `content`'s size, of a view styled `style`, as
    /// if it were that view's only layout child: as wide as the box when aligned.
    pub(crate) fn place(&mut self, style: &taffy::Style, content: taffy::Size<f32>) -> Rect {
        let aligned = self.text_align.is_some();
        let grow = if aligned { 1.0 } else { 0.0 };
        let mut rect = super::lone_child_rect(style, content, grow, &mut |known, available| {
            self.measure(known, available)
        });
        if aligned && rect.width() < f64::from(content.width) {
            (rect.x0, rect.x1) = (0.0, f64::from(content.width));
        }
        rect
    }

    /// The room to measure the text in where `available` is. Text that wraps breaks where its view
    /// is given less than it needs, and asks for all it needs.
    fn asked_room(
        &self,
        known_width: Option<f32>,
        mut available: taffy::Size<taffy::AvailableSpace>,
    ) -> taffy::Size<taffy::AvailableSpace> {
        let wraps = matches!(self.text_overflow, TextOverflow::Wrap { .. });
        let min_content = available.width == taffy::AvailableSpace::MinContent;
        if wraps && known_width.is_none() && min_content {
            available.width = taffy::AvailableSpace::MaxContent;
        }
        available
    }

    /// The content size of a view styled `style` whose only layout child is this text, given
    /// its known content size and the space available to it.
    pub(crate) fn content_size(
        &mut self,
        style: &taffy::Style,
        bounds: super::ContentBounds,
        available: taffy::Size<taffy::AvailableSpace>,
    ) -> taffy::Size<f32> {
        let available = self.asked_room(bounds.known.width, available);
        let grow = if self.text_align.is_some() { 1.0 } else { 0.0 };
        super::lone_child_content_size(style, bounds, available, grow, &mut |known, available| {
            self.measure(known, available)
        })
    }

    /// Creates a Taffy measure function backed by this shared text-layout state.
    pub fn create_taffy_layout_fn(layout_data: Rc<RefCell<Self>>) -> Box<MeasureFn> {
        Box::new(
            move |known_dimensions, available_space, node_id, _style, measure_ctx| {
                measure_ctx.needs_finalization(node_id);
                let mut layout_data = layout_data.borrow_mut();
                let available = layout_data.asked_room(known_dimensions.width, available_space);
                layout_data.measure(known_dimensions, available)
            },
        )
    }

    /// Creates a Taffy finalize function backed by this shared text-layout state.
    pub fn create_finalize_fn(layout_data: Rc<RefCell<Self>>) -> Box<FinalizeFn> {
        Box::new(move |_node_id, layout| {
            let mut layout_data = layout_data.borrow_mut();
            layout_data.finalize_for_width(layout.content_box_width());
        })
    }
}

/// Where each of `text_layout`'s clusters ends in its text, in order: the places an ellipsis
/// can cut it.
fn cluster_ends(text_layout: &TextLayout) -> Vec<usize> {
    let layout = text_layout.parley_layout();
    let mut ends: Vec<usize> = layout
        .lines()
        .flat_map(|line| line.runs().collect::<Vec<_>>())
        .flat_map(|run| {
            run.clusters()
                .map(|c| c.text_range().end)
                .collect::<Vec<_>>()
        })
        .map(|end| {
            text_layout.cursor_to_byte_index(&parley::Cursor::from_byte_index(
                layout,
                end,
                parley::Affinity::Upstream,
            ))
        })
        .filter(|&end| end > 0)
        .collect();
    ends.sort_unstable();
    ends.dedup();
    ends
}

#[cfg(test)]
mod tests {
    use super::TextLayoutState;
    use crate::{
        style::{NoWrapOverflow, TextOverflow},
        text::{Attrs, AttrsList, FamilyOwned, FontWeight, OverflowWrap, WordBreak},
        view::{LayoutNodeCx, MeasureFnCx},
    };
    use std::{cell::RefCell, rc::Rc};
    use taffy::{AvailableSpace, NodeId, Size, Style, TaffyTree};

    #[test]
    fn taffy_layout_updates_after_text_change_for_measured_text_child() {
        let layout_data = Rc::new(RefCell::new(TextLayoutState::new(None)));
        layout_data
            .borrow_mut()
            .set_text("short", AttrsList::new(Attrs::new()), None);
        layout_data
            .borrow_mut()
            .set_text_overflow(TextOverflow::NoWrap(NoWrapOverflow::Clip));

        let text_node = {
            let mut taffy = TaffyTree::<LayoutNodeCx>::new();
            let root = taffy.new_leaf(Style::DEFAULT).unwrap();
            let wrapper = taffy.new_leaf(Style::DEFAULT).unwrap();
            let text = taffy.new_leaf(Style::DEFAULT).unwrap();
            taffy.set_children(root, &[wrapper]).unwrap();
            taffy.set_children(wrapper, &[text]).unwrap();
            let layout_fn = TextLayoutState::create_taffy_layout_fn(layout_data.clone());
            let finalize_fn = TextLayoutState::create_finalize_fn(layout_data.clone());
            taffy
                .set_node_context(
                    text,
                    Some(LayoutNodeCx::Custom {
                        measure: layout_fn,
                        finalize: Some(finalize_fn),
                        baseline: None,
                    }),
                )
                .unwrap();

            let mut measure_cx = MeasureFnCx::default();
            taffy
                .compute_layout_with_measure(
                    root,
                    Size {
                        width: AvailableSpace::Definite(1000.0),
                        height: AvailableSpace::Definite(1000.0),
                    },
                    |inputs, node_id, node_context, style| {
                        taffy::compute_leaf_layout(
                            inputs,
                            style,
                            |_, _| 0.0,
                            |known_dimensions, available_space| match node_context {
                                Some(LayoutNodeCx::Custom { measure, .. }) => measure(
                                    known_dimensions,
                                    available_space,
                                    node_id,
                                    style,
                                    &mut measure_cx,
                                ),
                                None => Size::ZERO,
                            },
                        )
                    },
                )
                .unwrap();
            let short = taffy.layout(wrapper).unwrap().size.width;

            layout_data.borrow_mut().set_text(
                "a much longer piece of text",
                AttrsList::new(Attrs::new()),
                None,
            );

            taffy.mark_dirty(text).unwrap();
            measure_cx = MeasureFnCx::default();
            taffy
                .compute_layout_with_measure(
                    root,
                    Size {
                        width: AvailableSpace::Definite(1000.0),
                        height: AvailableSpace::Definite(1000.0),
                    },
                    |inputs, node_id, node_context, style| {
                        taffy::compute_leaf_layout(
                            inputs,
                            style,
                            |_, _| 0.0,
                            |known_dimensions, available_space| match node_context {
                                Some(LayoutNodeCx::Custom { measure, .. }) => measure(
                                    known_dimensions,
                                    available_space,
                                    node_id,
                                    style,
                                    &mut measure_cx,
                                ),
                                None => Size::ZERO,
                            },
                        )
                    },
                )
                .unwrap();
            let long = taffy.layout(wrapper).unwrap().size.width;
            assert!(long > short, "short={short}, long={long}");
            text
        };

        let _ = text_node;
    }

    const WORDS: &str = "word word word word word word word word word word word word word word";

    fn wrap(overflow_wrap: OverflowWrap) -> TextOverflow {
        TextOverflow::Wrap {
            overflow_wrap,
            word_break: WordBreak::Normal,
        }
    }

    fn state(text: &str, attrs: Attrs, overflow: TextOverflow) -> Rc<RefCell<TextLayoutState>> {
        let data = Rc::new(RefCell::new(TextLayoutState::new(None)));
        data.borrow_mut().set_text_overflow(overflow);
        data.borrow_mut()
            .set_text(text, AttrsList::new(attrs), None);
        data
    }

    /// Runs the text measure taffy calls for a leaf, as taffy would.
    fn measure(
        data: &Rc<RefCell<TextLayoutState>>,
        known_width: Option<f32>,
        available: (AvailableSpace, AvailableSpace),
    ) -> Size<f32> {
        let mut measure = TextLayoutState::create_taffy_layout_fn(data.clone());
        measure(
            Size {
                width: known_width,
                height: None,
            },
            Size {
                width: available.0,
                height: available.1,
            },
            NodeId::from(1_u64),
            &Style::DEFAULT,
            &mut MeasureFnCx::default(),
        )
    }

    fn at_120(data: &Rc<RefCell<TextLayoutState>>) -> Size<f32> {
        measure(
            data,
            None,
            (AvailableSpace::Definite(120.0), AvailableSpace::MaxContent),
        )
    }

    #[test]
    fn a_width_measured_again_is_not_laid_out_again() {
        let data = state(WORDS, Attrs::new(), wrap(OverflowWrap::Normal));
        let first = measure(
            &data,
            None,
            (AvailableSpace::Definite(120.0), AvailableSpace::MinContent),
        );
        let again = measure(
            &data,
            Some(120.0),
            (AvailableSpace::Definite(120.0), AvailableSpace::MaxContent),
        );
        assert_eq!(
            first.height, again.height,
            "the same width gives the same height"
        );
        assert_eq!(
            data.borrow().width_layouts,
            1,
            "two measures at width 120 lay the text out once"
        );
    }

    #[test]
    fn only_the_most_recent_widths_are_kept() {
        let data = state(WORDS, Attrs::new(), wrap(OverflowWrap::Normal));
        let at = |w: f32| {
            measure(
                &data,
                None,
                (AvailableSpace::Definite(w), AvailableSpace::MaxContent),
            )
        };
        for w in [100.0, 110.0, 120.0, 130.0] {
            at(w);
        }
        at(100.0);
        assert_eq!(
            data.borrow().width_layouts,
            4,
            "the fourth most recent width is kept"
        );
        at(140.0);
        at(110.0);
        assert_eq!(
            data.borrow().width_layouts,
            6,
            "a fifth width drops the least recently measured one"
        );
    }

    /// After `change`, a measure at a width measured before gives what a fresh state gives.
    fn assert_change_is_measured(
        what: &str,
        before: Rc<RefCell<TextLayoutState>>,
        change: impl FnOnce(&mut TextLayoutState),
        fresh: Rc<RefCell<TextLayoutState>>,
    ) {
        let old = at_120(&before);
        change(&mut before.borrow_mut());
        let new = at_120(&before);
        let expected = at_120(&fresh);
        assert_ne!(
            old, expected,
            "{what}: the change must move the size at width 120"
        );
        assert_eq!(
            new, expected,
            "{what}: measured as a fresh layout measures it"
        );
    }

    #[test]
    fn a_text_change_is_measured_afresh() {
        let longer = format!("{WORDS} {WORDS}");
        assert_change_is_measured(
            "text",
            state(WORDS, Attrs::new(), wrap(OverflowWrap::Normal)),
            |s| s.set_text(&longer, AttrsList::new(Attrs::new()), None),
            state(&longer, Attrs::new(), wrap(OverflowWrap::Normal)),
        );
    }

    #[test]
    fn a_font_size_change_is_measured_afresh() {
        assert_change_is_measured(
            "font size",
            state(WORDS, Attrs::new(), wrap(OverflowWrap::Normal)),
            |s| s.set_text(WORDS, AttrsList::new(Attrs::new().font_size(28.0)), None),
            state(
                WORDS,
                Attrs::new().font_size(28.0),
                wrap(OverflowWrap::Normal),
            ),
        );
    }

    #[test]
    fn a_font_family_change_is_measured_afresh() {
        let mono = [FamilyOwned::Monospace];
        assert_change_is_measured(
            "font family",
            state(WORDS, Attrs::new(), wrap(OverflowWrap::Normal)),
            |s| s.set_text(WORDS, AttrsList::new(Attrs::new().family(&mono)), None),
            state(
                WORDS,
                Attrs::new().family(&mono),
                wrap(OverflowWrap::Normal),
            ),
        );
    }

    #[test]
    fn a_font_weight_change_is_measured_afresh() {
        let bold = || Attrs::new().weight(FontWeight::BLACK);
        assert_change_is_measured(
            "font weight",
            state(WORDS, Attrs::new(), wrap(OverflowWrap::Normal)),
            |s| s.set_text(WORDS, AttrsList::new(bold()), None),
            state(WORDS, bold(), wrap(OverflowWrap::Normal)),
        );
    }

    #[test]
    fn a_wrap_mode_change_is_measured_afresh() {
        let word = "a".repeat(60);
        assert_change_is_measured(
            "wrap mode",
            state(&word, Attrs::new(), wrap(OverflowWrap::Normal)),
            |s| s.set_text_overflow(wrap(OverflowWrap::Anywhere)),
            state(&word, Attrs::new(), wrap(OverflowWrap::Anywhere)),
        );
    }

    #[test]
    fn a_kept_width_asked_with_another_overflow_mode_is_sized_for_that_mode() {
        let wrapping = wrap(OverflowWrap::Normal);
        let ellipsis = TextOverflow::NoWrap(NoWrapOverflow::Ellipsis);
        let data = state(WORDS, Attrs::new(), wrapping);
        let mut data = data.borrow_mut();
        let wrapped = data.compute_overflow_size(Some(120.0), wrapping);
        let cut = data.compute_overflow_size(Some(120.0), ellipsis);
        let fresh = |overflow| {
            state(WORDS, Attrs::new(), wrapping)
                .borrow_mut()
                .compute_overflow_size(Some(120.0), overflow)
        };
        assert_ne!(
            fresh(wrapping),
            fresh(ellipsis),
            "the two modes must size the text differently at width 120"
        );
        assert_eq!(wrapped, fresh(wrapping), "wrapped at 120");
        assert_eq!(
            cut,
            fresh(ellipsis),
            "ellipsized at 120, after wrapping at 120"
        );
    }

    #[test]
    fn an_overflow_mode_change_is_measured_afresh() {
        let ellipsis = TextOverflow::NoWrap(NoWrapOverflow::Ellipsis);
        assert_change_is_measured(
            "overflow mode",
            state(WORDS, Attrs::new(), wrap(OverflowWrap::Normal)),
            |s| s.set_text_overflow(ellipsis),
            state(WORDS, Attrs::new(), ellipsis),
        );
    }

    const DEJAVU_SERIF: &[u8] = include_bytes!("../../examples/webgpu/fonts/DejaVuSerif.ttf");
    const SENTENCE: &str = "one two three four five six";

    fn dejavu_serif() -> [FamilyOwned; 1] {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            crate::text::FONT_CONTEXT
                .lock()
                .collection
                .register_fonts(DEJAVU_SERIF.to_vec().into(), None);
        });
        [FamilyOwned::Name("DejaVu Serif".to_string())]
    }

    /// `text` in DejaVu Serif at 16 px under an ellipsis.
    fn ellipsized(text: &str) -> Rc<RefCell<TextLayoutState>> {
        let family = dejavu_serif();
        state(
            text,
            Attrs::new().family(&family).font_size(16.0),
            TextOverflow::NoWrap(NoWrapOverflow::Ellipsis),
        )
    }

    /// The width of `text` in DejaVu Serif at 16 px, unconstrained.
    fn width_of(text: &str) -> f64 {
        ellipsized(text)
            .borrow()
            .get_text_layout()
            .expect("a layout")
            .size()
            .width
    }

    /// What `data` shows cut to `width`: its text and width.
    fn shown_at(data: &Rc<RefCell<TextLayoutState>>, width: f32) -> (String, f64) {
        let mut data = data.borrow_mut();
        data.clear_overflow_state();
        data.finalize_for_width(width);
        let shown = data.get_effective_text_layout().expect("a layout");
        (shown.text().to_string(), shown.size().width)
    }

    /// The width the text measure gives `data` with `width` available.
    fn measured_at(data: &Rc<RefCell<TextLayoutState>>, width: f32) -> f32 {
        measure(
            data,
            None,
            (AvailableSpace::Definite(width), AvailableSpace::MaxContent),
        )
        .width
    }

    #[test]
    fn an_ellipsis_cut_fits_its_width_and_keeps_every_character_that_fits() {
        each_cut_fits_and_keeps_every_character_that_fits(SENTENCE, ellipsized);
    }

    #[test]
    fn an_ellipsis_cut_after_a_larger_first_span_keeps_every_character_that_fits() {
        each_cut_fits_and_keeps_every_character_that_fits(SENTENCE, |text| {
            let family = dejavu_serif();
            let attrs = Attrs::new().family(&family).font_size(16.0);
            let mut list = AttrsList::new(attrs.clone());
            list.add_span(0..3, attrs.font_size(40.0));
            let data = Rc::new(RefCell::new(TextLayoutState::new(None)));
            data.borrow_mut()
                .set_text_overflow(TextOverflow::NoWrap(NoWrapOverflow::Ellipsis));
            data.borrow_mut().set_text(text, list, None);
            data
        });
    }

    /// Sweeps widths from zero to past `text`'s own, laid out by `make`: at each, the shown text
    /// fits, one cluster more would not, and the measure is what is shown.
    fn each_cut_fits_and_keeps_every_character_that_fits(
        text: &str,
        make: impl Fn(&str) -> Rc<RefCell<TextLayoutState>>,
    ) {
        let width_of = |text: &str| {
            make(text)
                .borrow()
                .get_text_layout()
                .expect("a layout")
                .size()
                .width
        };
        let data = make(text);
        let full = width_of(text);
        let mut width = 0.0f32;
        while f64::from(width) < full + 10.0 {
            let (cut, shown) = shown_at(&data, width);
            let what = format!("at {width} wide, {cut:?} ({shown} wide)");
            assert!(shown <= f64::from(width), "{what} passes its width");
            if let Some(kept) = cut.strip_suffix("...") {
                let one_more = &text[..kept.len() + 1];
                if one_more.len() < text.len() {
                    let longer = width_of(&format!("{one_more}..."));
                    assert!(
                        longer > f64::from(width),
                        "{what}: {one_more:?}... is {longer} wide and would fit"
                    );
                }
            }
            assert_eq!(
                f64::from(measured_at(&data, width)),
                shown + 1.0,
                "{what}: the measure against what is shown, plus the measure's 1 px"
            );
            width += 0.5;
        }
    }

    #[test]
    fn an_ellipsized_text_that_fits_measures_its_own_width() {
        let data = ellipsized(SENTENCE);
        let full = width_of(SENTENCE);
        let width = full as f32 + 20.0;
        assert_eq!(
            f64::from(measured_at(&data, width)),
            full + 1.0,
            "{SENTENCE:?}, {full} wide, measured with {width} available"
        );
    }

    #[test]
    fn an_ellipsis_alone_shows_where_it_fits_and_no_character_does() {
        let data = ellipsized(SENTENCE);
        let dots = width_of("...");
        let width = dots as f32 + 0.5;
        assert!(
            width_of("o...") > f64::from(width),
            "the first character fits beside the dots at {width}"
        );
        assert_eq!(
            shown_at(&data, width).0,
            "...",
            "shown at {width} wide, where only the dots ({dots}) fit"
        );
        assert_eq!(
            shown_at(&data, dots as f32 - 0.5).0,
            "",
            "shown where not even the dots fit"
        );
    }

    #[test]
    fn an_ellipsis_cut_keeps_a_cluster_of_several_characters_whole() {
        // An `e` followed by a combining acute accent: one cluster of two characters, three
        // bytes.
        let text = "cafe\u{301} cafe\u{301} cafe\u{301}";
        let data = ellipsized(text);
        let full = width_of(text);
        let mut width = 0.0f32;
        while f64::from(width) < full {
            let (shown, _) = shown_at(&data, width);
            if let Some(kept) = shown.strip_suffix("...") {
                assert!(
                    !text[kept.len()..].starts_with('\u{301}'),
                    "at {width} wide the cut {kept:?} parts an accent from its letter"
                );
            }
            width += 0.5;
        }
    }
}
