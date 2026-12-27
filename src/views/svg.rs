use crate::style::PropExtractorExt;
use std::{cell::RefCell, rc::Rc};

use floem_reactive::Effect;
use floem_renderer::{
    Renderer,
    usvg::{self, Tree},
};
use peniko::{
    Brush, GradientKind, LinearGradientPosition,
    kurbo::{Point, Size},
};
use sha2::{Digest, Sha256};

use crate::{
    prop, prop_extractor,
    style::{Style, TextColor},
    style_class,
    view::ViewId,
    view::{LayoutNodeCx, MeasureFn, View},
};

use super::Decorators;

prop!(pub SvgColor: Option<Brush> {} = None);

prop_extractor! {
    SvgStyle {
        svg_color: SvgColor,
        text_color: TextColor,
    }
}

#[derive(Clone)]
struct SvgLayoutData {
    natural_width: f32,
    natural_height: f32,
}

impl SvgLayoutData {
    fn new() -> Self {
        Self {
            natural_width: 0.0,
            natural_height: 0.0,
        }
    }

    fn set_size(&mut self, width: f32, height: f32) {
        self.natural_width = width;
        self.natural_height = height;
    }

    fn aspect_ratio(&self) -> f32 {
        if self.natural_height == 0.0 {
            1.0
        } else {
            self.natural_width / self.natural_height
        }
    }

    fn create_taffy_layout_fn(layout_data: Rc<RefCell<Self>>) -> Box<MeasureFn> {
        Box::new(
            move |known_dimensions, available_space, _node_id, style, measure_ctx| {
                use taffy::*;

                measure_ctx.stays_in_box();

                let data = layout_data.borrow();
                let natural_width = data.natural_width;
                let natural_height = data.natural_height;
                let natural_aspect_ratio = data.aspect_ratio();
                let explicit_aspect_ratio = style
                    .aspect_ratio
                    .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
                    .unwrap_or(natural_aspect_ratio);

                if let (Some(width), Some(height)) =
                    (known_dimensions.width, known_dimensions.height)
                {
                    return Size { width, height };
                }

                if let Some(width) = known_dimensions.width {
                    let height = known_dimensions
                        .height
                        .unwrap_or(width / explicit_aspect_ratio);
                    return Size { width, height };
                }

                if let Some(height) = known_dimensions.height {
                    let width = if explicit_aspect_ratio == 0.0 {
                        0.0
                    } else {
                        height * explicit_aspect_ratio
                    };
                    return Size { width, height };
                }

                if natural_width > 0.0 && natural_height > 0.0 {
                    return Size {
                        width: natural_width,
                        height: natural_height,
                    };
                }

                match (available_space.width, available_space.height) {
                    (AvailableSpace::Definite(width), _) => Size {
                        width: if natural_width == 0.0 {
                            width
                        } else {
                            natural_width
                        },
                        height: if natural_width > 0.0 && explicit_aspect_ratio > 0.0 {
                            natural_width / explicit_aspect_ratio
                        } else {
                            0.0
                        },
                    },
                    (_, AvailableSpace::Definite(height)) => Size {
                        width: if natural_height > 0.0 && explicit_aspect_ratio > 0.0 {
                            height * explicit_aspect_ratio
                        } else {
                            0.0
                        },
                        height: if natural_height == 0.0 {
                            height
                        } else {
                            natural_height
                        },
                    },
                    _ => Size {
                        width: natural_width,
                        height: natural_height,
                    },
                }
            },
        )
    }
}

pub struct Svg {
    id: ViewId,
    svg_tree: Option<Tree>,
    svg_hash: Option<Vec<u8>>,
    svg_style: SvgStyle,
    svg_string: String,
    svg_css: Option<String>,
    css_prop: Option<Box<dyn SvgCssPropExtractor>>,
    aspect_ratio: f32,
    layout_data: Rc<RefCell<SvgLayoutData>>,
}

style_class!(pub SvgClass);

pub struct SvgStrFn {
    str_fn: Box<dyn Fn() -> String>,
}

impl<T, F> From<F> for SvgStrFn
where
    F: Fn() -> T + 'static,
    T: Into<String>,
{
    fn from(value: F) -> Self {
        SvgStrFn {
            str_fn: Box::new(move || value().into()),
        }
    }
}

