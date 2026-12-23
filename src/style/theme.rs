use std::time::Duration;

use super::unit::{DurationUnitExt, UnitExt};
use super::*;
use crate::style::Selectable;
use crate::views::resizable::{ResizableClass, ResizableHandleClass};
use crate::{
    prop, style_class, style_debug_group,
    views::{
        ButtonClass, CheckboxClass, LabelClass, LabelCustomExprStyle, LabelCustomStyle,
        LabeledCheckboxClass, LabeledRadioButtonClass, ListClass, ListItemClass,
        PlaceholderTextClass, RadioButtonClass, RadioButtonDotClass, SvgClass, TabSelectorClass,
        TextInputClass, ToggleButtonCircleRad, ToggleButtonClass, ToggleButtonInset, TooltipClass,
        dropdown,
        resizable::{ResizableCustomExprStyle, ResizableCustomStyle},
        scroll,
        slider::{SliderClass, SliderCustomExprStyle, SliderCustomStyle},
    },
};
use peniko::{Brush, Color, color::palette::css};
use smallvec::smallvec;

style_class!(pub HoverTargetClass);

style_debug_group!(
    pub BorderDebugGroup,
    inherited = inherited,
    members = [BorderLeft, BorderTop, BorderRight, BorderBottom]
);
style_debug_group!(
    pub BorderColorDebugGroup,
    inherited = inherited,
    members = [BorderLeftColor, BorderTopColor, BorderRightColor, BorderBottomColor]
);
style_debug_group!(
    pub BorderRadiusDebugGroup,
    inherited = inherited,
    members = [BorderTopLeftRadius, BorderTopRightRadius, BorderBottomLeftRadius, BorderBottomRightRadius]
);
style_debug_group!(
    pub PaddingDebugGroup,
    inherited = inherited,
    members = [PaddingLeft, PaddingTop, PaddingRight, PaddingBottom]
);
style_debug_group!(
    pub MarginDebugGroup,
    inherited = inherited,
    members = [MarginLeft, MarginTop, MarginRight, MarginBottom]
);

#[derive(Debug, Clone, PartialEq)]
pub struct DesignSystem {
    pub bg_base: Color,
    pub text_base: Color,
    pub text_lightness: f32,
    pub primary_base: Color,
    pub success_base: Color,
    pub warning_base: Color,
    pub danger_base: Color,
    pub is_dark: bool,
    pub padding: f32,
    pub border_radius: f32,
    pub font_size: f64,
}
// const BORDER_RADIUS: f32 = 5.0;
// const FONT_SIZE: f32 = 12.0;

impl DesignSystem {
    /// Create a light mode design system.
    pub fn light() -> Self {
        Self {
            bg_base: Color::from_rgb8(248, 248, 248),
            text_base: Color::from_rgb8(0, 0, 0),
            text_lightness: 0.05,
            primary_base: Color::from_rgb8(0x18, 0x96, 0xC2),
            success_base: Color::from_rgb8(0x2D, 0x9D, 0x67),
            warning_base: Color::from_rgb8(0xE5, 0xA2, 0x23),
            danger_base: Color::from_rgb8(0xD7, 0x37, 0x45),
            padding: 5.,
            border_radius: 5.,
            font_size: 14.,
            is_dark: false,
        }
    }

    /// Create a dark mode design system.
    pub fn dark() -> Self {
        Self {
            bg_base: Color::from_rgb8(0x24, 0x24, 0x24),
            text_base: Color::from_rgb8(255, 255, 255),
            text_lightness: 0.95,
            primary_base: Color::from_rgb8(0x3A, 0xAA, 0xD8),
            success_base: Color::from_rgb8(0x4A, 0xBE, 0x8A),
            warning_base: Color::from_rgb8(0xF5, 0xB8, 0x4E),
            danger_base: Color::from_rgb8(0xF0, 0x56, 0x54),
            padding: 5.,
            border_radius: 5.,
            font_size: 14.,
            is_dark: true,
        }
    }

    // Background levels

    pub fn bg_base(&self) -> Color {
        self.bg_base
    }

    pub fn bg_elevated(&self) -> Color {
        let adjustment = 0.05;
        self.bg_base.map_lightness(|l| l + adjustment)
    }

    pub fn bg_overlay(&self) -> Color {
        let adjustment = 0.10;
        self.bg_base.map_lightness(|l| l + adjustment)
    }

    pub fn bg_disabled(&self) -> Color {
        let adjustment = if self.is_dark { -0.05 } else { -0.1 };
        self.bg_base.map_lightness(|l| l + adjustment)
    }

    // Border

    pub fn border(&self) -> Color {
        let adjustment = if self.is_dark { 0.25 } else { -0.25 };
        self.bg_base.map_lightness(|l| l + adjustment)
    }

    pub fn border_muted(&self) -> Color {
        let adjustment = if self.is_dark { 0.15 } else { -0.15 };
        self.border()
            .map_lightness(|l| l + adjustment)
            .with_alpha(0.8)
    }

    // Text

    pub fn text(&self) -> Color {
        self.text_base.map_lightness(|_| self.text_lightness)
    }

    pub fn text_muted(&self) -> Color {
        let adjustment = if self.is_dark { -0.25 } else { 0.25 };
        self.text_base
            .map_lightness(|l| l + adjustment)
            .with_alpha(0.5)
    }

    // Primary

    pub fn primary(&self) -> Color {
        self.primary_base
    }

    pub fn primary_muted(&self) -> Color {
        self.primary_base.map_lightness(|l| l - 0.05)
    }

    // Semantic colors

    pub fn success(&self) -> Color {
        self.success_base
    }

    pub fn warning(&self) -> Color {
        self.warning_base
    }

    pub fn danger(&self) -> Color {
        self.danger_base
    }

    pub fn info(&self) -> Color {
        self.primary_base
    }

    pub fn padding(&self) -> f32 {
        self.padding
    }

    pub fn border_radius(&self) -> f32 {
        self.border_radius
    }

    pub fn font_size(&self) -> f64 {
        self.font_size
    }
}

