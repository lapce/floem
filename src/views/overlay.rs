//! Declarative overlay view that renders content above all other views.
//!
//! This module provides a declarative overlay that automatically manages
//! the overlay lifecycle, without requiring manual `add_overlay`/`remove_overlay` calls.

use floem_reactive::Scope;

use crate::{
    style::Style,
    view::{ParentView, View, ViewId},
};

/// A declarative overlay that renders content above all other views.
///
/// The overlay content remains in the view tree as a child of this view,
/// maintaining proper parent-child lifetime semantics. Floem reparents overlay
/// nodes in the box tree to the window root so they participate in normal
/// z-index ordering above regular content.
///
/// Visibility can be controlled through styles on the content itself.
///
/// ## Example
/// ```rust
/// use floem::prelude::*;
/// use floem::views::{Label, Overlay, Decorators};
///
/// let show_dialog = RwSignal::new(false);
///
/// Stack::vertical().children((
///     Button::new().children("Show Dialog").action(move || show_dialog.set(true)),
///     Overlay::new().children(move || {
///         let visible = show_dialog.get();
///         Stack::vertical().children((
///             Label::derived(|| "This is a dialog!".to_string()),
///             Button::new().children("Close").action(move || show_dialog.set(false)),
///         ))
///         .style(move |s| {
///             s.apply_if(!visible, |s| s.hide())
///                 .background(Color::WHITE)
///                 .padding(20)
///                 .border_radius(8)
///         })
///     }),
/// ));
/// ```
///
/// ## Notes
/// - The overlay is positioned absolutely at the window level
/// - Overlay uses a default `z-index: 1` so it sorts above non-overlay content
/// - You can style the overlay content using the view returned by `Overlay::new().children(...)`
/// - The overlay is automatically removed when this view is cleaned up
pub struct Overlay {
    id: ViewId,
    scope: Scope,
}

impl Overlay {
    /// Creates an overlay with no children; [`ParentView`] calls add its content.
    ///
    /// # Example
    /// ```rust
    /// use floem::prelude::*;
    /// use floem::views::Overlay;
    ///
    /// Overlay::new().children("Static overlay content");
    /// ```
    pub fn new() -> Self {
        Self::with_id(ViewId::new())
    }

    /// Creates a new overlay with no child.
    #[deprecated(since = "0.3.0", note = "use `Overlay::new()`")]
    pub fn base() -> Self {
        let id = ViewId::new();
        Self::with_id(id)
    }

    /// Creates a new overlay whose child will dynamically update in response to signal changes.
    #[deprecated(
        since = "0.3.0",
        note = "use `Overlay::new().children(..)` with a closure"
    )]
    pub fn new_dyn<CF, V>(child_fn: CF) -> Self
    where
        CF: Fn() -> V + 'static,
        V: crate::IntoView + 'static,
    {
        Self::with_id(ViewId::new()).children(child_fn)
    }

    /// Creates a new empty overlay with a specific ViewId.
    ///
    /// This is useful when you need to control the ViewId for the overlay.
    ///
    /// # Arguments
    /// * `id` - The ViewId to use for this overlay
    pub fn with_id(id: ViewId) -> Self {
        let scope = Scope::current().create_child();
        id.register_overlay();
        Overlay { id, scope }
    }
}

impl Default for Overlay {
    fn default() -> Self {
        Self::new()
    }
}

impl View for Overlay {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<Style> {
        Some(Style::new().z_index(1))
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Overlay".into()
    }
}

impl ParentView for Overlay {
    fn scope(&self) -> Option<Scope> {
        Some(self.scope)
    }
}

/// A trait that adds an `overlay` method to any type that implements `IntoView`. Use [`Overlay::new`] with [`ParentView::children`].
pub trait OverlayExt {
    /// Wrap the view in an overlay.
    #[deprecated(since = "0.3.0", note = "use `Overlay::new().children(..)`")]
    fn overlay(self) -> Overlay;
}

impl<T: crate::IntoView + 'static> OverlayExt for T {
    fn overlay(self) -> Overlay {
        Overlay::new().children(self)
    }
}
