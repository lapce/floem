//! The inspector's built-in swatches for floem's style value types and debug groups.

use crate::view::ParentView;
use floem_reactive::{RwSignal, SignalGet, SignalUpdate as _};
use floem_renderer::Renderer;
use floem_renderer::text::FontWeight;
use peniko::color::palette;
use peniko::kurbo::{self, Affine, Point, Stroke};
use peniko::{Brush, Color, Gradient, GradientKind, LinearGradientPosition};
use smallvec::SmallVec;
use taffy::prelude::{auto, fr};

use crate::AnyView;
use crate::platform::Duration;
use crate::prelude::ViewTuple;
use crate::style::theme::*;
use crate::style::*;
use crate::theme::StyleThemeExt;
use crate::view::IntoView;
use crate::views::{Canvas, Decorators, Empty, Label, Stack, Tooltip};

use super::swatches::value_swatch;
#[cfg(feature = "editor")]
use crate::views::editor::text::{RenderWhitespace, WrapMethod};
#[cfg(feature = "localization")]
use crate::views::localization::LocaleMap;
#[cfg(feature = "editor")]
use floem_editor_core::indent::IndentStyle;
#[cfg(feature = "localization")]
use unic_langid::LanguageIdentifier;

fn views(views: impl ViewTuple) -> Vec<AnyView> {
    views.into_views()
}

pub(crate) fn object_fit_swatch(value: &ObjectFit) -> Option<AnyView> {
    use peniko::kurbo::RoundedRect;

    let object_fit = *value;
    let container_color = RwSignal::new(palette::css::GRAY);
    let image_color = RwSignal::new(palette::css::BLUE);

    // Visual preview showing how an image with 2:1 aspect ratio fits in a square container
    let preview = Stack::new()
        .children(
            Canvas::new(move |cx, size| {
                let width = size.width;
                let height = size.height;
                let padding = 4.0;
                let container_size = width.min(height) - padding * 2.0;

                // Draw container box (square)
                let container_x = (width - container_size) / 2.0;
                let container_y = (height - container_size) / 2.0;
                let container_rect = RoundedRect::from_rect(
                    kurbo::Rect::new(
                        container_x,
                        container_y,
                        container_x + container_size,
                        container_y + container_size,
                    ),
                    2.0,
                );
                cx.stroke(
                    &container_rect,
                    container_color.get(),
                    &Stroke {
                        width: 1.5,
                        ..Default::default()
                    },
                );

                // Simulate an image with 2:1 aspect ratio (wider than tall)
                let image_aspect = 2.0;
                let (img_width, img_height) = match object_fit {
                    ObjectFit::Fill => {
                        // Stretch to fill container
                        (container_size, container_size)
                    }
                    ObjectFit::Contain => {
                        // Fit inside while maintaining aspect ratio
                        // Image is 2:1, container is 1:1, so width is the constraint
                        let w = container_size;
                        let h = w / image_aspect;
                        (w, h)
                    }
                    ObjectFit::Cover => {
                        // Cover entire container while maintaining aspect ratio
                        // Height is the constraint
                        let h = container_size;
                        let w = h * image_aspect;
                        (w, h)
                    }
                    ObjectFit::ScaleDown => {
                        // Like contain but don't scale up
                        // Assume natural image size is smaller than container
                        let natural_w = container_size * 0.6;
                        let natural_h = natural_w / image_aspect;
                        (natural_w, natural_h)
                    }
                    ObjectFit::None => {
                        // Natural size (simulated as 60% of container)
                        let natural_w = container_size * 0.6;
                        let natural_h = natural_w / image_aspect;
                        (natural_w, natural_h)
                    }
                };

                // Center the image in the container
                let img_x = container_x + (container_size - img_width) / 2.0;
                let img_y = container_y + (container_size - img_height) / 2.0;

                // Clip to container bounds for Cover mode
                if matches!(object_fit, ObjectFit::Cover) {
                    // Draw the image rect (it will extend beyond container)
                    let img_rect = RoundedRect::from_rect(
                        kurbo::Rect::new(img_x, img_y, img_x + img_width, img_y + img_height),
                        2.0,
                    );
                    // Show it as semi-transparent to indicate it's clipped
                    let clipped_color = image_color.get().with_alpha(0.7);
                    cx.fill(&img_rect, clipped_color, 0.0);
                } else {
                    // Draw the image rect normally
                    let img_rect = RoundedRect::from_rect(
                        kurbo::Rect::new(img_x, img_y, img_x + img_width, img_y + img_height),
                        2.0,
                    );
                    cx.fill(&img_rect, image_color.get(), 0.0);
                }
            })
            .style(|s| s.width(70.0).height(70.0)),
        )
        .style(move |s| {
            s.padding(4.0)
                .border(1.)
                .border_radius(5.0)
                .with_theme(move |s, t| s.border_color(t.border()))
        });

    let label_text = match object_fit {
        ObjectFit::Fill => "Fill",
        ObjectFit::Contain => "Contain",
        ObjectFit::Cover => "Cover",
        ObjectFit::ScaleDown => "ScaleDown",
        ObjectFit::None => "None",
    };

    let tooltip_view = move || {
        let description = match object_fit {
            ObjectFit::Fill => "Stretches content to fill the box.\nMay distort aspect ratio.",
            ObjectFit::Contain => {
                "Scales content to fit inside the box.\nPreserves aspect ratio (letterboxed)."
            }
            ObjectFit::Cover => {
                "Scales content to cover the box.\nPreserves aspect ratio (may clip)."
            }
            ObjectFit::ScaleDown => {
                "Like 'contain' but won't scale up.\nNever larger than natural size."
            }
            ObjectFit::None => {
                "Content keeps its natural size.\nMay overflow or be smaller than box."
            }
        };

        Stack::vertical()
            .children((
                Label::new(label_text).style(|s| s.font_bold()),
                Label::new(description).style(|s| s.with_theme(|s, t| s.color(t.text_muted()))),
            ))
            .style(|s| s.gap(8.0).padding(12.0).max_width(220.0))
    };

    Some(
        Tooltip::new(preview, tooltip_view)
            .style(|s| s.items_center())
            .into_any(),
    )
}

