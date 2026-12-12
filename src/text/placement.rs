use peniko::kurbo::Rect;
use taffy::{
    AlignContent, AlignContentKeyword, AlignItems, AlignItemsKeyword, AlignmentSafety,
    AvailableSpace, Dimension, Display, FlexDirection, FlexWrap, Size, Style, TaffyTree,
    compute_leaf_layout,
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
        _ => in_scratch_tree(style, content, flex_grow, measure),
    };
    Rect::from_origin_size((x as f64, y as f64), (width as f64, height as f64))
}

fn in_scratch_tree(
    style: &Style,
    content: Size<f32>,
    flex_grow: f32,
    measure: &mut LeafMeasure,
) -> (f32, f32, f32, f32) {
    let mut taffy: TaffyTree<()> = TaffyTree::new();
    taffy.disable_rounding();
    let child = taffy
        .new_leaf(Style {
            flex_grow,
            ..Style::DEFAULT
        })
        .expect("a new leaf");
    // The parent is the content box alone: definite, with nothing around it.
    let parent = taffy
        .new_with_children(
            Style {
                size: Size {
                    width: Dimension::length(content.width),
                    height: Dimension::length(content.height),
                },
                min_size: Size::auto(),
                max_size: Size::auto(),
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
    let _ = taffy.compute_layout_with_measure(parent, definite(content), |inputs, _, _, style| {
        compute_leaf_layout(inputs, style, |_, _| 0.0, &mut *measure)
    });
    taffy.layout(child).map_or((0.0, 0.0, 0.0, 0.0), |l| {
        (l.location.x, l.location.y, l.size.width, l.size.height)
    })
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
        AlignContent, AlignItems, AvailableSpace, Display, FlexDirection, FlexWrap, JustifyContent,
        Size, Style, TaffyTree,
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
}