impl From<String> for SvgStrFn {
    fn from(value: String) -> Self {
        SvgStrFn {
            str_fn: Box::new(move || value.clone()),
        }
    }
}

impl From<&str> for SvgStrFn {
    fn from(value: &str) -> Self {
        let value = value.to_string();
        SvgStrFn {
            str_fn: Box::new(move || value.clone()),
        }
    }
}

pub trait SvgCssPropExtractor {
    fn read_custom(&mut self, cx: &mut crate::context::StyleCx) -> bool;
    fn css_string(&self) -> String;
}

#[derive(Debug, Clone)]
pub(crate) enum SvgOrStyle {
    Svg(String),
    Style(String),
}

impl Svg {
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn update_value<S: Into<String>>(self, svg_str: impl Fn() -> S + 'static) -> Self {
        let id = self.id;
        Effect::new(move |_| {
            let new_svg_str = svg_str();
            id.update_state(SvgOrStyle::Svg(new_svg_str.into()));
        });
        self
    }

    pub fn set_css_extractor(mut self, css: impl SvgCssPropExtractor + 'static) -> Self {
        self.css_prop = Some(Box::new(css));
        self
    }
}

impl Svg {
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(svg_str_fn: impl Into<SvgStrFn> + 'static) -> Self {
        let id = ViewId::new();
        let svg_str_fn: SvgStrFn = svg_str_fn.into();
        Effect::new(move |_| {
            let new_svg_str = (svg_str_fn.str_fn)();
            id.update_state(SvgOrStyle::Svg(new_svg_str));
        });
        Self::empty(id)
    }

    /// An svg that shows nothing until `id` is sent an [`SvgOrStyle::Svg`].
    pub(crate) fn empty(id: ViewId) -> Self {
        let layout_data = Rc::new(RefCell::new(SvgLayoutData::new()));
        let mut svg = Svg {
            id,
            svg_tree: None,
            svg_hash: None,
            svg_style: Default::default(),
            svg_string: Default::default(),
            css_prop: None,
            svg_css: None,
            aspect_ratio: 1.,
            layout_data,
        };
        svg.set_taffy_layout();
        svg.class(SvgClass)
    }
}

/// Use [`Svg::new`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Svg::new(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn svg(svg_str_fn: impl Into<SvgStrFn> + 'static) -> Svg {
    Svg::new(svg_str_fn)
}

impl Svg {
    fn set_taffy_layout(&mut self) {
        let taffy_node = self.id.taffy_node();
        let taffy = self.id.taffy();
        let layout_fn = SvgLayoutData::create_taffy_layout_fn(self.layout_data.clone());
        let _ = taffy.borrow_mut().set_node_context(
            taffy_node,
            Some(LayoutNodeCx::Custom {
                measure: layout_fn,
                finalize: None,
                baseline: None,
            }),
        );
    }
}

