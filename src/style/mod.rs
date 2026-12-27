//! # Style
//! Traits and functions that allow for styling `Views`.
//!
//! # The Floem Style System
//!
//! ## The [Style] struct
//!
//! The style system is centered around a [Style] struct.
//! It holds values for props, transitions for them, and nested `Style`s for the states and classes
//! they apply in. A `Style` is cheap to clone.
//!
//! ## Applying `Style`s to `View`s
//!
//! A style can be applied to a view in two different ways.
//! A single `Style` can be added to the [view_style](crate::view::View::view_style) method of the view trait or multiple `Style`s can be added by calling [style](crate::views::Decorators::style) on an `IntoView` from the [Decorators](crate::views::Decorators) trait.
//!
//! Calls to `style` from the decorators trait have a higher precedence than the `view_style` method, meaning calls to `style` will override any matching value that came from the `view_style` method.
//!
//! If you make repeated calls to `style` from the decorators trait, each will be added separately to the `ViewState` that is managed by Floem and associated with the `ViewId` of the view that `style` was called on.
//! The `ViewState` stores a `Stack` of styles and later calls to `style` (and thus larger indicies in the style stack) will take precedence over earlier calls.
//!
//! `style` from the deocrators trait is reactive and the function that returns the style map with be re-run in response to any reactive updates that it depends on.
//! If it gets a reactive update, it will have tracked which index into the style stack it had when it was first called and will overrite that index and only that index so that other calls to `style` are not affected.
//!
//! ## Style Resolution
//!
//! A final `computed_style` is resolved in the `style_pass` of the `View` trait.
//!
//! ### Context
//!
//! It first received a `Style` map that is used as context.
//! The context is passed down the view tree and carries the inherited properties that were applied to any parent.
//! Inherited properties include all classes and any prop that has been marked as `inherited`.
//!
//! ### View Style
//!
//! The `style` first gets the `Style` (if any) from the `view_style` method.
//!
//! ### Style
//!
//! Then it gets the style from any calls to `style` from the decorators trait.
//! It starts with the first index in the style `Stack` and applies each successive `Style` over the combination of any previous ones.
//!
//! Then the style from the `Decorators` / `ViewState` is applied over (overriding any matching props) the style from `view_style`.
//!
//!
//! ### Nested map resolution
//!
//! Then any classes that have been applied to the view, and the active selector set are used to resolve nested maps.
//!
//! Nested maps such as classes and selectors are recursively applied, breadth first. So, deeper / more nested style maps take precendence.
//!
//! This style map is the combined style of the `View`.
//!
//! ### Updated context
//!
//! Finally, the context style is updated using the combined style, applying any style key that is `inherited` to the context so that the children will have acces to them.
//!
//! ## Prop Extraction
//!
//! The final computed style of a view will be passed to the `style_pass` method from the `View` trait.
//!
//! Views will store fields that are struct that are prop extractors.
//! These structs are created using the `prop_extractor!` macro.
//!
//! These structs can then be used from in the `style_pass` to extract props using the `read` (or `read_exact`) methods that are created by the `prop_extractor` macro.
//!
//! The read methods will take in the combined style for that `View` and will automatically extract any matching prop values and transitions for those props.
//!
//! ### Transition interpolation
//!
//! If there is a transition for a prop, the extractor will keep track of the current time and transition state and will set the final extracted value to a properly interpolated value using the state and current time.
//!
//!
//! ## Custom Style Props, Classes, and Extractors.
//!
//!
//! You can create custom style props with the [prop!](crate::prop) macro, classes with the [style_class!](crate::style_class) macro, and extractors with the [prop_extractor!](crate::prop_extractor) macro.
//!
//!
//! ### Custom Props
//!
//! You can create custom props.
//!
//! Doing this allows you to store arbitrary values in the style system.
//!
//! You can use these to style the view, change it's behavior, update it's state, or anything else.
//!
//! By implementing the [StylePropValue] trait for your prop (which you must do) you can
//!
//! - optionally set how the prop should be interpolated (allowing you to customize what interpolating means in the context of your prop)
//!
//! - optionally add a custom implementation of how a prop should be combined with another prop. This is different from interpolation and is useful when you want to specify how properties should override each other. The default implementation just replaces the old value with a new value, but if you have a prop with multiple optional fields, you might want to only replace the fields that have a `Some` value.
//!
//! You can also give your prop's value type a swatch in the Floem inspector with [`crate::inspector::register_value_swatch`]. It can be any view.
//!
//! ### Custom Classes
//!
//! If you create a custom class, you can apply that class to any view, and when the final style for that view is being resolved, if the style has that class as a nested map, it will be applied, overriding any prviously set values.
//!
//! ### Custom Extractors
//!
//! You can create custom extractors and embed them in your custom views so that you can get out any built in prop, or any of your custom props from the final combined style that is applied to your `View`.

