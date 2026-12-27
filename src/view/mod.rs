//! Views, and how to build one of your own.
//!
//! Most views are put together from others: a function that returns
//! `Stack::vertical().children(..)` is enough, and [`views`](crate::views) has what goes in it. A
//! type of its own that implements [`View`] is for what those cannot do, such as something drawn by
//! hand that takes the pointer.
//!
//! This page builds one, a row of five dots that shows a rating and lets the user pick another:
//!
//! ```
//! use std::any::Any;
//!
//! use floem::accesskit::{Node, Role};
//! use floem::context::{EventCx, PaintCx, StyleCx, UpdateCx};
//! use floem::event::{Event, EventPropagation, Phases, RouteKind};
//! use floem::kurbo::{Circle, Size};
//! use floem::prelude::*;
//! use floem::style::{FontSize, Style, StyleClass, StyleClassRef};
//! use floem::ui_events::{
//!     keyboard::{Key, KeyState, NamedKey},
//!     pointer::{PointerButton, PointerEvent, PointerType},
//! };
//! use floem::view::MeasureCx;
//! use floem::{Renderer, ViewId, custom_event, prop, prop_extractor, style_class};
//!
//! const DOTS: usize = 5;
//!
//! prop!(pub DotColor: Color {} = palette::css::ORANGE);
//! prop_extractor! { RatingStyle { color: DotColor, font_size: FontSize } }
//! style_class!(pub RatingClass);
//!
//! /// Fired when the user picks another rating.
//! #[derive(Clone, Debug, PartialEq)]
//! pub struct RatingChanged(pub usize);
//! custom_event!(RatingChanged for Rating);
//!
//! /// Five dots in a row, as many of them filled as the rating says.
//! pub struct Rating {
//!     id: ViewId,
//!     value: usize,
//!     style: RatingStyle,
//! }
//!
//! impl Rating {
//!     pub fn new(value: impl Fn() -> usize + 'static) -> Self {
//!         let id = ViewId::new();
//!         Effect::new(move |_| id.update_state(value()));
//!         Rating {
//!             id,
//!             value: 0,
//!             style: Default::default(),
//!         }
//!     }
//!
//!     pub fn on_change(self, on_change: impl Fn(usize) + 'static) -> Self {
//!         self.on_event_stop(RatingChanged::listener(), move |_, changed| {
//!             on_change(changed.0)
//!         })
//!     }
//!
//!     fn pick(&self, value: usize) {
//!         if value != self.value {
//!             let to_this_view = RouteKind::Directed {
//!                 target: self.id.element_id(),
//!                 phases: Phases::TARGET,
//!             };
//!             self.id
//!                 .route_event(Event::new_custom(RatingChanged(value)), to_this_view);
//!         }
//!     }
//! }
//!
//! impl View for Rating {
//!     fn id(&self) -> ViewId {
//!         self.id
//!     }
//!
//!     fn view_class(&self) -> Option<StyleClassRef> {
//!         Some(RatingClass::class_ref())
//!     }
//!
//!     fn view_style(&self) -> Option<Style> {
//!         Some(Style::new().theme_focus())
//!     }
//!
//!     fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
//!         if let Ok(value) = state.downcast::<usize>() {
//!             self.value = *value;
//!             self.id.request_paint();
//!         }
//!     }
//!
//!     fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
//!         if self.style.read(cx) {
//!             let _ = self.id.mark_view_layout_dirty();
//!             self.id.request_layout();
//!             self.id.request_paint();
//!         }
//!     }
//!
//!     fn measure(&mut self, _cx: &mut MeasureCx) -> Option<Size> {
//!         let dot = self.style.font_size();
//!         Some(Size::new(DOTS as f64 * dot, dot))
//!     }
//!
//!     fn paint(&mut self, cx: &mut PaintCx) {
//!         let content = self.id.local_content_rect();
//!         let dot = self.style.font_size();
//!         for at in 0..DOTS {
//!             let middle = content.origin() + ((at as f64 + 0.5) * dot, dot / 2.0);
//!             let filled = at < self.value;
//!             let color = self
//!                 .style
//!                 .color()
//!                 .multiply_alpha(if filled { 1.0 } else { 0.2 });
//!             cx.fill(&Circle::new(middle, dot * 0.4), color, 0.0);
//!         }
//!     }
//!
//!     fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
//!         match &cx.event {
//!             Event::Pointer(PointerEvent::Down(press))
//!                 if press.button == Some(PointerButton::Primary)
//!                     || press.pointer.pointer_type == PointerType::Touch =>
//!             {
//!                 let x = press.state.logical_point().x - self.id.local_content_rect().x0;
//!                 let dot = (x / self.style.font_size()).max(0.0) as usize;
//!                 self.pick(dot.min(DOTS - 1) + 1);
//!             }
//!             Event::Key(key) if key.event.state == KeyState::Down => match key.event.key {
//!                 Key::Named(NamedKey::ArrowRight) => self.pick(DOTS.min(self.value + 1)),
//!                 Key::Named(NamedKey::ArrowLeft) => self.pick(self.value.saturating_sub(1)),
//!                 _ => return EventPropagation::Continue,
//!             },
//!             _ => return EventPropagation::Continue,
//!         }
//!         EventPropagation::Stop
//!     }
//!
//!     fn semantics(&self, node: &mut Node) {
//!         node.set_role(Role::Slider);
//!         node.set_min_numeric_value(0.0);
//!         node.set_max_numeric_value(DOTS as f64);
//!         node.set_numeric_value(self.value as f64);
//!     }
//! }
//!
//! // An app uses it as any other view.
//! fn stars(stars: RwSignal<usize>) -> impl IntoView {
//!     Rating::new(move || stars.get())
//!         .on_change(move |value| stars.set(value))
//!         .style(|s| s.font_size(20).set(DotColor, palette::css::GOLD))
//! }
//! # let rating = RwSignal::new(2);
//! # let mut harness = floem::headless::HeadlessHarness::open(move |_| stars(rating), (200.0, 50.0));
//! # harness.settle().unwrap();
//! # harness.click(70.0, 10.0);
//! # assert_eq!(rating.get_untracked(), 4);
//! ```
//!
//! ## State
//!
//! A view has a [`ViewId`], made with it, and gives it from [`View::id`]. The struct is made once.
//! What changes later comes in by a message: an effect reads the signals and sends the value with
//! [`ViewId::update_state`], and [`View::update`] stores it and asks for what it changes, here to
//! paint again. A signal read outside an effect is read once.
//!
//! What to ask for, all on [`ViewId`]:
//!
//! | What changed | Call |
//! |---|---|
//! | what the view draws | [`request_paint`](ViewId::request_paint) |
//! | the size of its content | [`mark_view_layout_dirty`](ViewId::mark_view_layout_dirty) and [`request_layout`](ViewId::request_layout) |
//! | what [`View::view_style`] gives | [`request_style`](ViewId::request_style) with [`StyleReason::view_style`](crate::style::recalc::StyleReason::view_style) |
//! | what [`View::semantics`] tells, other than by a message or a signal | [`request_semantics`](ViewId::request_semantics) |
//!
//! ## Size
//!
//! [`View::measure`] gives the size of the content, here from the font size. Layout adds the
//! padding and the border, and the view's style can give it another size. [`MeasureCx`] has the
//! width when layout has settled it, for content that wraps. A view with nothing to measure leaves
//! it out and takes its size from its style.
//!
//! ## Painting
//!
//! [`View::paint`] draws with the [`PaintCx`], which is a [`Renderer`], from the view's own top
//! left corner. [`ViewId::local_content_rect`] is the box inside the padding and the border. floem
//! has drawn the background and the border by then, and draws the children after.
//!
//! A view that moves something by hand takes the time from [`ViewId::now`], and asks to paint again
//! while it moves.
//!
//! ## Styles
//!
//! [`prop!`](crate::prop) makes a style property, and [`prop_extractor!`](crate::prop_extractor) a
//! struct that reads some of them, floem's own too, in [`View::style_pass`]. `read` returns whether
//! one has changed. [`style_class!`](crate::style_class) and [`View::view_class`] give the view a
//! class, by which a theme or an app styles all of its kind. [`View::view_style`] is the style it
//! starts from, under all others.
//!
//! ## Pointer and keyboard
//!
//! [`View::event`] takes the events of the view and of the views in it, with every position from
//! the view's own top left corner. It returns [`EventPropagation::Stop`] for one it has used. A view
//! that wants an event before the views in it takes it in [`View::event_capture`].
//!
//! Keys go to the view that has the focus. `keyboard_navigable` in its style lets the view have it,
//! by the Tab key or a click. The rating's `theme_focus` does the same, and shows it by an outline. [`ViewId::request_focus`] gives it the focus by hand.
//!
//! ## An event of its own
//!
//! [`custom_event!`](crate::custom_event) makes a type an event, and names the view that fires it,
//! so that listening for it on another does not compile. [`ViewId::route_event`] fires it. A method
//! such as `on_change` spares an app the listener. The rating does not store the value it was given
//! by a click: the app does, and the effect brings it back.
//!
//! ## For a screen reader
//!
//! [`View::semantics`] says what the view is and what it shows. See
//! [`accessibility`](crate::accessibility). Tests find the view by it too.
//!
//! ## Children
//!
//! A view that holds others implements [`ParentView`], most often with nothing in it, and gets
//! `children` and its kin. floem lays its children out by the view's style, and paints them and
//! sends them events, so it does no more for them. They give the view its size, and `measure` is not
//! called:
//!
//! ```
//! use floem::prelude::*;
//! use floem::ViewId;
//!
//! struct Card {
//!     id: ViewId,
//! }
//!
//! impl View for Card {
//!     fn id(&self) -> ViewId {
//!         self.id
//!     }
//! }
//!
//! impl ParentView for Card {}
//!
//! let card = Card { id: ViewId::new() };
//! card.children(("Dots", Empty::new()));
//! ```
//!
//! ## Testing it
//!
//! A [`HeadlessHarness`](crate::headless::HeadlessHarness) opens a window with no screen, and
//! clicks, types and reads what was drawn. The
//! [rating example](https://github.com/lapce/floem/tree/main/examples/rating) is this view with its
//! tests.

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