impl StylePropValue for DesignSystem {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        use peniko::color::HueDirection;
        let t = value as f32;
        let inv_t = 1.0 - t;
        let t64 = value;
        let inv_t64 = 1.0 - t64;

        Some(DesignSystem {
            bg_base: self.bg_base.lerp(other.bg_base, t, HueDirection::default()),
            text_base: self
                .text_base
                .lerp(other.text_base, t, HueDirection::default()),
            text_lightness: self.text_lightness * inv_t + other.text_lightness * t,
            primary_base: self
                .primary_base
                .lerp(other.primary_base, t, HueDirection::default()),
            success_base: self
                .success_base
                .lerp(other.success_base, t, HueDirection::default()),
            warning_base: self
                .warning_base
                .lerp(other.warning_base, t, HueDirection::default()),
            danger_base: self
                .danger_base
                .lerp(other.danger_base, t, HueDirection::default()),
            is_dark: if t < 0.5 { self.is_dark } else { other.is_dark },
            padding: self.padding * inv_t + other.padding * t,
            border_radius: self.border_radius * inv_t + other.border_radius * t,
            font_size: self.font_size * inv_t64 + other.font_size * t64,
        })
    }
}

prop!(
    pub Theme: DesignSystem { inherited } = DesignSystem::light()
);

#[derive(Clone, Copy)]
pub struct ThemeExpr(pub(crate) ContextRef<Theme>);