impl View for Svg {
    fn id(&self) -> ViewId {
        self.id
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Image);
    }

    fn view_style(&self) -> Option<crate::style::Style> {
        if !self.aspect_ratio.is_nan() {
            Some(Style::new().aspect_ratio(self.aspect_ratio))
        } else {
            None
        }
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        // Only the svg's own style tints it. The inherited context resolves its theme expressions,
        // with `color` unset so an ancestor's text colour cannot fill in for the svg's own.
        let context = cx.indirect_style().clone().unset_color();
        let style = cx.direct_style().clone().with_inherited_context(&context);
        self.svg_style.read_style(cx, &style);
        if let Some(tree) = &self.svg_tree {
            let size = tree.size();
            let aspect_ratio = size.width() / size.height();
            if self.aspect_ratio != aspect_ratio {
                self.aspect_ratio = aspect_ratio;
                // self.id.request_style();
            }
        }
        if let Some(prop_reader) = &mut self.css_prop
            && prop_reader.read_custom(cx)
        {
            self.id
                .update_state(SvgOrStyle::Style(prop_reader.css_string()));
        }
    }

    fn update(&mut self, _cx: &mut crate::context::UpdateCx, state: Box<dyn std::any::Any>) {
        if let Ok(state) = state.downcast::<SvgOrStyle>() {
            let (text, style) = match *state {
                SvgOrStyle::Svg(text) => (text, self.svg_css.clone()),
                SvgOrStyle::Style(css) => (self.svg_string.clone(), Some(css)),
            };

            if text == self.svg_string && style == self.svg_css {
                return;
            }

            self.svg_string = text.clone();
            self.svg_css = style.clone();

            let svg_tree = Tree::from_str(
                text.as_str(),
                &usvg::Options {
                    style_sheet: style,
                    ..Default::default()
                },
            )
            .ok();
            {
                let mut layout_data = self.layout_data.borrow_mut();
                if let Some(tree) = svg_tree.as_ref() {
                    let size = tree.size();
                    layout_data.set_size(size.width(), size.height());
                } else {
                    layout_data.set_size(0.0, 0.0);
                }
            }
            self.aspect_ratio = svg_tree.as_ref().map_or(f32::NAN, |tree| {
                let size = tree.size();
                let width = size.width();
                let height = size.height();
                if height == 0.0 {
                    f32::NAN
                } else {
                    width / height
                }
            });
            self.svg_tree = svg_tree;

            let mut hasher = Sha256::new();
            hasher.update(text);
            let hash = hasher.finalize().to_vec();
            self.svg_hash = Some(hash);

            self.id.request_layout();
            self.id.request_paint();
        }
    }

    fn paint(&mut self, cx: &mut crate::context::PaintCx) {
        if let Some(tree) = self.svg_tree.as_ref() {
            let hash = self.svg_hash.as_ref().unwrap();
            let layout = self.id.layout().unwrap_or_default();
            let rect = Size::new(layout.size.width as f64, layout.size.height as f64).to_rect();
            let color = if let Some(brush) = self.svg_style.svg_color() {
                Some(brush)
            } else {
                self.svg_style.text_color().map(Brush::Solid)
            };
            cx.draw_svg(crate::RendererSvg { tree, hash }, rect, color.as_ref());
        }
    }
}

pub fn brush_to_css_string(brush: &Brush) -> String {
    match brush {
        Brush::Solid(color) => {
            let r = (color.components[0] * 255.0).round() as u8;
            let g = (color.components[1] * 255.0).round() as u8;
            let b = (color.components[2] * 255.0).round() as u8;
            let a = color.components[3];

            if a < 1.0 {
                format!("rgba({r}, {g}, {b}, {a})")
            } else {
                format!("#{r:02x}{g:02x}{b:02x}")
            }
        }
        Brush::Gradient(gradient) => {
            match &gradient.kind {
                GradientKind::Linear(LinearGradientPosition { start, end }) => {
                    let angle_degrees = calculate_angle(start, end);

                    let mut css = format!("linear-gradient({angle_degrees}deg, ");

                    for (i, stop) in gradient.stops.iter().enumerate() {
                        let color = &stop.color;
                        let r = (color.components[0] * 255.0).round() as u8;
                        let g = (color.components[1] * 255.0).round() as u8;
                        let b = (color.components[2] * 255.0).round() as u8;
                        let a = color.components[3];

                        let color_str = if a < 1.0 {
                            format!("rgba({r}, {g}, {b}, {a})")
                        } else {
                            format!("#{r:02x}{g:02x}{b:02x}")
                        };

                        css.push_str(&format!("{} {}%", color_str, (stop.offset * 100.0).round()));

                        if i < gradient.stops.len() - 1 {
                            css.push_str(", ");
                        }
                    }

                    css.push(')');
                    css
                }

                _ => "currentColor".to_string(), // Fallback for unsupported gradient types
            }
        }
        Brush::Image(_) => "currentColor".to_string(),
    }
}

fn calculate_angle(start: &Point, end: &Point) -> f64 {
    let angle_rad = (end.y - start.y).atan2(end.x - start.x);

    // CSS angles are measured clockwise from the positive y-axis
    let mut angle_deg = 90.0 - angle_rad.to_degrees();

    // Normalize to 0-360 range
    if angle_deg < 0.0 {
        angle_deg += 360.0;
    }

    angle_deg
}

#[cfg(test)]
mod tests {
    use crate::view::ParentView;
    use crate::views::Stack;
    use peniko::{Brush, Color};

    use super::{Svg, SvgColor};
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::paint::{PaintEntry, PaintRecord};
    use crate::style::theme::{DesignSystem, StyleThemeExt};
    use crate::view::View;
    use crate::views::Decorators;

