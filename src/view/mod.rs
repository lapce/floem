//! # View and Widget Traits
//! Views are self-contained components that can be composed together to create complex UIs.
//! Views are the main building blocks of Floem.
//!
//! Views are structs that implement the [`View`] and [`Widget`] traits. Many of these structs will also contain a child field that also implements [`View`]. In this way, views can be composed together easily to create complex UIs. This is the most common way to build UIs in Floem. For more information on how to compose views check out the [views](crate::views) module.
//!
//! Creating a struct and manually implementing the [`View`] and [`Widget`] traits is typically only needed for building new widgets and for special cases. The rest of this module documentation is for help when manually implementing [`View`] and [`Widget`] on your own types.
//!
//!
//! ## The View and Widget Traits
//! The [`View`] trait is the trait that Floem uses to build  and display elements, and it builds on the [`Widget`] trait. The [`Widget`] trait contains the methods for implementing updates, styling, layout, events, and painting.
//! Eventually, the goal is for Floem to integrate the [`Widget`] trait with other rust UI libraries so that the widget layer can be shared among all compatible UI libraries.
//!
//! ## State management
//!
//! For all reactive state that your type contains, either in the form of signals or derived signals, you need to process the changes within an effect.
//! The most common pattern is to [`get`](floem_reactive::ReadSignal::get) the data in an effect and pass it in to `id.update_state()` and then handle that data in the `update` method of the View trait.
//!
//! For example a minimal slider might look like the following. First, we define the struct with the [`ViewData`] that contains the [`Id`].
//! Then, the slider's constructor builds it. As part of the constructor we create an effect that will be re-run every time the signals in the  `percent` closure change.
//! In the effect we send the change to the associated [`Id`]. This change can then be handled in the [`Widget::update`] method.
//! ```rust
//! use floem::ViewId;
//! use floem::reactive::*;
//!
//! struct Slider {
//!     id: ViewId,
//! }
//! impl Slider {
//!     pub fn new(percent: impl Fn() -> f32 + 'static) -> Self {
//!         let id = ViewId::new();
//!
//!         // If the following effect is not created, and `percent` is accessed directly,
//!         // `percent` will only be accessed a single time and will not be reactive.
//!         // Therefore the following `Effect::new` is necessary for reactivity.
//!         Effect::new(move |_| {
//!             let percent = percent();
//!             id.update_state(percent);
//!         });
//!         Slider { id }
//!     }
//! }
//! ```
//!

mod id;
mod into_children;
mod into_iter;
mod into_value;
mod marker;
mod replace;

pub(crate) use replace::ChildReplacer;
pub(crate) mod stacking;
pub(crate) mod state;
mod storage;
pub mod tuple;
mod view_ref;

pub(crate) use id::request_structural_selector_restyle;
pub use id::{ViewId, process_pending_scope_reparents};
#[doc(hidden)]
pub use into_children::ChildrenSource;
pub use into_children::IntoChildren;
pub use into_iter::*;
#[doc(hidden)]
pub use into_value::ValueSource;
pub use into_value::{IntoText, IntoValue};
#[doc(hidden)]
pub use marker::{Reactive, Static};
pub use state::*;
pub(crate) use storage::*;
pub use storage::{BaselineFn, FinalizeFn, LayoutNodeCx, LayoutTree, MeasureCx, MeasureFn};
pub use tuple::*;
pub use view_ref::ViewRef;

use crate::call_site::CallSite;
use floem_reactive::{ReadSignal, RwSignal, Scope, SignalGet};
use peniko::kurbo::*;
use smallvec::SmallVec;
use std::any::Any;
use std::hash::Hash;
use std::rc::Rc;

use crate::{
    Renderer,
    context::{EventCx, PaintCx, StyleCx, UpdateCx},
    event::EventPropagation,
    style::{LayoutProps, Style, StyleClassRef},
    unit::Length,
    views::{
        DynamicView,
        dyn_stack::{FxIndexSet, HashRun, diff},
    },
    window::handle::with_root_current,
};
use state::ViewStyleProps;

/// type erased [`View`]
///
/// Views in Floem are strongly typed. [`AnyView`] allows you to escape the strong typing by converting any type implementing [`View`] into the [`AnyView`] type.
///
/// ## Bad Example
///```compile_fail
/// use floem::views::*;
/// use floem::widgets::*;
/// use floem::reactive::{RwSignal, SignalGet};
///
/// let check = true;
///
/// Stack::new().children(if check == true {
///     Checkbox::new(true)
/// } else {
///     Label::new("no check")
/// });
/// ```
/// The above example will fail to compile because `children` is expecting a single type implementing `View` so the if and
/// the else must return the same type. However the branches return different types. The solution to this is to use the [`IntoView::into_any`] method
/// to escape the strongly typed requirement.
///
/// ```
/// # use floem::ParentView;
/// use floem::reactive::{RwSignal, SignalGet};
/// use floem::views::*;
/// use floem::{IntoView, View};
///
/// let check = true;
///
/// Stack::new().children(if check == true {
///     Checkbox::new(true).into_any()
/// } else {
///     Label::new("no check").into_any()
/// });
/// ```
pub type AnyView = Box<dyn View>;

/// Converts a value into a [`View`].
///
/// This trait can be implemented on types which can be built into another type that implements the `View` trait.
///
/// For example, `&str` implements `IntoView` by building a `Label` and can therefore be used directly in a View tuple.
/// ```rust
/// # use floem::ParentView;
/// # use floem::reactive::*;
/// # use floem::views::*;
/// # use floem::IntoView;
/// fn app_view() -> impl IntoView {
///     Stack::vertical().children(("Item One", "Item Two"))
/// }
/// ```
/// Check out the [other types](#foreign-impls) that `IntoView` is implemented for.
///
/// A tuple, a `Vec` and `()` are lists of children for
/// [`ParentView::children`], not views: where one view is taken, use
/// `Stack::new().children(..)` with the same items, or `Empty::new()`.
///
/// ```compile_fail,E0277
/// use floem::{IntoView, views::Empty};
/// fn view() -> impl IntoView {
///     (Empty::new(), Empty::new())
/// }
/// ```
///
/// ```compile_fail,E0277
/// use floem::{IntoView, views::Empty};
/// fn view() -> impl IntoView {
///     vec![Empty::new(), Empty::new()]
/// }
/// ```
///
/// ```compile_fail,E0277
/// use floem::IntoView;
/// fn view() -> impl IntoView {}
/// ```
pub trait IntoView: Sized {
    /// The final View type this converts to.
    type V: View + 'static;

    /// The value a [decorator](crate::views::Decorators) returns: it has the [`ViewId`] the view
    /// will have, so a decorator does not erase the receiver's type and the receiver's own
    /// methods chain after it.
    ///
    /// A [`View`] is its own intermediate. A type that is not a view can be its own intermediate
    /// by implementing [`HasViewId`] for the id its view will have; it must then implement
    /// [`into_view`](IntoView::into_view) as well, since the default converts through the
    /// intermediate and would call itself.
    type Intermediate: HasViewId + IntoView<V = Self::V, Intermediate = Self::Intermediate>;