impl ThemeExpr {
    pub fn def<T>(self, f: impl Fn(DesignSystem) -> T + 'static) -> ContextValue<T>
    where
        T: 'static,
    {
        self.0.def(f)
    }

    pub fn bg_base(self) -> ContextValue<Color> {
        self.def(|t| t.bg_base())
    }
    pub fn bg_elevated(self) -> ContextValue<Color> {
        self.def(|t| t.bg_elevated())
    }
    pub fn bg_overlay(self) -> ContextValue<Color> {
        self.def(|t| t.bg_overlay())
    }
    pub fn bg_disabled(self) -> ContextValue<Color> {
        self.def(|t| t.bg_disabled())
    }
    pub fn border(self) -> ContextValue<Color> {
        self.def(|t| t.border())
    }
    pub fn border_muted(self) -> ContextValue<Color> {
        self.def(|t| t.border_muted())
    }
    pub fn text(self) -> ContextValue<Color> {
        self.def(|t| t.text())
    }
    pub fn text_muted(self) -> ContextValue<Color> {
        self.def(|t| t.text_muted())
    }
    pub fn primary(self) -> ContextValue<Color> {
        self.def(|t| t.primary())
    }
    pub fn primary_muted(self) -> ContextValue<Color> {
        self.def(|t| t.primary_muted())
    }
    pub fn success(self) -> ContextValue<Color> {
        self.def(|t| t.success())
    }
    pub fn warning(self) -> ContextValue<Color> {
        self.def(|t| t.warning())
    }
    pub fn danger(self) -> ContextValue<Color> {
        self.def(|t| t.danger())
    }
    pub fn info(self) -> ContextValue<Color> {
        self.def(|t| t.info())
    }
    pub fn padding(self) -> ContextValue<Length> {
        self.def(|t| t.padding().into())
    }
    pub fn border_radius(self) -> ContextValue<Length> {
        self.def(|t| t.border_radius().into())
    }
    pub fn font_size(self) -> ContextValue<f64> {
        self.def(|t| t.font_size())
    }
    pub fn is_dark(self) -> ContextValue<bool> {
        self.def(|t| t.is_dark)
    }
    pub fn warning_base(self) -> ContextValue<Color> {
        self.def(|t| t.warning_base)
    }
}

pub trait StyleThemeExt {
    fn theme(self, theme: DesignSystem) -> Self;
    fn with_theme(self, f: impl Fn(ExprStyle, ThemeExpr) -> ExprStyle + 'static) -> Self
    where
        Self: std::marker::Sized;
}

impl StyleThemeExt for Style {
    fn theme(self, theme: DesignSystem) -> Self {
        self.set(Theme, theme)
    }
    fn with_theme(self, f: impl Fn(ExprStyle, ThemeExpr) -> ExprStyle + 'static) -> Self {
        self.with::<Theme>(|s, t| f(s, ThemeExpr(t)))
    }
}

impl StyleThemeExt for ExprStyle {
    fn theme(self, theme: DesignSystem) -> Self {
        self.set(Theme, theme)
    }
    fn with_theme(self, f: impl Fn(ExprStyle, ThemeExpr) -> ExprStyle + 'static) -> Self {
        self.with::<Theme>(|s, t| f(s, ThemeExpr(t)))
    }
}

// pub fn hover_style() -> Style {
//     Style::new().hover(|s| s.with::<Theme>(|s, t| s.translate_x(t.def(|t| t.padding))))
// }
pub fn hover_style() -> Style {
    Style::new().hover(|s| s.with_theme(|s, t| s.background(t.def(|t| t.bg_elevated()))))
}

pub fn focus_style() -> Style {
    focus_ring().keyboard_navigable()
}

fn focus_ring() -> Style {
    let focus_visible_applied_style = Style::new().outline(3.0);

    Style::new()
        .with::<Theme>(|s, t| s.outline_color(t.def(|t| t.primary().with_alpha(0.5))))
        .focus_visible(|_| focus_visible_applied_style.clone())
}

pub fn border_style(with_radius: bool) -> Style {
    Style::new()
        .with_theme(move |s, t| {
            s.border_color(t.border())
                .disabled(|s| s.border_color(t.border()))
                .padding(t.padding())
                .apply_if(with_radius, |s| s.border_radius(t.border_radius()))
        })
        .border(1.0)
}

pub fn item_selected_style() -> Style {
    Style::new().selected(|s| {
        s.with_theme(|s, t| {
            s.background(t.primary())
                .color(t.bg_base())
                .hover(|s| s.background(t.primary_muted()))
        })
        .transition_background(Transition::linear(100.millis()))
    })
}

pub fn overlay_style() -> Style {
    Style::new()
        .with_theme(|s, t| {
            let shadow_color = Color::from_rgb8(0, 0, 0);
            s.border_color(t.border())
                .border_radius(t.border_radius())
                .padding(t.padding())
                .color(t.text())
                .background(t.bg_overlay())
                .set_context(
                    BoxShadowProp,
                    t.def(move |theme| {
                        let base_opacity = if theme.is_dark { 0.7 } else { 0.18 };
                        smallvec![
                            BoxShadow::new()
                                .color(shadow_color.with_alpha(base_opacity * 1.2))
                                .v_offset(1.)
                                .blur_radius(2.)
                                .spread(0.),
                            BoxShadow::new()
                                .color(shadow_color.with_alpha(base_opacity * 0.8))
                                .v_offset(4.)
                                .blur_radius(8.)
                                .spread(-1.),
                            BoxShadow::new()
                                .color(shadow_color.with_alpha(base_opacity * 0.5))
                                .v_offset(12.)
                                .blur_radius(24.)
                                .spread(-4.),
                        ]
                    }),
                )
        })
        .dark_mode(|s| s.border(1).border_top(2.))
}

fn design_system(os_theme: winit::window::Theme) -> DesignSystem {
    match os_theme {
        winit::window::Theme::Light => DesignSystem::light(),
        winit::window::Theme::Dark => DesignSystem::dark(),
    }
}

/// The style a window's views start from. A window that does not apply the default theme gets its
/// behaviour without its look.
pub(crate) fn window_theme(os_theme: winit::window::Theme, apply_default_theme: bool) -> Style {
    let system = design_system(os_theme);
    let behaviour = default_behaviour().theme(system.clone());
    if apply_default_theme {
        behaviour.apply(default_look(system))
    } else {
        behaviour
    }
}

/// What the default theme decides that is not a look: which views take focus and are tab stops,
/// which text can be selected, and the groups the inspector folds a view's rows by. Windows that
/// do not apply the default theme get this too.
fn default_behaviour() -> Style {
    let tab_stop = |s: Style| s.keyboard_navigable();
    Style::new()
        .debug_group(BorderDebugGroup)
        .debug_group(BorderColorDebugGroup)
        .debug_group(BorderRadiusDebugGroup)
        .debug_group(PaddingDebugGroup)
        .debug_group(MarginDebugGroup)
        .class(LabelClass, |s| s.focusable())
        .class(ButtonClass, |s| s.keyboard_navigable().selectable(false))
        .class(CheckboxClass, tab_stop)
        .class(LabeledCheckboxClass, |s| {
            s.keyboard_navigable()
                .selectable(false)
                .class(CheckboxClass, |s| s.focus_none())
        })
        .class(RadioButtonClass, tab_stop)
        .class(LabeledRadioButtonClass, |s| {
            s.selectable(false)
                .class(RadioButtonClass, |s| s.focus_none())
        })
        .class(ToggleButtonClass, tab_stop)
        .class(SliderClass, tab_stop)
        .class(ListClass, tab_stop)
        .class(TextInputClass, tab_stop)
        .class(TabSelectorClass, |s| {
            s.keyboard_navigable()
                .selectable(false)
                .custom_style_class(|s: LabelCustomStyle| s.selectable(false))
        })
        .class(dropdown::DropdownClass, |s| {
            s.keyboard_navigable().selectable(false)
        })
}

/// How the default theme looks. Focus and text selection belong in [`default_behaviour`].
fn default_look(system: DesignSystem) -> Style {
    let button_style = Style::new()
        .with_theme(|s, t| {
            s.background(t.bg_elevated())
                .padding(t.padding())
                .disabled(|s| {
                    s.background(t.bg_disabled())
                        .color(t.text_muted())
                        .unset_cursor()
                })
                .hover(|s| s.background(t.bg_overlay()))
                .active(move |s| {
                    s.background(t.def(|theme| {
                        let adjustment = if theme.is_dark { 0.1 } else { -0.2 };
                        Brush::Solid(theme.bg_overlay().map_lightness(|l| l + adjustment))
                    }))
                })
        })
        .transition(Background, Transition::linear(100.millis()))
        .justify_center()
        .items_center()
        .cursor(CursorStyle::Pointer)
        .apply(focus_ring())
        .apply(border_style(true));

    let checkbox_style = Style::new()
        .size(20, 20)
        .with_theme(|s, t| {
            s.background(t.bg_base())
                .color(t.text())
                .active(|s| s.background(t.bg_elevated()))
                .disabled(|s| {
                    s.background(t.def(|t| t.bg_elevated().with_alpha(0.3)))
                        .color(t.text_muted())
                        .unset_cursor()
                })
        })
        .transition(Background, Transition::linear(100.millis()))
        .focus(|s| s.with_theme(|s, t| s.hover(|s| s.background(t.bg_overlay()))))
        .cursor(CursorStyle::Pointer)
        .apply(border_style(true))
        .apply(hover_style())
        .apply(focus_ring());

    let labeled_checkbox_style = Style::new()
        .with_theme(|s, t| {
            s.hover(|s| s.background(t.def(|t| t.primary_muted().with_alpha(0.7))))
                .col_gap(t.padding())
                .padding(t.padding())
                .border_radius(t.border_radius())
                .active(|s| {
                    s.class(CheckboxClass, |s| s.background(t.primary()))
                        .background(t.primary())
                })
                .disabled(|s| {
                    s.unset_cursor()
                        .color(t.text_muted())
                        .class(CheckboxClass, |s| {
                            s.background(t.bg_disabled())
                                .color(t.text_muted())
                                .hover(|s| s.background(t.def(|t| t.bg_elevated().with_alpha(0.3))))
                        })
                })
        })
        .cursor(CursorStyle::Pointer)
        .transition(Background, Transition::linear(100.millis()))
        .focus(|s| {
            s.class(CheckboxClass, |s| {
                s.with_theme(|s, t| s.border_color(t.primary()))
            })
            .with_theme(|s, t| s.hover(|s| s.background(t.bg_overlay())))
        })
        .apply(hover_style())
        .apply(focus_ring());

    let radio_button_style = Style::new()
        .size(20, 20)
        .items_center()
        .justify_center()
        .with_theme(|s, t| {
            s.background(t.bg_base())
                .active(|s| s.background(t.bg_base()))
                .hover(|s| s.background(t.bg_elevated()))
                .disabled(|s| {
                    s.background(t.bg_disabled())
                        .color(t.text_muted())
                        .unset_cursor()
                })
        })
        .cursor(CursorStyle::Pointer)
        .transition(Background, Transition::linear(100.millis()))
        .focus(|s| s.with_theme(|s, t| s.hover(|s| s.background(t.bg_overlay()))))
        .border_radius(100.pct())
        .flex_shrink(0.0_f32)
        .apply(border_style(false))
        .apply(focus_ring());

    let radio_button_dot_style = Style::new()
        .size(8, 8)
        .border_radius(100.0)
        .with_theme(|s, t| {
            s.background(t.text()).disabled(|s| {
                s.background(t.text_muted())
                    .hover(|s| s.background(t.text_muted()))
            })
        });

    let labeled_radio_button_style = Style::new()
        .with_theme(move |s, t| {
            s.col_gap(t.padding())
                .padding(t.padding())
                .border_radius(t.border_radius())
                .hover(|s| s.background(t.def(|t| t.primary_muted().with_alpha(0.7))))
                .active(|s| s.class(RadioButtonClass, |s| s.background(t.bg_elevated())))
                .selected(|s| s.disabled(|s| s.color(t.bg_elevated())))
                .disabled(|s| s.color(t.text_muted()).unset_cursor())
        })
        .cursor(CursorStyle::Pointer)
        .transition(Background, Transition::linear(100.millis()))
        .focus(|s| {
            s.with_theme(|s, t| s.hover(|s| s.background(t.def(|t| t.primary().with_alpha(0.7)))))
        });

    let toggle_button_style = Style::new()
        .height(1.75.em())
        .with_theme(|s, t| {
            s.background(t.bg_elevated())
                .padding(t.padding())
                .set_context_opt(Foreground, t.def(|t| Some(Brush::Solid(t.text_muted()))))
                .active(|s| {
                    s.background(t.primary())
                        .color(t.bg_base())
                        .set_context_opt(Foreground, t.def(|t| Some(Brush::Solid(t.bg_base()))))
                })
                .hover(|s| s.background(t.bg_overlay()))
        })
        .aspect_ratio(2.0_f32)
        // .focus(|s| s.with_theme(|s, t| s.hover(|s| s.background(t.bg_overlay()))))
        .border_radius(50.pct())
        .set(ToggleButtonCircleRad, 75.pct())
        .set(ToggleButtonInset, 10.pct())
        .apply(border_style(false))
        .apply(focus_ring());

    let input_style = Style::new()
        .with_theme(|s, t| {
            s.background(t.bg_base())
                .padding(t.padding())
                .set_context(
                    SelectionColor,
                    t.def(|t| Brush::Solid(t.primary_muted().with_alpha(0.5))),
                )
                .cursor_color(t.primary_muted())
                .hover(|s| s.background(t.bg_elevated()))
                .disabled(|s| {
                    s.background(t.bg_disabled())
                        .color(t.text_muted())
                        .unset_cursor()
                })
        })
        .focus(|s| s.with_theme(|s, t| s.hover(|s| s.background(t.bg_overlay()))))
        .apply(border_style(true))
        .apply(focus_ring())
        .cursor(CursorStyle::Text);

    let tab_selector_style = Style::new()
        .with_theme(|s, t| {
            s.background(t.bg_base())
                .padding(t.padding())
                .color(t.text_muted())
                .border_bottom(2.)
                .disabled(|s| s.background(t.bg_disabled()).color(t.text_muted()))
                .selected(|s| {
                    s.background(t.bg_elevated())
                        .color(t.text())
                        .border_color(t.primary())
                })
                .hover(|s| s.background(t.bg_elevated()).color(t.text()))
        })
        .border_color(Color::TRANSPARENT)
        .transition(Background, Transition::linear(100.millis()))
        .transition(Foreground, Transition::linear(100.millis()))
        .justify_center()
        .items_center()
        .text_clip()
        .apply(focus_ring())
        .apply(hover_style());

    // let item_unfocused_style = Style::new().with_theme(|s, t| {
    //     s.hover(|s| s.background(t.bg_elevated())).selected(|s| {
    //         s.background(t.bg_elevated())
    //             .hover(|s| s.background(t.bg_overlay()))
    //     })
    // });

    Style::new()
        .color(system.text())
        .font_size(system.font_size())
        .background(system.bg_base())
        .line_height(1.2)
        .class(LabelClass, |s| {
            s.with_theme(|s, t| {
                s.custom(|s: LabelCustomExprStyle| {
                    s.selection_color(t.def(|t| Brush::Solid(t.primary_muted().with_alpha(0.5))))
                })
            })
            .with::<Selectable>(|s, selectable| {
                s.set_context_opt(
                    Cursor,
                    selectable.def(|selectable| {
                        if selectable {
                            Some(CursorStyle::Text)
                        } else {
                            None
                        }
                    }),
                )
            })
        })
        .class(ListClass, |s| {
            s.apply(focus_ring()).class(ListItemClass, |s| {
                s.with_theme(|s, t| {
                    s.hover(|s| s.background(t.bg_elevated())).selected(|s| {
                        s.background(t.primary())
                            .color(t.bg_base())
                            .hover(|s| s.background(t.primary_muted()))
                            .transition_background(Transition::linear(100.millis()))
                    })
                })
                .with_theme(|s, t| s.border_radius(t.border_radius()).padding_left(t.padding()))
                .items_center()
            })
        })
        .class(CheckboxClass, |_| checkbox_style)
        .class(LabeledCheckboxClass, |_| labeled_checkbox_style)
        .class(RadioButtonClass, |_| radio_button_style)
        .class(RadioButtonDotClass, |_| radio_button_dot_style)
        .class(LabeledRadioButtonClass, |_| labeled_radio_button_style)
        .class(TextInputClass, |_| input_style)
        .class(ButtonClass, |_| button_style)
        .class(TabSelectorClass, |_| tab_selector_style)
        .custom_style_class(|s: scroll::ScrollCustomStyle| {
            s.handle_border_radius(4.0)
                .handle_rounded(false)
                .apply_if(cfg!(target_os = "macos"), |s| s.handle_rounded(true))
        })
        .class(scroll::Handle, |s| {
            s.with_theme(|s, t| {
                s.background(t.border())
                    .active(|s| s.background(t.text_muted()))
                    .hover(|s| s.background(t.text_muted()))
            })
            .transition_background(Transition::ease_in_out(Duration::from_millis(300)))
        })
        .class(scroll::Track, |s| {
            s.with_theme(|s, t| s.hover(|s| s.background(t.def(|t| t.border().with_alpha(0.3)))))
                .background(css::TRANSPARENT)
                .transition_background(Transition::ease_in_out(Duration::from_millis(300)))
        })
        .class(ToggleButtonClass, |_| toggle_button_style)
        .class(SliderClass, |s| {
            s.apply(focus_ring())
                .custom(|cs: SliderCustomStyle| {
                    cs.bar_radius(100.pct())
                        .accent_bar_radius(100.pct())
                        .handle_radius(100.pct())
                        .edge_align(true)
                })
                .with_theme(|s, t| {
                    s.custom(|cs: SliderCustomExprStyle| {
                        cs.bar_color(t.def(|t| Some(Brush::Solid(t.border()))))
                            .accent_bar_color(t.def(|t| Brush::Solid(t.primary())))
                            .handle_color(t.def(|t| Some(Brush::Solid(t.text()))))
                    })
                })
        })
        .class(PlaceholderTextClass, |s| {
            s.with_theme(|s, t| {
                s.color(t.text_muted()).disabled(|s| {
                    s.color(t.def(|t| t.text_muted().with_alpha(0.5)))
                        .set(Background, Some(Brush::Solid(css::BLACK)))
                })
            })
        })
        .class(TooltipClass, |s| s.apply(overlay_style()))
        .class(dropdown::DropdownClass, move |s| {
            s.padding(3)
                .apply(focus_ring())
                .apply(border_style(true))
                .class(dropdown::DropdownPreviewClass, |s| {
                    s.gap(0.75.em()).class(SvgClass, |s| {
                        s.with_theme(|s, t| {
                            s.hover(|s| s.background(t.bg_elevated()))
                                .border_radius(t.border_radius())
                                .color(t.text())
                        })
                        .padding(5.)
                        .size(1.em(), 1.em())
                    })
                })
                .class(scroll::ScrollClass, move |s| {
                    s.width_full()
                        .margin_top(3)
                        .padding_vert(3)
                        .apply(overlay_style())
                        .items_center()
                        .class(ListItemClass, move |s| {
                            s.padding(6).with_theme(|s, t| {
                                s.hover(|s| {
                                    s.background(t.bg_elevated())
                                        .selected(|s| s.background(t.primary_muted()))
                                })
                            })
                        })
                })
        })
        .class(ResizableClass, |s| s.padding_right(3))
        .class(ResizableHandleClass, |s| {
            s.custom(|cs: ResizableCustomStyle| cs.handle_thickness(3.))
                .with_theme(|s, t| {
                    s.custom(|cs: ResizableCustomExprStyle| {
                        cs.handle_color(t.def(|t| Brush::Solid(t.primary_muted().with_alpha(0.5))))
                            .hover(|s| s.handle_color(t.def(|t| Brush::Solid(t.primary()))))
                    })
                })
        })
        .class(HoverTargetClass, |s| {
            s.with_theme(|s, t| {
                s.padding(t.padding())
                    .border_radius(t.border_radius())
                    .background(t.bg_elevated())
                    .outline(3)
                    .file_hover(|s| s.background(t.bg_overlay()).outline_color(t.primary()))
            })
            .cursor(CursorStyle::Pointer)
            .transition(Background, Transition::linear(100.millis()))
        })
}

#[cfg(test)]
mod tests {
    use crate::Application;
    use crate::window::Window;
    use std::{cell::RefCell, rc::Rc, sync::Arc};

