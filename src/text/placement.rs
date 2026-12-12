use peniko::kurbo::Rect;
use taffy::{
    AlignContent, AlignContentKeyword, AlignItems, AlignItemsKeyword, AlignmentSafety,
    AvailableSpace, BoxSizing, Dimension, Display, FlexDirection, FlexWrap, LayoutInput,
    LengthPercentageAuto, MaybeMath, MaybeResolve, ResolveOrZero, Size, SizingMode, Style,
    TaffyTree, compute_leaf_layout,
};

/// A leaf's measure, called as taffy calls it.
pub(crate) type LeafMeasure<'a> =
    dyn FnMut(Size<Option<f32>>, Size<AvailableSpace>) -> Size<f32> + 'a;

/// The rect, in `content`'s coordinates, that taffy gives the only child of a node styled
/// `style` whose content box is `content`, when that child has taffy's default style apart from
/// `flex_grow` and is sized by `measure`.
///
/// Flex follows css-flexbox-1 §9 for a single item. Other displays are rare on a text view and
/// are laid out by taffy on a throwaway tree.
pub(crate) fn lone_child_rect(
    style: &Style,
    content: Size<f32>,
    flex_grow: f32,
    measure: &mut LeafMeasure,
) -> Rect {
    let (x, y, width, height) = match style.display {
        Display::Flex => flex(style, content, flex_grow, measure),
        _ => {
            let bounds = ContentBounds {
                known: Size {
                    width: Some(content.width),
                    height: Some(content.height),
                },
                ..ContentBounds::default()
            };
            scratch_tree(style, bounds, definite(content), flex_grow, measure).1
        }
    };
    Rect::from_origin_size((x as f64, y as f64), (width as f64, height as f64))
}

/// The content size taffy gives a node styled `style` whose only child has taffy's default
/// style apart from `flex_grow` and is sized by `measure`, given the node's content bounds and
/// the space `compute_leaf_layout` makes available.
pub(crate) fn lone_child_content_size(
    style: &Style,
    bounds: ContentBounds,
    available: Size<AvailableSpace>,
    flex_grow: f32,
    measure: &mut LeafMeasure,
) -> Size<f32> {
    match style.display {
        Display::Flex => flex_content_size(style, bounds, available, flex_grow, measure),
        _ => scratch_tree(style, bounds, available, flex_grow, measure).0,
    }
}

/// A leaf's content box as `compute_leaf_layout` sizes it: its known size, and the min and max
/// it is clamped to.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ContentBounds {
    pub(crate) known: Size<Option<f32>>,
    pub(crate) min: Size<Option<f32>>,
    pub(crate) max: Size<Option<f32>>,
}

/// The content box a leaf styled `style` and laid out with `inputs` is sized within: its known
/// size as `compute_leaf_layout` works it out (the known size, else the style's, clamped), and
/// its min and max, which a flex container applies in every sizing mode, all less padding and
/// border.
pub(crate) fn content_bounds(style: &Style, inputs: &LayoutInput) -> ContentBounds {
    let calc = |_, _| 0.0;
    let parent_width = inputs.parent_size.width;
    let inset = style.padding.resolve_or_zero(parent_width, calc)
        + style.border.resolve_or_zero(parent_width, calc);
    let box_sizing = if style.box_sizing == BoxSizing::ContentBox {
        inset.sum_axes()
    } else {
        Size::ZERO
    };
    let min = style
        .min_size
        .maybe_resolve(inputs.parent_size, calc)
        .maybe_apply_aspect_ratio(style.aspect_ratio)
        .maybe_add(box_sizing);
    let max = style
        .max_size
        .maybe_resolve(inputs.parent_size, calc)
        .maybe_add(box_sizing);
    let node_size = match inputs.sizing_mode {
        SizingMode::ContentSize => inputs.known_dimensions,
        SizingMode::InherentSize => {
            let style_size = style
                .size
                .maybe_resolve(inputs.parent_size, calc)
                .maybe_apply_aspect_ratio(style.aspect_ratio)
                .maybe_add(box_sizing);
            inputs.known_dimensions.or(style_size).maybe_clamp(min, max)
        }
    };
    let content = |size: Size<Option<f32>>| Size {
        width: size
            .width
            .map(|w| (w - inset.horizontal_axis_sum()).max(0.0)),
        height: size
            .height
            .map(|h| (h - inset.vertical_axis_sum()).max(0.0)),
    };
    ContentBounds {
        known: content(node_size),
        min: content(min),
        max: content(max),
    }
}