pub use id::ViewId;
pub(crate) use id::process_pending_scope_reparents;
pub(crate) use id::request_structural_selector_restyle;
#[doc(hidden)]
pub use into_children::ChildrenSource;
pub use into_children::IntoChildren;
pub use into_iter::*;
#[doc(hidden)]
pub use into_value::ValueSource;
pub use into_value::{IntoText, IntoValue};
#[doc(hidden)]
pub use marker::{Reactive, Static};
pub(crate) use state::*;
pub(crate) use storage::*;
pub use storage::{
    AvailableSpace, BaselineFn, FinalizeFn, LayoutNodeCx, LayoutTree, MeasureCx, MeasureFn,
    MeasureFnCx,
};
pub use tuple::*;
pub use view_ref::ViewRef;

use crate::call_site::CallSite;
use floem_reactive::{Effect, ReadSignal, RwSignal, Scope, SignalGet};
use peniko::{Brush, kurbo::*};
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
    ///
    /// A view given to it as an argument is built before it and does not find its context.
    /// Build the view in a closure, `provider.children(move || ..)`, to have it.
    fn scope(&self) -> Option<Scope> {
        None
    }

    /// What this view keeps in place of `child`: `child` itself, or a view around it.
    #[doc(hidden)]
    fn holder_of(child: AnyView) -> AnyView {
        child
    }

    /// Adds children to this view: one view or a list of them (an array, a tuple, a `Vec`, a
    /// slice, or `()` for none), or a closure returning one, which runs again when anything it
    /// reads changes. See [`IntoChildren`].
    ///
    /// [`children_from`](Self::children_from) builds children from one value, and only that
    /// value counts. [`keyed_children`](Self::keyed_children) is for a list, where the rows that
    /// stay are kept.
    ///
    /// Static children are converted into views now, in this view's scope, and attached at the
    /// next update. A child built under another window's root panics here.
    ///
    /// A closure is called at the next update and again whenever what it read changes. Each
    /// run replaces this call's children, and only them; the children of the previous run are
    /// removed from the view tree and their scope disposed. Removing the view stops the
    /// tracking.
    ///
    /// A floem callback (an event handler, the handler of a value sent from another
    /// thread, timer, animation callback, menu action or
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
    /// What a run builds is in a scope of that run, and so is what is nested in it, however deep.
    /// All of it finds the context of the views around it.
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
                    .enter(move || {
                        children()
                            .into_iter()
                            .map(Self::holder_of)
                            .collect::<Vec<_>>()
                    });
                for child in &children {
                    id::assert_same_root(id, child.id());
                }
                id.set_child_call_waiting(call, children.iter().map(|child| child.id()).collect());
                id.setup_reactive_children_deferred(move || {
                    id.set_child_call_waiting(call, Vec::new());
                    id.attach_child_call_views(call, children);
                    id.request_all();
                });
            }
            ChildrenSource::Reactive(children_fn) => {
                let site = CallSite::caller();
                id.setup_reactive_children_deferred(move || {
                    id.in_child_call_scope(call, || {
                        let children_fn = Box::new(Scope::current().enter_child(move |_| {
                            children_fn().into_iter().map(Self::holder_of).collect()
                        }));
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

    /// Adds children made from one value, and only that value counts.
    ///
    /// `state_fn` returns the value, and what it reads is tracked. `children_fn` builds this
    /// call's children from the value, one view or a list of them, and what it reads is not
    /// tracked. When what `state_fn` read changes, this call's children are replaced in its place (see
    /// [`ParentView::children`]); the old ones are removed from the view tree and their scope
    /// disposed. Removing the view stops the tracking.
    ///
    /// Writes made in one floem callback rebuild these children once, when it returns, with
    /// every write applied, as [`ParentView::children`] describes.
    ///
    /// What is built for a state is in a scope of its own, and so is what is nested in it,
    /// however deep. All of it finds the context of the views around it.
    ///
    /// ## Example
    /// ```rust,no_run
    /// use floem::prelude::*;
    /// use floem::views::Stack;
    ///
    /// let count = RwSignal::new(2);
    ///
    /// Stack::new().children_from(
    ///     move || count.get(),
    ///     |n| (0..n).map(|i| Label::new(i)).collect::<Vec<_>>(),
    /// );
    /// ```
    #[cfg_attr(debug_assertions, track_caller)]
    fn children_from<S, SF, CF, C>(self, state_fn: SF, children_fn: CF) -> Self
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
                    let children = children_fn(state).into_view_iter();
                    children.map(Self::holder_of).collect::<Vec<_>>()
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

    /// Adds children for a list, where the rows that stay are kept.
    ///
    /// `children` with a closure builds all its children again on every update. Here a key says
    /// which item is which: a new key gets a new child, and a key that stays keeps its child.
    /// This call's
    /// children keep its place among the view's children (see [`ParentView::children`]); a child
    /// whose key leaves is removed from the view tree and its scope disposed, after its
    /// `on_cleanup` actions run. Removing the view stops the tracking.
    ///
    /// Writes made in one floem callback rebuild these children once, when it returns, with
    /// every write applied, as [`ParentView::children`] describes.
    ///
    /// Each child is built in a scope of its own, and so is what is nested in it, however deep. All
    /// of it finds the context of the views around it.
    ///
    /// The list reruns for the signals that `items_fn` and `key_fn` read. What `view_fn` reads
    /// is read once: give the child a closure, or children of its own, to follow a signal.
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
                let build = Scope::current()
                    .enter_child(move |item: T| Self::holder_of(view_fn(item).into_any()));
                // What an item reads as it is built would rerun the whole list.
                let view_fn = move |item| Effect::untrack(|| build(item));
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

/// What floem draws, lays out and sends events to.
///
/// Only [`id`](Self::id) has to be there. The others are for what the view does itself. The
/// [module's page](self) builds one.
pub trait View {
    /// The id the view was made with.
    fn id(&self) -> ViewId;

    /// The style the view starts from, under every other one it gets. Read again only after
    /// [`ViewId::request_all`], or a [`ViewId::request_style`] with
    /// [`StyleReason::view_style`](crate::style::recalc::StyleReason::view_style).
    fn view_style(&self) -> Option<Style> {
        None
    }

    /// The class of all views of this kind, by which a theme and an app style them.
    fn view_class(&self) -> Option<StyleClassRef> {
        None
    }

    /// The name of the view in the inspector and in messages: the type's name.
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

    /// Takes a message sent to the view with [`ViewId::update_state`], most often by an effect that
    /// read a signal.
    ///
    /// Downcast `state` to the type that was sent, store it, and ask for what it changes:
    /// [`ViewId::request_paint`] for what is drawn, [`ViewId::mark_view_layout_dirty`] and
    /// [`ViewId::request_layout`] for the size of the content, [`ViewId::request_style`] for what
    /// [`view_style`](Self::view_style) gives.
    fn update(&mut self, cx: &mut UpdateCx, state: Box<dyn Any>) {
        // these are here to just ignore these arguments in the default case
        let _ = cx;
        let _ = state;
    }

    /// Reads the view's own style properties, once floem has worked out its style.
    ///
    /// A [`prop_extractor!`](crate::prop_extractor) struct reads them, and says whether one has
    /// changed. Then ask for what depends on them: [`ViewId::request_paint`] for what is drawn, and
    /// [`ViewId::mark_view_layout_dirty`] and [`ViewId::request_layout`] for the size of the
    /// content.
    fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
        let _ = cx;
    }

    /// The size of the view's content, for a view that takes its size from what it draws, as text
    /// or an image does.
    ///
    /// Layout asks it of a view that has no children, and adds the padding and the border. `None`,
    /// the default, says that the view has no content of its own to size: its box is what its
    /// style and its parent make it. A view with children is not asked, as they give it its size.
    ///
    /// It can be called several times in a layout, with other room each time, so it should be
    /// cheap when it is asked the same again.
    ///
    /// Layout is running, so use the fields of the view. An id cannot be asked for a place or a
    /// size, and a signal that is read here is not followed. What follows a signal that is set
    /// here runs after the layout. When the size of the content changes, the view calls
    /// [`ViewId::mark_view_layout_dirty`] and [`ViewId::request_layout`]. Without the first, layout
    /// uses the size it has.
    ///
    /// A view that lays out several boxes, needs its final size or has a baseline puts a
    /// [`LayoutNodeCx`] on its layout node in place of this.
    ///
    /// ```
    /// use floem::kurbo::Size;
    /// use floem::view::{MeasureCx, View, ViewId};
    ///
    /// /// Dots of 10 by 10, in as many rows as they need.
    /// struct Dots {
    ///     id: ViewId,
    ///     count: usize,
    /// }
    ///
    /// impl View for Dots {
    ///     fn id(&self) -> ViewId {
    ///         self.id
    ///     }
    ///
    ///     fn measure(&mut self, cx: &mut MeasureCx) -> Option<Size> {
    ///         let in_a_row = match cx.width() {
    ///             Some(width) => ((width / 10.0) as usize).max(1),
    ///             None => self.count.max(1),
    ///         };
    ///         let rows = self.count.div_ceil(in_a_row);
    ///         Some(Size::new(in_a_row as f64 * 10.0, rows as f64 * 10.0))
    ///     }
    /// }
    /// ```
    fn measure(&mut self, cx: &mut MeasureCx) -> Option<Size> {
        let _ = cx;
        None
    }

    /// Handles an event during the **capture phase** of event propagation.
    ///
    /// The capture phase runs **from the root of the dispatch path down toward
    /// the target element**, before the target itself receives the event. This
    /// method is invoked for each element encountered during that downward
    /// traversal, and not for the target: a view takes an event of its own, such as a
    /// press on it, in [`Self::event`].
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
    /// 1. [`Self::event_capture`] on the ancestors, from the root down to the target's parent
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

    /// Draws the view's own content, from its top left corner.
    ///
    /// floem has drawn the background and the border before, and draws the children after.
    fn paint(&mut self, cx: &mut PaintCx) {
        let _ = cx;
    }

    /// Draws over the view's children, after them.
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

    fn measure(&mut self, cx: &mut MeasureCx) -> Option<Size> {
        (**self).measure(cx)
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
    use crate::{
        paint::{BorderPath, BorderPathEvent},
        unit::Pct,
    };

    let border = layout_style.border();
    let color = style.border_color();
    let borders = [
        (border.top, color.top),
        (border.right, color.right),
        (border.bottom, color.bottom),
        (border.left, color.left),
    ]
    .map(|(stroke, brush)| (stroke.unwrap_or(Stroke::new(0.)), brush.unwrap_or_default()));

    // Early return if no borders
    if borders.iter().all(|b| b.0.width == 0.0) {
        return;
    }

    let Pct(border_progress) = style.border_progress();

    // vger draws neither a part of a border nor dashes, and shows where the pieces of a path meet.
    let vger = cx.is_vger();
    let whole = vger || border_progress >= 100.;
    let undashed = vger || borders.iter().all(|b| b.0.dash_pattern.is_empty());
    let square = radii_max(border_to_radii_view(style, rect.size(), &cx.font_size_cx)) == 0.0;
    let sides_differ = borders.windows(2).any(|sides| sides[0] != sides[1]);
    if sides_differ && whole && square {
        paint_square_sides(cx, &borders, rect);
        return;
    }
    // The path along the middle of a border has round joins and an open end, which take off the
    // corners of a square box.
    if whole && undashed && (sides_differ || (square && !vger)) {
        let radii = border_to_radii_view(style, rect.size(), &cx.font_size_cx);
        paint_round_sides(cx, &borders, rect, radii);
        return;
    }

    let [top, right, bottom, left] = [0, 1, 2, 3].map(|side| borders[side].0.width / 2.0);
    let rect = rect.inset(Insets::new(-left, -top, -right, -bottom));

    let radii = border_to_radii_view(style, rect.size(), &cx.font_size_cx);
    let inner = |r: f64, a: f64, b: f64| (r - (a + b) / 2.0).max(0.0);
    let radii = RoundedRectRadii {
        top_left: inner(radii.top_left, top, left),
        top_right: inner(radii.top_right, top, right),
        bottom_right: inner(radii.bottom_right, bottom, right),
        bottom_left: inner(radii.bottom_left, bottom, left),
    };

    if vger && !sides_differ {
        let (stroke, brush) = &borders[0];
        if square {
            cx.stroke(&rect, brush, &stroke.clone().with_join(Join::Miter));
        } else {
            cx.stroke(&rect.to_rounded_rect(radii), brush, stroke);
        }
        return;
    }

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

/// Paints the sides of a border that are not all alike, inside a `rect` with square corners.
/// `borders` starts at the top and goes clockwise.
fn paint_square_sides(cx: &mut PaintCx, borders: &[(Stroke, Brush); 4], rect: Rect) {
    // The top and the bottom go over the left and the right, as with vger.
    for side in [3, 1, 0, 2] {
        let (stroke, brush) = &borders[side];
        if stroke.width == 0.0 {
            continue;
        }
        let across = stroke.width.min(if side % 2 == 0 {
            rect.height()
        } else {
            rect.width()
        });
        let band = match side {
            0 => Rect {
                y1: rect.y0 + across,
                ..rect
            },
            1 => Rect {
                x0: rect.x1 - across,
                ..rect
            },
            2 => Rect {
                y0: rect.y1 - across,
                ..rect
            },
            _ => Rect {
                x1: rect.x0 + across,
                ..rect
            },
        };
        if stroke.dash_pattern.is_empty() {
            cx.fill(&band, brush, 0.0);
        } else {
            let middle = band.center();
            let line = if side % 2 == 0 {
                Line::new((band.x0, middle.y), (band.x1, middle.y))
            } else {
                Line::new((middle.x, band.y0), (middle.x, band.y1))
            };
            cx.stroke(&line, brush, stroke);
        }
    }
}

/// Paints a border between the rounded `rect` and the inner edge that the widths of the sides
/// leave.
fn paint_round_sides(
    cx: &mut PaintCx,
    borders: &[(Stroke, Brush); 4],
    rect: Rect,
    radii: RoundedRectRadii,
) {
    // Sides next to each other of one brush are one outline, or their shared edge at a corner would
    // show.
    let goes_on = |side: usize| {
        let ((from, one), (to, other)) = (&borders[side % 4], &borders[(side + 1) % 4]);
        from.width > 0.0 && to.width > 0.0 && one == other
    };
    if (0..4).all(goes_on) {
        let path = round_sides(0, 4, borders, rect, radii);
        cx.fill(&path, &borders[0].1, 0.0);
        return;
    }
    for first in (0..4).filter(|side| borders[*side].0.width > 0.0 && !goes_on(side + 3)) {
        let count = 1 + (first..first + 3).take_while(|side| goes_on(*side)).count();
        let path = round_sides(first, count, borders, rect, radii);
        cx.fill(&path, &borders[first].1, 0.0);
    }
}

/// The outline of `count` sides of a border from the side `first` on, clockwise. A side shares a
/// corner with the side next to it half and half, and has all of it if there is no border on that
/// one.
fn round_sides(
    first: usize,
    count: usize,
    borders: &[(Stroke, Brush); 4],
    rect: Rect,
    radii: RoundedRectRadii,
) -> BezPath {
    let max_radius = rect.size().min_side() / 2.0;
    let width = |side: usize| borders[side % 4].0.width;
    // The arc of a corner, clockwise, on the outer or the inner edge. Corner `n` is where side
    // `n` starts.
    let arc = |corner: usize, inner: bool, from: f64, to: f64| {
        let corner = corner % 4;
        let (at, into, radius) = match corner {
            0 => (
                Point::new(rect.x0, rect.y0),
                Vec2::new(1.0, 1.0),
                radii.top_left,
            ),
            1 => (
                Point::new(rect.x1, rect.y0),
                Vec2::new(-1.0, 1.0),
                radii.top_right,
            ),
            2 => (
                Point::new(rect.x1, rect.y1),
                Vec2::new(-1.0, -1.0),
                radii.bottom_right,
            ),
            _ => (
                Point::new(rect.x0, rect.y1),
                Vec2::new(1.0, -1.0),
                radii.bottom_left,
            ),
        };
        let radius = radius.clamp(0.0, max_radius);
        let (one, other) = (width(corner), width(corner + 3));
        let inset = match (inner, corner % 2) {
            (false, _) => Vec2::ZERO,
            (true, 0) => Vec2::new(other, one),
            (true, _) => Vec2::new(one, other),
        };
        let center = at + into * radius;
        let arc_radii = Vec2::new(radius - inset.x, radius - inset.y);
        if arc_radii.x <= 0.0 || arc_radii.y <= 0.0 {
            // The inner edge has a square corner.
            let at = at + Vec2::new(into.x * inset.x, into.y * inset.y);
            return Arc::new(at, Vec2::ZERO, 0.0, 0.0, 0.0);
        }
        let quarter = std::f64::consts::FRAC_PI_2;
        Arc::new(
            center,
            arc_radii,
            quarter * ((corner + 2) as f64 + from),
            quarter * (to - from),
            0.0,
        )
    };
    let last = first + count;
    let ring = count == 4;
    let from = match width(first + 3) > 0.0 {
        true if !ring => 0.5,
        _ => 0.0,
    };
    let to = match width(last) > 0.0 {
        true if !ring => 0.5,
        _ => 1.0,
    };
    // The part of a corner that the sides have.
    let part = |corner: usize| {
        let from = if corner == first { from } else { 0.0 };
        (from, if corner == last { to } else { 1.0 })
    };
    let corners = first..if ring { last } else { last + 1 };
    let outer = corners.clone().map(|corner| {
        let (from, to) = part(corner);
        arc(corner, false, from, to)
    });
    let inner = corners.rev().map(|corner| {
        let (from, to) = part(corner);
        arc(corner, true, to, from)
    });
    let mut path = BezPath::new();
    let mut add = |arcs: &mut dyn Iterator<Item = Arc>, mut starts: bool| {
        for el in arcs.flat_map(|arc| arc.path_elements(0.01).collect::<Vec<_>>()) {
            match el {
                PathEl::MoveTo(at) if !starts => path.line_to(at),
                el => path.push(el),
            }
            starts = false;
        }
    };
    let (mut outer, mut inner) = (outer, inner);
    add(&mut outer, true);
    add(&mut inner, ring);
    path.close_path();
    path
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
    use peniko::Color;
    use peniko::color::palette::css;
    use peniko::kurbo::{Rect, Shape};

    use super::{HasViewId, ParentView, ViewId};
    use crate::paint::record::PaintEntry;
    use crate::prelude::UnitExt;
    use crate::style::Style;
    use crate::{
        headless::{HeadlessHarness, LeakOnPanic, TestRoot},
        views::{Decorators, Empty, Stack},
    };
    use peniko::kurbo::Point;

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
        crate::window::current::set_or_unset(current);
        size.set(20.0);
        crate::window::current::set_or_unset(Some(harness_a.root_id()));

        let child: ViewId = *parent_id.children().last().expect("a child");
        assert_eq!(
            child.root(),
            harness_a.root_id(),
            "the rebuilt child belongs to the builder's window"
        );
        harness_a.rebuild();
        let rect = harness_a.layout_rect_in_parent(child);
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
    fn keyed_children_rebuilt_while_another_window_is_current_build_into_their_own() {
        rebuild_with_another_window_current(|size, stem| {
            stem.keyed_children(move || [size.get()], |size| size.to_bits(), sized)
        });
    }

    #[test]
    fn children_from_rebuilt_while_another_window_is_current_build_into_their_own() {
        rebuild_with_another_window_current(|size, stem| {
            stem.children_from(move || size.get(), |size| vec![sized(size)])
        });
    }

    #[test]
    fn children_from_rebuilt_with_no_current_view_build_into_their_window() {
        rebuild_with_current(false, |size, stem| {
            stem.children_from(move || size.get(), |size| vec![sized(size)])
        });
    }

    /// The box whose border the tests draw, on white.
    const BORDERED: Rect = Rect::new(20.0, 20.0, 80.0, 50.0);

    fn bordered(scale: f64, style: impl Fn(Style) -> Style + 'static) -> HeadlessHarness {
        let root = TestRoot::new();
        let view = Stack::new()
            .children(Empty::new().style(move |s| {
                style(
                    s.absolute()
                        .inset_left(BORDERED.x0)
                        .inset_top(BORDERED.y0)
                        .size(BORDERED.width(), BORDERED.height()),
                )
            }))
            .style(|s| s.size_full().background(css::WHITE));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 70.0);
        harness.set_scale(scale);
        harness.set_size(100.0, 70.0);
        harness
    }

    /// Checks each pixel of a picture at `scale` against `want`, which gives the color at a point
    /// of the window. A pixel is the mean over its area, give or take `slack`.
    fn assert_drawn(
        what: &str,
        scale: f64,
        slack: f64,
        style: impl Fn(Style) -> Style + 'static,
        want: impl Fn(Point) -> Color,
    ) {
        const N: usize = 4;
        let harness = bordered(scale, style);
        let shot = harness
            .with_window(|window| window.screenshot())
            .expect("a screenshot");
        assert_eq!(f64::from(shot.width), 100.0 * scale);
        for y in 0..shot.height as usize {
            for x in 0..shot.width as usize {
                let mut mean = [0.0; 3];
                for n in 0..N * N {
                    let at = |i: usize| (i as f64 + 0.5) / N as f64;
                    let (px, py) = (x as f64 + at(n % N), y as f64 + at(n / N));
                    let point = Point::new(px / scale, py / scale);
                    let color = want(point).to_rgba8();
                    for (mean, part) in mean.iter_mut().zip([color.r, color.g, color.b]) {
                        *mean += f64::from(part) / (N * N) as f64;
                    }
                }
                let at = (y * shot.width as usize + x) * 4;
                let got = &shot.data[at..at + 3];
                assert!(
                    got.iter()
                        .zip(mean)
                        .all(|(got, want)| (f64::from(*got) - want).abs() <= slack * 255.0 + 1.0),
                    "{what}, scale {scale}: pixel ({x}, {y}) is {got:?}, not {mean:?}"
                );
            }
        }
    }

    /// Whether `point` is in the border of these widths, from the top clockwise, around
    /// [`BORDERED`] with corners of `radius`.
    fn in_border(point: Point, [top, right, bottom, left]: [f64; 4], radius: f64) -> bool {
        let inside = |rect: Rect, radii: [(f64, f64); 4]| {
            let corner = |x: f64, y: f64, (rx, ry): (f64, f64)| {
                // How far `point` is into the corner's box, which is `rx` by `ry`.
                let (dx, dy) = (rx - x, ry - y);
                dx <= 0.0 || dy <= 0.0 || (dx / rx).hypot(dy / ry) <= 1.0
            };
            let (l, t) = (point.x - rect.x0, point.y - rect.y0);
            let (r, b) = (rect.x1 - point.x, rect.y1 - point.y);
            rect.contains(point)
                && corner(l, t, radii[0])
                && corner(r, t, radii[1])
                && corner(r, b, radii[2])
                && corner(l, b, radii[3])
        };
        let hole = Rect::new(
            BORDERED.x0 + left,
            BORDERED.y0 + top,
            BORDERED.x1 - right,
            BORDERED.y1 - bottom,
        );
        let less = |x: f64, y: f64| ((radius - x).max(0.0), (radius - y).max(0.0));
        inside(BORDERED, [(radius, radius); 4])
            && !inside(
                hole,
                [
                    less(left, top),
                    less(right, top),
                    less(right, bottom),
                    less(left, bottom),
                ],
            )
    }

    fn widths(s: Style, [top, right, bottom, left]: [f64; 4]) -> Style {
        s.border_top(top)
            .border_right(right)
            .border_bottom(bottom)
            .border_left(left)
    }

    fn one_side_or_uneven() -> Vec<[f64; 4]> {
        let mut all = vec![
            [2.0, 4.0, 6.0, 8.0],
            [3.0, 3.0, 0.0, 0.0],
            [1.0, 0.0, 1.0, 0.0],
        ];
        for width in [1.0, 8.0] {
            for side in 0..4 {
                let mut one = [0.0; 4];
                one[side] = width;
                all.push(one);
            }
        }
        all
    }

    #[test]
    fn a_border_fills_the_width_of_each_side_inside_its_box() {
        for scale in [1.0, 2.0] {
            for sides in one_side_or_uneven() {
                assert_drawn(
                    &format!("{sides:?}"),
                    scale,
                    0.0,
                    move |s| widths(s, sides).border_color(css::NAVY),
                    move |point| match in_border(point, sides, 0.0) {
                        true => css::NAVY,
                        false => css::WHITE,
                    },
                );
            }
        }
    }

    #[test]
    fn a_border_alike_on_all_sides_fills_the_corners_of_a_square_box() {
        for scale in [1.0, 2.0] {
            for width in [1.0, 2.0, 8.0] {
                assert_drawn(
                    &format!("{width} on all sides"),
                    scale,
                    0.0,
                    move |s| s.border(width).border_color(css::NAVY),
                    move |point| match in_border(point, [width; 4], 0.0) {
                        true => css::NAVY,
                        false => css::WHITE,
                    },
                );
            }
        }
    }

    #[test]
    fn a_border_on_some_sides_of_a_round_box_follows_its_corners() {
        for scale in [1.0, 2.0] {
            for sides in one_side_or_uneven() {
                for radius in [5.0, 12.0] {
                    assert_drawn(
                        &format!("{sides:?}, radius {radius}"),
                        scale,
                        0.2,
                        move |s| {
                            widths(s, sides)
                                .border_color(css::BLACK)
                                .border_radius(radius)
                        },
                        move |point| match in_border(point, sides, radius) {
                            true => css::BLACK,
                            false => css::WHITE,
                        },
                    );
                }
            }
        }
    }

    #[test]
    fn sides_of_their_own_color_meet_without_a_hole() {
        let [top, right, bottom, left] = [2.0, 4.0, 6.0, 8.0];
        let colors = |s: Style| {
            s.border_top_color(css::RED)
                .border_right_color(css::GREEN)
                .border_bottom_color(css::BLUE)
                .border_left_color(css::BLACK)
        };
        for scale in [1.0, 2.0] {
            assert_drawn(
                "a color for each side",
                scale,
                0.0,
                move |s| colors(widths(s, [top, right, bottom, left])),
                move |point| match point {
                    _ if !BORDERED.contains(point) => css::WHITE,
                    Point { y, .. } if y < BORDERED.y0 + top => css::RED,
                    Point { y, .. } if y >= BORDERED.y1 - bottom => css::BLUE,
                    Point { x, .. } if x < BORDERED.x0 + left => css::BLACK,
                    Point { x, .. } if x >= BORDERED.x1 - right => css::GREEN,
                    _ => css::WHITE,
                },
            );
        }
    }

    #[test]
    fn a_side_that_no_style_colors_has_the_text_color() {
        type Colored = fn(Style) -> Style;
        let none = |s: Style| s.set(crate::style::BorderLeftColor, None);
        let cases: [(&str, Colored, [Color; 4]); 6] = [
            ("the text color of the theme", |s| s, [css::BLACK; 4]),
            ("a text color", |s| s.color(css::RED), [css::RED; 4]),
            (
                "transparent",
                |s| s.color(css::RED).border_color(Color::TRANSPARENT),
                [css::WHITE; 4],
            ),
            (
                "one side of its own",
                |s| s.color(css::RED).border_top_color(css::BLUE),
                [css::BLUE, css::RED, css::RED, css::RED],
            ),
            (
                "one side of none",
                none,
                [css::BLACK, css::BLACK, css::BLACK, css::WHITE],
            ),
            (
                "one side unset again",
                |s| {
                    s.border_color(css::BLUE)
                        .unset_border_right_color()
                        .color(css::RED)
                },
                [css::BLUE, css::RED, css::BLUE, css::BLUE],
            ),
        ];
        for (what, colored, colors) in cases {
            let widths = [4.0; 4];
            let [top, right, bottom, left] = colors;
            assert_drawn(
                what,
                1.0,
                0.0,
                move |s| colored(s.border(4.0)),
                move |point| match point {
                    _ if !in_border(point, widths, 0.0) => css::WHITE,
                    Point { y, .. } if y < BORDERED.y0 + 4.0 => top,
                    Point { y, .. } if y >= BORDERED.y1 - 4.0 => bottom,
                    Point { x, .. } if x < BORDERED.x0 + 4.0 => left,
                    _ => right,
                },
            );
        }
    }

    #[test]
    fn a_border_goes_with_a_text_color_from_above_that_changes() {
        use peniko::Brush;

        let root = TestRoot::new();
        let themed = crate::style::theme::DesignSystem::light().text();
        let color = RwSignal::new(None);
        let bordered = Empty::new().style(|s| {
            s.size(40.0, 20.0)
                .border(2.0)
                .hover(|s| s.color(css::GREEN))
        });
        let id = bordered.view_id();
        let view = Stack::new()
            .children(bordered)
            .style(move |s| s.apply_opt(color.get(), Style::color));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 70.0);
        let mut drawn = || {
            harness.rebuild();
            let record = harness.paint_record();
            let brushes = record.draws_of(id).filter_map(|entry| match entry {
                PaintEntry::Stroke { brush, .. } | PaintEntry::Fill { brush, .. } => {
                    Some(brush.clone())
                }
                _ => None,
            });
            brushes.collect::<Vec<_>>()
        };
        let all_are = |drawn: Vec<Brush>, color: Color| {
            assert!(!drawn.is_empty(), "nothing is drawn, not {color:?}");
            assert!(
                drawn.iter().all(|brush| *brush == Brush::Solid(color)),
                "{drawn:?}, not {color:?}"
            );
        };
        all_are(drawn(), themed);
        color.set(Some(css::RED));
        all_are(drawn(), css::RED);
        color.set(None);
        all_are(drawn(), themed);
        harness.clear_paint_request();
        harness.pointer_move(5.0, 5.0);
        assert!(harness.paint_requested());
        let record = harness.paint_record();
        let green = record.draws_of(id).any(|entry| {
            matches!(entry, PaintEntry::Stroke { brush, .. } | PaintEntry::Fill { brush, .. }
                if *brush == Brush::Solid(css::GREEN))
        });
        assert!(green, "under the pointer");
    }

    #[test]
    fn a_border_is_animated_from_its_own_color_or_the_text_color_and_back() {
        use crate::{animate::Animation, platform::Duration};
        use peniko::Brush;

        let to_blue: fn(Animation) -> Animation = |a| {
            a.keyframe(0, |f| f.computed_style()).keyframe(100, |f| {
                f.style(|s| s.border_color(css::BLUE)).ease_linear()
            })
        };
        let from_blue: fn(Animation) -> Animation =
            |a| a.keyframe(0, |f| f.style(|s| s.border_color(css::BLUE)).ease_linear());
        let of_the_text: fn(Style) -> Style = |s| s.color(css::RED);
        let its_own: fn(Style) -> Style = |s| s.color(css::LIME).border_color(css::RED);
        for (frames, goes_to_blue, red) in [
            (to_blue, true, of_the_text),
            (from_blue, false, of_the_text),
            (to_blue, true, its_own),
            (from_blue, false, its_own),
        ] {
            let root = TestRoot::new();
            let view = Empty::new()
                .style(move |s| red(s.size(40.0, 20.0).border(2.0)))
                .animation(move |a| frames(a).duration(Duration::from_millis(1000)));
            let id = view.view_id();
            let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 70.0);
            let mut before = if goes_to_blue { 0.0 } else { 1.0 };
            for step in 1..9 {
                harness.advance_clock(Duration::from_millis(100));
                harness.rebuild();
                let record = harness.paint_record();
                let mut sides = record.draws_of(id).filter_map(|entry| match entry {
                    PaintEntry::Stroke {
                        brush: Brush::Solid(color),
                        ..
                    }
                    | PaintEntry::Fill {
                        brush: Brush::Solid(color),
                        ..
                    } => Some(*color),
                    _ => None,
                });
                let color = sides.next();
                let color = color.unwrap_or_else(|| panic!("nothing is drawn at step {step}"));
                assert!(sides.all(|side| side == color), "step {step}: {color:?}");
                let [red, green, blue, alpha] = color.components;
                assert_eq!((green, alpha), (0.0, 1.0), "step {step}: {color:?}");
                assert!(red > 0.0 && blue > 0.0, "step {step}: {color:?}");
                assert_eq!(blue > before, goes_to_blue, "step {step}: {color:?}");
                before = blue;
            }
        }
    }

    #[test]
    fn a_round_border_alike_on_all_sides_is_one_stroke_along_its_middle() {
        for (radius, progress) in [(8.0, 100.0), (8.0, 50.0), (0.0, 50.0)] {
            let mut harness = bordered(1.0, move |s| {
                s.border(4.0)
                    .border_color(css::NAVY)
                    .border_radius(radius)
                    .border_progress(progress.pct())
            });
            let record = harness.paint_record();
            let strokes: Vec<_> = record
                .entries()
                .iter()
                .filter_map(|entry| match entry {
                    PaintEntry::Stroke { path, width, .. } => Some((path.bounding_box(), *width)),
                    _ => None,
                })
                .collect();
            let middle = BORDERED.inset(-2.0);
            let [(drawn, width)] = strokes[..] else {
                panic!("{} strokes", strokes.len());
            };
            assert_eq!(width, 4.0);
            if progress == 100.0 {
                assert_eq!(drawn, middle, "radius {radius}");
            } else {
                assert_eq!(drawn.union(middle), middle, "part of it");
            }
        }
    }
}
