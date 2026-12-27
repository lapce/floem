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
///     Button::new().children("Show Dialog").on_click(move |_| show_dialog.set(true)),
///     Overlay::new().children(move || {
///         let visible = show_dialog.get();
///         Stack::vertical().children((
///             Label::new("This is a dialog!"),
///             Button::new().children("Close").on_click(move |_| show_dialog.set(false)),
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
/// - The overlay keeps its place in its parent's layout. To place its content by the window, give
///   the content `fixed()`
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
        let id = ViewId::new();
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
