#![deny(missing_docs)]
#![allow(deprecated)]

use crate::{
    view::ViewId,
    view::{IntoView, View},
};

/// A simple wrapper around another View.
///
/// Wrapping a [View](crate::view::View) with a [`Container`] allows using another
/// set of styles completely separate from the child View that is being wrapped.
#[doc(hidden)]
#[deprecated(
    since = "0.3.0",
    note = "use `Stack::new().children(..)`, with a closure for derived content"
)]
pub struct Container {
    id: ViewId,
}

impl Container {
    fn new(child: impl IntoView) -> Self {
        let id = ViewId::new();
        id.set_children([child.into_view()]);
        Container { id }
    }
}

/// A simple wrapper around another View
///
/// Wrapping a [View](crate::view::View) with a [`Container`] allows using another
/// set of styles completely separate from the child View that is being wrapped.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Stack::new().children(..)`")]
pub fn container<V: IntoView + 'static>(child: V) -> Container {
    Container::new(child)
}

impl View for Container {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Container".into()
    }
}

/// A trait that adds a `container` method to any type that implements `IntoView`. Use [`Stack`](super::Stack) with [`ParentView::children`](crate::ParentView::children).
#[doc(hidden)]
pub trait ContainerExt {
    /// Wrap the view in a container.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `Stack::new().children(..)`")]
    fn container(self) -> Container;
}

impl<T: IntoView + 'static> ContainerExt for T {
    fn container(self) -> Container {
        Container::new(self)
    }
}