    use peniko::kurbo::Size;
    use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
    use winit::window::Theme as OsTheme;

    use super::*;
    use crate::{
        AnyView, IntoView, ParentView, View, ViewId,
        event::listener,
        headless::{HeadlessHarness, TestRoot},
        reactive::{RwSignal, SignalGet, SignalUpdate},
        style::StyleKeyInfo,
        views::{
            Button, Checkbox, Decorators, Empty, Label, List, RadioButton, Stack, TextInput,
            ToggleButton, ToggleChanged, VirtualList,
            dropdown::{Dropdown, DropdownOpenChanged},
            slider::{Slider, SliderChanged},
        },
        window::{
            handle::{HeadlessConfig, WindowHandle},
            mock::MockWindow,
        },
    };

    /// A window with `apply_default_theme(applied)` that opens in `theme` and shows `view`.
    fn window(applied: bool, theme: OsTheme, view: impl FnOnce() -> AnyView) -> HeadlessHarness {
        let root = TestRoot::new().id();
        HeadlessHarness::from_window(root, || {
            WindowHandle::new_headless_on(
                root,
                view,
                Arc::new(MockWindow::with_size(800, 600)),
                Size::new(800.0, 600.0),
                1.0,
                false,
                HeadlessConfig {
                    apply_default_theme: applied,
                    theme: Some(theme),
                    ..Default::default()
                },
            )
        })
    }