mod custom;
mod cx;
pub mod recalc;
pub mod theme;

pub use custom::CustomStylable;
pub use cx::{PropExtractorExt, StyleCx};
pub use theme::{DesignSystem, StyleThemeExt, ThemeExpr};

#[doc(hidden)]
#[allow(deprecated)]
pub use floem_style::ColGap;
#[doc(inline)]
pub use floem_style::unit;
#[doc(inline)]
pub use floem_style::{
    AffineLerp, AlignContent, AlignContentProp, AlignItems, AlignItemsProp, AlignSelf, AnchorAbout,
    Angle, AspectRatio, Auto, Background, Border, BorderBottom, BorderBottomColor,
    BorderBottomLeftRadius, BorderBottomRightRadius, BorderColor, BorderLeft, BorderLeftColor,
    BorderProgress, BorderRadius, BorderRight, BorderRightColor, BorderTop, BorderTopColor,
    BorderTopLeftRadius, BorderTopRightRadius, BoxShadow, BoxShadowProp, BoxSizing, BoxSizingProp,
    BuiltinStyle, ColumnGap, ContextRef, ContextValue, Cursor, CursorColor, CursorStyle,
    CustomStyle, Dimension, DirectTransition, Disabled, Display, DisplayProp, DurationUnitExt, Em,
    ExprStyle, ExtractorField, FlexBasis, FlexDirection, FlexDirectionProp, FlexGrow, FlexShrink,
    FlexWrap, FlexWrapProp, Focus, FocusScope, FocusScopeProp, Focusable, FontFamily, FontProps,
    FontSize, FontSizeCx, FontStyle, FontWeight, Foreground, GridAutoColumns, GridAutoFlow,
    GridAutoRows, GridColumn, GridRow, GridTemplateColumns, GridTemplateRows, Height, InsetBottom,
    InsetLeft, InsetRight, InsetTop, InteractionState, JustifyContent, JustifyContentProp,
    JustifyItems, JustifyItemsProp, JustifySelf, LayoutProps, Length, LengthAuto, Lh, LineHeight,
    LineHeightValue, Margin, MarginBottom, MarginLeft, MarginRight, MarginTop, MaxHeight, MaxWidth,
    MinHeight, MinWidth, NoWrapOverflow, NthChild, ObjectFit, ObjectFitProp, ObjectPosition,
    ObjectPositionProp, Opacity, Outline, OutlineColor, OutlineProgress, OverflowX, OverflowY,
    Padding, PaddingBottom, PaddingLeft, PaddingRight, PaddingTop, Pct, PointerEvents,
    PointerEventsProp, Position, PositionProp, PropExtractor, Pt, ResponsiveSelectors, RotateAbout,
    Rotation, RowGap, ScaleAbout, ScaleX, ScaleY, ScrollbarWidth, Selectable, Selected,
    SelectionColor, SelectionCornerRadius, SelectionStyle, StrokeWrap, StructuralSelector,
    StructuralSelectors, Style, StyleClass, StyleClassInfo, StyleClassRef, StyleDebugGroup,
    StyleDebugGroupInfo, StyleDebugGroupRef, StyleKey, StyleProp, StylePropInfo, StylePropReader,
    StylePropRef, StylePropValue, StyleSelector, StyleSelectors, StyleValue, TextAlignProp,
    TextBoxEdgeProp, TextCenterEdgeProp, TextColor, TextOverflow, TextOverflowProp, Transform,
    TransformProps, Transition, TransitionState, TranslateX, TranslateY, UnitExt, Width, ZIndex,
};
pub(crate) use floem_style::{BorderColorOrText, unset_border_color};
/// What a host of the engine works with.
#[doc(hidden)]
pub use floem_style::{
    InheritedInteractionCx, StyleCache, StyleCacheKey, StyleKeyInfo, StyleMapValue,
    resolve_nested_maps,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(deprecated)]
    fn the_old_type_of_a_column_gap_is_the_new_one() {
        let prop: ColGap = ColGap;
        let style = Style::new().set(prop, 6.0).set_focus(Focus::Keyboard);
        assert_eq!(style.get(ColumnGap), Length::Pt(6.0));
        assert_eq!(style.get(Focusable), Focus::Keyboard);
    }
}