    /// Converts the value into its [`Intermediate`](IntoView::Intermediate).
    #[cfg_attr(debug_assertions, track_caller)]
    fn into_intermediate(self) -> Self::Intermediate;

    /// Converts the value into a [`View`].
    #[cfg_attr(debug_assertions, track_caller)]
    fn into_view(self) -> Self::V {
        self.into_intermediate().into_view()
    }

    /// Converts the value into a [`AnyView`].
    #[cfg_attr(debug_assertions, track_caller)]
    fn into_any(self) -> AnyView {
        Box::new(self.into_view())
    }
}

/// A trait for types that have an associated [`ViewId`].
///
/// Implemented for every [`View`]; a type that is not a view can implement it to give the id of
/// the view it stands for.
pub trait HasViewId {
    /// Returns the [`ViewId`] associated with this value.
    fn view_id(&self) -> ViewId;
}

/// Blanket implementation of [`HasViewId`] for all [`View`] types.
impl<V: View> HasViewId for V {
    fn view_id(&self) -> ViewId {
        self.id()
    }
}

/// A trait for views that can accept children.
///
/// This provides a builder-pattern API for adding children to views,
/// similar to GPUI's `ParentElement` trait. Both methods append to
/// existing children rather than replacing them.
///
/// Views opt-in to this trait by implementing it. Not all views should
/// have children (e.g., `Label`, `TextInput`), so there is no blanket
/// implementation.
///
/// ## Example
/// ```rust,no_run
/// # use floem::prelude::*;
/// Stack::new()
///     .children(Label::new("Header"))
///     .children((0..5).map(|i| Label::new(format!("Item {i}"))))
///     .children(Label::new("Footer"));
/// ```
pub trait ParentView: HasViewId + Sized {
    /// Returns the scope associated with this view, if any.
    ///
    /// Views that need to provide context to children should:
    /// 1. Create a scope in their constructor: `Scope::new()` or `Scope::current().create_child()`
    /// 2. Provide context in that scope: `scope.provide_context(...)`
    /// 3. Override this method to return that scope
    ///
    /// When this returns `Some(scope)`, the scope is stored on the view (via `set_scope()`)
    /// so that descendants can find it via `ViewId::find_scope()`.
    fn scope(&self) -> Option<Scope> {
        None
    }