    /// Each class the theme styles, after the classes it is styled within.
    fn themed_classes(style: &Style, within: &[StyleKey], found: &mut Vec<Vec<StyleKey>>) {
        for (key, value) in style.entries() {
            let mut path = within.to_vec();
            match key.info {
                StyleKeyInfo::Class(_) => {
                    path.push(*key);
                    if !found.contains(&path) {
                        found.push(path.clone());
                    }
                }
                StyleKeyInfo::Selector(_) => {}
                _ => continue,
            }
            let nested = value.downcast_ref::<Style>().expect("a nested style");
            themed_classes(nested, &path, found);
        }
    }

    /// What `style` sets that is a look, by class and state too.
    fn looks(style: &Style, within: &str, found: &mut Vec<String>) {
        let behaviour = [Focusable::key(), Selectable::key(), Theme::key()];
        for (key, value) in style.entries() {
            let name = format!("{within}{key:?}");
            match key.info {
                StyleKeyInfo::Class(_) | StyleKeyInfo::Selector(_) => {
                    let nested = value.downcast_ref::<Style>().expect("a nested style");
                    looks(nested, &format!("{name} > "), found);
                }
                StyleKeyInfo::DebugGroup(_) => {}
                _ if behaviour.contains(key) => {}
                _ => found.push(name),
            }
        }
    }

