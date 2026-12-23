use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

use super::ViewId;

/// A handle to a view, filled with the view's [`ViewId`] once the view exists.
///
/// Make one with [`ViewRef::new`], hand it to the view with
/// [`Decorators::view_ref`](crate::views::Decorators::view_ref), and read the id with
/// [`get`](Self::get) when it is needed, for example to focus or scroll to the view.
/// It is cleared when the view is removed or disposed. A ref given to a second view
/// holds the newest one.
///
/// It lives in the reactive scope it is created in.
///
/// ```rust
/// # use floem::prelude::*;
/// # use floem::views::Empty;
/// fn view() -> impl IntoView {
///     let input = ViewRef::new();
///     Stack::vertical().children((
///         Empty::new().style(|s| s.focusable()).view_ref(input),
///         Button::new().children("Focus").on_click(move |_| {
///             if let Some(id) = input.get_untracked() {
///                 id.request_focus();
///             }
///         }),
///     ))
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewRef(RwSignal<Option<ViewId>>);

impl ViewRef {
    /// An empty handle.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new() -> Self {
        Self(RwSignal::new(None))
    }

    /// The view's id, if it exists. Tracked: an effect reading it reruns when it is set
    /// or cleared.
    pub fn get(&self) -> Option<ViewId> {
        self.0.try_get().flatten()
    }

    /// The view's id, if it exists, without tracking.
    pub fn get_untracked(&self) -> Option<ViewId> {
        self.0.try_get_untracked().flatten()
    }

    pub(crate) fn set(&self, id: ViewId) {
        self.0.try_update(|held| *held = Some(id));
    }

    pub(crate) fn clear(&self, id: ViewId) {
        if self.get_untracked() == Some(id) {
            self.0.try_update(|held| *held = None);
        }
    }
}

impl Default for ViewRef {
    #[cfg_attr(debug_assertions, track_caller)]
    fn default() -> Self {
        Self::new()
    }
}