    /// Adds a single child to this view.
    #[deprecated(
        since = "0.3.0",
        note = "use `children`, which takes one view as well as a list"
    )]
    fn child(self, child: impl IntoView + 'static) -> Self {
        self.children(child)
    }

    /// Adds children to this view: one view or a list of them (an array, a tuple, a `Vec`, a
    /// slice, or `()` for none), or a closure returning one. See [`IntoChildren`].
    ///
    /// Static children are converted into views now, in this view's scope, and attached at the
    /// next update. A child built under another window's root panics here.
    ///
    /// A closure is called at the next update and again whenever what it read changes. Each
    /// run replaces this call's children, and only them; the children of the previous run are
    /// removed from the view tree and their scope disposed. Removing the view stops the
    /// tracking.
    ///
    /// A floem callback (an event handler, ext action, timer, animation callback, menu action or
    /// the app event listener) runs as one [`Effect::batch`](floem_reactive::Effect::batch), so
    /// the closure reruns once, when the callback returns, with all of its writes applied, and
    /// its children are in place for the update that follows. Code in the callback that needs
    /// the new children before it returns calls [`Effect::flush`](floem_reactive::Effect::flush).
    ///
    /// A replaced child first plays its remove animations, and those of its subtree, except
    /// ones that loop forever ([`Animation::run_on_remove`](crate::animate::Animation::run_on_remove)).
    /// It stays in the tree, laid out and interactive, until they end; then it is removed and
    /// the newest run's children go in and play their create animations, and those of their
    /// subtrees ([`Animation::run_on_create`](crate::animate::Animation::run_on_create)), except
    /// ones that loop forever. The first run's
    /// children play none. Children of a run made while others are leaving and replaced by a
    /// later run never go in: they are disposed. The same holds for every `ParentView` call
    /// that replaces its children on a rerun.
    ///
    /// A removed child's `on_cleanup` actions, and those of its subtree, run before the scope
    /// it was built in is disposed, so signals made in that scope can still be read there.
    ///
    /// The scope is resolved at the next update by walking up the view hierarchy to find the
    /// nearest ancestor with a scope (via `ViewId::find_scope()`).
    ///
    /// Each `ParentView` call's children keep the call's place: after the children the view
    /// already held when its first call was made, then in call order.
    ///
    /// ## Example
    /// ```rust,no_run
    /// use floem::prelude::*;
    ///
    /// let items = RwSignal::new(vec!["a", "b", "c"]);
    ///
    /// Stack::new()
    ///     .children(Label::new("Items"))
    ///     .children(move || items.get().into_iter().map(Label::new));
    /// ```
    #[cfg_attr(debug_assertions, track_caller)]
    fn children<M>(self, children: impl IntoChildren<M>) -> Self {
        let id = self.view_id();
        if let Some(scope) = self.scope() {
            id.set_scope(scope);
        }
        let call = id.add_child_call();
        match children.into_children() {
            ChildrenSource::Static(children) => {
                let children = id
                    .find_scope()
                    .unwrap_or_else(Scope::current)
                    .enter(children);
                for child in &children {
                    id::assert_same_root(id, child.id());
                }
                id.setup_reactive_children_deferred(move || {
                    id.attach_child_call_views(call, children);
                    id.request_all();
                });
            }
            ChildrenSource::Reactive(children_fn) => {
                let site = CallSite::caller();
                id.setup_reactive_children_deferred(move || {
                    id.in_child_call_scope(call, || {
                        let children_fn = Box::new(
                            Scope::current()
                                .enter_child(move |_| with_root_current(id, &children_fn)),
                        );
                        let replacer = ChildReplacer::new(id, call);
                        let for_effect = replacer.clone();
                        let (initial_children, initial_scope) = site.updater(
                            move || children_fn(()),
                            move |(new_children, new_scope): (Vec<AnyView>, Scope)| {
                                for_effect.replace(new_children, new_scope);
                            },
                        );
                        replacer.first_built(initial_scope);
                        id.set_child_call_views(call, initial_children);
                    });
                });
            }
        }
        self
    }

    /// Adds reactive children that update when signals change: [`ParentView::children`] with
    /// a closure.
    #[deprecated(since = "0.3.0", note = "use `children` with a closure")]
    #[cfg_attr(debug_assertions, track_caller)]
    fn derived_children<CF, C>(self, children_fn: CF) -> Self
    where
        CF: Fn() -> C + 'static,
        C: IntoViewIter + 'static,
    {
        self.children(children_fn)
    }

    /// Adds a single reactive child with explicit state tracking.
    ///
    /// Takes two closures: one that tracks reactive dependencies and returns state,
    /// and another that builds a view from that state. When the state changes, this call's
    /// child is replaced in its place (see [`ParentView::children`]); the old child is removed from
    /// the view tree and its scope disposed. Removing the view stops the tracking.
    ///
    /// For a simpler API where a single closure both tracks deps and returns a view,
    /// use `derived_child` instead.
    ///
    /// The scope is resolved at build time by walking up the view hierarchy
    /// to find the nearest ancestor with a scope (via `ViewId::find_scope()`).
    ///
    /// ## Example
    /// ```rust,no_run
    /// use floem::prelude::*;
    /// use floem::views::Stack;
    ///
    /// #[derive(Clone)]
    /// enum ViewType { One, Two }
    ///
    /// let view_type = RwSignal::new(ViewType::One);
    ///
    /// Stack::new().stateful_children(
    ///     move || view_type.get(),
    ///     |value| match value {
    ///         ViewType::One => Label::new("One"),
    ///         ViewType::Two => Label::new("Two"),
    ///     }
    /// );
    /// ```
    #[deprecated(
        since = "0.3.0",
        note = "use `stateful_children`, whose closure can return one view as well as a list"
    )]
    #[cfg_attr(debug_assertions, track_caller)]
    fn stateful_child<S, SF, CF, V>(self, state_fn: SF, child_fn: CF) -> Self
    where
        SF: Fn() -> S + 'static,
        CF: Fn(S) -> V + 'static,
        V: IntoView + 'static,
        S: 'static,
    {
        let id = self.view_id();
        if let Some(scope) = self.scope() {
            id.set_scope(scope);
        }
        let call = id.add_child_call();
        let site = CallSite::caller();
        id.setup_reactive_children_deferred(move || {
            id.in_child_call_scope(call, || {
                let child_fn = Scope::current().enter_child(move |state: S| {
                    with_root_current(id, || child_fn(state).into_any())
                });
                let child_fn: Rc<dyn Fn(S) -> (AnyView, Scope)> = Rc::new(child_fn);
                let replacer = ChildReplacer::new(id, call);
                let (child_fn_for_effect, for_effect) = (child_fn.clone(), replacer.clone());
                let initial_state = site.updater(state_fn, move |new_state: S| {
                    let (new_child, new_scope) = child_fn_for_effect(new_state);
                    for_effect.replace(vec![new_child], new_scope);
                });
                let (initial_child, initial_scope) = child_fn(initial_state);
                replacer.first_built(initial_scope);
                id.set_child_call_views(call, vec![initial_child]);
            });
        });
        self
    }

    /// Adds reactive children with explicit state tracking.
    ///
    /// Takes two closures: one that tracks reactive dependencies and returns state, and another
    /// that builds this call's children from that state: one view, or a list of them. When the
    /// state changes, this call's children are replaced in its place (see
    /// [`ParentView::children`]); the old ones are removed from the view tree and their scope
    /// disposed. Removing the view stops the tracking.
    ///
    /// Writes made in one floem callback rebuild these children once, when it returns, with
    /// every write applied, as [`ParentView::children`] describes.
    ///
    /// The scope is resolved at build time by walking up the view hierarchy
    /// to find the nearest ancestor with a scope (via `ViewId::find_scope()`).
    ///
    /// ## Example
    /// ```rust,no_run
    /// use floem::prelude::*;
    /// use floem::views::Stack;
    ///
    /// let count = RwSignal::new(2);
    ///
    /// Stack::new().stateful_children(
    ///     move || count.get(),
    ///     |n| (0..n).map(|i| Label::new(i)).collect::<Vec<_>>(),
    /// );
    /// ```
    #[cfg_attr(debug_assertions, track_caller)]
    fn stateful_children<S, SF, CF, C>(self, state_fn: SF, children_fn: CF) -> Self
    where
        SF: Fn() -> S + 'static,
        CF: Fn(S) -> C + 'static,
        C: IntoViewIter + 'static,
        S: 'static,
    {
        let id = self.view_id();
        if let Some(scope) = self.scope() {
            id.set_scope(scope);
        }
        let call = id.add_child_call();
        let site = CallSite::caller();
        id.setup_reactive_children_deferred(move || {
            id.in_child_call_scope(call, || {
                let children_fn = Scope::current().enter_child(move |state: S| {
                    with_root_current(id, || {
                        children_fn(state).into_view_iter().collect::<Vec<_>>()
                    })
                });
                let children_fn: Rc<dyn Fn(S) -> (Vec<AnyView>, Scope)> = Rc::new(children_fn);
                let replacer = ChildReplacer::new(id, call);
                let (children_fn_for_effect, for_effect) = (children_fn.clone(), replacer.clone());
                let initial_state = site.updater(state_fn, move |new_state: S| {
                    let (new_children, new_scope) = children_fn_for_effect(new_state);
                    for_effect.replace(new_children, new_scope);
                });
                let (initial_children, initial_scope) = children_fn(initial_state);
                replacer.first_built(initial_scope);
                id.set_child_call_views(call, initial_children);
            });
        });
        self
    }

    /// Adds keyed reactive children that efficiently update when signals change.
    ///
    /// Unlike `children` with a closure, which recreates all its children on every update,
    /// `keyed_children` uses keys to identify items and only creates/removes
    /// children that actually changed. Views for unchanged items are reused. This call's
    /// children keep its place among the view's children (see [`ParentView::children`]); a child
    /// whose key leaves is removed from the view tree and its scope disposed, after its
    /// `on_cleanup` actions run. Removing the view stops the tracking.
    ///
    /// Writes made in one floem callback rebuild these children once, when it returns, with
    /// every write applied, as [`ParentView::children`] describes.
    ///
    /// The scope is resolved at build time by walking up the view hierarchy
    /// to find the nearest ancestor with a scope (via `ViewId::find_scope()`).
    ///
    /// ## Arguments
    /// - `items_fn`: A function that returns an iterator of items
    /// - `key_fn`: A function that extracts a unique key from each item
    /// - `view_fn`: A function that creates a view from an item
    ///
    /// ## Example
    /// ```rust,no_run
    /// use floem::prelude::*;
    /// use floem::views::Stack;
    ///
    /// let items = RwSignal::new(vec!["a", "b", "c"]);
    ///
    /// Stack::new().keyed_children(
    ///     move || items.get(),
    ///     |item| *item,  // key by the item itself
    ///     |item| Label::new(item),
    /// );
    /// ```
    #[cfg_attr(debug_assertions, track_caller)]
    fn keyed_children<IF, I, T, K, KF, VF, V>(self, items_fn: IF, key_fn: KF, view_fn: VF) -> Self
    where
        IF: Fn() -> I + 'static,
        I: IntoIterator<Item = T>,
        KF: Fn(&T) -> K + 'static,
        K: Eq + Hash + 'static,
        VF: Fn(T) -> V + 'static,
        V: IntoView + 'static,
        T: 'static,
    {
        let id = self.view_id();
        if let Some(scope) = self.scope() {
            id.set_scope(scope);
        }
        let call = id.add_child_call();
        let site = CallSite::caller();
        id.setup_reactive_children_deferred(move || {
            id.in_child_call_scope(call, || {
                let view_fn = Scope::current()
                    .enter_child(move |item: T| with_root_current(id, || view_fn(item).into_any()));
                let keyed: Rc<std::cell::RefCell<Vec<(ViewId, Scope)>>> = Rc::default();

                site.effect(move |prev_hash_run: Option<HashRun<FxIndexSet<K>>>| {
                    let items: SmallVec<[T; 128]> = items_fn().into_iter().collect();
                    let new_keys: FxIndexSet<K> = items.iter().map(&key_fn).collect();

                    let mut children: Vec<Option<(ViewId, Scope)>> =
                        keyed.take().into_iter().map(Some).collect();

                    if let Some(HashRun(prev_keys)) = prev_hash_run {
                        let mut diff_result = diff::<K, T>(&prev_keys, &new_keys);
                        let mut items: SmallVec<[Option<T>; 128]> =
                            items.into_iter().map(Some).collect();
                        for added in &mut diff_result.added {
                            added.view = items[added.at].take();
                        }
                        let views_to_remove =
                            apply_keyed_diff(id, &mut children, diff_result, &view_fn);
                        id.request_remove_views(views_to_remove);
                    } else {
                        for item in items {
                            let (view, scope) = view_fn(item);
                            let child_id = view.id();
                            child_id.set_parent(id);
                            child_id.set_view(view);
                            children.push(Some((child_id, scope)));
                        }
                    }

                    let children: Vec<(ViewId, Scope)> = children.into_iter().flatten().collect();
                    id.set_child_call_children(call, children.iter().map(|c| c.0).collect());
                    *keyed.borrow_mut() = children;

                    id.request_all();
                    HashRun(new_keys)
                });
            });
        });

        self
    }

    /// Adds a single reactive child that updates when signals change.
    ///
    /// The closure both tracks reactive dependencies and returns a view.
    /// When any tracked dependency changes, this call's child is replaced in its place (see
    /// [`ParentView::children`]); the old child is removed from the view tree and its scope
    /// disposed. Removing the view stops the tracking.
    ///
    /// This is consistent with `children`, which also takes a single
    /// closure. For explicit state tracking with separate closures, use
    /// `stateful_child` instead.
    ///
    /// The scope is resolved at build time by walking up the view hierarchy
    /// to find the nearest ancestor with a scope (via `ViewId::find_scope()`).
    ///
    /// ## Example
    /// ```rust,no_run
    /// use floem::prelude::*;
    /// use floem::views::Stack;
    ///
    /// #[derive(Clone)]
    /// enum ViewType { One, Two }
    ///
    /// let view_type = RwSignal::new(ViewType::One);
    ///
    /// Stack::new().children(move || {
    ///     match view_type.get() {  // tracking happens here
    ///         ViewType::One => Label::new("One").into_any(),
    ///         ViewType::Two => Label::new("Two").into_any(),
    ///     }
    /// });
    /// ```
    #[deprecated(
        since = "0.3.0",
        note = "use `children` with a closure, which can return one view as well as a list"
    )]
    #[cfg_attr(debug_assertions, track_caller)]
    fn derived_child<CF, V>(self, child_fn: CF) -> Self
    where
        CF: Fn() -> V + 'static,
        V: IntoView + 'static,
    {
        let id = self.view_id();
        if let Some(scope) = self.scope() {
            id.set_scope(scope);
        }
        let call = id.add_child_call();
        let site = CallSite::caller();
        id.setup_reactive_children_deferred(move || {
            id.in_child_call_scope(call, || {
                let child_fn = Box::new(
                    Scope::current()
                        .enter_child(move |_: ()| with_root_current(id, || child_fn().into_any())),
                );
                let replacer = ChildReplacer::new(id, call);
                let for_effect = replacer.clone();
                let (initial_child, initial_scope) = site.updater(
                    move || child_fn(()),
                    move |(new_child, new_scope): (AnyView, Scope)| {
                        for_effect.replace(vec![new_child], new_scope);
                    },
                );
                replacer.first_built(initial_scope);
                id.set_child_call_views(call, vec![initial_child]);
            });
        });
        self
    }
}

