//! Custom styling traits for view-specific styling capabilities.
//!
//! This module provides traits that allow views to have specialized styling methods
//! beyond the basic Style properties:
//!
//! - [`CustomStyle`] - Base trait for defining custom style types
//! - [`CustomStylable`] - Trait for views that can accept custom styling

use floem_reactive::UpdaterEffect;

use crate::view::{IntoView, View};

use super::CustomStyle;

/// A trait that enables views to accept custom styling beyond the standard Style properties.
///
/// This trait allows specific view types to provide their own specialized styling methods
/// that are tailored to their functionality. For example, a label might have custom
/// selection styling, or a button might have custom press animations.
///
/// # Type Parameters
///
/// * `S` - The custom style type associated with this view (e.g., `LabelCustomStyle`)
///
/// # Example
///
/// ```rust
/// use floem::prelude::*;
/// use floem::style::CustomStylable;
/// use palette::css;
///
/// // Using custom styling on a view that implements CustomStylable
/// Label::new("Hello World")
///     .custom_style(|s: LabelCustomStyle| {
///         s.selection_color(css::BLUE)
///          .selectable(false)
///     });
/// ```
pub trait CustomStylable<S: CustomStyle + 'static>: IntoView<V = Self::DV> + Sized {
    /// The view type that this custom stylable converts to.
    type DV: View;

    /// Applies custom styling to the view with access to specialized custom style methods.
    ///
    /// This method allows you to use custom styling methods that are specific to this
    /// view type, going beyond the standard styling properties available on all views.
    ///
    /// # Parameters
    ///
    /// * `style` - A closure that takes the custom style type and returns the modified style
    ///
    /// # Implementation Note
    ///
    /// For trait implementors: Don't implement this method yourself, just use the trait's
    /// default implementation. The default implementation properly handles style registration
    /// and updates.
    ///
    /// # Example
    ///
    /// ```rust
    /// use floem::prelude::*;
    /// use floem::style::CustomStylable;
    ///
    /// // Custom styling with theme integration
    /// Label::new("Status")
    ///     .custom_style(|s: LabelCustomStyle| {
    ///         s.selection_color(Color::from_rgb8(100, 150, 255))
    ///          .selectable(true)
    ///     });
    /// ```
    #[cfg_attr(debug_assertions, track_caller)]
    fn custom_style(self, style: impl Fn(S) -> S + 'static) -> Self::DV {
        let view = self.into_view();
        let id = view.id();
        let view_state = id.state();
        let offset = view_state.borrow_mut().style.next_offset();
        let style = UpdaterEffect::new(
            move || style(S::default()),
            move |style| id.update_style(offset, style.into()),
        );
        view_state.borrow_mut().style.push(style.into());
        view
    }
}