pub(crate) fn object_position_swatch(value: &ObjectPosition) -> Option<AnyView> {
    use peniko::kurbo::{Circle, RoundedRect};

    let object_position = *value;
    let container_color = RwSignal::new(palette::css::GRAY);
    let image_color = RwSignal::new(palette::css::BLUE);
    let marker_color = RwSignal::new(palette::css::RED);

    let preview = Stack::new()
        .children(
            Canvas::new(move |cx, size| {
                let width = size.width;
                let height = size.height;
                let padding = 6.0;
                let container_size = width.min(height) - padding * 2.0;
                let container_x = (width - container_size) / 2.0;
                let container_y = (height - container_size) / 2.0;
                let container_rect = RoundedRect::from_rect(
                    kurbo::Rect::new(
                        container_x,
                        container_y,
                        container_x + container_size,
                        container_y + container_size,
                    ),
                    2.0,
                );
                cx.stroke(
                    &container_rect,
                    container_color.get(),
                    &Stroke {
                        width: 1.5,
                        ..Default::default()
                    },
                );

                let image_w = container_size * 0.55;
                let image_h = container_size * 0.35;
                let free_x = container_size - image_w;
                let free_y = container_size - image_h;
                let font_size_cx = crate::style::FontSizeCx::new(16.0, 16.0);

                let (offset_x, offset_y) = match object_position {
                    ObjectPosition::TopLeft => (0.0, 0.0),
                    ObjectPosition::Top => (free_x * 0.5, 0.0),
                    ObjectPosition::TopRight => (free_x, 0.0),
                    ObjectPosition::Left => (0.0, free_y * 0.5),
                    ObjectPosition::Center => (free_x * 0.5, free_y * 0.5),
                    ObjectPosition::Right => (free_x, free_y * 0.5),
                    ObjectPosition::BottomLeft => (0.0, free_y),
                    ObjectPosition::Bottom => (free_x * 0.5, free_y),
                    ObjectPosition::BottomRight => (free_x, free_y),
                    ObjectPosition::Custom(x, y) => (
                        x.resolve(free_x, &font_size_cx),
                        y.resolve(free_y, &font_size_cx),
                    ),
                };

                let img_x = container_x + offset_x;
                let img_y = container_y + offset_y;
                let img_rect = RoundedRect::from_rect(
                    kurbo::Rect::new(img_x, img_y, img_x + image_w, img_y + image_h),
                    2.0,
                );
                cx.fill(&img_rect, image_color.get(), 0.0);

                let marker = Circle::new(
                    kurbo::Point::new(img_x + image_w / 2.0, img_y + image_h / 2.0),
                    2.5,
                );
                cx.fill(&marker, marker_color.get(), 0.0);
            })
            .style(|s| s.width(70.0).height(70.0)),
        )
        .style(move |s| {
            s.padding(4.0)
                .border(1.)
                .border_radius(5.0)
                .with_theme(move |s, t| s.border_color(t.border()))
        });

    let (label_text, description) = match object_position {
        ObjectPosition::TopLeft => ("TopLeft", "Anchors content to the top-left corner."),
        ObjectPosition::Top => (
            "Top",
            "Anchors content to the top edge, centered horizontally.",
        ),
        ObjectPosition::TopRight => ("TopRight", "Anchors content to the top-right corner."),
        ObjectPosition::Left => (
            "Left",
            "Anchors content to the left edge, centered vertically.",
        ),
        ObjectPosition::Center => ("Center", "Centers content on both axes."),
        ObjectPosition::Right => (
            "Right",
            "Anchors content to the right edge, centered vertically.",
        ),
        ObjectPosition::BottomLeft => ("BottomLeft", "Anchors content to the bottom-left corner."),
        ObjectPosition::Bottom => (
            "Bottom",
            "Anchors content to the bottom edge, centered horizontally.",
        ),
        ObjectPosition::BottomRight => {
            ("BottomRight", "Anchors content to the bottom-right corner.")
        }
        ObjectPosition::Custom(x, y) => {
            let label = format!("Custom({x:?}, {y:?})");
            let description = "Uses explicit horizontal and vertical offsets. Percentages resolve against remaining free space.";
            return Some(
                Tooltip::new(preview, move || {
                    Stack::vertical()
                        .children((
                            Label::new(label.clone()).style(|s| s.font_bold()),
                            Label::new(description)
                                .style(|s| s.with_theme(|s, t| s.color(t.text_muted()))),
                        ))
                        .style(|s| s.gap(8.0).padding(12.0).max_width(240.0))
                })
                .style(|s| s.items_center())
                .into_any(),
            );
        }
    };

    Some(
        Tooltip::new(preview, move || {
            Stack::vertical()
                .children((
                    Label::new(label_text).style(|s| s.font_bold()),
                    Label::new(description).style(|s| s.with_theme(|s, t| s.color(t.text_muted()))),
                ))
                .style(|s| s.gap(8.0).padding(12.0).max_width(240.0))
        })
        .style(|s| s.items_center())
        .into_any(),
    )
}

pub(crate) fn small_vec_swatch<A: smallvec::Array>(value: &SmallVec<A>) -> Option<AnyView>
where
    <A as smallvec::Array>::Item: StylePropValue + 'static,
{
    if value.is_empty() {
        return Some(
            Label::new("smallvec\n[]")
                .style(|s| s.with_theme(|s, t| s.color(t.text_muted())))
                .into_any(),
        );
    }

    let count = value.len();
    let is_spilled = value.spilled();

    // Create a preview that shows count and whether it has spilled to heap
    let preview = Label::new(move || {
        if is_spilled {
            format!("smallvec\n[{}] (heap)", count)
        } else {
            format!("smallvec\n[{}] (inline)", count)
        }
    })
    .style(|s| {
        s.padding(2.0)
            .padding_horiz(6.0)
            .items_center()
            .justify_center()
            .text_align(parley::Alignment::Center)
            .border(1.)
            .border_radius(5.0)
            .margin_left(6.0)
            .with_theme(|s, t| s.color(t.text()).border_color(t.border()))
            .with::<FontSize>(|s, fs| s.font_size(fs.map(|fs| fs * 0.85)))
    });

    // Clone items for the tooltip view
    let items = value.to_vec();

    let tooltip_view = move || {
        Stack::vertical()
            .children(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let index_label = Label::new(format!("[{}]", i))
                            .style(|s| s.with_theme(|s, t| s.color(t.text_muted())));

                        let item_view = value_swatch(item).unwrap_or_else(|| {
                            Label::new(format!("{:?}", item))
                                .style(|s| s.flex_grow(1.0_f32))
                                .into_any()
                        });

                        Stack::new()
                            .children((index_label, item_view))
                            .style(|s| s.items_center().gap(8.0).padding(4.0))
                    })
                    .collect::<Vec<_>>(),
            )
            .style(|s| s.gap(4.0))
    };

    // Return the tooltip view wrapped in the preview
    Some(
        Stack::new()
            .children((preview, tooltip_view()))
            .style(|s| s.gap(8.0))
            .into_any(),
    )
}