/// Apply keyed diff operations to children.
///
/// Returns a list of ViewIds to remove (removal is deferred via message).
fn apply_keyed_diff<T, VF>(
    parent_id: ViewId,
    children: &mut Vec<Option<(ViewId, Scope)>>,
    diff: crate::views::dyn_stack::Diff<T>,
    view_fn: &VF,
) -> Vec<ViewId>
where
    VF: Fn(T) -> (AnyView, Scope),
{
    use crate::views::dyn_stack::{DiffOpAdd, DiffOpMove, DiffOpRemove};

    let mut views_to_remove = Vec::new();

    // Resize children if needed
    if diff.added.len() > diff.removed.len() {
        let target_size = children.len() + diff.added.len() - diff.removed.len();
        children.resize_with(target_size, || None);
    }

    // Items to move (deferred to avoid overwriting)
    let mut items_to_move = Vec::with_capacity(diff.moved.len());

    // 1. Clear all if requested
    if diff.clear {
        for child in &mut *children {
            if let Some((view_id, scope)) = child.take() {
                views_to_remove.push(view_id);
                view_id.run_cleanup();
                scope.dispose();
            }
        }
    }

    // 2. Remove items (collect for deferred removal)
    for DiffOpRemove { at } in diff.removed {
        if let Some((view_id, scope)) = children[at].take() {
            views_to_remove.push(view_id);
            view_id.run_cleanup();
            scope.dispose();
        }
    }

    // 3. Collect items to move
    for DiffOpMove { from, to } in diff.moved {
        if let Some(item) = children[from].take() {
            items_to_move.push((to, item));
        }
    }

    // 4. Add new items
    for DiffOpAdd { at, view } in diff.added {
        if let Some(item) = view {
            let (view, scope) = view_fn(item);
            let child_id = view.id();
            child_id.set_parent(parent_id);
            child_id.set_view(view);
            children[at] = Some((child_id, scope));
        }
    }

    // 5. Apply moves
    for (to, item) in items_to_move {
        children[to] = Some(item);
    }

    // 6. Remove holes
    children.retain(|c| c.is_some());

    views_to_remove
}

/// A value with a [`ViewId`] made before its view: converting it builds a
/// [`Label`](crate::views::Label) on that id.
///
/// ## Example
/// ```rust
/// # #![allow(deprecated)]
/// use floem::{IntoView, LazyView, View};
///
/// let lazy = LazyView::new("Hello");
/// let id = lazy.id;
/// let view = lazy.into_view();
/// assert_eq!(view.id(), id);
/// ```
#[deprecated(
    since = "0.3.0",
    note = "use `Label::new`; for the view's id before it is in the tree, use `.view_ref(r)`"
)]
pub struct LazyView<T> {
    /// The ViewId created eagerly for this lazy view.
    pub id: ViewId,
    /// The content that will be converted into a view.
    pub content: T,
}