    /// A window of one view for each class the theme styles, in the classes it is styled within.
    struct Classes {
        harness: HeadlessHarness,
        views: Vec<(String, ViewId)>,
    }

    impl Classes {
        fn open(applied: bool, theme: OsTheme) -> Self {
            let mut paths = Vec::new();
            themed_classes(&window_theme(theme, true), &[], &mut paths);
            let made = Rc::new(RefCell::new(Vec::new()));
            let views = made.clone();
            let harness = window(applied, theme, move || {
                let mut all = Vec::new();
                for path in paths {
                    let mut view = Empty::new().into_any();
                    let innermost = view.id();
                    for (depth, key) in path.iter().rev().enumerate() {
                        if depth > 0 {
                            view = Stack::new().children(view).into_any();
                        }
                        view.id().add_class(StyleClassRef { key: *key });
                    }
                    views.borrow_mut().push((format!("{path:?}"), innermost));
                    all.push(view);
                }
                Stack::new().children(all).into_any()
            });
            let views = made.take();
            assert!(!views.is_empty(), "the theme styles classes");
            Self { harness, views }
        }

        /// The looks each view has, and those the classes in reach of it would give in a state.
        fn looks(&self) -> Vec<String> {
            let mut found = Vec::new();
            for (class, view) in &self.views {
                let style = self.harness.get_computed_style(*view);
                looks(&style, &format!("{class}: "), &mut found);
                let state = view.state();
                looks(
                    &state.borrow().class_cx,
                    &format!("within {class}: "),
                    &mut found,
                );
            }
            found
        }
    }

    #[test]
    fn a_window_without_the_default_theme_has_none_of_its_look() {
        for theme in [OsTheme::Light, OsTheme::Dark] {
            let with = Classes::open(true, theme).looks();
            assert_ne!(with, Vec::<String>::new(), "{theme:?}, the theme applied");
            let without = Classes::open(false, theme).looks();
            assert_eq!(without, Vec::<String>::new(), "{theme:?}, not applied");
        }
    }

    #[test]
    fn each_class_behaves_the_same_with_and_without_the_default_theme() {
        let behaviour = |applied: bool| -> Vec<_> {
            let classes = Classes::open(applied, OsTheme::Light);
            let of = |(class, view): &(String, ViewId)| {
                let style = classes.harness.get_computed_style(*view);
                (class.clone(), style.get(Selectable), style.get(Focusable))
            };
            classes.views.iter().map(of).collect()
        };
        assert_eq!(behaviour(true), behaviour(false));
    }

    #[test]
    fn a_change_of_theme_brings_no_look_back() {
        type Change = fn(&mut HeadlessHarness);
        let changes: [(&str, Change); 3] = [
            ("set_theme", |_| {
                Window::current().set_theme(Some(OsTheme::Dark))
            }),
            ("set_global_theme", |_| {
                Application::set_global_theme(OsTheme::Dark)
            }),
            ("the platform's", |harness| {
                harness.with_window(|window| {
                    window.window_state.theme_overriden = false;
                    window.set_theme(Some(OsTheme::Dark), true);
                })
            }),
        ];
        for (name, change) in changes {
            let mut classes = Classes::open(false, OsTheme::Light);
            change(&mut classes.harness);
            classes.harness.settle().unwrap();
            let shown = classes
                .harness
                .with_window(|window| window.window_state.light_dark_theme.get());
            assert_eq!(shown, OsTheme::Dark, "{name}");
            assert_eq!(classes.looks(), Vec::<String>::new(), "{name}");
        }
    }

    #[test]
    fn a_window_without_the_default_theme_keeps_the_design_system_of_its_theme() {
        let background = |harness: &HeadlessHarness, view: ViewId| {
            let style = harness.get_computed_style(view);
            (style.get(Background), style.get(TextColor))
        };
        let expected =
            |system: DesignSystem, text: Color| (Some(Brush::Solid(system.bg_base())), Some(text));
        for applied in [true, false] {
            let made = Rc::new(RefCell::new(None));
            let view = made.clone();
            let mut harness = window(applied, OsTheme::Dark, move || {
                let themed = Empty::new().style(|s| {
                    s.with_theme(|s, t| s.background(t.bg_base()))
                        .color(css::RED)
                        .dark_mode(|s| s.color(css::BLUE))
                });
                *view.borrow_mut() = Some(themed.id());
                themed.into_any()
            });
            let view = made.take().unwrap();
            assert_eq!(
                background(&harness, view),
                expected(DesignSystem::dark(), css::BLUE),
                "dark at open, the theme applied: {applied}"
            );
            Window::current().set_theme(Some(OsTheme::Light));
            harness.settle().unwrap();
            assert_eq!(
                background(&harness, view),
                expected(DesignSystem::light(), css::RED),
                "then light, the theme applied: {applied}"
            );
        }
    }