pub(crate) fn font_weight_swatch(value: &FontWeight) -> Option<AnyView> {
    let clone = *value;
    Some(
        format!("{clone:?}")
            .style(move |s| s.font_weight(clone))
            .into_any(),
    )
}

pub(crate) fn font_style_swatch(value: &crate::text::FontStyle) -> Option<AnyView> {
    let clone = *value;
    Some(
        format!("{clone:?}")
            .style(move |s| s.font_style(clone))
            .into_any(),
    )
}

pub(crate) fn vec_swatch<T: StylePropValue + 'static>(value: &[T]) -> Option<AnyView> {
    if value.is_empty() {
        return Some(
            Label::new("[]")
                .style(|s| s.with_theme(|s, t| s.color(t.text_muted())))
                .into_any(),
        );
    }

    let count = value.len();
    let _swatch = Label::new(move || format!("[{}]", count)).style(|s| {
        s.padding(2.0)
            .padding_horiz(6.0)
            .border(1.)
            .border_radius(5.0)
            .margin_left(6.0)
            .with_theme(|s, t| s.color(t.text()).border_color(t.border()))
            .with::<FontSize>(|s, fs| s.font_size(fs.map(|fs| fs * 0.85)))
    });

    let items = value.to_vec();
    let tooltip_view = move || {
        Stack::vertical()
            .children(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let index_label = Label::new(format!("[{}]", i))
                            .style(|s| s.with_theme(|s, t| s.color(t.text_muted())));

                        let item_view = value_swatch(item).unwrap_or_else(|| {
                            Label::new(format!("{:?}", item))
                                .style(|s| s.flex_grow(1.0_f32))
                                .into_any()
                        });

                        Stack::new()
                            .children((index_label, item_view))
                            .style(|s| s.items_center().gap(8.0).padding(4.0))
                    })
                    .collect::<Vec<_>>(),
            )
            .style(|s| s.gap(4.0))
    };

    Some(
        // preview
        tooltip_view().into_any(),
    )
}

pub(crate) fn pt_swatch(value: &Pt) -> Option<AnyView> {
    Some(Label::new(format!("{} pt", value.0)).into_any())
}

#[allow(deprecated)]
pub(crate) fn px_swatch(value: &crate::unit::Px) -> Option<AnyView> {
    pt_swatch(&Pt(value.0))
}

pub(crate) fn pct_swatch(value: &Pct) -> Option<AnyView> {
    Some(Label::new(format!("{}%", value.0)).into_any())
}

pub(crate) fn length_auto_swatch(value: &LengthAuto) -> Option<AnyView> {
    let label = match value {
        LengthAuto::Pt(v) => format!("{v} pt"),
        LengthAuto::Pct(v) => format!("{v}%"),
        LengthAuto::Em(v) => format!("{v} em"),
        LengthAuto::Lh(v) => format!("{v} lh"),
        LengthAuto::Auto => "auto".to_string(),
    };
    Some(Label::new(label).into_any())
}

#[allow(deprecated)]
pub(crate) fn px_pct_auto_swatch(value: &crate::unit::PxPctAuto) -> Option<AnyView> {
    length_auto_swatch(&LengthAuto::from(*value))
}

pub(crate) fn length_swatch(value: &Length) -> Option<AnyView> {
    let label = match value {
        Length::Pt(v) => format!("{v} pt"),
        Length::Pct(v) => format!("{v}%"),
        Length::Em(v) => format!("{v} em"),
        Length::Lh(v) => format!("{v} lh"),
    };
    Some(Label::new(label).into_any())
}

#[allow(deprecated)]
pub(crate) fn px_pct_swatch(value: &crate::unit::PxPct) -> Option<AnyView> {
    length_swatch(&Length::from(*value))
}

