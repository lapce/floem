#![deny(missing_docs)]
use crate::{IntoView, ParentView, View, ViewId, style_class, views::Decorators};

style_class!(
    /// The style class that is applied to buttons.
    pub ButtonClass
);

/// Creates a new simple [Button] view with the default [ButtonClass] style.
///
/// ### Examples
/// ```rust
/// # use floem::views::Button;
/// # use floem::prelude::{*, palette::css};
/// # use floem::views::Decorators;
/// # use floem::style::CursorStyle;
/// // Basic usage
/// let button1 = Button::new().children("Click me").on_click(move |_| println!("Button1 clicked!"));
/// let button2 = Button::new().children("Click me").on_click(move |_| println!("Button2 clicked!"));
/// // Apply styles for the button
/// let styled = Button::new().children("Click me")
///     .on_click(|_| println!("Styled button clicked!"))
///     .style(|s| s
///         .border(1.0)
///         .border_radius(10.0)
///         .padding(10.0)
///         .background(css::YELLOW_GREEN)
///         .color(css::DARK_GREEN)
///         .cursor(CursorStyle::Pointer)
///         .active(|s| s.color(css::WHITE).background(css::RED))
///         .hover(|s| s.background(Color::from_rgb8(244, 67, 54)))
///         .focus_visible(|s| s.border(2.).border_color(css::BLUE))
///     );
/// ```
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Button::new().children(..)`")]
pub fn button<V: IntoView + 'static>(child: V) -> Button {
    Button::new().children(child)
}

/// A simple Button view. See [`Button::new`].
pub struct Button {
    id: ViewId,
}

impl View for Button {
    fn id(&self) -> ViewId {
        self.id
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
    }
}

impl Button {
    /// Creates a [Button] with no children; [`ParentView`] calls add its content.
    ///
    /// ### Examples
    /// ```rust
    /// # use floem::views::Button;
    /// # use floem::prelude::{*, palette::css};
    /// # use floem::views::Decorators;
    /// # use floem::style::CursorStyle;
    /// // Basic usage
    /// let button1 = Button::new().children("Click me").on_click(move |_| println!("Button1 clicked!"));
    /// let button2 = Button::new().children("Click me").on_click(move |_| println!("Button2 clicked!"));
    /// // Apply styles for the button
    /// let styled = Button::new().children("Click me")
    ///     .on_click(|_| println!("Styled button clicked!"))
    ///     .style(|s| s
    ///         .border(1.0)
    ///         .border_radius(10.0)
    ///         .padding(10.0)
    ///         .background(css::YELLOW_GREEN)
    ///         .color(css::DARK_GREEN)
    ///         .cursor(CursorStyle::Pointer)
    ///         .active(|s| s.color(css::WHITE).background(css::RED))
    ///         .hover(|s| s.background(Color::from_rgb8(244, 67, 54)))
    ///         .focus_visible(|s| s.border(2.).border_color(css::BLUE))
    ///     );
    /// ```
    ///
    /// ### Reactivity
    /// Button's label is not reactive. For reactive content, add a reactive view as a child, or
    /// use [`ParentView::children`] with a closure.
    pub fn new() -> Self {
        Button { id: ViewId::new() }.class(ButtonClass)
    }

    /// Runs `action` when the button is clicked.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `on_click(|_| ..)`")]
    pub fn action(self, mut action: impl FnMut() + 'static) -> Self {
        self.on_click(move |_| action())
    }
}

impl Default for Button {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentView for Button {}

/// A trait that adds a `button` method to any type that implements `IntoView`. Use [`Button::new`] with [`ParentView::children`].
#[doc(hidden)]
pub trait ButtonExt {
    /// Create a [Button] from the parent.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `Button::new().children(..)`")]
    fn button(self) -> Button;
}
impl<T: IntoView + 'static> ButtonExt for T {
    fn button(self) -> Button {
        Button::new().children(self)
    }
}
