//! Which value types of floem's props, and which debug groups, get an
//! inspector preview.

use std::time::Duration;

use floem_editor_core::indent::IndentStyle;
use peniko::kurbo::{Affine, Stroke};
use peniko::{Brush, Color};
use smallvec::{SmallVec, smallvec};
use taffy::MinMax;
use taffy::prelude::length;
use taffy::prelude::{GridPlacement, Line};
use taffy::style::{
    AlignContent, AlignItems, BoxSizing, Display, FlexDirection, FlexWrap, GridTemplateComponent,
    MaxTrackSizingFunction, MinTrackSizingFunction, Overflow, Position,
};

use crate::style::theme::{
    BorderColorDebugGroup, BorderDebugGroup, BorderRadiusDebugGroup, MarginDebugGroup,
    PaddingDebugGroup,
};
use crate::style::{
    BoxShadow, CursorStyle, DesignSystem, Focusable, ObjectFit, ObjectPosition, PointerEvents,
    Style, StyleDebugGroup, StyleProp, StylePropValue, TextOverflow,
};
use crate::text::{Alignment, FontStyle, FontWeight, LineHeightValue};
use crate::unit::{AnchorAbout, Angle, Length, LengthAuto, Pct, Pt};
use crate::views::editor::text::{RenderWhitespace, WrapMethod};

use super::previews::{group_preview, prop_preview};

fn has_value_preview<T: StylePropValue + 'static>(value: T) -> bool {
    prop_preview(&value).is_some()
}

fn has_group_preview<G: StyleDebugGroup>(style: &Style) -> bool {
    group_preview(G::key())
        .and_then(|preview| preview(style))
        .is_some()
}

/// Checks every `(sample, expected)` row and reports all mismatches at once.
macro_rules! check_previews {
    ($($value:expr => $expected:expr),* $(,)?) => {{
        let mut mismatches = Vec::new();
        $(
            let actual = has_value_preview($value);
            if actual != $expected {
                mismatches.push(format!(
                    "{}: expected preview {}, got {}",
                    stringify!($value),
                    $expected,
                    actual
                ));
            }
        )*
        assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    }};
}

#[test]
fn value_types_of_floem_props_keep_their_previews() {
    let blue = Color::from_rgb8(0, 0, 255);
    let grid_track: MinMax<MinTrackSizingFunction, MaxTrackSizingFunction> = length(10.0_f32);
    let box_shadow: SmallVec<[BoxShadow; 3]> = smallvec![BoxShadow {
        blur_radius: Length::Pt(2.0),
        color: blue,
        ..BoxShadow::default()
    }];

    check_previews! {
        // Built-in props.
        Display::Grid => false,
        Position::Absolute => false,
        true => false,
        LengthAuto::Pt(10.0) => true,
        FlexDirection::Column => false,
        FlexWrap::Wrap => false,
        2.0_f32 => false,
        Some(AlignContent::Center) => false,
        Some(AlignItems::Center) => false,
        Some(BoxSizing::ContentBox) => false,
        vec![GridTemplateComponent::<String>::Single(length(10.0_f32))] => true,
        vec![grid_track] => true,
        taffy::GridAutoFlow::Column => false,
        Line { start: GridPlacement::<String>::Line(1.into()), end: GridPlacement::Auto } => false,
        Brush::Solid(blue) => true,
        Stroke::new(2.0) => true,
        Pct(50.0) => true,
        Some(Brush::Solid(blue)) => true,
        Length::Pt(4.0) => true,
        Some(PointerEvents::None) => false,
        Some(3_i32) => false,
        Some(CursorStyle::Pointer) => false,
        Some(blue) => true,
        box_shadow => true,
        16.0_f64 => false,
        Some("Inter".to_string()) => false,
        Some(FontWeight::BOLD) => true,
        Some(FontStyle::Italic) => true,
        TextOverflow::Wrap { overflow_wrap: Default::default(), word_break: Default::default() } => false,
        Some(Alignment::End) => false,
        LineHeightValue::Pt(20.0) => false,
        Some(1.5_f32) => false,
        ObjectFit::Cover => true,
        ObjectPosition::TopLeft => true,
        Pt(12.0) => true,
        Overflow::Scroll => false,
        <Focusable as StyleProp>::Type::Keyboard => false,
        Affine::scale(2.0) => true,
        AnchorAbout::TOP_LEFT => false,
        Angle::Deg(45.0) => false,
        // Props declared with `prop!` across floem's views.
        DesignSystem::dark() => true,
        Duration::from_millis(250) => false,
        7_usize => false,
        blue => true,
        WrapMethod::None => true,
        RenderWhitespace::All => true,
        IndentStyle::Tabs => true,
    }
}

#[cfg(feature = "localization")]
#[test]
fn localization_value_types_keep_their_previews() {
    use crate::views::localization::LocaleMap;

    check_previews! {
        Some("en-GB".parse::<unic_langid::LanguageIdentifier>().unwrap()) => true,
        LocaleMap(imbl::HashMap::new()) => true,
    }
}

#[test]
fn debug_groups_keep_their_previews() {
    let blue = Color::from_rgb8(0, 0, 255);
    let style = Style::new()
        .border(2.0)
        .border_color(blue)
        .border_radius(4.0)
        .padding(6.0)
        .margin(8.0);

    let mut mismatches = Vec::new();
    for (name, actual) in [
        ("border", has_group_preview::<BorderDebugGroup>(&style)),
        (
            "border color",
            has_group_preview::<BorderColorDebugGroup>(&style),
        ),
        (
            "border radius",
            has_group_preview::<BorderRadiusDebugGroup>(&style),
        ),
        ("padding", has_group_preview::<PaddingDebugGroup>(&style)),
        ("margin", has_group_preview::<MarginDebugGroup>(&style)),
    ] {
        if !actual {
            mismatches.push(format!("{name} group: expected a preview, got none"));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
