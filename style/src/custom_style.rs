//! The custom style trait: a typed wrapper around [`Style`] for one kind of view.

use std::rc::Rc;

use super::responsive::ScreenSize;

use super::{
    NthChild, StructuralSelector, Style, StyleClass, StyleProp, StyleSelector, Transition,
};

/// A trait for custom styling of specific view types.
///
/// This trait allows views to have specialized styling methods beyond the basic Style properties.
/// Each implementing type provides custom styling capabilities for a particular view type.
///
/// # Example
/// ```rust
/// use floem_style::{CustomStyle, Style, style_class};
/// use peniko::color::palette::css;
///
/// style_class!(pub CardClass);
///
/// #[derive(Default, Clone)]
/// pub struct CardStyle(Style);
///
/// impl From<CardStyle> for Style {
///     fn from(s: CardStyle) -> Style {
///         s.0
///     }
/// }
///
/// impl From<Style> for CardStyle {
///     fn from(s: Style) -> CardStyle {
///         CardStyle(s)
///     }
/// }
///
/// impl CustomStyle for CardStyle {
///     type StyleClass = CardClass;
/// }
///
/// let card = CardStyle::default().hover(|s| s.style(|s| s.background(css::BLUE)));
/// let _style: Style = card.into();
/// ```
pub trait CustomStyle: Default + Clone + Into<Style> + From<Style> {
    /// The CSS class associated with this custom style type.
    type StyleClass: StyleClass;

    /// Applies standard styling methods to this custom style.
    ///
    /// This method allows you to use any of the standard Style methods while working
    /// within a custom style context.
    ///
    /// # Example
    /// ```rust
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # use peniko::color::palette::css;
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// # let my_style = MyStyle::default();
    /// my_style.style(|s| s.padding(10.0).background(css::RED))
    /// # ;
    /// ```
    fn style(self, style: impl FnOnce(Style) -> Style) -> Self {
        let self_style = self.into();
        let new = style(self_style);
        new.into()
    }

    /// Applies custom styling when the element is hovered.
    ///
    /// This method allows you to define how the custom style should change
    /// when the mouse hovers over the element.
    ///
    /// # Example
    /// ```rust
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # use peniko::color::palette::css;
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// # let my_style = MyStyle::default();
    /// my_style.hover(|s| s.style(|s| s.background(css::BLUE)))
    /// # ;
    /// ```
    fn hover(self, style: impl FnOnce(Self) -> Self) -> Self {
        let self_style: Style = self.into();
        let new = self_style.selector(StyleSelector::Hover, |_| style(Self::default()).into());
        new.into()
    }

    /// Applies custom styling when the element has keyboard focus.
    ///
    /// This method allows you to define how the custom style should change
    /// when the element gains keyboard focus.
    ///
    /// # Example
    /// ```rust
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # use peniko::color::palette::css;
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// # let my_style = MyStyle::default();
    /// my_style.focus(|s| s.style(|s| s.background(css::GREEN)))
    /// # ;
    /// ```
    fn focus(self, style: impl FnOnce(Self) -> Self) -> Self {
        let self_style: Style = self.into();
        let new = self_style.selector(StyleSelector::Focus, |_| style(Self::default()).into());
        new.into()
    }

    /// Similar to the `:focus-visible` css selector, this style only activates when tab navigation is used.
    fn focus_visible(self, style: impl FnOnce(Self) -> Self) -> Self {
        let self_style: Style = self.into();
        let new = self_style.selector(StyleSelector::FocusVisible, |_| {
            style(Self::default()).into()
        });
        new.into()
    }

    /// Similar to the `:focus-within` css selector, this style activates when this
    /// view or any descendant is in the focus path.
    fn focus_within(self, style: impl FnOnce(Self) -> Self) -> Self {
        let self_style: Style = self.into();
        let new = self_style.selector(StyleSelector::FocusWithin, |_| {
            style(Self::default()).into()
        });
        new.into()
    }

    /// Similar to the `:first-child` css selector.
    fn first_child(self, style: impl FnOnce(Self) -> Self) -> Self {
        let self_style: Style = self.into();
        let new = self_style.structural_selector(StructuralSelector::FirstChild, |_| {
            style(Self::default()).into()
        });
        new.into()
    }

    /// Similar to the `:last-child` css selector.
    fn last_child(self, style: impl FnOnce(Self) -> Self) -> Self {
        let self_style: Style = self.into();
        let new = self_style.structural_selector(StructuralSelector::LastChild, |_| {
            style(Self::default()).into()
        });
        new.into()
    }

    /// Similar to the `:nth-child(...)` css selector.
    fn nth_child(self, nth: NthChild, style: impl FnOnce(Self) -> Self) -> Self {
        let self_style: Style = self.into();
        let new = self_style.structural_selector(StructuralSelector::NthChild(nth), |_| {
            style(Self::default()).into()
        });
        new.into()
    }

    /// Applies custom styling when the element is in a selected state.
    ///
    /// This method allows you to define how the custom style should change
    /// when the element is selected.
    ///
    /// # Example
    /// ```rust
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # use peniko::color::palette::css;
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// # let my_style = MyStyle::default();
    /// my_style.selected(|s| s.style(|s| s.background(css::ORANGE)))
    /// # ;
    /// ```
    fn selected(self, style: impl FnOnce(Self) -> Self) -> Self {
        let self_style: Style = self.into();
        let new = self_style.selector(StyleSelector::Selected, |_| style(Self::default()).into());
        new.into()
    }

