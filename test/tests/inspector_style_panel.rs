//! The inspector's style panel builds a row for every built-in prop.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use floem::inspector::{register_group_swatch, register_value_swatch};
use floem::peniko::Brush;
use floem::prelude::*;
use floem::style::*;
use floem::text::{FontStyle as TextFontStyle, FontWeight as TextFontWeight};
use floem::{prop, style_debug_group};
use floem_test::prelude::*;

#[derive(Clone, Debug, PartialEq)]
struct Swatch(u8);
impl StylePropValue for Swatch {}

prop!(SwatchProp: Swatch {} = Swatch(0));
prop!(SwatchMember: Swatch {} = Swatch(0));
style_debug_group!(SwatchGroup, members = [SwatchMember]);

/// Sets each prop to its default value, so the style holds an entry for every one of them.
macro_rules! set_defaults {
    ($style:expr; $($prop:ty),* $(,)?) => {
        $style$(.set(<$prop>::default(), <$prop as StyleProp>::default_value()))*
    };
}

fn every_builtin_prop() -> Style {
    set_defaults!(Style::new();
        DisplayProp,
        PositionProp,
        IsFixed,
        Width,
        Height,
        MinWidth,
        MinHeight,
        MaxWidth,
        MaxHeight,
        FlexDirectionProp,
        FlexWrapProp,
        FlexGrow,
        FlexShrink,
        FlexBasis,
        JustifyContentProp,
        JustifyItemsProp,
        BoxSizingProp,
        JustifySelf,
        AlignItemsProp,
        AlignContentProp,
        GridTemplateRows,
        GridTemplateColumns,
        GridAutoRows,
        GridAutoColumns,
        GridAutoFlow,
        GridRow,
        GridColumn,
        AlignSelf,
        OutlineColor,
        Outline,
        OutlineProgress,
        BorderProgress,
        BorderLeft,
        BorderTop,
        BorderRight,
        BorderBottom,
        BorderLeftColor,
        BorderTopColor,
        BorderRightColor,
        BorderBottomColor,
        BorderTopLeftRadius,
        BorderTopRightRadius,
        BorderBottomLeftRadius,
        BorderBottomRightRadius,
        PaddingLeft,
        PaddingTop,
        PaddingRight,
        PaddingBottom,
        MarginLeft,
        MarginTop,
        MarginRight,
        MarginBottom,
        InsetLeft,
        InsetTop,
        InsetRight,
        InsetBottom,
        PointerEventsProp,
        ZIndex,
        Cursor,
        TextColor,
        Background,
        Foreground,
        BoxShadowProp,
        FontSize,
        FontFamily,
        FontWeight,
        FontStyle,
        CursorColor,
        SelectionCornerRadius,
        Selectable,
        TextOverflowProp,
        TextAlignProp,
        LineHeight,
        AspectRatio,
        ObjectFitProp,
        ObjectPositionProp,
        ColGap,
        RowGap,
        ScrollbarWidth,
        OverflowX,
        OverflowY,
        ScaleX,
        ScaleY,
        TranslateX,
        TranslateY,
        Rotation,
        RotateAbout,
        ScaleAbout,
        Transform,
        Opacity,
        Selected,
        Disabled,
        Focusable,
    )
}

#[test]
fn style_panel_builds_a_row_for_every_builtin_prop() {
    let swatches = Rc::new(Cell::new(0));
    let counted = swatches.clone();
    register_value_swatch::<Swatch>(move |_| {
        counted.set(counted.get() + 1);
        None
    });
    let group_swatches = Rc::new(Cell::new(0));
    let group_counted = group_swatches.clone();
    register_group_swatch::<SwatchGroup>(move |_| {
        group_counted.set(group_counted.get() + 1);
        None
    });

    let blue = palette::css::BLUE;
    let style = every_builtin_prop()
        .background(blue)
        .color(blue)
        .border(2.0)
        .border_color(Brush::Solid(blue))
        .border_radius(4.0)
        .padding(6.0)
        .margin(8.0)
        .outline_color(blue)
        .font_weight(TextFontWeight::BOLD)
        .font_style(TextFontStyle::Italic)
        .box_shadow_blur(3.0)
        .box_shadow_color(blue)
        .transition(Background, Transition::linear(Duration::from_millis(100)))
        .debug_group(SwatchGroup)
        .set(SwatchProp, Swatch(1))
        .set(SwatchMember, Swatch(2));

    let root = TestRoot::new();
    let panel = style.debug_view(None);
    let mut harness = HeadlessHarness::new_with_size(root, panel, 800.0, 4000.0);
    harness.rebuild();

    assert!(
        swatches.get() > 0,
        "the app prop's row was never built, so the panel's prop rows did not render"
    );
    assert!(
        group_swatches.get() > 0,
        "the app group's row was never built"
    );
}
