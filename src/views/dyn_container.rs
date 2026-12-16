use std::marker::PhantomData;
use std::rc::Rc;

use floem_reactive::Scope;

use crate::{
    IntoView, ViewId,
    call_site::CallSite,
    view::{AnyView, ChildReplacer, View},
    window::handle::with_root_current,
};

/// A [`DynamicContainer`] for one signal: use [`ParentView::stateful_children`](crate::ParentView::stateful_children)
/// or [`ParentView::children`](crate::ParentView::children) with a closure.
#[deprecated(
    since = "0.3.0",
    note = "use `Stack::new().stateful_children(..)`, or `children` with a closure"
)]
#[macro_export]
macro_rules! dyn_view {
    ($signal:ident, $new:ident => $body:expr) => {
        dyn_container(
            move || {
                use floem::reactive::SignalGet;
                $signal.get()
            },
            move |$new| $body,
        )
    };

    ($signal:ident => $body:expr) => {
        dyn_container(
            move || {
                use floem::reactive::SignalGet;
                $signal.get()
            },
            move |$signal| $body,
        )
    };
}

/// A container for a dynamically updating View. See [`DynamicContainer::new`].
///
/// `Stack::new().stateful_children(update_view, child_fn)` builds the same tree and behaves the
/// same way; see [`ParentView::stateful_children`](crate::ParentView::stateful_children).
#[deprecated(
    since = "0.3.0",
    note = "use `Stack::new().stateful_children(..)`, or `children` with a closure"
)]
pub struct DynamicContainer<T: 'static> {
    id: ViewId,
    value: PhantomData<fn() -> T>,
}

#[allow(deprecated)]
impl<T: 'static> DynamicContainer<T> {
    /// A container for a dynamically updating View. When `update_view`'s value changes,
    /// `child_fn` builds the new child at once; the old child plays its remove animations and
    /// stays until they end, then the newest child goes in and plays its create animations (see
    /// [`ParentView::children`](crate::ParentView::children)).
    ///
    /// ## Example
    /// ```
    /// # #![allow(deprecated)]
    /// use floem::{
    ///     reactive::{RwSignal, SignalGet, SignalUpdate},
    ///     views::{Decorators, DynamicContainer, Label, Stack, ToggleButton, ToggleChanged},
    ///     IntoView, ParentView, View,
    /// };
    ///
    /// #[derive(Clone)]
    /// enum ViewSwitcher {
    ///     One,
    ///     Two,
    /// }
    ///
    /// fn app_view() -> impl View {
    ///     let view = RwSignal::new(ViewSwitcher::One);
    ///     Stack::vertical().children((
    ///         ToggleButton::new(true)
    ///             .on_event_stop(ToggleChanged::listener(), move |_cx, is_on| {
    ///                 if *is_on {
    ///                     view.update(|val| *val = ViewSwitcher::One);
    ///                 } else {
    ///                     view.update(|val| *val = ViewSwitcher::Two);
    ///                 }
    ///             })
    ///             .style(|s| s.margin_bottom(20)),
    ///         DynamicContainer::new(
    ///             move || view.get(),
    ///             move |value| match value {
    ///                 ViewSwitcher::One => Label::new("One").into_any(),
    ///                 ViewSwitcher::Two => Stack::vertical().children((Label::new("Stacked"), Label::new("Two"))).into_any(),
    ///             },
    ///         ),
    ///     ))
    ///     .style(|s| {
    ///         s.width_full()
    ///             .height_full()
    ///             .items_center()
    ///             .justify_center()
    ///             .row_gap(10)
    ///     })
    /// }
    /// ```
    #[deprecated(
        since = "0.3.0",
        note = "use `Stack::new().stateful_children(..)`, or `children` with a closure"
    )]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<CF: Fn(T) -> IV + 'static, IV: IntoView>(
        update_view: impl Fn() -> T + 'static,
        child_fn: CF,
    ) -> Self {
        let id = ViewId::new();
        let call = id.add_child_call();
        let site = CallSite::caller();
        id.in_child_call_scope(call, || {
            let child_fn = Scope::current()
                .enter_child(move |value: T| with_root_current(id, || child_fn(value).into_any()));
            let child_fn: Rc<dyn Fn(T) -> (AnyView, Scope)> = Rc::new(child_fn);
            let replacer = ChildReplacer::new(id, call);
            let (child_fn_for_effect, for_effect) = (child_fn.clone(), replacer.clone());
            let initial = site.updater(update_view, move |value: T| {
                let (child, scope) = child_fn_for_effect(value);
                for_effect.replace(vec![child], scope);
            });
            let (child, scope) = child_fn(initial);
            replacer.first_built(scope);
            id.set_child_call_views(call, vec![child]);
        });
        DynamicContainer {
            id,
            value: PhantomData,
        }
    }
}

/// Use [`ParentView::stateful_children`](crate::ParentView::stateful_children).
#[deprecated(
    since = "0.3.0",
    note = "use `Stack::new().stateful_children(..)`, or `children` with a closure"
)]
#[allow(deprecated)]
#[cfg_attr(debug_assertions, track_caller)]
pub fn dyn_container<CF: Fn(T) -> IV + 'static, T: 'static, IV: IntoView>(
    update_view: impl Fn() -> T + 'static,
    child_fn: CF,
) -> DynamicContainer<T> {
    DynamicContainer::new(update_view, child_fn)
}

#[allow(deprecated)]
impl<T: 'static> View for DynamicContainer<T> {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Dynamic Container".into()
    }
}
