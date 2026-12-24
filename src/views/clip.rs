#![deny(missing_docs)]

use taffy::Overflow;

use crate::{
    style::Style,
    view::{IntoView, ParentView, View, ViewId},
};

/// A wrapper around a child View that clips painting so the child does not show outside of the viewport.
///
/// This can be useful for limiting child painting, including for rounded borders using border radius.
pub struct Clip {
    id: ViewId,
}

impl Clip {
    /// Creates a clip view with no children; [`ParentView`] calls add them.
    ///
    /// ## Example
    /// ```rust
    /// use floem::prelude::*;
    /// use floem::views::Clip;
    ///
    /// let clipped = Clip::new().children(Label::new("Clipped content"));
    /// ```
    pub fn new() -> Self {
        Clip { id: ViewId::new() }
    }
}

impl Default for Clip {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentView for Clip {}

/// A clip is a wrapper around a child View that will clip the painting of the child so that it does not show outside of the viewport of the [`Clip`].
///
/// This can be useful for limiting child painting, including for rounded borders using border radius.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Clip::new().children(..)`")]
pub fn clip<V: IntoView + 'static>(child: V) -> Clip {
    Clip::new().children(child)
}

impl View for Clip {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<crate::style::Style> {
        Some(
            Style::new()
                .overflow_x(Overflow::Clip)
                .overflow_y(Overflow::Clip),
        )
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Clip".into()
    }
}

/// A trait that adds a `clip` method to any type that implements `IntoView`. Use [`Clip::new`] with [`ParentView::children`].
#[doc(hidden)]
pub trait ClipExt {
    /// Wrap the view in a clip view.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `Clip::new().children(..)`")]
    fn clip(self) -> Clip;
}

impl<T: IntoView + 'static> ClipExt for T {
    fn clip(self) -> Clip {
        Clip::new().children(self)
    }
}