    /// Applies custom styling when the element is disabled.
    ///
    /// This method allows you to define how the custom style should change
    /// when the element is in a disabled state.
    ///
    /// # Example
    /// ```rust
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # use peniko::color::palette::css;
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// # let my_style = MyStyle::default();
    /// my_style.disabled(|s| s.style(|s| s.background(css::GRAY)))
    /// # ;
    /// ```
    fn disabled(self, style: impl FnOnce(Self) -> Self) -> Self {
        let self_style: Style = self.into();
        let new = self_style.selector(StyleSelector::Disabled, |_| style(Self::default()).into());
        new.into()
    }

    /// Applies custom styling when the application is in dark mode.
    ///
    /// This method allows you to define how the custom style should change
    /// when the application switches to dark mode.
    ///
    /// # Example
    /// ```rust
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # use peniko::color::palette::css;
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// # let my_style = MyStyle::default();
    /// my_style.dark_mode(|s| s.style(|s| s.background(css::WHITE)))
    /// # ;
    /// ```
    fn dark_mode(self, style: impl FnOnce(Self) -> Self) -> Self {
        let self_style: Style = self.into();
        let new = self_style.selector(StyleSelector::DarkMode, |_| style(Self::default()).into());
        new.into()
    }

    /// Applies custom styling when the element is being actively pressed.
    ///
    /// This method allows you to define how the custom style should change
    /// when the element is being actively pressed (e.g., mouse button down).
    ///
    /// # Example
    /// ```rust
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # use peniko::color::palette::css;
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// # let my_style = MyStyle::default();
    /// my_style.active(|s| s.style(|s| s.background(css::RED)))
    /// # ;
    /// ```
    fn active(self, style: impl FnOnce(Self) -> Self) -> Self {
        let self_style: Style = self.into();
        let new = self_style.selector(StyleSelector::Active, |_| style(Self::default()).into());
        new.into()
    }

    /// Applies custom styling that activates at specific screen sizes (responsive design).
    ///
    /// This method allows you to define how the custom style should change
    /// based on the screen size, enabling responsive custom styling.
    ///
    /// # Example
    /// ```rust
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # use peniko::color::palette::css;
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// # let my_style = MyStyle::default();
    /// # use floem_style::responsive::ScreenSize;
    /// my_style.responsive(ScreenSize::SM, |s| s.style(|s| s.background(css::PURPLE)))
    /// # ;
    /// ```
    fn responsive(self, size: ScreenSize, style: impl FnOnce(Self) -> Self) -> Self {
        let over = style(Self::default());
        let over_style: Style = over.into();
        let mut self_style: Style = self.into();
        self_style = self_style.responsive(size, |_| over_style);
        self_style.into()
    }

    /// Applies custom styling when window width is at least `min`.
    fn min_window_width(self, min: impl Into<super::Pt>, style: impl FnOnce(Self) -> Self) -> Self {
        let over = style(Self::default());
        let over_style: Style = over.into();
        let self_style: Style = self.into();
        self_style.min_window_width(min, |_| over_style).into()
    }

    /// Applies custom styling when window width is at most `max`.
    fn max_window_width(self, max: impl Into<super::Pt>, style: impl FnOnce(Self) -> Self) -> Self {
        let over = style(Self::default());
        let over_style: Style = over.into();
        let self_style: Style = self.into();
        self_style.max_window_width(max, |_| over_style).into()
    }

    /// Applies custom styling when window width is within `[min, max]` (inclusive).
    fn window_width_range(
        self,
        min: impl Into<super::Pt>,
        max: impl Into<super::Pt>,
        style: impl FnOnce(Self) -> Self,
    ) -> Self {
        let over = style(Self::default());
        let over_style: Style = over.into();
        let self_style: Style = self.into();
        self_style
            .window_width_range(min, max, |_| over_style)
            .into()
    }

    /// Conditionally applies custom styling based on a boolean condition.
    ///
    /// This method allows you to apply custom styling only when a condition is true,
    /// providing a convenient way to chain conditional styling operations.
    ///
    /// # Example
    /// ```rust
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # use peniko::color::palette::css;
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// # let my_style = MyStyle::default();
    /// # let is_highlighted = true;
    /// my_style.apply_if(is_highlighted, |s| s.style(|s| s.background(css::YELLOW)))
    /// # ;
    /// ```
    fn apply_if(self, cond: bool, style: impl FnOnce(Self) -> Self) -> Self {
        if cond { style(self) } else { self }
    }

    /// Conditionally applies custom styling based on an optional value.
    ///
    /// This method allows you to apply custom styling only when an optional value is Some,
    /// passing the unwrapped value to the styling function.
    ///
    /// # Example
    /// ```rust
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # use peniko::color::palette::css;
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// # let my_style = MyStyle::default();
    /// # let maybe_color = Some(css::BLUE);
    /// my_style.apply_opt(maybe_color, |s, color| s.style(|s| s.background(color)))
    /// # ;
    /// ```
    fn apply_opt<T>(self, opt: Option<T>, f: impl FnOnce(Self, T) -> Self) -> Self {
        if let Some(t) = opt { f(self, t) } else { self }
    }

    /// Sets a transition animation for a specific custom style property.
    ///
    /// This method allows you to animate changes to custom style properties,
    /// creating smooth transitions when the property values change.
    ///
    /// # Example
    /// ```rust
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # use peniko::color::palette::css;
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// # let my_style = MyStyle::default();
    /// # use std::time::Duration;
    /// // Note: Actual property types vary by custom style implementation
    /// # let _ = my_style;
    /// ```
    fn transition<P: StyleProp>(self, _prop: P, transition: Transition) -> Self {
        let mut self_style: Style = self.into();
        self_style
            .map_mut()
            .insert(P::prop_ref().info().transition_key, Rc::new(transition));
        self_style.into()
    }
}