#[allow(deprecated)]
impl<T> LazyView<T> {
    /// Creates a new `LazyView` wrapper with an eagerly-created [`ViewId`].
    pub fn new(content: T) -> Self {
        Self {
            id: ViewId::new(),
            content,
        }
    }

    /// Creates a new `LazyView` wrapper with an existing [`ViewId`].
    pub fn with_id(id: ViewId, content: T) -> Self {
        Self { id, content }
    }
}

#[allow(deprecated)]
impl<T> HasViewId for LazyView<T> {
    fn view_id(&self) -> ViewId {
        self.id
    }
}

impl<IV: IntoView + 'static> IntoView for Box<dyn Fn() -> IV> {
    type V = DynamicView;
    type Intermediate = DynamicView;

    fn into_intermediate(self) -> Self::Intermediate {
        crate::views::create_dyn_view(self)
    }
}

impl<T: IntoView + Clone + 'static> IntoView for RwSignal<T> {
    type V = DynamicView;
    type Intermediate = DynamicView;

    fn into_intermediate(self) -> Self::Intermediate {
        crate::views::create_dyn_view(move || self.get())
    }
}

impl<T: IntoView + Clone + 'static> IntoView for ReadSignal<T> {
    type V = DynamicView;
    type Intermediate = DynamicView;

    fn into_intermediate(self) -> Self::Intermediate {
        crate::views::create_dyn_view(move || self.get())
    }
}

impl<VW: View + 'static> IntoView for VW {
    type V = VW;
    type Intermediate = Self;

    fn into_intermediate(self) -> Self::Intermediate {
        self
    }

    fn into_view(self) -> Self::V {
        self
    }
}

impl IntoView for i32 {
    type V = crate::views::Label;
    type Intermediate = crate::views::Label;

    fn into_intermediate(self) -> Self::Intermediate {
        crate::views::Label::new(self)
    }
}

impl IntoView for usize {
    type V = crate::views::Label;
    type Intermediate = crate::views::Label;

    fn into_intermediate(self) -> Self::Intermediate {
        crate::views::Label::new(self)
    }
}

impl IntoView for &str {
    type V = crate::views::Label;
    type Intermediate = crate::views::Label;

    fn into_intermediate(self) -> Self::Intermediate {
        crate::views::Label::new(self.to_string())
    }
}

impl IntoView for String {
    type V = crate::views::Label;
    type Intermediate = crate::views::Label;

    fn into_intermediate(self) -> Self::Intermediate {
        crate::views::Label::new(self)
    }
}

#[allow(deprecated)]
impl IntoView for LazyView<i32> {
    type V = crate::views::Label;
    type Intermediate = Self;

    fn into_intermediate(self) -> Self::Intermediate {
        self
    }

    fn into_view(self) -> Self::V {
        crate::views::Label::with_id(self.id, self.content)
    }
}

#[allow(deprecated)]
impl IntoView for LazyView<usize> {
    type V = crate::views::Label;
    type Intermediate = Self;

    fn into_intermediate(self) -> Self::Intermediate {
        self
    }

    fn into_view(self) -> Self::V {
        crate::views::Label::with_id(self.id, self.content)
    }
}

#[allow(deprecated)]
impl IntoView for LazyView<&str> {
    type V = crate::views::Label;
    type Intermediate = Self;

    fn into_intermediate(self) -> Self::Intermediate {
        self
    }

    fn into_view(self) -> Self::V {
        crate::views::Label::with_id(self.id, self.content)
    }
}

#[allow(deprecated)]
impl IntoView for LazyView<String> {
    type V = crate::views::Label;
    type Intermediate = Self;

    fn into_intermediate(self) -> Self::Intermediate {
        self
    }

    fn into_view(self) -> Self::V {
        crate::views::Label::with_id(self.id, self.content)
    }
}

/// The View trait contains the methods for implementing updates, styling, layout, events, and painting.
///
/// The [`id`](View::id) method must be implemented.
/// The other methods may be implemented as necessary to implement the functionality of the View.
/// ## State Management in a Custom View
///
/// For all reactive state that your type contains, either in the form of signals or derived signals, you need to process the changes within an effect.
/// The most common pattern is to [`get`](floem_reactive::SignalGet::get) the data in an effect and pass it in to `id.update_state()` and then handle that data in the `update` method of the `View` trait.
///
/// For example a minimal slider might look like the following. First, we define the struct that contains the [`ViewId`](crate::ViewId).
/// Then, the slider's constructor builds it. As part of the constructor we create an effect that will be re-run every time the signals in the  `percent` closure change.
/// In the effect we send the change to the associated [`ViewId`](crate::ViewId). This change can then be handled in the [`View::update`](crate::View::update) method.
/// ```rust
/// # use floem::{*, views::*, reactive::*};
///
/// struct Slider {
///     id: ViewId,
///     percent: f32,
/// }
/// impl Slider {
///     pub fn new(percent: impl Fn() -> f32 + 'static) -> Self {
///         let id = ViewId::new();
///
///         // If the following effect is not created, and `percent` is accessed directly,
///         // `percent` will only be accessed a single time and will not be reactive.
///         // Therefore the following `Effect::new` is necessary for reactivity.
///         Effect::new(move |_| {
///             let percent = percent();
///             id.update_state(percent);
///         });
///         Slider { id, percent: 0.0 }
///     }
/// }
/// impl View for Slider {
///     fn id(&self) -> ViewId {
///         self.id
///     }
///
///     fn update(&mut self, cx: &mut floem::context::UpdateCx, state: Box<dyn std::any::Any>) {
///         if let Ok(percent) = state.downcast::<f32>() {
///             self.percent = *percent;
///             self.id.request_layout();
///         }
///     }
/// }
/// ```
pub trait View {
    fn id(&self) -> ViewId;

    fn view_style(&self) -> Option<Style> {
        None
    }

    fn view_class(&self) -> Option<StyleClassRef> {
        None
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        core::any::type_name::<Self>().into()
    }