pub(crate) fn color_swatch(value: &Color) -> Option<AnyView> {
    let color = *value;
    let swatch = Stack::new()
        .children(Empty::new().style(move |s| {
            s.background(color)
                .width(22.0)
                .height(14.0)
                .border(1.)
                .border_color(palette::css::WHITE.with_alpha(0.5))
                .border_radius(5.0)
        }))
        .style(|s| {
            s.border(1.)
                .border_color(palette::css::BLACK.with_alpha(0.5))
                .border_radius(5.0)
        });

    let tooltip_view = move || {
        // Convert to RGBA8 for standard representations
        let c = color.to_rgba8();
        let (r, g, b, a) = (c.r, c.g, c.b, c.a);

        // Hex representation
        let hex = if a == 255 {
            format!("#{:02X}{:02X}{:02X}", r, g, b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", r, g, b, a)
        };

        // RGBA string
        let rgba_str = format!("rgba({}, {}, {}, {:.3})", r, g, b, a as f32 / 255.0);

        // Alpha percentage
        let alpha_str = format!(
            "{:.1}% ({:.3})",
            (a as f32 / 255.0) * 100.0,
            a as f32 / 255.0
        );

        let components = color.components;
        let color_space_str = format!("{:?}", color.cs);

        let hex = views((
            "Hex:".style(|s| s.font_bold().min_width(80.0).justify_end()),
            Label::new(move || hex.clone()),
        ));
        let rgba = views((
            "RGBA:".style(|s| s.font_bold().min_width(80.0).justify_end()),
            Label::new(move || rgba_str.clone()),
        ));
        let components = views((
            "Components:".style(|s| s.font_bold().min_width(80.0).justify_end()),
            Stack::vertical()
                .children((
                    Label::new(move || format!("[0]: {:.3}", components[0])),
                    Label::new(move || format!("[1]: {:.3}", components[1])),
                    Label::new(move || format!("[2]: {:.3}", components[2])),
                    Label::new(move || format!("[3]: {:.3}", components[3])),
                ))
                .style(|s| s.gap(2.0)),
        ));
        let color_space = views((
            "Color Space:".style(|s| s.font_bold().min_width(80.0).justify_end()),
            Label::new(move || color_space_str.clone()),
        ));
        let alpha = views((
            "Alpha:".style(|s| s.font_bold().min_width(80.0).justify_end()),
            Label::new(move || alpha_str.clone()),
        ));
        Stack::new()
            .children(
                [hex, rgba, components, color_space, alpha]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>(),
            )
            .style(|s| {
                s.grid()
                    .grid_template_columns([auto(), fr(1.0_f32)])
                    .justify_center()
                    .items_center()
                    .row_gap(20)
                    .column_gap(10)
                    .padding(30)
            })
    };

    Some(
        Tooltip::new(swatch, tooltip_view)
            .style(|s| s.items_center())
            .into_any(),
    )
}

pub(crate) fn gradient_swatch(value: &Gradient) -> Option<AnyView> {
    let box_width = 22.;
    let box_height = 14.;
    let mut grad = value.clone();
    grad.kind = match grad.kind {
        GradientKind::Linear(LinearGradientPosition { start, end }) => {
            let dx = end.x - start.x;
            let dy = end.y - start.y;

            let scale_x = box_width / dx.abs();
            let scale_y = box_height / dy.abs();
            let scale = scale_x.min(scale_y);

            let new_dx = dx * scale;
            let new_dy = dy * scale;

            let new_start = Point {
                x: if dx > 0.0 { 0.0 } else { box_width },
                y: if dy > 0.0 { 0.0 } else { box_height },
            };

            let new_end = Point {
                x: new_start.x + new_dx,
                y: new_start.y + new_dy,
            };

            GradientKind::Linear(LinearGradientPosition {
                start: new_start,
                end: new_end,
            })
        }
        _ => grad.kind,
    };
    let color = Empty::new().style(move |s| {
        s.background(grad.clone())
            .width(box_width)
            .height(box_height)
            .border(1.)
            .border_color(palette::css::WHITE.with_alpha(0.5))
            .border_radius(5.0)
    });
    let color = Stack::new().children(color).style(|s| {
        s.border(1.)
            .border_color(palette::css::BLACK.with_alpha(0.5))
            .border_radius(5.0)
            .margin_left(6.0)
    });
    Some(
        Stack::new()
            .children((Label::new(format!("{value:?}")), color))
            .style(|s| s.items_center())
            .into_any(),
    )
}

pub(crate) fn stroke_swatch(value: &Stroke) -> Option<AnyView> {
    let stroke = value.clone();
    let clone = stroke.clone();

    let color = RwSignal::new(palette::css::RED);

    // Visual preview of the stroke
    let preview = Stack::new()
        .children(
            Canvas::new(move |cx, size| {
                cx.stroke(
                    &kurbo::Line::new(
                        Point::new(0., size.height / 2.),
                        Point::new(size.width, size.height / 2.),
                    ),
                    color.get(),
                    &clone,
                );
            })
            .style(move |s| s.width(80.0).height(20.0)),
        )
        .style(move |s| {
            s.with_theme(move |s, t| s.border_color(t.border()))
                .defer::<Theme>(move |t| color.set(t.primary()))
                .padding(4.0)
        });

    let tooltip_view = move || {
        let stroke = stroke.clone();

        let width_row = views((
            "Width:".style(|s| s.font_bold().min_width(100.0).justify_end()),
            Label::new(move || format!("{:.1}px", stroke.width)),
        ));

        let join_row = views((
            "Join:".style(|s| s.font_bold().min_width(100.0).justify_end()),
            Label::new(move || format!("{:?}", stroke.join)),
        ));

        let miter_row = views((
            "Miter Limit:".style(|s| s.font_bold().min_width(100.0).justify_end()),
            Label::new(move || format!("{:.2}", stroke.miter_limit)),
        ));

        let start_cap_row = views((
            "Start Cap:".style(|s| s.font_bold().min_width(100.0).justify_end()),
            Label::new(move || format!("{:?}", stroke.start_cap)),
        ));

        let end_cap_row = views((
            "End Cap:".style(|s| s.font_bold().min_width(100.0).justify_end()),
            Label::new(move || format!("{:?}", stroke.end_cap)),
        ));

        let pattern_clone = stroke.dash_pattern.clone();

        let dash_pattern_row = views((
            "Dash Pattern:".style(|s| s.font_bold().min_width(100.0).justify_end()),
            Label::new(move || {
                if pattern_clone.is_empty() {
                    "Solid".to_string()
                } else {
                    format!("{:?}", pattern_clone.as_slice())
                }
            }),
        ));

        let dash_offset_row = if !stroke.dash_pattern.is_empty() {
            Some(views((
                "Dash Offset:".style(|s| s.font_bold().min_width(100.0).justify_end()),
                Label::new(move || format!("{:.1}", stroke.dash_offset)),
            )))
        } else {
            None
        };

        let mut rows = vec![
            Stack::new().children(width_row).into_any(),
            Stack::new().children(join_row).into_any(),
            Stack::new().children(miter_row).into_any(),
            Stack::new().children(start_cap_row).into_any(),
            Stack::new().children(end_cap_row).into_any(),
            Stack::new().children(dash_pattern_row).into_any(),
        ];

        if let Some(offset_row) = dash_offset_row {
            rows.push(Stack::new().children(offset_row).into_any());
        }

        Stack::vertical().children(rows).style(|s| {
            s.grid()
                .grid_template_columns([auto(), fr(1.0_f32)])
                .justify_center()
                .items_center()
                .row_gap(12)
                .column_gap(10)
                .padding(20)
        })
    };

    Some(
        Tooltip::new(preview, tooltip_view)
            .style(|s| s.items_center())
            .into_any(),
    )
}

pub(crate) fn brush_swatch(value: &Brush) -> Option<AnyView> {
    match value {
        Brush::Solid(color) => color_swatch(color),
        Brush::Gradient(grad) => gradient_swatch(grad),
        Brush::Image(_) => None,
    }
}

pub(crate) fn rect_swatch(value: &kurbo::Rect) -> Option<AnyView> {
    let r = *value;

    let w = r.x1 - r.x0;
    let h = r.y1 - r.y0;

    let coords = Stack::vertical().children([
        format!("x0: {:.2}", r.x0),
        format!("y0: {:.2}", r.y0),
        format!("x1: {:.2}", r.x1),
        format!("y1: {:.2}", r.y1),
    ]);

    let wh = Stack::horizontal().children([format!("w: {:.2}", w), format!("h: {:.2}", h)]);

    let preview = Empty::new().style(move |s| {
        let max = w.abs().max(h.abs()).max(1.0);
        let scale = 60.0 / max;

        s.width(w.abs() * scale)
            .height(h.abs() * scale)
            .border(1.0)
            .with_theme(|s, t| {
                s.border_color(t.border())
                    .background(t.primary_muted())
                    .border_radius(t.border_radius())
            })
    });

    Some(
        Stack::vertical()
            .children((
                "Rect",
                preview,
                coords.style(|s| s.gap(2)),
                wh.style(|s| s.gap(8)),
            ))
            .into_any(),
    )
}

pub(crate) fn affine_swatch(value: &Affine) -> Option<AnyView> {
    let affine = *value;
    let coeffs = affine.as_coeffs();

    // Decompose to show meaningful transform components
    let (scale, rotation) = affine.svd();
    let translation = affine.translation();

    // Create a visual preview showing the transform effect
    let preview = Stack::new()
        .children(
            Canvas::new(move |cx, size| {
                let center = Point::new(size.width / 2., size.height / 2.);
                let box_size = 20.0;

                // Draw original position (dashed outline)
                let original_rect =
                    kurbo::Rect::from_center_size(center, kurbo::Size::new(box_size, box_size));
                cx.stroke(
                    &original_rect,
                    palette::css::GRAY.with_alpha(0.5),
                    &kurbo::Stroke::new(1.0).with_dashes(0., [3., 3.]),
                );

                // Draw transformed position
                let transform_offset =
                    Affine::translate((center.x - box_size / 2., center.y - box_size / 2.));
                let display_transform = transform_offset * affine * transform_offset.inverse();

                let transformed_rect = kurbo::Rect::new(0., 0., box_size, box_size);
                cx.fill(
                    &display_transform.transform_rect_bbox(transformed_rect),
                    palette::css::BLUE.with_alpha(0.7),
                    0.,
                );
                cx.stroke(
                    &(display_transform.transform_rect_bbox(transformed_rect)),
                    palette::css::BLUE,
                    &kurbo::Stroke::new(2.0),
                );

                // Draw origin point
                let origin_marker = kurbo::Circle::new(display_transform * Point::ZERO, 3.0);
                cx.fill(&origin_marker, palette::css::RED, 0.);
            })
            .style(|s| s.width(80.0).height(60.0)),
        )
        .style(|s| {
            s.padding(4.0)
                .border(1.)
                .border_radius(5.0)
                .with_theme(|s, t| s.border_color(t.border()))
        });

    let tooltip_view = move || {
        // Matrix coefficients in a grid
        let matrix_label = Label::new("Matrix:").style(|s| s.font_bold().margin_bottom(8.0));

        let matrix_grid = Stack::vertical()
            .children((
                Stack::new().children((
                    Label::new(format!("{:.3}", coeffs[0])),
                    Label::new(format!("{:.3}", coeffs[2])),
                    Label::new(format!("{:.3}", coeffs[4])),
                )),
                Stack::new().children((
                    Label::new(format!("{:.3}", coeffs[1])),
                    Label::new(format!("{:.3}", coeffs[3])),
                    Label::new(format!("{:.3}", coeffs[5])),
                )),
                Stack::new().children((Label::new("0"), Label::new("0"), Label::new("1"))),
            ))
            .style(|s| {
                s.gap(4.0)
                    .padding(8.0)
                    .border(1.)
                    .border_radius(4.0)
                    .with_theme(|s, t| {
                        s.background(t.map(|t| t.primary().with_alpha(0.5)))
                            .border_color(t.border())
                    })
            });

        // Decomposed components
        let components_label =
            Label::new("Components:").style(|s| s.font_bold().margin_top(16.0).margin_bottom(8.0));

        let translate_row = views((
            "Translate:".style(|s| s.font_bold().min_width(100.0).justify_end()),
            Label::new(move || format!("({:.2}, {:.2})", translation.x, translation.y)),
        ));

        let rotate_row = views((
            "Rotate:".style(|s| s.font_bold().min_width(100.0).justify_end()),
            Label::new(move || format!("{:.1}°", rotation.to_degrees())),
        ));

        let scale_row = views((
            "Scale:".style(|s| s.font_bold().min_width(100.0).justify_end()),
            Label::new(move || format!("({:.2}, {:.2})", scale.x, scale.y)),
        ));

        // Check for special properties
        let is_identity = affine == Affine::IDENTITY;
        let determinant = coeffs[0] * coeffs[3] - coeffs[1] * coeffs[2];
        let has_reflection = determinant < 0.0;

        let properties = if is_identity {
            Some(
                Label::new("Identity (no transform)")
                    .style(|s| s.with_theme(|s, t| s.color(t.text_muted()))),
            )
        } else if has_reflection {
            Some(
                Label::new("⚠ Contains reflection")
                    .style(|s| s.with_theme(|s, t| s.color(t.warning()))),
            )
        } else {
            None
        };

        let components_grid = Stack::new()
            .children(
                [translate_row, rotate_row, scale_row]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>(),
            )
            .style(|s| {
                s.grid()
                    .grid_template_columns([auto(), fr(1.0_f32)])
                    .justify_center()
                    .items_center()
                    .row_gap(8)
                    .column_gap(10)
            });

        let mut content = vec![
            matrix_label.into_any(),
            matrix_grid.into_any(),
            components_label.into_any(),
            components_grid.into_any(),
        ];

        if let Some(props) = properties {
            content.push(props.into_any());
        }

        Stack::vertical().children(content).style(|s| s.padding(20))
    };

    Some(
        Tooltip::new(preview, tooltip_view)
            .style(|s| s.items_center())
            .into_any(),
    )
}

pub(crate) fn border_swatch(value: &Border) -> Option<AnyView> {
    let border = value.clone();
    let details_view = move || {
        let sides = [
            ("Left:", border.left),
            ("Top:", border.top),
            ("Right:", border.right),
            ("Bottom:", border.bottom),
        ];

        Stack::vertical()
            .children(
                sides
                    .into_iter()
                    .filter_map(|(l, v)| v.map(|v| (l, v)))
                    .map(|(label, value)| {
                        Stack::horizontal()
                            .children((
                                label.style(|s| s.font_weight(FontWeight::BOLD).width(80.0)),
                                stroke_swatch(&value).unwrap(),
                            ))
                            .style(|s| s.items_center().gap(4.0))
                            .into_any()
                    }),
            )
            .style(|s| s.gap(4.0).padding(8.0))
    };
    Some(details_view().into_any())
}

pub(crate) fn border_color_swatch(value: &BorderColor) -> Option<AnyView> {
    let border_color = value.clone();
    let details_view = move || {
        let sides = [
            ("Left:", border_color.left),
            ("Top:", border_color.top),
            ("Right:", border_color.right),
            ("Bottom:", border_color.bottom),
        ];

        Stack::vertical()
            .children(
                sides
                    .into_iter()
                    .filter_map(|(l, v)| v.map(|v| (l, v)))
                    .map(|(label, color)| {
                        Stack::horizontal()
                            .children((
                                label.style(|s| s.font_weight(FontWeight::BOLD).width(80.0)),
                                brush_swatch(&color).unwrap(),
                            ))
                            .style(|s| s.items_center().gap(4.0))
                    }),
            )
            .style(|s| s.gap(4.0).padding(8.0))
    };
    Some(details_view().into_any())
}

pub(crate) fn border_radius_swatch(value: &BorderRadius) -> Option<AnyView> {
    let border_radius = *value;
    let details_view = move || {
        let corners = [
            ("Top Left:", border_radius.top_left),
            ("Top Right:", border_radius.top_right),
            ("Bottom Left:", border_radius.bottom_left),
            ("Bottom Right:", border_radius.bottom_right),
        ];

        Stack::vertical()
            .children(
                corners
                    .into_iter()
                    .filter_map(|(l, v)| v.map(|v| (l, v)))
                    .map(|(label, radius)| {
                        Stack::horizontal()
                            .children((
                                label.style(|s| s.font_weight(FontWeight::BOLD).width(80.0)),
                                length_swatch(&radius).unwrap(),
                            ))
                            .style(|s| s.items_center().gap(4.0))
                    }),
            )
            .style(|s| s.gap(4.0).padding(8.0))
    };
    Some(details_view().into_any())
}

pub(crate) fn padding_swatch(value: &Padding) -> Option<AnyView> {
    let padding = *value;
    let details_view = move || {
        let sides = [
            ("Left:", padding.left),
            ("Top:", padding.top),
            ("Right:", padding.right),
            ("Bottom:", padding.bottom),
        ];

        Stack::vertical()
            .children(
                sides
                    .into_iter()
                    .filter_map(|(l, v)| v.map(|v| (l, v)))
                    .map(|(label, padding)| {
                        Stack::horizontal()
                            .children((
                                label.style(|s| s.font_weight(FontWeight::BOLD).width(80.0)),
                                length_swatch(&padding).unwrap(),
                            ))
                            .style(|s| s.items_center().gap(4.0))
                    }),
            )
            .style(|s| s.gap(4.0).padding(8.0))
    };
    Some(details_view().into_any())
}

pub(crate) fn margin_swatch(value: &Margin) -> Option<AnyView> {
    let margin = *value;
    let details_view = move || {
        let sides = [
            ("Left:", margin.left),
            ("Top:", margin.top),
            ("Right:", margin.right),
            ("Bottom:", margin.bottom),
        ];

        Stack::vertical()
            .children(
                sides
                    .into_iter()
                    .filter_map(|(l, v)| v.map(|v| (l, v)))
                    .map(|(label, margin)| {
                        Stack::horizontal()
                            .children((
                                label.style(|s| s.font_weight(FontWeight::BOLD).width(80.0)),
                                length_auto_swatch(&margin).unwrap(),
                            ))
                            .style(|s| s.items_center().gap(4.0))
                    }),
            )
            .style(|s| s.gap(4.0).padding(8.0))
    };
    Some(details_view().into_any())
}

pub(crate) fn box_shadow_swatch(value: &BoxShadow) -> Option<AnyView> {
    // Create a preview container that shows a visual representation of the shadow
    let shadow = *value;

    // Shadow preview box
    let shadow_swatch = Stack::new()
        .children(Empty::new().style(move |s| s.width(50.0).height(50.0)))
        .style(move |s| {
            s.background(Color::TRANSPARENT)
                .border(1.)
                .apply_box_shadows(vec![shadow])
                .margin(10.0)
                .with_theme(|s, t| s.border_color(t.border()).border_radius(t.border_radius()))
        });

    // Create a details section showing the shadow properties
    let details_view = move || {
        Stack::vertical()
            .children((
                Stack::horizontal()
                    .children((
                        "Color:".style(|s| s.font_weight(FontWeight::BOLD).width(80.0)),
                        color_swatch(&shadow.color).unwrap(),
                    ))
                    .style(|s| s.items_center().gap(4.0)),
                Stack::horizontal()
                    .children((
                        "Blur:".style(|s| s.font_weight(FontWeight::BOLD).width(80.0)),
                        format!("{:?}", shadow.blur_radius),
                    ))
                    .style(|s| s.items_center().gap(4.0)),
                Stack::horizontal()
                    .children((
                        "Spread:".style(|s| s.font_weight(FontWeight::BOLD).width(80.0)),
                        format!("{:?}", shadow.spread),
                    ))
                    .style(|s| s.items_center().gap(4.0)),
                Stack::horizontal()
                    .children((
                        "Offset:".style(|s| s.font_weight(FontWeight::BOLD).width(80.0)),
                        format!(
                            "L: {:?}, R: {:?}, T: {:?}, B: {:?}",
                            shadow.left_offset,
                            shadow.right_offset,
                            shadow.top_offset,
                            shadow.bottom_offset
                        ),
                    ))
                    .style(|s| s.items_center().gap(4.0)),
            ))
            .style(|s| s.gap(4.0).padding(8.0))
    };

    // Combine preview and details
    let view = Tooltip::new(shadow_swatch, details_view);

    Some(view.into_any())
}

pub(crate) fn design_system_swatch(value: &DesignSystem) -> Option<AnyView> {
    use crate::prelude::*;
    use crate::views::Stack;

    let design_system = value.clone();
    let is_expanded = RwSignal::new(false);

    let color_swatch = |label: &str, color: Color| {
        Stack::new()
            .children((
                label.to_string().style(|s| s.width(120.0).font_size(12.0)),
                color_swatch(&color).unwrap(),
            ))
            .style(|s| s.flex_row().items_center().gap(8.0).padding_vert(2.0))
    };

    let scalar_field = |label: &str, value: f64| {
        Stack::new()
            .children((
                label.to_string().style(|s| s.width(120.0).font_size(12.0)),
                format!("{:.2}", value).style(|s| s.font_size(12.0)),
            ))
            .style(|s| s.flex_row().items_center().gap(8.0).padding_vert(2.0))
    };

    let chevron = move || {
        if is_expanded.get() {
            Svg::new(
                r#"<svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor"><path d="M4.427 6.427l3.396 3.396a.25.25 0 00.354 0l3.396-3.396A.25.25 0 0011.396 6H4.604a.25.25 0 00-.177.427z"/></svg>"#,
            )
        } else {
            Svg::new(
                r#"<svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor"><path d="M6.427 4.427l3.396 3.396a.25.25 0 010 .354l-3.396 3.396A.25.25 0 016 11.396V4.604a.25.25 0 01.427-.177z"/></svg>"#,
            )
        }.style(|s| s.size_full().with_theme(|s, t| s.color(t.text())))
    };

    let header = Stack::new()
        .children((
            Stack::new()
                .children(chevron)
                .class(ButtonClass)
                .style(|s| s.size(16.0, 16.0).padding(0.)),
            "Design System"
                .to_string()
                .style(|s| s.font_size(14.0).font_weight(FontWeight::SEMI_BOLD)),
        ))
        .on_click(move |_| {
            is_expanded.update(|v| *v = !*v);
        })
        .style(|s| {
            s.flex_row()
                .items_center()
                .gap(8.0)
                .cursor(CursorStyle::Pointer)
        });

    let content = Stack::new()
        .children((
            header,
            Clip::new()
                .children(
                    Stack::new()
                        .children((
                            color_swatch("bg_base", design_system.bg_base),
                            color_swatch("text_base", design_system.text_base),
                            color_swatch("primary_base", design_system.primary_base),
                            color_swatch("success_base", design_system.success_base),
                            color_swatch("warning_base", design_system.warning_base),
                            color_swatch("danger_base", design_system.danger_base),
                            scalar_field("text_lightness", f64::from(design_system.text_lightness)),
                            scalar_field("padding", f64::from(design_system.padding)),
                            scalar_field("border_radius", f64::from(design_system.border_radius)),
                            scalar_field("font_size", design_system.font_size),
                            format!("is_dark: {}", design_system.is_dark)
                                .style(|s| s.font_size(12.0)),
                        ))
                        .style(move |s| s.flex_col().gap(4.0)),
                )
                .style(move |s| {
                    s.height(100.pct())
                        .apply_if(!is_expanded.get(), |s| s.height(0.pct()))
                        .transition_height(Transition::ease_in_out(Duration::from_millis(200)))
                }),
        ))
        .style(|s| {
            // this view here should be getting set to have a height of just the two children combined
            // I think this is a bug in taffy
            s.flex_col()
                .padding(8.0)
                .border(1.)
                .border_color(palette::css::WHITE.with_alpha(0.3))
                .border_radius(6.0)
                .min_width(280.0)
                .min_height(0.pct())
                .flex_grow(0.0_f32)
                .flex_shrink(1.0_f32)
        });

    Some(content.into_any())
}

#[cfg(feature = "localization")]
pub(crate) fn locale_map_swatch(value: &LocaleMap) -> Option<AnyView> {
    use crate::prelude::*;

    let languages: Vec<String> = value.0.keys().map(|lang_id| lang_id.to_string()).collect();

    let count = languages.len();

    let view = Stack::new()
        .children((
            format!("Languages ({count})").style(|s| {
                s.font_size(12.0)
                    .font_weight(floem_renderer::text::FontWeight::SEMI_BOLD)
            }),
            Stack::vertical()
                .children(languages.into_iter().map(|lang| {
                    lang.style(|s| {
                        s.font_size(11.0)
                            .color(Color::WHITE.with_alpha(0.7))
                            .width_full()
                            .items_center()
                            .justify_center()
                            .text_align(parley::Alignment::Center)
                    })
                }))
                .style(|s| s.gap(2.0).width_full()),
        ))
        .style(|s| {
            s.flex_row()
                .gap(8.0)
                .items_center()
                .padding(8.0)
                .border(1.)
                .border_color(palette::css::WHITE.with_alpha(0.3))
                .border_radius(6.0)
                .min_width(120.0)
        });

    Some(view.into_any())
}

#[cfg(feature = "localization")]
pub(crate) fn language_identifier_swatch(value: &LanguageIdentifier) -> Option<AnyView> {
    Some(crate::views::Label::new(format!("{value:?}")).into_any())
}

#[cfg(feature = "editor")]
pub(crate) fn wrap_method_swatch(value: &WrapMethod) -> Option<AnyView> {
    Some(crate::views::Label::new(value).into_any())
}

#[cfg(feature = "editor")]
pub(crate) fn render_whitespace_swatch(value: &RenderWhitespace) -> Option<AnyView> {
    Some(crate::views::Label::new(value).into_any())
}

#[cfg(feature = "editor")]
pub(crate) fn indent_style_swatch(value: &IndentStyle) -> Option<AnyView> {
    Some(Label::new(value).into_any())
}

pub(crate) fn border_group_swatch(style: &Style) -> Option<AnyView> {
    border_swatch(&Border {
        left: style.get_prop::<BorderLeft>(),
        top: style.get_prop::<BorderTop>(),
        right: style.get_prop::<BorderRight>(),
        bottom: style.get_prop::<BorderBottom>(),
    })
}

pub(crate) fn border_color_group_swatch(style: &Style) -> Option<AnyView> {
    border_color_swatch(&BorderColor {
        left: style.get_prop::<BorderLeftColor>().flatten(),
        top: style.get_prop::<BorderTopColor>().flatten(),
        right: style.get_prop::<BorderRightColor>().flatten(),
        bottom: style.get_prop::<BorderBottomColor>().flatten(),
    })
}

pub(crate) fn border_radius_group_swatch(style: &Style) -> Option<AnyView> {
    border_radius_swatch(&BorderRadius {
        top_left: style.get_prop::<BorderTopLeftRadius>(),
        top_right: style.get_prop::<BorderTopRightRadius>(),
        bottom_left: style.get_prop::<BorderBottomLeftRadius>(),
        bottom_right: style.get_prop::<BorderBottomRightRadius>(),
    })
}

pub(crate) fn padding_group_swatch(style: &Style) -> Option<AnyView> {
    padding_swatch(&Padding {
        left: style.get_prop::<PaddingLeft>(),
        top: style.get_prop::<PaddingTop>(),
        right: style.get_prop::<PaddingRight>(),
        bottom: style.get_prop::<PaddingBottom>(),
    })
}

pub(crate) fn margin_group_swatch(style: &Style) -> Option<AnyView> {
    margin_swatch(&Margin {
        left: style.get_prop::<MarginLeft>(),
        top: style.get_prop::<MarginTop>(),
        right: style.get_prop::<MarginRight>(),
        bottom: style.get_prop::<MarginBottom>(),
    })
}

pub(crate) fn transition_swatch(transition: &Transition) -> AnyView {
    let transition = transition.clone();
    let easing_clone = transition.easing.clone();

    let curve_color = RwSignal::new(palette::css::BLUE);
    let axis_color = RwSignal::new(palette::css::GRAY);

    // Visual preview of the easing curve
    let preview = Stack::new()
        .children(
            Canvas::new(move |cx, size| {
                let width = size.width;
                let height = size.height;
                let padding = 4.0;
                let graph_width = width - padding * 2.0;
                let graph_height = height - padding * 2.0;

                // Sample the easing function
                let sample_count = 50;
                let mut path = kurbo::BezPath::new();

                for i in 0..=sample_count {
                    let t = i as f64 / sample_count as f64;
                    let eased = easing_clone.eval(t);
                    let x = padding + t * graph_width;
                    let y = padding + (1.0 - eased) * graph_height;

                    if i == 0 {
                        path.move_to(Point::new(x, y));
                    } else {
                        path.line_to(Point::new(x, y));
                    }
                }

                // Draw the curve
                cx.stroke(
                    &path,
                    curve_color.get(),
                    &Stroke {
                        width: 2.0,
                        ..Default::default()
                    },
                );

                // Draw axes
                let axis_stroke = Stroke {
                    width: 1.0,
                    ..Default::default()
                };

                // X axis
                cx.stroke(
                    &kurbo::Line::new(
                        Point::new(padding, height - padding),
                        Point::new(width - padding, height - padding),
                    ),
                    axis_color.get(),
                    &axis_stroke,
                );

                // Y axis
                cx.stroke(
                    &kurbo::Line::new(
                        Point::new(padding, padding),
                        Point::new(padding, height - padding),
                    ),
                    axis_color.get(),
                    &axis_stroke,
                );
            })
            .style(|s| s.width(80.0).height(60.0)),
        )
        .style(move |s| {
            s.padding(4.0)
                .border(1.)
                .border_radius(5.0)
                .with_theme(move |s, t| s.border_color(t.border()))
        });

    let tooltip_view = move || {
        let transition = transition.clone();

        let duration_row = views((
            "Duration:".style(|s| s.font_bold().min_width(80.0).justify_end()),
            Label::new(move || format!("{:.0}ms", transition.duration.as_millis())),
        ));

        let easing_name = format!("{:?}", transition.easing);
        let easing_row = views((
            "Easing:".style(|s| s.font_bold().min_width(80.0).justify_end()),
            Label::new(move || easing_name.clone()),
        ));

        // Show velocity at key points if available
        let velocity_samples = if transition.easing.velocity(0.0).is_some() {
            let samples = vec![0.0, 0.25, 0.5, 0.75, 1.0]
                .into_iter()
                .filter_map(|t| {
                    transition
                        .easing
                        .velocity(t)
                        .map(|v| Label::new(format!("t={:.2}: {:.3}", t, v)))
                })
                .collect::<Vec<_>>();

            if !samples.is_empty() {
                Some(views((
                    "Velocity:".style(|s| s.font_bold().min_width(80.0).justify_end()),
                    Stack::vertical().children(samples).style(|s| s.gap(2.0)),
                )))
            } else {
                None
            }
        } else {
            None
        };

        let mut rows = vec![
            Stack::new().children(duration_row).into_any(),
            Stack::new().children(easing_row).into_any(),
        ];

        if let Some(velocity_row) = velocity_samples {
            rows.push(Stack::new().children(velocity_row).into_any());
        }

        Stack::vertical().children(rows).style(|s| {
            s.grid()
                .grid_template_columns([auto(), fr(1.0_f32)])
                .justify_center()
                .items_center()
                .row_gap(12)
                .column_gap(10)
                .padding(20)
        })
    };

    Tooltip::new(preview, tooltip_view)
        .style(|s| s.items_center())
        .into_any()
}