    #[test]
    fn a_widgets_text_is_not_selectable_with_or_without_the_default_theme() {
        let widgets = [
            ButtonClass::class_ref(),
            dropdown::DropdownClass::class_ref(),
            TabSelectorClass::class_ref(),
            LabeledCheckboxClass::class_ref(),
            LabeledRadioButtonClass::class_ref(),
        ];
        for applied in [true, false] {
            let labels = Rc::new(RefCell::new(Vec::new()));
            let made = labels.clone();
            let harness = window(applied, OsTheme::Light, move || {
                let label = |of: Option<StyleClassRef>| {
                    let label = Label::new("text");
                    made.borrow_mut().push((of, label.id()));
                    label
                };
                let mut all = vec![label(None).into_any()];
                for class in widgets {
                    let view = Stack::new().children(label(Some(class)));
                    view.id().add_class(class);
                    all.push(view.into_any());
                }
                // A tab selector is a class for a label itself.
                let tab = label(Some(TabSelectorClass::class_ref()));
                all.push(tab.class(TabSelectorClass).into_any());
                Stack::new().children(all).into_any()
            });
            for (of, label) in labels.take() {
                let selectable = harness.get_computed_style(label).get(Selectable);
                assert_eq!(
                    selectable,
                    of.is_none(),
                    "a label in {of:?}, the theme applied: {applied}"
                );
            }
        }
    }

    #[test]
    fn the_inspector_folds_a_views_rows_with_and_without_the_default_theme() {
        for applied in [true, false] {
            let made = Rc::new(RefCell::new(None));
            let view = made.clone();
            let harness = window(applied, OsTheme::Light, move || {
                let empty = Empty::new();
                *view.borrow_mut() = Some(empty.id());
                empty.into_any()
            });
            let style = harness.get_computed_style(made.take().unwrap());
            for group in [
                BorderDebugGroup::key(),
                BorderColorDebugGroup::key(),
                BorderRadiusDebugGroup::key(),
                PaddingDebugGroup::key(),
                MarginDebugGroup::key(),
            ] {
                assert!(
                    style.debug_group_enabled(group),
                    "{group:?}, the theme applied: {applied}"
                );
            }
        }
    }

    #[test]
    fn the_focus_style_makes_a_tab_stop() {
        assert!(focus_style().get(Focusable).allows_keyboard_navigation());
    }

    type Worked = RwSignal<bool>;

    struct Widget {
        name: String,
        make: Box<dyn Fn(Worked) -> AnyView>,
        /// The keys that work it.
        keys: Vec<(Key, Code)>,
    }

    const ENTER: (Key, Code) = (Key::Named(NamedKey::Enter), Code::Enter);
    const DOWN: (Key, Code) = (Key::Named(NamedKey::ArrowDown), Code::ArrowDown);
    const RIGHT: (Key, Code) = (Key::Named(NamedKey::ArrowRight), Code::ArrowRight);

    fn typed(text: &str, code: Code) -> (Key, Code) {
        (Key::Character(text.into()), code)
    }

    fn space() -> (Key, Code) {
        typed(" ", Code::Space)
    }

    /// Every floem widget in the Tab order, then a view of each class that is.
    fn widgets() -> Vec<Widget> {
        fn widget(
            name: &'static str,
            keys: Vec<(Key, Code)>,
            make: fn(Worked) -> AnyView,
        ) -> Widget {
            Widget {
                name: name.into(),
                make: Box::new(make),
                keys,
            }
        }
        let mut widgets = vec![
            widget("button", vec![ENTER, space()], |worked| {
                Button::new()
                    .children("button")
                    .action(move || worked.set(true))
                    .into_any()
            }),
            widget("checkbox", vec![ENTER, space()], |worked| {
                Checkbox::new(false)
                    .on_change(move |_| worked.set(true))
                    .into_any()
            }),
            widget("labeled checkbox", vec![ENTER, space()], |worked| {
                Checkbox::labeled(false, "label")
                    .on_change(move |_| worked.set(true))
                    .into_any()
            }),
            widget("radio button", vec![ENTER, space()], |worked| {
                RadioButton::new(1, 0)
                    .on_change(move |_| worked.set(true))
                    .into_any()
            }),
            widget("labeled radio button", vec![ENTER, space()], |worked| {
                RadioButton::new_labeled(1, 0, "label")
                    .on_change(move |_| worked.set(true))
                    .into_any()
            }),
            widget("toggle button", vec![ENTER, space()], |worked| {
                ToggleButton::new(false)
                    .on_event_stop(ToggleChanged::listener(), move |_, _| worked.set(true))
                    .into_any()
            }),
            widget("slider", vec![RIGHT], |worked| {
                Slider::new(20.pct())
                    .on_event_stop(SliderChanged::listener(), move |_, _| worked.set(true))
                    .into_any()
            }),
            widget("ranged slider", vec![RIGHT], |worked| {
                Slider::new_ranged(20.0, 0.0..=100.0)
                    .on_event_stop(SliderChanged::listener(), move |_, _| worked.set(true))
                    .into_any()
            }),
            widget("list", vec![DOWN], |worked| {
                let list = List::new(["a", "b"]);
                let selection = list.selection();
                list.on_event_cont(listener::KeyUp, move |_, _| {
                    worked.set(selection.get_untracked() == Some(1))
                })
                .into_any()
            }),
            widget("virtual list", vec![DOWN], |worked| {
                let list = VirtualList::new(|| 0..3usize);
                let selection = list.selection();
                list.style(|s| s.flex_col().size(50.0, 50.0))
                    .on_event_cont(listener::KeyUp, move |_, _| {
                        worked.set(selection.get_untracked() == Some(0))
                    })
                    .into_any()
            }),
            widget("dropdown", vec![ENTER, space()], |worked| {
                Dropdown::new(1, 1..=3)
                    .on_event_stop(DropdownOpenChanged::listener(), move |_, open| {
                        worked.set(*open)
                    })
                    .into_any()
            }),
            widget("text input", vec![typed("a", Code::KeyA)], |worked| {
                let text = RwSignal::new("text".to_string());
                TextInput::new(text)
                    .on_event_cont(listener::KeyUp, move |_, _| {
                        worked.set(text.get_untracked() != "text")
                    })
                    .into_any()
            }),
        ];
        widgets.extend(tab_stop_classes().into_iter().map(|class| Widget {
            name: format!("{class:?}"),
            make: Box::new(move |worked| {
                let view = Empty::new().style(|s| s.size(20.0, 20.0));
                view.id().add_class(class);
                view.action(move || worked.set(true)).into_any()
            }),
            keys: vec![ENTER, space()],
        }));
        widgets
    }