    /// Fills this view's node in the window's semantics tree from the view's own state.
    ///
    /// `node` arrives with the generic fill (role [`accesskit::Role::GenericContainer`], bounds,
    /// states and actions); the [`semantics`](crate::views::Decorators::semantics) modifiers run
    /// after this method. Its children are set by floem. See [`crate::accessibility`]. The default
    /// fills nothing.
    ///
    /// A window's [`TreeUpdates`](crate::accessibility::TreeUpdates) stream rebuilds the node,
    /// running this method and the modifiers again, when one of its inputs changes value:
    ///
    /// - a signal read while this method or the modifiers ran;
    /// - an update message the view takes ([`View::update`]);
    /// - its bounds, its transform, or a generic-fill state: disabled, selected, focusable, a click
    ///   listener, clipping;
    /// - its visible children: added, removed, reordered, shown or hidden;
    /// - [`ViewId::request_semantics`](crate::ViewId::request_semantics).
    ///
    /// A view whose method reads state that changes any other way, such as a buffer edited in an
    /// event handler, calls `request_semantics` when it changes, or the stream keeps the old node.
    ///
    /// ```
    /// use floem::accesskit::{Node, Role};
    /// use floem::{View, ViewId};
    ///
    /// struct Gauge {
    ///     id: ViewId,
    ///     level: f64,
    /// }
    ///
    /// impl View for Gauge {
    ///     fn id(&self) -> ViewId {
    ///         self.id
    ///     }
    ///
    ///     fn semantics(&self, node: &mut Node) {
    ///         node.set_role(Role::Meter);
    ///         node.set_numeric_value(self.level);
    ///     }
    /// }
    /// ```
    fn semantics(&self, node: &mut accesskit::Node) {
        let _ = node;
    }

    /// Use this method to react to changes in view-related state.
    /// You will usually send state to this hook manually using the `View`'s `Id` handle
    ///
    /// ```ignore
    /// self.id.update_state(SomeState)
    /// ```
    ///
    /// You are in charge of downcasting the state to the expected type.
    ///
    /// If the update needs other passes to run you're expected to call
    /// `_cx.window_state_mut().request_changes`.
    fn update(&mut self, cx: &mut UpdateCx, state: Box<dyn Any>) {
        // these are here to just ignore these arguments in the default case
        let _ = cx;
        let _ = state;
    }

    /// Use this method to style the view's children.
    ///
    /// If the style changes needs other passes to run you're expected to call
    /// `cx.window_state.style_dirty.insert(view_id)`.
    fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
        let _ = cx;
    }

    /// Handles an event during the **capture phase** of event propagation.
    ///
    /// The capture phase runs **from the root of the dispatch path down toward
    /// the target element**, before the target itself receives the event. This
    /// method is invoked for each element encountered during that downward
    /// traversal.
    ///
    /// In contrast, [`Self::event`] runs during the **target and bubble phases**,
    /// after the event reaches the target and begins propagating back up the
    /// ancestor chain.
    ///
    /// Capture handlers are useful when an element must observe or influence an
    /// event **before the target processes it**. This can be necessary when:
    ///
    /// - the ancestor needs an opportunity to intercept or block the event before
    ///   it reaches the target
    /// - the ancestor must coordinate state across a subtree before the target
    ///   reacts
    /// - the event must be transformed or redirected before normal handling occurs
    ///
    /// Returning [`EventPropagation::Stop`] prevents the event from propagating to
    /// additional elements further along the dispatch path. The current element’s
    /// handlers will still complete.
    ///
    /// This differs from [`EventCx::stop_immediate_propagation`], which halts
    /// dispatch **immediately**, preventing any remaining handlers on the current
    /// element from running.
    ///
    /// Calling [`EventCx::prevent_default`] marks the event as having its default
    /// behavior suppressed. This flag is shared across all phases of dispatch,
    /// allowing capture handlers to prevent the default action before the event
    /// reaches the target.
    ///
    /// # See also
    ///
    /// - [`Self::event`] — handles the same event during the target and bubble phases.
    ///
    /// # Default behavior
    ///
    /// The default implementation ignores the event and allows propagation to
    /// continue.
    fn event_capture(&mut self, _cx: &mut EventCx) -> EventPropagation {
        EventPropagation::Continue
    }

    /// Handles an event during the **target and bubble phases** of event propagation.
    ///
    /// After the capture phase completes, the event is delivered to the **target
    /// element** and then propagates upward through its ancestors. This method is
    /// invoked for the target and for each ancestor encountered during that upward
    /// traversal.
    ///
    /// In contrast, [`Self::event_capture`] runs earlier during the **capture phase**
    /// while the event travels downward toward the target.
    ///
    /// Returning [`EventPropagation::Stop`] prevents the event from propagating to
    /// additional elements further along the dispatch path. The current element’s
    /// handlers will still complete.
    ///
    /// This differs from [`EventCx::stop_immediate_propagation`], which stops
    /// dispatch immediately and prevents any remaining handlers on the current
    /// element from executing.
    ///
    /// Calling [`EventCx::prevent_default`] suppresses the event’s default behavior.
    /// This flag is shared across all phases of dispatch and can be set in either
    /// [`Self::event_capture`] or [`Self::event`].
    ///
    /// # Propagation behavior
    ///
    /// Event dispatch proceeds in this order:
    ///
    /// 1. [`Self::event_capture`] on ancestors from root → target
    /// 2. [`Self::event`] on the target
    /// 3. [`Self::event`] on ancestors from target → root
    ///
    /// Propagation may be stopped at any point by returning
    /// [`EventPropagation::Stop`] or by calling
    /// [`EventCx::stop_immediate_propagation`].
    ///
    /// # Default behavior
    ///
    /// The default implementation ignores the event and allows propagation to
    /// continue.
    fn event(&mut self, _cx: &mut EventCx) -> EventPropagation {
        EventPropagation::Continue
    }

    /// `View`-specific implementation. Called during paint traversal for this view.
    /// Children are painted automatically by Floem.
    /// Views should only paint their own content (backgrounds, borders, custom drawing).
    fn paint(&mut self, cx: &mut PaintCx) {
        let _ = cx;
        // Default implementation: no custom painting
        // Children are painted automatically by traversal
    }

    fn post_paint(&mut self, cx: &mut PaintCx) {
        let _ = cx;
    }
}

impl View for Box<dyn View> {
    fn id(&self) -> ViewId {
        (**self).id()
    }

    fn view_style(&self) -> Option<Style> {
        (**self).view_style()
    }

    fn view_class(&self) -> Option<StyleClassRef> {
        (**self).view_class()
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        (**self).debug_name()
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        (**self).semantics(node)
    }

    fn update(&mut self, cx: &mut UpdateCx, state: Box<dyn Any>) {
        (**self).update(cx, state)
    }

    fn style_pass(&mut self, cx: &mut StyleCx) {
        (**self).style_pass(cx)
    }

    fn event_capture(&mut self, cx: &mut EventCx) -> EventPropagation {
        (**self).event_capture(cx)
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        (**self).event(cx)
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        (**self).paint(cx)
    }

    fn post_paint(&mut self, cx: &mut PaintCx) {
        (**self).post_paint(cx)
    }
}

pub(crate) fn border_radius(
    radius: crate::unit::Length,
    size: f64,
    resolve_cx: &crate::unit::FontSizeCx,
) -> f64 {
    radius.resolve(size, resolve_cx)
}