    /// Each svg draw in `record`, with its view and the brush it is tinted with.
    fn svg_draws(record: &PaintRecord) -> Vec<(Option<crate::ViewId>, Option<Brush>)> {
        record
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                PaintEntry::Svg { view, brush, .. } => Some((*view, brush.clone())),
                _ => None,
            })
            .collect()
    }

    crate::style_class!(TestIcon);

    const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#c00"/></svg>"##;
    const PARENT: Color = Color::from_rgb8(0x11, 0x22, 0x33);
    const OWN: Color = Color::from_rgb8(0x44, 0x55, 0x66);
    const SVG_COLOR: Color = Color::from_rgb8(0x77, 0x88, 0x99);

    /// The brush the svg built by `icon` is painted with, inside a parent styled by `parent`.
    fn painted_tint(
        icon: impl FnOnce() -> super::Svg,
        parent: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> Option<Brush> {
        let root = TestRoot::new();
        let icon = icon().style(|s| s.size(10.0, 10.0));
        let id = icon.id();
        let view = Stack::new()
            .children(icon)
            .style(move |s| parent(s.size(20.0, 20.0)));
        let mut harness = HeadlessHarness::new_with_size(root, view, 20.0, 20.0);
        let tints: Vec<_> = svg_draws(&harness.paint_record())
            .into_iter()
            .filter(|(view, _)| *view == Some(id))
            .collect();
        assert_eq!(tints.len(), 1, "the svg is painted once");
        tints[0].1.clone()
    }

    #[test]
    fn an_svg_without_a_colour_of_its_own_keeps_its_fills_inside_a_coloured_parent() {
        let tint = painted_tint(|| Svg::new(ICON), |s| s.color(PARENT));
        assert_eq!(tint, None);
    }

    #[test]
    fn an_svg_is_tinted_with_the_colour_set_on_it() {
        let tint = painted_tint(
            || Svg::new(ICON).style(|s| s.color(OWN)),
            |s| s.color(PARENT),
        );
        assert_eq!(tint, Some(Brush::Solid(OWN)));
    }

    #[test]
    fn an_svg_is_tinted_with_the_colour_its_class_rule_sets() {
        let tint = painted_tint(
            || Svg::new(ICON).class(TestIcon),
            |s| s.color(PARENT).class(TestIcon, |s| s.color(OWN)),
        );
        assert_eq!(tint, Some(Brush::Solid(OWN)));
    }

    #[test]
    fn svg_color_wins_over_color() {
        let tint = painted_tint(
            || Svg::new(ICON).style(|s| s.color(OWN).set(SvgColor, Some(Brush::Solid(SVG_COLOR)))),
            |s| s,
        );
        assert_eq!(tint, Some(Brush::Solid(SVG_COLOR)));
    }

    /// The brush a checked checkbox's tick is painted with, under the dark theme inside a parent
    /// with another colour.
    fn dark_checkbox_tick(disabled: bool) -> Option<Brush> {
        let root = TestRoot::new();
        let checkbox =
            crate::views::Checkbox::new(|| true).style(move |s| s.set_disabled(disabled));
        let view = Stack::new()
            .children(checkbox)
            .style(|s| s.size(40.0, 40.0).theme(DesignSystem::dark()).color(PARENT));
        let mut harness = HeadlessHarness::new_with_size(root, view, 40.0, 40.0);
        let draws = svg_draws(&harness.paint_record());
        assert_eq!(draws.len(), 1, "the tick is the only svg painted");
        draws[0].1.clone()
    }

    #[test]
    fn a_checkbox_tick_takes_the_theme_text_colour() {
        let dark = DesignSystem::dark();
        assert_eq!(
            dark_checkbox_tick(false),
            Some(Brush::Solid(dark.text())),
            "enabled"
        );
        assert_eq!(
            dark_checkbox_tick(true),
            Some(Brush::Solid(dark.text_muted())),
            "disabled"
        );
    }

    #[test]
    fn a_theme_expression_on_the_svg_resolves_against_the_active_theme() {
        let tint = painted_tint(
            || Svg::new(ICON).style(|s| s.with_theme(|s, t| s.color(t.primary()))),
            |s| s.theme(DesignSystem::dark()),
        );
        assert_eq!(tint, Some(Brush::Solid(DesignSystem::dark().primary())));
    }
}