/// css-flexbox-1 §9 for a container of one item whose own size is not set.
fn flex_content_size(
    style: &Style,
    bounds: ContentBounds,
    available: Size<AvailableSpace>,
    flex_grow: f32,
    measure: &mut LeafMeasure,
) -> Size<f32> {
    let is_row = matches!(
        style.flex_direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    let stretched = matches!(
        style.align_items.keyword,
        AlignItemsKeyword::Normal | AlignItemsKeyword::Stretch
    );
    let ContentBounds { known, min, max } = bounds;
    let with_width = |width: Option<f32>, height: Option<f32>| Size { width, height };
    if is_row {
        let base = measure(
            with_width(None, known.height.filter(|_| stretched)),
            Size {
                width: AvailableSpace::MaxContent,
                height: available.height,
            },
        )
        .width;
        let min_content = |measure: &mut LeafMeasure| {
            measure(
                with_width(None, None),
                Size {
                    width: AvailableSpace::MinContent,
                    height: available.height,
                },
            )
            .width
        };
        // §9.2: with its width unknown, a row is as wide as its item's flex base size, or its
        // min-content contribution when sized under a min-content constraint.
        let width = known.width.unwrap_or_else(|| {
            match available.width {
                AvailableSpace::MinContent => min_content(measure),
                _ => base,
            }
            .maybe_clamp(min.width, max.width)
        });
        let item_width = if base < width {
            if flex_grow > 0.0 { width } else { base }
        } else if base > width {
            width.max(min_content(measure))
        } else {
            base
        };
        let height = known
            .height
            .unwrap_or_else(|| measure(with_width(Some(item_width), None), available).height);
        Size { width, height }
    } else {
        // The item's own width when the column does not stretch it to a known one.
        let own_width = measure(with_width(None, None), available).width;
        let width = known
            .width
            .unwrap_or_else(|| own_width.maybe_clamp(min.width, max.width));
        let item_width = if stretched { width } else { own_width };
        let height = known.height.unwrap_or_else(|| {
            measure(
                with_width(Some(item_width), None),
                Size {
                    width: available.width,
                    height: AvailableSpace::MaxContent,
                },
            )
            .height
        });
        Size { width, height }
    }
}

/// Lays the node and its child out with taffy on a throwaway tree: the node as its content box
/// alone, `known` where set. Returns the content size and the child's rect.
fn scratch_tree(
    style: &Style,
    bounds: ContentBounds,
    available: Size<AvailableSpace>,
    flex_grow: f32,
    measure: &mut LeafMeasure,
) -> (Size<f32>, (f32, f32, f32, f32)) {
    let mut taffy: TaffyTree<()> = TaffyTree::new();
    taffy.disable_rounding();
    let child = taffy
        .new_leaf(Style {
            flex_grow,
            ..Style::DEFAULT
        })
        .expect("a new leaf");
    let parent = taffy
        .new_with_children(
            Style {
                size: Size {
                    width: bounds
                        .known
                        .width
                        .map_or(Dimension::auto(), Dimension::length),
                    height: bounds
                        .known
                        .height
                        .map_or(Dimension::auto(), Dimension::length),
                },
                min_size: bounds
                    .min
                    .map(|v| v.map_or(LengthPercentageAuto::auto(), LengthPercentageAuto::length)),
                max_size: bounds
                    .max
                    .map(|v| v.map_or(LengthPercentageAuto::auto(), LengthPercentageAuto::length)),
                aspect_ratio: None,
                margin: taffy::Rect::zero(),
                padding: taffy::Rect::zero(),
                border: taffy::Rect::zero(),
                inset: taffy::Rect::auto(),
                position: taffy::Position::Relative,
                overflow: taffy::Point {
                    x: taffy::Overflow::Visible,
                    y: taffy::Overflow::Visible,
                },
                ..style.clone()
            },
            &[child],
        )
        .expect("a new node");
    let layout = |taffy: &mut TaffyTree<()>, root, measure: &mut LeafMeasure| {
        let _ = taffy.compute_layout_with_measure(root, available, |inputs, _, _, style| {
            compute_leaf_layout(inputs, style, |_, _| 0.0, &mut *measure)
        });
    };
    if let AvailableSpace::Definite(width) = available.width {
        // As an absolutely placed box, the node is sized to fit its content within the available
        // width, as taffy sizes a child it measures, rather than filling it as a root does.
        let _ = taffy.set_style(
            parent,
            Style {
                position: taffy::Position::Absolute,
                inset: taffy::Rect {
                    left: LengthPercentageAuto::length(0.0),
                    top: LengthPercentageAuto::length(0.0),
                    ..taffy::Rect::auto()
                },
                ..taffy.style(parent).expect("the node's style").clone()
            },
        );
        let root = taffy
            .new_with_children(
                Style {
                    display: Display::Block,
                    position: taffy::Position::Relative,
                    size: Size {
                        width: Dimension::length(width),
                        height: match available.height {
                            AvailableSpace::Definite(h) => Dimension::length(h),
                            _ => Dimension::auto(),
                        },
                    },
                    ..Style::DEFAULT
                },
                &[parent],
            )
            .expect("a new node");
        layout(&mut taffy, root, measure);
    } else {
        layout(&mut taffy, parent, measure);
    }
    let size = taffy.layout(parent).map_or(Size::ZERO, |l| l.size);
    let rect = taffy.layout(child).map_or((0.0, 0.0, 0.0, 0.0), |l| {
        (l.location.x, l.location.y, l.size.width, l.size.height)
    });
    (size, rect)
}

fn definite(size: Size<f32>) -> Size<AvailableSpace> {
    Size {
        width: AvailableSpace::Definite(size.width),
        height: AvailableSpace::Definite(size.height),
    }
}

fn flex(
    style: &Style,
    content: Size<f32>,
    flex_grow: f32,
    measure: &mut LeafMeasure,
) -> (f32, f32, f32, f32) {
    let is_row = matches!(
        style.flex_direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    let is_reverse = matches!(
        style.flex_direction,
        FlexDirection::RowReverse | FlexDirection::ColumnReverse
    );
    let is_wrap = style.flex_wrap != FlexWrap::NoWrap;
    let is_wrap_reverse = style.flex_wrap == FlexWrap::WrapReverse;
    let align_self = match style.align_items.keyword {
        AlignItemsKeyword::Normal => AlignItems::STRETCH,
        _ => style.align_items,
    };
    let align_content = match style.align_content.keyword {
        AlignContentKeyword::Normal => AlignContent::STRETCH,
        _ => style.align_content,
    };
    let justify_content = match style.justify_content.keyword {
        AlignContentKeyword::Normal => AlignContent::FLEX_START,
        _ => style.justify_content,
    };
    let (main, cross) = if is_row {
        (content.width, content.height)
    } else {
        (content.height, content.width)
    };
    let along = |main: Option<f32>, cross: Option<f32>| {
        if is_row {
            Size {
                width: main,
                height: cross,
            }
        } else {
            Size {
                width: cross,
                height: main,
            }
        }
    };
    let main_of = |s: Size<f32>| if is_row { s.width } else { s.height };
    let cross_of = |s: Size<f32>| if is_row { s.height } else { s.width };
    let available = definite(content);
    // A single-line container's line is as tall as its content box (§9.4 step 8), so a
    // stretched item's cross size is known before its main size.
    let stretched = align_self.keyword == AlignItemsKeyword::Stretch;
    let known_cross = (stretched && !is_wrap).then_some(cross);

    // §9.2 step 3: the flex base size is the item's max-content main size.
    let mut max_content = available;
    if is_row {
        max_content.width = AvailableSpace::MaxContent;
    } else {
        max_content.height = AvailableSpace::MaxContent;
    }
    let base = main_of(measure(along(None, known_cross), max_content));
    // §4.5: an item's automatic minimum main size is its min-content main size.
    let min_content = |measure: &mut LeafMeasure| {
        let mut space = available;
        if is_row {
            space.width = AvailableSpace::MinContent;
        } else {
            space.height = AvailableSpace::MinContent;
        }
        main_of(measure(along(None, known_cross), space))
    };
    // §9.7: a single item takes all positive free space if it grows, and shrinks to the line
    // but not below its minimum.
    let item_main = if base < main {
        if flex_grow > 0.0 { main } else { base }
    } else if base > main {
        main.max(min_content(measure))
    } else {
        base
    };
    let hypothetical_cross = cross_of(measure(along(Some(item_main), None), available));
    // §9.4 steps 8 and 15: a multi-line container sizes its line to the item, then stretches
    // it with align-content.
    let line_cross = if !is_wrap
        || (align_content.keyword == AlignContentKeyword::Stretch && hypothetical_cross < cross)
    {
        cross
    } else {
        hypothetical_cross
    };
    let item_cross = if stretched {
        line_cross
    } else {
        hypothetical_cross
    };

    let main_offset = content_offset(main - item_main, justify_content, is_reverse);
    let line_offset = if is_wrap {
        content_offset(cross - line_cross, align_content, is_wrap_reverse)
    } else {
        0.0
    };
    let cross_offset =
        line_offset + self_offset(line_cross - item_cross, align_self, is_wrap_reverse);

    if is_row {
        (main_offset, cross_offset, item_main, item_cross)
    } else {
        (cross_offset, main_offset, item_cross, item_main)
    }
}

/// Where a lone subject sits with `free_space` left over, per css-align-3 §5.3 and §4.3, and
/// the single-item fallbacks of its §6.1.
fn content_offset(free_space: f32, alignment: AlignContent, reversed: bool) -> f32 {
    let mut safe = alignment.safety == AlignmentSafety::Safe;
    let keyword = match alignment.keyword {
        AlignContentKeyword::Normal | AlignContentKeyword::Stretch => {
            AlignContentKeyword::FlexStart
        }
        AlignContentKeyword::SpaceBetween => {
            safe = true;
            AlignContentKeyword::FlexStart
        }
        AlignContentKeyword::SpaceAround | AlignContentKeyword::SpaceEvenly => {
            safe = true;
            AlignContentKeyword::Center
        }
        keyword => keyword,
    };
    if free_space <= 0.0 && safe {
        return 0.0;
    }
    match keyword {
        AlignContentKeyword::End => free_space,
        AlignContentKeyword::FlexStart if reversed => free_space,
        AlignContentKeyword::FlexEnd if !reversed => free_space,
        AlignContentKeyword::Center => free_space / 2.0,
        _ => 0.0,
    }
}

/// Where a lone item sits across its line with `free_space` left over, per css-align-3 §6.3.
fn self_offset(free_space: f32, alignment: AlignItems, wrap_reversed: bool) -> f32 {
    if alignment.safety == AlignmentSafety::Safe && free_space < 0.0 {
        return 0.0;
    }
    match alignment.keyword {
        AlignItemsKeyword::End => free_space,
        // A lone item has no baseline to share, so baseline acts as flex-start.
        AlignItemsKeyword::FlexStart | AlignItemsKeyword::Baseline if wrap_reversed => free_space,
        AlignItemsKeyword::FlexEnd if !wrap_reversed => free_space,
        AlignItemsKeyword::Center => free_space / 2.0,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::lone_child_rect;
    use taffy::{
        AlignContent, AlignItems, AvailableSpace, Dimension, Display, FlexDirection, FlexWrap,
        JustifyContent, Size, Style, TaffyTree,
    };

    /// How a fake text of `natural` width in `word`-wide words, `line` high, answers a measure,
    /// as `TextLayoutState`'s measure does: one pixel wider than the text, a known width kept.
    #[derive(Clone, Copy, Debug)]
    enum Overflow {
        Wrap,
        Clip,
        Ellipsis,
    }

    #[derive(Clone, Copy, Debug)]
    struct FakeText {
        natural: f32,
        word: f32,
        line: f32,
        overflow: Overflow,
    }

    impl FakeText {
        fn measure(self, known: Size<Option<f32>>, available: Size<AvailableSpace>) -> Size<f32> {
            let constraint = known.width.or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                AvailableSpace::MinContent => match self.overflow {
                    Overflow::Clip => None,
                    _ => Some(5.0),
                },
                AvailableSpace::MaxContent => None,
            });
            let (width, height) = match (constraint, self.overflow) {
                (Some(w), Overflow::Wrap) if w < self.natural => {
                    let per_line = ((w / self.word).floor() * self.word).max(self.word);
                    (per_line, (self.natural / per_line).ceil() * self.line)
                }
                (Some(w), Overflow::Ellipsis) if w < self.natural => (w.max(0.0), self.line),
                _ => (self.natural, self.line),
            };
            Size {
                width: known.width.unwrap_or(width) + 1.0,
                height: known.height.unwrap_or(height),
            }
        }
    }

    /// The child's rect from a real two-node taffy tree.
    fn taffy_rect(style: &Style, grow: f32, text: FakeText) -> (f32, f32, f32, f32) {
        let mut taffy: TaffyTree<FakeText> = TaffyTree::new();
        taffy.disable_rounding();
        let child = taffy
            .new_leaf_with_context(
                Style {
                    flex_grow: grow,
                    ..Style::DEFAULT
                },
                text,
            )
            .unwrap();
        let parent = taffy.new_with_children(style.clone(), &[child]).unwrap();
        taffy
            .compute_layout_with_measure(
                parent,
                Size {
                    width: AvailableSpace::MaxContent,
                    height: AvailableSpace::MaxContent,
                },
                |inputs, _, text, style| {
                    taffy::compute_leaf_layout(
                        inputs,
                        style,
                        |_, _| 0.0,
                        |known, available| {
                            text.as_ref()
                                .map_or(Size::ZERO, |t| t.measure(known, available))
                        },
                    )
                },
            )
            .unwrap();
        let l = taffy.layout(child).unwrap();
        (l.location.x, l.location.y, l.size.width, l.size.height)
    }

    #[test]
    fn a_lone_child_is_placed_where_taffy_places_it() {
        let content = Size {
            width: 200.0,
            height: 100.0,
        };
        let texts = [
            ("fits", 40.0, Overflow::Wrap),
            ("wraps", 500.0, Overflow::Wrap),
            ("clipped", 500.0, Overflow::Clip),
            ("ellipsized", 500.0, Overflow::Ellipsis),
            ("fits, clipped", 40.0, Overflow::Clip),
        ]
        .map(|(what, natural, overflow)| {
            (
                what,
                FakeText {
                    natural,
                    word: 30.0,
                    line: 16.8,
                    overflow,
                },
            )
        });
        let justify = [
            JustifyContent::NORMAL,
            JustifyContent::START,
            JustifyContent::END,
            JustifyContent::FLEX_START,
            JustifyContent::FLEX_END,
            JustifyContent::CENTER,
            JustifyContent::STRETCH,
            JustifyContent::SPACE_BETWEEN,
            JustifyContent::SPACE_AROUND,
            JustifyContent::SPACE_EVENLY,
            JustifyContent::SAFE_CENTER,
            JustifyContent::SAFE_END,
        ];
        let align = [
            AlignItems::NORMAL,
            AlignItems::START,
            AlignItems::END,
            AlignItems::FLEX_START,
            AlignItems::FLEX_END,
            AlignItems::CENTER,
            AlignItems::BASELINE,
            AlignItems::STRETCH,
            AlignItems::SAFE_CENTER,
        ];
        let align_content = [
            AlignContent::NORMAL,
            AlignContent::START,
            AlignContent::END,
            AlignContent::CENTER,
            AlignContent::SPACE_AROUND,
        ];
        let mut wrong = Vec::new();
        let mut checked = 0;
        for display in [Display::Flex, Display::Block, Display::Grid] {
            for direction in [
                FlexDirection::Row,
                FlexDirection::RowReverse,
                FlexDirection::Column,
                FlexDirection::ColumnReverse,
            ] {
                for wrap in [FlexWrap::NoWrap, FlexWrap::Wrap, FlexWrap::WrapReverse] {
                    for justify_content in justify {
                        for align_items in align {
                            for align_content in align_content {
                                for grow in [0.0, 1.0] {
                                    for (what, text) in texts {
                                        let style = Style {
                                            display,
                                            flex_direction: direction,
                                            flex_wrap: wrap,
                                            justify_content,
                                            align_items,
                                            align_content,
                                            size: Size {
                                                width: taffy::Dimension::length(content.width),
                                                height: taffy::Dimension::length(content.height),
                                            },
                                            ..Style::DEFAULT
                                        };
                                        let expected = taffy_rect(&style, grow, text);
                                        let r =
                                            lone_child_rect(&style, content, grow, &mut |k, a| {
                                                text.measure(k, a)
                                            });
                                        let got = (
                                            r.x0 as f32,
                                            r.y0 as f32,
                                            r.width() as f32,
                                            r.height() as f32,
                                        );
                                        checked += 1;
                                        let close = |a: f32, b: f32| (a - b).abs() < 0.001;
                                        if !(close(got.0, expected.0)
                                            && close(got.1, expected.1)
                                            && close(got.2, expected.2)
                                            && close(got.3, expected.3))
                                        {
                                            wrong.push(format!(
                                                "{display:?} {direction:?} {wrap:?} justify {justify_content:?} align {align_items:?} content {align_content:?} grow {grow} {what}: taffy {expected:?}, placed {got:?}"
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut groups = std::collections::BTreeMap::<String, (usize, &String)>::new();
        for w in &wrong {
            let key = w.split(" justify").next().unwrap_or_default().to_string();
            groups.entry(key).or_insert((0, w)).0 += 1;
        }
        assert!(
            wrong.is_empty(),
            "{} of {checked} placements differ from taffy's; by display, direction and wrap, with the first of each:\n{}",
            wrong.len(),
            groups
                .values()
                .map(|(n, first)| format!("{n}: {first}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    #[test]
    fn a_node_measured_as_a_leaf_is_sized_and_places_its_text_as_with_a_text_child() {
        use super::lone_child_content_size;
        use taffy::{LengthPercentage, LengthPercentageAuto, Position};
        type Arrange = fn(Style) -> (Style, Style);
        let parents: [(&str, Arrange); 8] = [
            ("absolute, left inset", |l| {
                (
                    Style::DEFAULT,
                    Style {
                        position: Position::Absolute,
                        inset: taffy::Rect {
                            left: LengthPercentageAuto::length(10.0),
                            ..taffy::Rect::auto()
                        },
                        ..l
                    },
                )
            }),
            ("absolute, both insets", |l| {
                (
                    Style::DEFAULT,
                    Style {
                        position: Position::Absolute,
                        inset: taffy::Rect {
                            left: LengthPercentageAuto::length(10.0),
                            right: LengthPercentageAuto::length(10.0),
                            ..taffy::Rect::auto()
                        },
                        ..l
                    },
                )
            }),
            ("row", |l| (Style::DEFAULT, l)),
            ("row, items_start", |l| {
                (
                    Style {
                        align_items: AlignItems::FLEX_START,
                        ..Style::DEFAULT
                    },
                    l,
                )
            }),
            ("column", |l| {
                (
                    Style {
                        flex_direction: FlexDirection::Column,
                        ..Style::DEFAULT
                    },
                    l,
                )
            }),
            ("column, items_start", |l| {
                (
                    Style {
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::FLEX_START,
                        ..Style::DEFAULT
                    },
                    l,
                )
            }),
            ("block", |l| {
                (
                    Style {
                        display: Display::Block,
                        ..Style::DEFAULT
                    },
                    l,
                )
            }),
            ("grid", |l| {
                (
                    Style {
                        display: Display::Grid,
                        ..Style::DEFAULT
                    },
                    l,
                )
            }),
        ];
        type Label = fn() -> Style;
        let labels: [(&str, Label); 6] = [
            ("flex row", || Style::DEFAULT),
            ("flex column", || Style {
                flex_direction: FlexDirection::Column,
                ..Style::DEFAULT
            }),
            ("flex row, centred", || Style {
                align_items: AlignItems::CENTER,
                justify_content: JustifyContent::CENTER,
                ..Style::DEFAULT
            }),
            ("flex column, items_start", || Style {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FLEX_START,
                ..Style::DEFAULT
            }),
            ("block", || Style {
                display: Display::Block,
                ..Style::DEFAULT
            }),
            ("grid", || Style {
                display: Display::Grid,
                ..Style::DEFAULT
            }),
        ];
        let texts = [
            ("fits", 40.0, Overflow::Wrap),
            ("wraps", 500.0, Overflow::Wrap),
            ("clipped", 500.0, Overflow::Clip),
            ("ellipsized", 500.0, Overflow::Ellipsis),
        ]
        .map(|(what, natural, overflow)| {
            (
                what,
                FakeText {
                    natural,
                    word: 30.0,
                    line: 16.8,
                    overflow,
                },
            )
        });
        let mut wrong = Vec::new();
        let mut checked = 0;
        for (parent_what, arrange) in parents {
            for (label_what, label) in labels {
                for padding in [0.0, 7.0] {
                    for (sizing, width, min_width, max_width, max_height) in [
                        ("auto", None, None, None, None),
                        ("width 150", Some(150.0), None, None, None),
                        ("max width 120", None, None, Some(120.0), None),
                        ("min width 250", None, Some(250.0), None, None),
                        ("max height 20", None, None, None, Some(20.0)),
                    ] {
                        for grow in [0.0, 1.0] {
                            for (text_what, text) in texts {
                                let label_style = Style {
                                    padding: taffy::Rect::length(padding),
                                    border: taffy::Rect {
                                        top: LengthPercentage::length(padding / 7.0 * 2.0),
                                        ..taffy::Rect::zero()
                                    },
                                    size: Size {
                                        width: width.map_or(Dimension::auto(), Dimension::length),
                                        height: Dimension::auto(),
                                    },
                                    min_size: Size {
                                        width: min_width.map_or(
                                            LengthPercentageAuto::auto(),
                                            LengthPercentageAuto::length,
                                        ),
                                        height: LengthPercentageAuto::auto(),
                                    },
                                    max_size: Size {
                                        width: max_width.map_or(
                                            LengthPercentageAuto::auto(),
                                            LengthPercentageAuto::length,
                                        ),
                                        height: max_height.map_or(
                                            LengthPercentageAuto::auto(),
                                            LengthPercentageAuto::length,
                                        ),
                                    },
                                    ..label()
                                };
                                let (parent_style, label_style) = arrange(label_style);
                                let parent_style = Style {
                                    size: Size {
                                        width: Dimension::length(400.0),
                                        height: Dimension::length(300.0),
                                    },
                                    position: Position::Relative,
                                    ..parent_style
                                };
                                let expected = two_node(&parent_style, &label_style, grow, text);
                                let got = one_node(
                                    &parent_style,
                                    &label_style,
                                    grow,
                                    text,
                                    |s, k, a, m| lone_child_content_size(s, k, a, grow, m),
                                );
                                checked += 1;
                                let close = |a: [f32; 8], b: [f32; 8]| {
                                    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.001)
                                };
                                if !close(got, expected) {
                                    wrong.push(format!(
                                        "{parent_what} / {label_what} / padding {padding} / {sizing} / grow {grow} / {text_what}: label and text rects, with a text child {expected:?}, as a leaf {got:?}"
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of {checked} arrangements differ, first ones:\n{}",
            wrong.len(),
            wrong[..wrong.len().min(12)].join("\n")
        );
    }

    fn rect_of(l: &taffy::Layout) -> [f32; 4] {
        [l.location.x, l.location.y, l.size.width, l.size.height]
    }

    /// The label's rect in its parent and the text's rect in the label, with the text as the
    /// label's child.
    fn two_node(parent: &Style, label: &Style, grow: f32, text: FakeText) -> [f32; 8] {
        let mut taffy: TaffyTree<FakeText> = TaffyTree::new();
        taffy.disable_rounding();
        let leaf = taffy
            .new_leaf_with_context(
                Style {
                    flex_grow: grow,
                    ..Style::DEFAULT
                },
                text,
            )
            .unwrap();
        let label = taffy.new_with_children(label.clone(), &[leaf]).unwrap();
        let root = taffy.new_with_children(parent.clone(), &[label]).unwrap();
        taffy
            .compute_layout_with_measure(root, max_content(), |inputs, _, text, style| {
                taffy::compute_leaf_layout(
                    inputs,
                    style,
                    |_, _| 0.0,
                    |known, available| {
                        text.as_ref()
                            .map_or(Size::ZERO, |t| t.measure(known, available))
                    },
                )
            })
            .unwrap();
        let [a, b, c, d] = rect_of(taffy.layout(label).unwrap());
        let [e, f, g, h] = rect_of(taffy.layout(leaf).unwrap());
        [a, b, c, d, e, f, g, h]
    }

    /// The same, with the label a leaf that measures its text through `content_size` and places
    /// it with `lone_child_rect`.
    fn one_node(
        parent: &Style,
        label: &Style,
        grow: f32,
        text: FakeText,
        content_size: impl Fn(
            &Style,
            super::ContentBounds,
            Size<AvailableSpace>,
            &mut super::LeafMeasure,
        ) -> Size<f32>,
    ) -> [f32; 8] {
        let mut taffy: TaffyTree<FakeText> = TaffyTree::new();
        taffy.disable_rounding();
        let label_node = taffy.new_leaf_with_context(label.clone(), text).unwrap();
        let root = taffy
            .new_with_children(parent.clone(), &[label_node])
            .unwrap();
        taffy
            .compute_layout_with_measure(root, max_content(), |inputs, _, text, style| {
                taffy::compute_leaf_layout(
                    inputs,
                    style,
                    |_, _| 0.0,
                    |_, available| match text {
                        Some(t) => {
                            let t = *t;
                            let bounds = super::content_bounds(style, &inputs);
                            content_size(style, bounds, available, &mut |k, a| t.measure(k, a))
                        }
                        None => Size::ZERO,
                    },
                )
            })
            .unwrap();
        let l = *taffy.layout(label_node).unwrap();
        let content = Size {
            width: l.content_box_width(),
            height: l.content_box_height(),
        };
        let r = lone_child_rect(label, content, grow, &mut |k, a| text.measure(k, a));
        let [a, b, c, d] = rect_of(&l);
        [
            a,
            b,
            c,
            d,
            r.x0 as f32 + l.border.left + l.padding.left,
            r.y0 as f32 + l.border.top + l.padding.top,
            r.width() as f32,
            r.height() as f32,
        ]
    }

    fn max_content() -> Size<AvailableSpace> {
        Size {
            width: AvailableSpace::MaxContent,
            height: AvailableSpace::MaxContent,
        }
    }
}
