#![deny(missing_docs)]
#![allow(deprecated)]

use floem_reactive::{Scope, UpdaterEffect};

use crate::{
    context::UpdateCx,
    view::ViewId,
    view::{IntoView, View},
    window::handle::with_root_current,
};

/// A simple wrapper around another View.
///
/// Wrapping a [View](crate::view::View) with a [`Container`] allows using another
/// set of styles completely separate from the child View that is being wrapped.
#[deprecated(
    since = "0.3.0",
    note = "use `Stack::new().children(..)`, with a closure for derived content"
)]
pub struct Container {
    id: ViewId,
    child_scope: Scope,
}

impl Container {
    /// Creates a new container wrapping the given child view.
    ///
    /// ## Example
    /// ```rust
    /// # #![allow(deprecated)]
    /// use floem::views::{Container, Label};
    ///
    /// let wrapped = Container::new(Label::new("Content"));
    /// ```
    #[deprecated(since = "0.3.0", note = "use `Stack::new().children(..)`")]
    pub fn new(child: impl IntoView) -> Self {
        let id = ViewId::new();
        id.set_children([child.into_view()]);
        Container {
            id,
            child_scope: Scope::current(),
        }
    }

    /// Creates a new container with derived (reactive) content.
    ///
    /// The content function is called initially and re-called whenever
    /// its reactive dependencies change, replacing the container's child.
    ///
    /// ## Example
    /// ```rust
    /// # #![allow(deprecated)]
    /// use floem::prelude::*;
    /// use floem::views::{Container, Label};
    ///
    /// let count = RwSignal::new(0);
    ///
    /// Container::derived(move || {
    ///     Label::new(move || format!("Count: {}", count.get()))
    /// });
    /// ```
    #[deprecated(
        since = "0.3.0",
        note = "use `Stack::new().children(..)` with a closure"
    )]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn derived<CF, IV>(content: CF) -> Self
    where
        CF: Fn() -> IV + 'static,
        IV: IntoView + 'static,
    {
        let id = ViewId::new();
        let content_fn = Box::new(
            Scope::current().enter_child(move |_| with_root_current(id, || content().into_view())),
        );

        let (child, child_scope) = UpdaterEffect::new(
            move || content_fn(()),
            move |(new_view, new_scope)| {
                let old_child = id.children();
                id.set_children([new_view]);
                id.update_state((old_child, new_scope));
            },
        );

        id.set_children([child]);
        Container { id, child_scope }
    }

    /// Creates a new container with a specific ViewId wrapping the given child view.
    ///
    /// This is useful when you need to control the ViewId for lazy view creation.
    #[deprecated(
        since = "0.3.0",
        note = "use `Stack::new().children(..)` with `.view_ref(r)`"
    )]
    pub fn with_id(id: ViewId, child: impl IntoView) -> Self {
        id.set_children([child.into_view()]);
        Container {
            id,
            child_scope: Scope::current(),
        }
    }
}

/// A simple wrapper around another View
///
/// Wrapping a [View](crate::view::View) with a [`Container`] allows using another
/// set of styles completely separate from the child View that is being wrapped.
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

    fn update(&mut self, cx: &mut UpdateCx, state: Box<dyn std::any::Any>) {
        if let Ok(val) = state.downcast::<(Vec<ViewId>, Scope)>() {
            let old_child_scope = self.child_scope;
            let (old_children, child_scope) = *val;
            self.child_scope = child_scope;
            for child in old_children {
                cx.window_state.remove_view(child);
            }
            old_child_scope.dispose();
            self.id.request_all();
        }
    }
}

/// A trait that adds a `container` method to any type that implements `IntoView`. Use [`Stack`](super::Stack) with [`ParentView::children`](crate::ParentView::children).
pub trait ContainerExt {
    /// Wrap the view in a container.
    #[deprecated(since = "0.3.0", note = "use `Stack::new().children(..)`")]
    fn container(self) -> Container;
}

impl<T: IntoView + 'static> ContainerExt for T {
    fn container(self) -> Container {
        Container::new(self)
    }
}

#[cfg(test)]
#[allow(deprecated)]
mod tests {
    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

    use super::Container;
    use crate::{
        HasViewId,
        headless::{HeadlessHarness, LeakOnPanic, TestRoot},
        message::CURRENT_RUNNING_VIEW_HANDLE,
        views::{Decorators, Empty},
    };

    #[test]
    fn a_derived_container_rebuilt_while_another_window_is_current_builds_into_its_own() {
        let size = RwSignal::new(10.0);
        let root_a = TestRoot::new();
        let container = Container::derived(move || {
            let size = size.get();
            Empty::new().style(move |s| s.size(size, size))
        });
        let container_id = container.view_id();
        let mut harness_a = LeakOnPanic::new(HeadlessHarness::new_with_size(
            root_a, container, 100.0, 100.0,
        ));
        harness_a.rebuild();
        let root_b = TestRoot::new();
        let mut harness_b = LeakOnPanic::new(HeadlessHarness::new_with_size(
            root_b,
            Empty::new(),
            100.0,
            100.0,
        ));
        harness_b.rebuild();

        CURRENT_RUNNING_VIEW_HANDLE.with_borrow_mut(|current| *current = Some(harness_b.root_id()));
        size.set(20.0);

        let child = container_id.children()[0];
        assert_eq!(
            child.root(),
            harness_a.root_id(),
            "the rebuilt child belongs to the container's window"
        );
        harness_a.rebuild();
        let rect = harness_a.get_layout_rect(child);
        assert_eq!(
            (rect.width(), rect.height()),
            (20.0, 20.0),
            "the rebuilt child is laid out in the container's window"
        );
    }
}