fn border_to_radii_view(
    style: &ViewStyleProps,
    size: Size,
    resolve_cx: &crate::unit::FontSizeCx,
) -> RoundedRectRadii {
    let border_radii = style.border_radius();
    RoundedRectRadii {
        top_left: border_radius(
            border_radii.top_left.unwrap_or(Length::Pt(0.0)),
            size.min_side(),
            resolve_cx,
        ),
        top_right: border_radius(
            border_radii.top_right.unwrap_or(Length::Pt(0.0)),
            size.min_side(),
            resolve_cx,
        ),
        bottom_left: border_radius(
            border_radii.bottom_left.unwrap_or(Length::Pt(0.0)),
            size.min_side(),
            resolve_cx,
        ),
        bottom_right: border_radius(
            border_radii.bottom_right.unwrap_or(Length::Pt(0.0)),
            size.min_side(),
            resolve_cx,
        ),
    }
}

pub(crate) fn paint_bg(cx: &mut PaintCx, style: &ViewStyleProps, rect: Rect) {
    let radii = border_to_radii_view(style, rect.size(), &cx.font_size_cx);
    if radii_max(radii) > 0.0 {
        paint_box_shadow(cx, style, rect, Some(radii));
        let bg = match style.background() {
            Some(color) => color,
            None => return,
        };
        let rounded_rect = rect.to_rounded_rect(radii);
        cx.fill(&rounded_rect, &bg, 0.0);
    } else {
        paint_box_shadow(cx, style, rect, None);
        let bg = match style.background() {
            Some(color) => color,
            None => return,
        };
        cx.fill(&rect, &bg, 0.0);
    }
}

fn paint_box_shadow(
    cx: &mut PaintCx,
    style: &ViewStyleProps,
    rect: Rect,
    rect_radius: Option<RoundedRectRadii>,
) {
    for shadow in &style.shadow() {
        let min = rect.size().min_side();
        let left_offset = shadow.left_offset.resolve(min, &cx.font_size_cx);
        let right_offset = shadow.right_offset.resolve(min, &cx.font_size_cx);
        let top_offset = shadow.top_offset.resolve(min, &cx.font_size_cx);
        let bottom_offset = shadow.bottom_offset.resolve(min, &cx.font_size_cx);
        let spread = shadow.spread.resolve(min, &cx.font_size_cx);
        let blur_radius = shadow.blur_radius.resolve(min, &cx.font_size_cx);
        let inset = Insets::new(
            left_offset / 2.0,
            top_offset / 2.0,
            right_offset / 2.0,
            bottom_offset / 2.0,
        );
        let rect = rect.inflate(spread, spread).inset(inset);
        if let Some(radii) = rect_radius {
            let rounded_rect = RoundedRect::from_rect(rect, radii_add(radii, spread));
            cx.fill(&rounded_rect, shadow.color, blur_radius);
        } else {
            cx.fill(&rect, shadow.color, blur_radius);
        }
    }
}
pub(crate) fn paint_outline(cx: &mut PaintCx, style: &ViewStyleProps, rect: Rect) {
    if cx.is_vger() {
        let outline = &style.outline();
        if outline.width == 0. {
            return;
        }
        let half = outline.width / 2.0;
        let rect = rect.inflate(half, half);
        let border_radii = border_to_radii_view(style, rect.size(), &cx.font_size_cx);
        cx.stroke(
            &rect.to_rounded_rect(radii_add(border_radii, half)),
            &style.outline_color(),
            outline,
        );
        return;
    }

    use crate::{
        paint::{BorderPath, BorderPathEvent},
        unit::Pct,
    };

    let outlines = [
        (style.outline(), style.outline_color()),
        (style.outline(), style.outline_color()),
        (style.outline(), style.outline_color()),
        (style.outline(), style.outline_color()),
    ];

    // Early return if no outlines
    if outlines.iter().any(|o| o.0.width == 0.0) {
        return;
    }

    let outline_color = style.outline_color();
    let Pct(outline_progress) = style.outline_progress();

    let half_width = outlines[0].0.width / 2.0;
    let rect = rect.inflate(half_width, half_width);

    let radii = radii_map(
        border_to_radii_view(style, rect.size(), &cx.font_size_cx),
        |r| (r + half_width).max(0.0),
    );

    let mut outline_path = BorderPath::new(rect, radii);

    // Only create subsegment if needed
    if outline_progress < 100. {
        outline_path.subsegment(0.0..(outline_progress.clamp(0.0, 100.) / 100.));
    }

    let mut current_path = Vec::new();
    for event in outline_path.path_elements(&outlines, 0.1) {
        match event {
            BorderPathEvent::PathElement(el) => current_path.push(el),
            BorderPathEvent::NewStroke(stroke) => {
                // Render current path with previous stroke if any
                if !current_path.is_empty() {
                    cx.stroke(&current_path.as_slice(), &outline_color, &stroke.0);
                    current_path.clear();
                }
            }
        }
    }
    assert!(current_path.is_empty());
}

