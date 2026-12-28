use parley::style::{FontWeight as FontWeightProp, OverflowWrap, WordBreak};
use peniko::color::palette;
use peniko::kurbo::{Affine, Stroke};
use peniko::{Brush, Color};
use smallvec::SmallVec;
use taffy::GridTemplateComponent;

use taffy::style::{
    AlignContent, AlignItems, BoxSizing, Display, FlexDirection, FlexWrap, JustifyContent,
    JustifyItems,
};
use taffy::{
    geometry::MinMax,
    prelude::{GridPlacement, Line},
    style::{MaxTrackSizingFunction, MinTrackSizingFunction, Overflow},
};

use super::components::{Focus, FocusScope};

use super::*;

/// Defines built-in style properties with optional builder methods.
///
/// Properties can be marked with flags in braces:
/// - `nocb` (no callback/no chain builder) - no fluent builder method generated
/// - `tr` (transition) - generates a `transition_property_name()` method
///
/// For `Option<T>` properties, specify the inner type in brackets after the full type:
///
/// ```text
/// Color color { tr }: Option<Color> [Color] { inherited } = None,
/// ```
///
/// This generates a setter that accepts `impl Into<Color>` and wraps in `Some`,
/// rather than the confusing `impl Into<Option<Color>>`. Use `unset_*()` to clear.
///
/// Examples:
/// - `name: Type {}`                           plain prop, setter takes Into<Type>
/// - `name {nocb}: Type {}`                    no setter generated
/// - `name {tr}: Type {}`                      setter + transition_name() generated
/// - `name {nocb, tr}: Type {}`                no setter, but transition_name() generated
/// - `name {tr}: Option<Type> [Type] {}`       setter takes Into<Type>, wraps in Some
/// - `name {nocb}: Option<Type> [Type] {}`     no setter generated
/// - `name {number}: f32 {}`                 setter takes Into<f64>, so any plain number;
///   the same for `Option<f32> [f32]`
///
/// All properties get:
/// - A getter method in `BuiltinStyle`
/// - An `unset_property_name()` method, or `unset_plain()` for `Type set_plain as plain`
macro_rules! define_builtin_props {
    (
        $(
            $(#[$meta:meta])*
            $type_name:ident $name:ident $(as $plain:ident)? $({ $($flags:ident),* })? :
            $typ:ty $( [$inner:ty] )? { $($options:tt)* } = $val:expr
        ),*
        $(,)?
    ) => {
        $(
            prop!($(#[$meta])* pub $type_name: $typ { $($options)* } = $val);
        )*
        impl Style {
            $(
                define_builtin_props!(decl: $(#[$meta])* $type_name $name $({ $($flags),* })? : $typ $( [$inner] )? = $val);
            )*
            $(
                define_builtin_props!(unset: $type_name $name $($plain)?);
            )*
            $(
                define_builtin_props!(transition: $(#[$meta])* $type_name $name $({ $($flags),* })?);
            )*
        }
        impl BuiltinStyle<'_> {
            $(
                $(#[$meta])*
                pub fn $name(&self) -> $typ {
                    self.style.get($type_name)
                }
            )*
        }
        impl ExprStyle {
            $(
                define_builtin_props!(expr_decl: $(#[$meta])* $type_name $name $({ $($flags),* })? : $typ $( [$inner] )? = $val);
            )*
            $(
                define_builtin_props!(expr_unset: $type_name $name $($plain)?);
            )*
        }
    };

    // Built-in setters for `Option<T> [T]` take `Into<T>` and wrap in `Some`.
    (decl: $(#[$meta:meta])* $type_name:ident $name:ident { $($flags:ident),* } : $typ:ty [$inner:ty] = $val:expr) => {
        define_builtin_props!(@opt_check_nocb $(#[$meta])* $type_name $name [$($flags)*]: $inner);
    };
    (decl: $(#[$meta:meta])* $type_name:ident $name:ident : $typ:ty [$inner:ty] = $val:expr) => {
        $(#[$meta])*
        pub fn $name(self, v: impl Into<$inner>) -> Self {
            self.set($type_name, Some(v.into()))
        }
    };
    (decl: $(#[$meta:meta])* $type_name:ident $name:ident { $($flags:ident),* } : $typ:ty = $val:expr) => {
        define_builtin_props!(@check_nocb $(#[$meta])* $type_name $name [$($flags)*]: $typ);
    };
    (decl: $(#[$meta:meta])* $type_name:ident $name:ident : $typ:ty = $val:expr) => {
        $(#[$meta])*
        pub fn $name(self, v: impl Into<$typ>) -> Self {
            self.set($type_name, v.into())
        }
    };

    (expr_decl: $(#[$meta:meta])* $type_name:ident $name:ident { $($flags:ident),* } : $typ:ty [$inner:ty] = $val:expr) => {
        define_builtin_props!(@opt_check_nocb_expr $(#[$meta])* $type_name $name [$($flags)*]: $inner);
    };
    (expr_decl: $(#[$meta:meta])* $type_name:ident $name:ident : $typ:ty [$inner:ty] = $val:expr) => {
        $(#[$meta])*
        pub fn $name<T>(self, v: $crate::ContextValue<T>) -> Self
        where
            T: Into<$inner> + 'static,
        {
            self.set($type_name, v.map(|x| Some(x.into())))
        }
    };
    (expr_decl: $(#[$meta:meta])* $type_name:ident $name:ident { $($flags:ident),* } : $typ:ty = $val:expr) => {
        define_builtin_props!(@check_nocb_expr $(#[$meta])* $type_name $name [$($flags)*]: $typ);
    };
    (expr_decl: $(#[$meta:meta])* $type_name:ident $name:ident : $typ:ty = $val:expr) => {
        $(#[$meta])*
        pub fn $name<T>(self, v: $crate::ContextValue<T>) -> Self
        where
            T: Into<$typ> + 'static,
        {
            self.set($type_name, v.map(Into::into))
        }
    };

    (@opt_check_nocb $(#[$meta:meta])* $type_name:ident $name:ident [nocb $($rest:ident)*]: $inner:ty) => {};
    (@opt_check_nocb $(#[$meta:meta])* $type_name:ident $name:ident [number $($rest:ident)*]: $inner:ty) => {
        $(#[$meta])*
        pub fn $name(self, v: impl Into<f64>) -> Self {
            self.set($type_name, Some(v.into() as $inner))
        }
    };
    (@opt_check_nocb $(#[$meta:meta])* $type_name:ident $name:ident [$first:ident $($rest:ident)*]: $inner:ty) => {
        define_builtin_props!(@opt_check_nocb $(#[$meta])* $type_name $name [$($rest)*]: $inner);
    };
    (@opt_check_nocb $(#[$meta:meta])* $type_name:ident $name:ident []: $inner:ty) => {
        $(#[$meta])*
        pub fn $name(self, v: impl Into<$inner>) -> Self {
            self.set($type_name, Some(v.into()))
        }
    };

    (@opt_check_nocb_expr $(#[$meta:meta])* $type_name:ident $name:ident [nocb $($rest:ident)*]: $inner:ty) => {};
    (@opt_check_nocb_expr $(#[$meta:meta])* $type_name:ident $name:ident [number $($rest:ident)*]: $inner:ty) => {
        $(#[$meta])*
        pub fn $name<T>(self, v: $crate::ContextValue<T>) -> Self
        where
            T: Into<f64> + 'static,
        {
            self.set($type_name, v.map(|x| Some(x.into() as $inner)))
        }
    };
    (@opt_check_nocb_expr $(#[$meta:meta])* $type_name:ident $name:ident [$first:ident $($rest:ident)*]: $inner:ty) => {
        define_builtin_props!(@opt_check_nocb_expr $(#[$meta])* $type_name $name [$($rest)*]: $inner);
    };
    (@opt_check_nocb_expr $(#[$meta:meta])* $type_name:ident $name:ident []: $inner:ty) => {
        $(#[$meta])*
        pub fn $name<T>(self, v: $crate::ContextValue<T>) -> Self
        where
            T: Into<$inner> + 'static,
        {
            self.set($type_name, v.map(|x| Some(x.into())))
        }
    };

    // -------------------------------------------------------------------------
    // @check_nocb — plain (non-Option) setter, respects nocb flag
    // -------------------------------------------------------------------------

    (@check_nocb $(#[$meta:meta])* $type_name:ident $name:ident [nocb $($rest:ident)*]: $typ:ty) => {};
    (@check_nocb $(#[$meta:meta])* $type_name:ident $name:ident [number $($rest:ident)*]: $typ:ty) => {
        $(#[$meta])*
        pub fn $name(self, v: impl Into<f64>) -> Self {
            self.set($type_name, v.into() as $typ)
        }
    };
    (@check_nocb $(#[$meta:meta])* $type_name:ident $name:ident [$first:ident $($rest:ident)*]: $typ:ty) => {
        define_builtin_props!(@check_nocb $(#[$meta])* $type_name $name [$($rest)*]: $typ);
    };
    (@check_nocb $(#[$meta:meta])* $type_name:ident $name:ident []: $typ:ty) => {
        $(#[$meta])*
        pub fn $name(self, v: impl Into<$typ>) -> Self {
            self.set($type_name, v.into())
        }
    };

    (@check_nocb_expr $(#[$meta:meta])* $type_name:ident $name:ident [nocb $($rest:ident)*]: $typ:ty) => {};
    (@check_nocb_expr $(#[$meta:meta])* $type_name:ident $name:ident [number $($rest:ident)*]: $typ:ty) => {
        $(#[$meta])*
        pub fn $name<T>(self, v: $crate::ContextValue<T>) -> Self
        where
            T: Into<f64> + 'static,
        {
            self.set($type_name, v.map(|x| x.into() as $typ))
        }
    };
    (@check_nocb_expr $(#[$meta:meta])* $type_name:ident $name:ident [$first:ident $($rest:ident)*]: $typ:ty) => {
        define_builtin_props!(@check_nocb_expr $(#[$meta])* $type_name $name [$($rest)*]: $typ);
    };
    (@check_nocb_expr $(#[$meta:meta])* $type_name:ident $name:ident []: $typ:ty) => {
        $(#[$meta])*
        pub fn $name<T>(self, v: $crate::ContextValue<T>) -> Self
        where
            T: Into<$typ> + 'static,
        {
            self.set($type_name, v.map(Into::into))
        }
    };

    // -------------------------------------------------------------------------
    // unset — generated for all properties
    // -------------------------------------------------------------------------

    (unset: $type_name:ident $name:ident $plain:ident) => {
        define_builtin_props!(unset: $type_name $plain);
    };
    (unset: $type_name:ident $name:ident) => {
        paste::paste! {
            #[doc = "Unsets the `" $name "` property."]
            pub fn [<unset_ $name>](self) -> Self {
                self.set_style_value($type_name, $crate::StyleValue::Unset)
            }
        }
    };

    (expr_unset: $type_name:ident $name:ident $plain:ident) => {
        define_builtin_props!(expr_unset: $type_name $plain);
    };
    (expr_unset: $type_name:ident $name:ident) => {
        paste::paste! {
            #[doc = "Unsets the `" $name "` property."]
            pub fn [<unset_ $name>](self) -> Self {
                self.set($type_name, $crate::StyleValue::Unset)
            }
        }
    };

    // -------------------------------------------------------------------------
    // transition — generated when `tr` flag is present
    // -------------------------------------------------------------------------

    // With flags — check for tr
    (transition: $(#[$meta:meta])* $type_name:ident $name:ident { $($flags:ident),* }) => {
        define_builtin_props!(@check_tr $(#[$meta])* $type_name $name [$($flags)*]);
    };
    // Without flags — never generate
    (transition: $(#[$meta:meta])* $type_name:ident $name:ident) => {};

    (@check_tr $(#[$meta:meta])* $type_name:ident $name:ident [tr $($rest:ident)*]) => {
        paste::paste! {
            #[doc = "Sets a transition for the `" $name "` property."]
            $(#[$meta])*
            pub fn [<transition_ $name>](self, transition: impl Into<Transition>) -> Self {
                self.transition($type_name, transition.into())
            }
        }
    };
    (@check_tr $(#[$meta:meta])* $type_name:ident $name:ident [$first:ident $($rest:ident)*]) => {
        define_builtin_props!(@check_tr $(#[$meta])* $type_name $name [$($rest)*]);
    };
    (@check_tr $(#[$meta:meta])* $type_name:ident $name:ident []) => {};
}

pub struct BuiltinStyle<'a> {
    pub(super) style: &'a Style,
}

define_builtin_props!(
    /// Controls the display type of the view.
    ///
    /// This determines how the view participates in layout.
    DisplayProp display {}: Display {} = Display::Flex,

    /// Sets the positioning scheme for the view, as CSS `position`.
    ///
    /// A view is `Relative` unless set, so every view is the containing block of its absolute
    /// descendants unless it opts out with `Static`. `Position::default()` is taffy's `Static`,
    /// not floem's default.
    ///
    /// A `Sticky` view moves within its nearest scroll container to stay inside it by its
    /// insets, without leaving its parent's content box. It paints in tree order like any other
    /// relatively positioned view, so later siblings paint over it unless it has a z-index. In
    /// a virtual list, a sticky list item goes once its item leaves the materialised range;
    /// a sticky view inside an item works while the item lives.
    PositionProp position {}: Position {} = Position::Relative,

    /// Sets the width of the view.
    ///
    /// Can be specified in pixels, percentages, or auto.
    Width width {tr}: LengthAuto {} = LengthAuto::Auto,

    /// Sets the height of the view.
    ///
    /// Can be specified in pixels, percentages, or auto.
    Height height {tr}: LengthAuto {} = LengthAuto::Auto,

    /// Sets the minimum width of the view.
    ///
    /// The view will not shrink below this width.
    MinWidth min_width {tr}: LengthAuto {} = LengthAuto::Auto,

    /// Sets the minimum height of the view.
    ///
    /// The view will not shrink below this height.
    MinHeight min_height {tr}: LengthAuto {} = LengthAuto::Auto,

    /// Sets the maximum width of the view.
    ///
    /// The view will not grow beyond this width.
    MaxWidth max_width {tr}: LengthAuto {} = LengthAuto::Auto,

    /// Sets the maximum height of the view.
    ///
    /// The view will not grow beyond this height.
    MaxHeight max_height {tr}: LengthAuto {} = LengthAuto::Auto,

    /// Sets the direction of the main axis for flex items.
    ///
    /// Determines whether flex items are laid out in rows or columns.
    FlexDirectionProp flex_direction {}: FlexDirection {} = FlexDirection::Row,

    /// Controls whether flex items wrap to new lines.
    ///
    /// When enabled, items that don't fit will wrap to the next line.
    FlexWrapProp flex_wrap {}: FlexWrap {} = FlexWrap::NoWrap,

    /// Sets the flex grow factor for the flex item.
    ///
    /// Determines how much the item should grow relative to other items.
    FlexGrow flex_grow {number}: f32 {} = 0.0,

    /// Sets the flex shrink factor for the flex item.
    ///
    /// Determines how much the item should shrink relative to other items.
    FlexShrink flex_shrink {number}: f32 {} = 1.0,

    /// Sets the initial main size of a flex item.
    ///
    /// This is the size of the item before free space is distributed.
    FlexBasis flex_basis {tr}: LengthAuto {} = LengthAuto::Auto,

    /// Controls alignment of flex items along the main axis.
    ///
    /// Determines how extra space is distributed between and around items.
    JustifyContentProp justify_content {}: Option<JustifyContent> [JustifyContent] {} = None,

    /// Controls default alignment of grid items along the inline axis.
    ///
    /// Sets the default justify-self value for all items in the container.
    JustifyItemsProp justify_items {}: Option<JustifyItems> [JustifyItems] {} = None,

    /// Controls how the total width and height are calculated.
    ///
    /// Determines whether borders and padding are included in the view's size.
    BoxSizingProp box_sizing {}: Option<BoxSizing> [BoxSizing] {} = None,

    /// Controls individual alignment along the inline axis.
    ///
    /// Overrides the container's justify-items value for this specific item.
    JustifySelf justify_self {}: Option<AlignItems> [AlignItems] {} = None,

    /// Controls alignment of flex items along the cross axis.
    ///
    /// Determines how items are aligned when they don't fill the container's cross axis.
    AlignItemsProp align_items {}: Option<AlignItems> [AlignItems] {} = None,

    /// Controls alignment of wrapped flex lines.
    ///
    /// Only has an effect when flex-wrap is enabled and there are multiple lines.
    AlignContentProp align_content {}: Option<AlignContent> [AlignContent] {} = None,

    /// Defines the line names and track sizing functions of the grid rows.
    ///
    /// Specifies the size and names of the rows in a grid layout.
    GridTemplateRows grid_template_rows {}: Vec<GridTemplateComponent<String>> {} = Vec::new(),

    /// Defines the line names and track sizing functions of the grid columns.
    ///
    /// Specifies the size and names of the columns in a grid layout.
    GridTemplateColumns grid_template_columns {}: Vec<GridTemplateComponent<String>> {} = Vec::new(),

    /// Specifies the size of implicitly-created grid rows.
    ///
    /// Sets the default size for rows that are created automatically.
    GridAutoRows grid_auto_rows {}: Vec<MinMax<MinTrackSizingFunction, MaxTrackSizingFunction>> {} = Vec::new(),

    /// Specifies the size of implicitly-created grid columns.
    ///
    /// Sets the default size for columns that are created automatically.
    GridAutoColumns grid_auto_columns {}: Vec<MinMax<MinTrackSizingFunction, MaxTrackSizingFunction>> {} = Vec::new(),

    /// Controls how auto-placed items get flowed into the grid.
    ///
    /// Determines the direction that grid items are placed when not explicitly positioned.
    GridAutoFlow grid_auto_flow {}: taffy::GridAutoFlow {} = taffy::GridAutoFlow::Row,

    /// Specifies a grid item's location within the grid row.
    ///
    /// Determines which grid rows the item spans.
    GridRow grid_row {}: Line<GridPlacement> {} = Line::default(),

    /// Specifies a grid item's location within the grid column.
    ///
    /// Determines which grid columns the item spans.
    GridColumn grid_column {}: Line<GridPlacement> {} = Line::default(),

    /// Controls individual alignment along the cross axis.
    ///
    /// Overrides the container's align-items value for this specific item.
    AlignSelf align_self {}: Option<AlignItems> [AlignItems] {} = None,

    /// Sets the color of the view's outline.
    ///
    /// The outline is drawn outside the border and doesn't affect layout.
    OutlineColor outline_color {tr}: Brush {} = Brush::Solid(palette::css::TRANSPARENT),

    /// Sets the outline stroke properties.
    ///
    /// Defines the width, style, and other properties of the outline.
    Outline outline {nocb, tr}: Stroke {} = Stroke::new(0.),

    /// Controls the progress/completion of the outline animation.
    ///
    /// Useful for creating animated outline effects.
    OutlineProgress outline_progress {tr}: Pct {} = Pct(100.),

    /// Controls the progress/completion of the border animation.
    ///
    /// Useful for creating animated border effects.
    BorderProgress border_progress {tr}: Pct {} = Pct(100.),

    /// Sets the left border.
    BorderLeft border_left {nocb, tr}: Stroke {} = Stroke::new(0.),
    /// Sets the top border.
    BorderTop border_top {nocb, tr}: Stroke {} = Stroke::new(0.),
    /// Sets the right border.
    BorderRight border_right {nocb, tr}: Stroke {} = Stroke::new(0.),
    /// Sets the bottom border.
    BorderBottom border_bottom {nocb, tr}: Stroke {} = Stroke::new(0.),

    /// Sets the left border color.
    ///
    /// Where no style sets it, that side has the text color, or black if there is none.
    BorderLeftColor border_left_color { tr }: Option<Brush> [Brush] {} = None,
    /// Sets the top border color.
    ///
    /// Where no style sets it, that side has the text color, or black if there is none.
    BorderTopColor border_top_color {  tr }: Option<Brush> [Brush] {} = None,
    /// Sets the right border color.
    ///
    /// Where no style sets it, that side has the text color, or black if there is none.
    BorderRightColor border_right_color { tr }: Option<Brush> [Brush] {} = None,
    /// Sets the bottom border color.
    ///
    /// Where no style sets it, that side has the text color, or black if there is none.
    BorderBottomColor border_bottom_color { tr }: Option<Brush> [Brush] {} = None,

    /// Sets the top-left border radius.
    BorderTopLeftRadius border_top_left_radius { tr }: Length {} = Length::Pt(0.),
    /// Sets the top-right border radius.
    BorderTopRightRadius border_top_right_radius { tr }: Length {} = Length::Pt(0.),
    /// Sets the bottom-left border radius.
    BorderBottomLeftRadius border_bottom_left_radius { tr }: Length {} = Length::Pt(0.),
    /// Sets the bottom-right border radius.
    BorderBottomRightRadius border_bottom_right_radius { tr }: Length {} = Length::Pt(0.),

    /// Sets the left padding.
    PaddingLeft padding_left { tr }: Length {} = Length::Pt(0.),
    /// Sets the top padding.
    PaddingTop padding_top { tr }: Length {} = Length::Pt(0.),
    /// Sets the right padding.
    PaddingRight padding_right { tr }: Length {} = Length::Pt(0.),
    /// Sets the bottom padding.
    PaddingBottom padding_bottom { tr }: Length {} = Length::Pt(0.),

    /// Sets the left margin.
    MarginLeft margin_left { tr }: LengthAuto {} = LengthAuto::Pt(0.),
    /// Sets the top margin.
    MarginTop margin_top { tr }: LengthAuto {} = LengthAuto::Pt(0.),
    /// Sets the right margin.
    MarginRight margin_right { tr }: LengthAuto {} = LengthAuto::Pt(0.),
    /// Sets the bottom margin.
    MarginBottom margin_bottom { tr }: LengthAuto {} = LengthAuto::Pt(0.),

    /// Sets the left offset for positioned views.
    InsetLeft inset_left {tr}: LengthAuto {} = LengthAuto::Auto,

    /// Sets the top offset for positioned views.
    InsetTop inset_top {tr}: LengthAuto {} = LengthAuto::Auto,

    /// Sets the right offset for positioned views.
    InsetRight inset_right {tr}: LengthAuto {} = LengthAuto::Auto,

    /// Sets the bottom offset for positioned views.
    InsetBottom inset_bottom {tr}: LengthAuto {} = LengthAuto::Auto,

    /// Controls whether the view can be the target of mouse events.
    ///
    /// When disabled, mouse events pass through to views behind.
    PointerEventsProp pointer_events {}: Option<PointerEvents> [PointerEvents] { inherited } = None,

    /// Controls the stack order of positioned views.
    ///
    /// This is not a global z-index and will only be used as an override to the sorted order of sibling elements.
    /// If you want a view positioned above others, use an overlay.
    ///
    /// Higher values appear in front of lower values.
    ZIndex z_index {  tr }: Option<i32> [i32] {} = None,

    /// Sets the cursor style when hovering over the view.
    ///
    /// Changes the appearance of the mouse cursor.
    Cursor cursor { }: Option<CursorStyle> [CursorStyle] {} = None,

    /// Sets the text color.
    ///
    /// This property is inherited by child views.
    TextColor color { tr }: Option<Color> [Color] { inherited } = None,

    /// Sets the background color or image.
    ///
    /// Can be a solid color, gradient, or image.
    Background background { tr }: Option<Brush> [Brush] {} = None,

    /// Sets the foreground color or pattern.
    ///
    /// Used for drawing content like icons or shapes.
    Foreground foreground { tr }: Option<Brush> [Brush] {} = None,

    /// Adds one or more drop shadows to the view.
    ///
    /// Can create depth and visual separation effects.
    BoxShadowProp box_shadow {  tr }: SmallVec<[BoxShadow; 3]> {} = SmallVec::new(),

    /// Sets the font size for text content.
    ///
    /// This property is inherited by child views.
    FontSize font_size { nocb, tr }: f64 { inherited } = 14.,

    /// Sets the font family for text content.
    ///
    /// This property is inherited by child views.
    FontFamily font_family { }: Option<String> [String] { inherited } = None,

    /// Sets the font weight (boldness) for text content.
    ///
    /// This property is inherited by child views.
    FontWeight font_weight { }: Option<FontWeightProp> [FontWeightProp] { inherited } = None,

    /// Sets the font style (italic, normal) for text content.
    ///
    /// This property is inherited by child views.
    FontStyle font_style { }: Option<parley::style::FontStyle> [parley::style::FontStyle] { inherited } = None,

    /// Sets the color of the text cursor.
    ///
    /// Visible when text input views have focus.
    CursorColor cursor_color { tr }: Brush {} = Brush::Solid(palette::css::BLACK.with_alpha(0.3)),

    /// Sets the corner radius of text selections.
    ///
    /// Controls how rounded the corners of selected text appear.
    SelectionCornerRadius selection_corner_radius { nocb, tr }: f64 {} = 1.,

    /// Controls whether the view's text can be selected.
    ///
    /// This property is inherited by child views.
    // TODO: rename this TextSelectable
    Selectable selectable {}: bool { inherited } = true,

    /// Controls how overflowed text content is handled.
    ///
    /// Text breaks where its view is given less width than it needs, inside a word that is longer
    /// than the view too. [`text_wrap`](Style::text_wrap) says when that is.
    TextOverflowProp text_overflow {}: TextOverflow { inherited } = TextOverflow::Wrap {
        overflow_wrap: OverflowWrap::BreakWord,
        word_break: WordBreak::Normal,
    },

    /// Sets text alignment within the view.
    ///
    /// Controls horizontal alignment of text content.
    TextAlignProp text_align {}: Option<parley::Alignment> [parley::Alignment] {} = None,

    /// Sets the line height for text content.
    ///
    /// This property is inherited by child views.
    LineHeight line_height { tr }: LineHeightValue { inherited } = LineHeightValue::Normal(1.),

    /// Sets where text's box starts above its first line and ends below its last.
    ///
    /// [`TextBoxEdge::Cap`] centres capitals where the line box would leave them high. This
    /// property is inherited by child views.
    TextBoxEdgeProp text_box_edge {}: TextBoxEdge { inherited } = TextBoxEdge::LineBox,

    /// Sets the band of each line of text whose centre moves onto the centre of the line's box.
    ///
    /// [`TextBoxEdge::Cap`] centres capitals in their line boxes. Only the glyphs move: no box
    /// changes size. This property is inherited by child views.
    TextCenterEdgeProp text_center_edge {}: TextBoxEdge { inherited } = TextBoxEdge::LineBox,

    /// Sets the preferred aspect ratio for the view.
    ///
    /// Maintains width-to-height proportions during layout.
    AspectRatio aspect_ratio {number, tr}: Option<f32> [f32] {} = None,

    /// Controls how replaced content (like images) should be resized to fit its container.
    ///
    /// This property specifies how an image or other replaced element should be resized
    /// to fit within its container while potentially preserving its aspect ratio.
    /// Corresponds to the CSS `object-fit` property.
    ObjectFitProp object_fit {}: ObjectFit {} = ObjectFit::Fill,

    /// Controls where replaced content is anchored inside its content box.
    ///
    /// This property affects paint-time placement for images and other replaced content.
    /// Corresponds to common CSS `object-position` keyword combinations.
    ObjectPositionProp object_position {}: ObjectPosition {} = ObjectPosition::Center,

    /// Sets the gap between columns in grid or flex layouts.
    ///
    /// Creates space between items in the horizontal direction.
    ColumnGap column_gap { tr }: Length {} = Length::Pt(0.),

    /// Sets the gap between rows in grid or flex layouts.
    ///
    /// Creates space between items in the vertical direction.
    RowGap row_gap { tr }: Length {} = Length::Pt(0.),

    /// The thickness of a scroll view's bars, in pixels.
    ///
    /// The bars paint over the content and take no layout space, so content flows under them.
    /// To keep content clear of the vertical bar, give the scroll view `padding_right` of at
    /// least the bar's thickness plus its inset; `padding_bottom` does the same for the
    /// horizontal bar. Content that scrolls toward a bar, such as sideways on a scroll that
    /// scrolls both ways, still passes under the bar until the end of its travel.
    ///
    /// ```rust,ignore
    /// // An 8px bar with content kept clear of it
    /// .scrollbar_width(8.0).padding_right(8.0)
    /// ```
    ///
    /// **Default:** `8px`
    ScrollbarWidth scrollbar_width {tr}: Pt {} = Pt(8.),

    /// How children overflowing their container in X axis should affect layout
    OverflowX overflow_x {}: Overflow {} = Overflow::default(),

    /// How children overflowing their container in Y axis should affect layout
    OverflowY overflow_y {}: Overflow {} = Overflow::default(),

    /// Sets the horizontal scale transform.
    ///
    /// Values less than 100% shrink the view, greater than 100% enlarge it.
    /// Scale is applied last in the transform sequence, after translation and rotation.
    /// The scaling occurs around the anchor point specified by `scale_about`.
    /// Transform order: translate → rotate → scale (matches CSS individual transform properties).
    ScaleX scale_x {tr}: Pct {} = Pct(100.),

    /// Sets the vertical scale transform.
    ///
    /// Values less than 100% shrink the view, greater than 100% enlarge it.
    /// Scale is applied last in the transform sequence, after translation and rotation.
    /// The scaling occurs around the anchor point specified by `scale_about`.
    /// Transform order: translate → rotate → scale (matches CSS individual transform properties).
    ScaleY scale_y {tr}: Pct {} = Pct(100.),

    /// Sets the horizontal translation transform.
    ///
    /// Moves the view left (negative) or right (positive).
    /// Translation is applied first in the transform sequence, in the element's local coordinate space.
    /// This matches CSS individual transform properties behavior.
    /// Transform order: translate → rotate → scale.
    TranslateX translate_x {tr}: Length {} = Length::Pt(0.),

    /// Sets the vertical translation transform.
    ///
    /// Moves the view up (negative) or down (positive).
    /// Translation is applied first in the transform sequence, in the element's local coordinate space.
    /// This matches CSS individual transform properties behavior.
    /// Transform order: translate → rotate → scale.
    TranslateY translate_y {tr}: Length {} = Length::Pt(0.),

    /// Sets the rotation transform angle.
    ///
    /// Positive values rotate clockwise, negative values rotate counter-clockwise.
    /// An angle says its unit: `45.deg()` or `0.5.rad()`. A bare number is not one.
    /// Rotation is applied after translation but before scaling, around the anchor point
    /// specified by `rotate_about`.
    /// Transform order: translate → rotate → scale (matches CSS individual transform properties).
    Rotation rotate {tr}: Angle {} = Angle::Rad(0.0),

    /// Sets the anchor point for rotation transformations.
    ///
    /// Determines the point around which the view rotates. Use predefined constants
    /// like `AnchorAbout::CENTER` or create custom anchor points with pixel or percentage values.
    /// The anchor point is specified in the element's local coordinate space (before any transforms).
    RotateAbout rotate_about {}: AnchorAbout {} = AnchorAbout::CENTER,

    /// Sets the anchor point for scaling transformations.
    ///
    /// Determines the point around which the view scales. Use predefined constants
    /// like `AnchorAbout::CENTER` or create custom anchor points with pixel or percentage values.
    /// The anchor point is specified in the element's local coordinate space (before any transforms).
    /// Transform order: translate → rotate → scale (matches CSS individual transform properties).
    ScaleAbout scale_about {tr}: AnchorAbout {} = AnchorAbout::CENTER,

    /// Sets a custom affine transformation matrix.
    ///
    /// This property allows you to specify an arbitrary 2D affine transformation that will be
    /// applied in addition to the individual transform properties (translate_x, translate_y,
    /// scale_x, scale_y, rotate).
    ///
    /// **Transform application order:**
    /// 1. Individual `translate_x` and `translate_y` properties
    /// 2. Individual `rotate` property
    /// 3. Individual `scale_x` and `scale_y` properties
    /// 4. **This `transform` property (applied last)**
    ///
    /// This matches CSS behavior where individual transform properties are applied before
    /// the `transform` property. The `transform` matrix is applied in the final coordinate
    /// space after all individual transforms.
    ///
    /// **Example:**
    /// ```rust
    /// # use peniko::kurbo::Affine;
    /// # use floem_style::Style;
    /// let _style = Style::new()
    ///     .translate_x(10.0) // Applied first
    ///     .scale(1.5) // Applied second
    ///     .transform(Affine::rotate(0.5)); // Applied last
    /// ```
    Transform transform {tr}: Affine {} = Affine::IDENTITY,

    /// Sets the opacity of the view.
    ///
    /// Values range from 0.0 (fully transparent) to 1.0 (fully opaque).
    /// This affects the entire view including its children.
    Opacity opacity {number, tr}: f32 {} = 1.0,

    /// Sets the selected state of the view.
    ///
    /// This property is inherited by child views.
    Selected set_selected as selected {}: bool { inherited } = false,

    /// Controls the disabled state of the view.
    ///
    /// This property is inherited by child views.
    Disabled set_disabled as disabled {}: bool { inherited } = false,

    /// Controls whether the view can receive focus during navigation such as tab or arrow navigation.
    Focusable set_focus as focus {}: Focus { } = Focus::None,

    /// Makes the view a focus scope: see [`FocusScope`].
    FocusScopeProp focus_scope {}: FocusScope { } = FocusScope::new(),
);

#[deprecated(since = "0.3.0", note = "use `ColumnGap`")]
#[doc(hidden)]
pub type ColGap = ColumnGap;

#[deprecated(since = "0.3.0", note = "use `ColumnGap`")]
#[doc(hidden)]
#[allow(non_upper_case_globals)]
pub const ColGap: ColumnGap = ColumnGap;

impl BuiltinStyle<'_> {
    #[deprecated(since = "0.3.0", note = "use `column_gap`")]
    #[doc(hidden)]
    pub fn col_gap(&self) -> Length {
        self.column_gap()
    }

    #[deprecated(since = "0.3.0", note = "use `selection_corner_radius`")]
    #[doc(hidden)]
    pub fn selection_corer_radius(&self) -> f64 {
        self.selection_corner_radius()
    }
}

impl LayoutProps {
    #[deprecated(since = "0.3.0", note = "use `column_gap`")]
    #[doc(hidden)]
    pub fn col_gap(&self) -> Length {
        self.column_gap()
    }
}