    fn press(harness: &mut HeadlessHarness, (key, code): (Key, Code)) {
        harness.key_press(key, code, Modifiers::empty());
        harness.settle().unwrap();
    }

    fn focused(harness: &HeadlessHarness) -> Option<ViewId> {
        harness.with_window(|window| window.window_state.focused_view())
    }

    /// The widgets Tab stops at, by the view that takes the focus, up to where it wraps.
    fn tab_stops(harness: &mut HeadlessHarness) -> Vec<ViewId> {
        let mut stops = Vec::new();
        loop {
            press(harness, (Key::Named(NamedKey::Tab), Code::Tab));
            match focused(harness) {
                Some(view) if stops.first() != Some(&view) => stops.push(view),
                _ => return stops,
            }
            assert!(stops.len() < 50, "Tab wraps");
        }
    }

    /// The classes the theme makes tab stops.
    fn tab_stop_classes() -> Vec<StyleClassRef> {
        window_theme(OsTheme::Light, true)
            .entries()
            .filter(|(key, value)| {
                matches!(key.info, StyleKeyInfo::Class(_))
                    && value
                        .downcast_ref::<Style>()
                        .expect("a class's style")
                        .get(Focusable)
                        .allows_keyboard_navigation()
            })
            .map(|(key, _)| StyleClassRef { key: *key })
            .collect()
    }

    #[test]
    fn the_tab_order_is_the_same_with_and_without_the_default_theme() {
        assert!(
            tab_stop_classes().contains(&TabSelectorClass::class_ref()),
            "a tab selector, which no floem widget is, is a tab stop"
        );
        // The radio button and the toggle set their focus in their own style, which a class rule
        // does not override.
        let own_focus = ["radio button", "labeled radio button", "toggle button"];
        for applied in [true, false] {
            for ruled_out in [false, true] {
                let case = format!("the theme applied: {applied}, a rule: {ruled_out}");
                let made = Rc::new(RefCell::new(Vec::new()));
                let views = made.clone();
                let mut harness = window(applied, OsTheme::Light, move || {
                    let mut column = Vec::new();
                    for widget in widgets() {
                        let view = (widget.make)(RwSignal::new(false));
                        views.borrow_mut().push((widget.name, view.id()));
                        column.push(view);
                    }
                    Stack::vertical()
                        .children(column)
                        .style(move |mut s| {
                            if ruled_out {
                                for class in tab_stop_classes() {
                                    let rule = Rc::new(Style::new().focus_none());
                                    s.apply_iter([(&class.key, &(rule as _))].into_iter(), None);
                                }
                            }
                            s
                        })
                        .into_any()
                });
                let made = made.take();
                let expected: Vec<_> = made
                    .iter()
                    .map(|(name, _)| name.as_str())
                    .filter(|name| !ruled_out || own_focus.contains(name))
                    .collect();
                let stops: Vec<_> = tab_stops(&mut harness)
                    .into_iter()
                    .map(|stop| {
                        made.iter()
                            .find(|(_, view)| *view == stop)
                            .map_or("a view inside a widget", |(name, _)| name.as_str())
                    })
                    .collect();
                assert_eq!(stops, expected, "{case}");
            }
        }
    }

    #[test]
    fn the_same_keys_work_each_widget_with_and_without_the_default_theme() {
        for applied in [true, false] {
            for widget in widgets() {
                for key in widget.keys {
                    let worked = RwSignal::new(false);
                    let mut harness = window(applied, OsTheme::Light, || (widget.make)(worked));
                    press(&mut harness, (Key::Named(NamedKey::Tab), Code::Tab));
                    press(&mut harness, key.clone());
                    assert!(
                        worked.get_untracked(),
                        "{:?} on the {}, the theme applied: {applied}",
                        key.0,
                        widget.name
                    );
                }
            }
        }
    }

    #[test]
    fn a_labels_text_is_selected_and_copied_with_and_without_the_default_theme() {
        for applied in [true, false] {
            let case = format!("the theme applied: {applied}");
            let made = Rc::new(RefCell::new(None));
            let view = made.clone();
            let mut harness = window(applied, OsTheme::Light, move || {
                let label = Label::new("some text");
                *view.borrow_mut() = Some(label.id());
                Stack::new()
                    .children(label)
                    .style(|s| s.items_start())
                    .into_any()
            });
            let label = made.take().unwrap();
            let size = harness.get_layout_rect(label).size();
            let y = size.height / 2.0;
            let copy = |harness: &mut HeadlessHarness| {
                let ctrl = if cfg!(target_os = "macos") {
                    Modifiers::META
                } else {
                    Modifiers::CONTROL
                };
                let (key, code) = typed("c", Code::KeyC);
                harness.key_down(key, code, ctrl);
                crate::Clipboard::get_contents().unwrap()
            };
            let drawn =
                |harness: &mut HeadlessHarness| harness.paint_record().draws_of(label).count();
            let unselected = drawn(&mut harness);
            assert_eq!(copy(&mut harness), "", "{case}: a copy before any press");

            harness.click(2.0, y);
            harness.settle().unwrap();
            assert!(harness.is_focused(label), "{case}: focused by a click");
            assert_eq!(drawn(&mut harness), unselected, "{case}: no highlight");
            assert_eq!(copy(&mut harness), "", "{case}: a copy after a click");

            label.clear_focus();
            harness.settle().unwrap();
            harness.pointer_down(1.0, y);
            harness.pointer_move(size.width / 2.0, y);
            harness.pointer_move(size.width - 1.0, y);
            harness.pointer_up(size.width - 1.0, y);
            harness.settle().unwrap();
            assert!(harness.is_focused(label), "{case}: focused by a drag");
            assert!(drawn(&mut harness) > unselected, "{case}: a highlight");
            assert_eq!(copy(&mut harness), "some text", "{case}: a copy");
        }
    }
}