pub(crate) fn paint_border(
    cx: &mut PaintCx,
    layout_style: &LayoutProps,
    style: &ViewStyleProps,
    rect: Rect,
) {
    if cx.is_vger() {
        let border = layout_style.border();

        let left = border.left.unwrap_or(Stroke::new(0.));
        let top = border.top.unwrap_or(Stroke::new(0.));
        let right = border.right.unwrap_or(Stroke::new(0.));
        let bottom = border.bottom.unwrap_or(Stroke::new(0.));

        if left.width == top.width
            && top.width == right.width
            && right.width == bottom.width
            && bottom.width == left.width
            && left.width > 0.0
            && style.border_color().left.is_some()
            && style.border_color().top.is_some()
            && style.border_color().right.is_some()
            && style.border_color().bottom.is_some()
            && style.border_color().left == style.border_color().top
            && style.border_color().top == style.border_color().right
            && style.border_color().right == style.border_color().bottom
        {
            let half = left.width / 2.0;
            let rect = rect.inflate(-half, -half);
            let radii = border_to_radii_view(style, rect.size(), &cx.font_size_cx);
            if let Some(color) = style.border_color().left {
                if radii_max(radii) > 0.0 {
                    let radii = radii_map(radii, |r| (r - half).max(0.0));
                    cx.stroke(&rect.to_rounded_rect(radii), &color, &left);
                } else {
                    cx.stroke(&rect, &color, &left);
                }
            }
        } else {
            if left.width > 0.0
                && let Some(color) = style.border_color().left
            {
                let half = left.width / 2.0;
                cx.stroke(
                    &Line::new(Point::new(half, 0.0), Point::new(half, rect.height())),
                    &color,
                    &left,
                );
            }
            if right.width > 0.0
                && let Some(color) = style.border_color().right
            {
                let half = right.width / 2.0;
                cx.stroke(
                    &Line::new(
                        Point::new(rect.width() - half, 0.0),
                        Point::new(rect.width() - half, rect.height()),
                    ),
                    &color,
                    &right,
                );
            }
            if top.width > 0.0
                && let Some(color) = style.border_color().top
            {
                let half = top.width / 2.0;
                cx.stroke(
                    &Line::new(Point::new(0.0, half), Point::new(rect.width(), half)),
                    &color,
                    &top,
                );
            }
            if bottom.width > 0.0
                && let Some(color) = style.border_color().bottom
            {
                let half = bottom.width / 2.0;
                cx.stroke(
                    &Line::new(
                        Point::new(0.0, rect.height() - half),
                        Point::new(rect.width(), rect.height() - half),
                    ),
                    &color,
                    &bottom,
                );
            }
        }
        return;
    }

    use crate::{
        paint::{BorderPath, BorderPathEvent},
        unit::Pct,
    };

    let border = layout_style.border();
    let borders = [
        (
            border.top.unwrap_or(Stroke::new(0.)),
            style.border_color().top.unwrap_or_default(),
        ),
        (
            border.right.unwrap_or(Stroke::new(0.)),
            style.border_color().right.unwrap_or_default(),
        ),
        (
            border.bottom.unwrap_or(Stroke::new(0.)),
            style.border_color().bottom.unwrap_or_default(),
        ),
        (
            border.left.unwrap_or(Stroke::new(0.)),
            style.border_color().left.unwrap_or_default(),
        ),
    ];

    // Early return if no borders
    if borders.iter().all(|b| b.0.width == 0.0) {
        return;
    }

    let Pct(border_progress) = style.border_progress();

    let half_width = borders[0].0.width / 2.0;
    let rect = rect.inflate(-half_width, -half_width);

    let radii = radii_map(
        border_to_radii_view(style, rect.size(), &cx.font_size_cx),
        |r| (r - half_width).max(0.0),
    );

    let mut border_path = BorderPath::new(rect, radii);

    // Only create subsegment if needed
    if border_progress < 100. {
        border_path.subsegment(0.0..(border_progress.clamp(0.0, 100.) / 100.));
    }

    // optimize for maximum which is 12 paths and a single move to
    let mut current_path = smallvec::SmallVec::<[_; 13]>::new();
    for event in border_path.path_elements(&borders, 0.1) {
        match event {
            BorderPathEvent::PathElement(el) => {
                if !current_path.is_empty() && matches!(el, PathEl::MoveTo(_)) {
                    // extra move to's will mess up dashed patterns
                    continue;
                }
                current_path.push(el)
            }
            BorderPathEvent::NewStroke(stroke) => {
                // Render current path with previous stroke if any
                if !current_path.is_empty() && stroke.0.width > 0. {
                    cx.stroke(&current_path.as_slice(), &stroke.1, &stroke.0);
                    current_path.clear();
                } else if stroke.0.width == 0. {
                    current_path.clear();
                }
            }
        }
    }
    assert!(current_path.is_empty());
}

// Helper functions for futzing with RoundedRectRadii. These should probably be in kurbo.

fn radii_map(radii: RoundedRectRadii, f: impl Fn(f64) -> f64) -> RoundedRectRadii {
    RoundedRectRadii {
        top_left: f(radii.top_left),
        top_right: f(radii.top_right),
        bottom_left: f(radii.bottom_left),
        bottom_right: f(radii.bottom_right),
    }
}

pub(crate) const fn radii_max(radii: RoundedRectRadii) -> f64 {
    radii
        .top_left
        .max(radii.top_right)
        .max(radii.bottom_left)
        .max(radii.bottom_right)
}

fn radii_add(radii: RoundedRectRadii, offset: f64) -> RoundedRectRadii {
    radii_map(radii, |r| r + offset)
}

#[cfg(test)]
mod tests {
    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

    use super::{HasViewId, IntoView, ParentView, ViewId};
    use crate::{
        headless::{HeadlessHarness, LeakOnPanic, TestRoot},
        message::CURRENT_RUNNING_VIEW_HANDLE,
        views::{Decorators, Empty, Stack},
    };

    fn sized(size: f64) -> Empty {
        Empty::new().style(move |s| s.size(size, size))
    }

    /// Builds a parent with `build` in window A, rebuilds its children by setting the size
    /// while window B's root is current, and checks the new last child is laid out in A.
    fn rebuild_with_another_window_current(build: impl FnOnce(RwSignal<f64>, Stack) -> Stack) {
        rebuild_with_current(true, build);
    }

    /// Builds a parent with `build` in window A, rebuilds its children by setting the size
    /// with window B's root current, or with no view current, and checks the new last child is
    /// laid out in A.
    fn rebuild_with_current(b_current: bool, build: impl FnOnce(RwSignal<f64>, Stack) -> Stack) {
        let size = RwSignal::new(10.0);
        let root_a = TestRoot::new();
        let parent = build(size, Stack::new());
        let parent_id = parent.view_id();
        let mut harness_a =
            LeakOnPanic::new(HeadlessHarness::new_with_size(root_a, parent, 100.0, 100.0));
        harness_a.rebuild();
        let root_b = TestRoot::new();
        let mut harness_b = LeakOnPanic::new(HeadlessHarness::new_with_size(
            root_b,
            Empty::new(),
            100.0,
            100.0,
        ));
        harness_b.rebuild();

        let current = b_current.then(|| harness_b.root_id());
        CURRENT_RUNNING_VIEW_HANDLE.with_borrow_mut(|c| *c = current);
        size.set(20.0);
        CURRENT_RUNNING_VIEW_HANDLE.with_borrow_mut(|c| *c = Some(harness_a.root_id()));

        let child: ViewId = *parent_id.children().last().expect("a child");
        assert_eq!(
            child.root(),
            harness_a.root_id(),
            "the rebuilt child belongs to the builder's window"
        );
        harness_a.rebuild();
        let rect = harness_a.get_layout_rect(child);
        assert_eq!(
            (rect.width(), rect.height()),
            (20.0, 20.0),
            "the rebuilt child is laid out in the builder's window"
        );
    }

    #[test]
    fn reactive_children_rebuilt_while_another_window_is_current_build_into_their_own() {
        rebuild_with_another_window_current(|size, stem| {
            stem.children(move || vec![sized(size.get())])
        });
    }

    #[test]
    #[allow(deprecated)]
    fn a_derived_child_rebuilt_while_another_window_is_current_builds_into_its_own() {
        rebuild_with_another_window_current(|size, stem| {
            stem.derived_child(move || sized(size.get()).into_any())
        });
    }

    #[test]
    fn keyed_children_rebuilt_while_another_window_is_current_build_into_their_own() {
        rebuild_with_another_window_current(|size, stem| {
            stem.keyed_children(move || [size.get()], |size| size.to_bits(), sized)
        });
    }

    #[test]
    #[allow(deprecated)]
    fn a_stateful_child_rebuilt_while_another_window_is_current_builds_into_its_own() {
        rebuild_with_another_window_current(|size, stem| {
            stem.stateful_child(move || size.get(), sized)
        });
    }

    #[test]
    #[allow(deprecated)]
    fn a_stateful_child_rebuilt_with_no_current_view_builds_into_its_window() {
        rebuild_with_current(false, |size, stem| {
            stem.stateful_child(move || size.get(), sized)
        });
    }
}
