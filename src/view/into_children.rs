//! What [`ParentView::children`](super::ParentView::children) takes.

use super::marker::{Reactive, Static};
use super::{AnyView, IntoViewIter};

/// Children for [`ParentView::children`](super::ParentView::children): a view or a list of views,
/// or a closure returning one.
///
/// A value is static: it is built once and never rebuilt. A closure (or a function) is reactive:
/// it runs now and again whenever what it read changes, and each run replaces the children of
/// that call. The form is chosen by the argument's type.
///
/// ```rust,no_run
/// use floem::prelude::*;
///
/// let items = RwSignal::new(vec!["a", "b"]);
///
/// Stack::new()
///     .children(Label::new("Header"))
///     .children(move || items.get().into_iter().map(Label::new));
/// ```
///
/// A list of views is a tuple of up to 16, an array, a `Vec`, or an iterator whose last step is a
/// `map` to views. Collect any other iterator into a `Vec`:
///
/// ```rust,no_run
/// use floem::prelude::*;
///
/// Stack::new().children((Label::new("Name"), Empty::new()));
/// Stack::new().children([Label::new("a"), Label::new("b")]);
/// Stack::new().children((0..3).map(Label::new));
/// let shown = [Some("a"), None].into_iter().flatten().map(Label::new);
/// Stack::new().children(shown.rev().collect::<Vec<_>>());
/// ```
///
/// A closure must be able to run more than once, so one that moves a view out of what it
/// captures does not compile:
///
/// ```rust,compile_fail,E0525
/// use floem::prelude::*;
///
/// let label = Label::new("once");
/// Stack::new().children(move || label);
/// ```
///
/// Neither does an argument that is not a view, a list of views or a closure returning one:
///
/// ```rust,compile_fail,E0277
/// use floem::prelude::*;
///
/// Stack::new().children(1.5_f64);
/// ```
///
/// A `Box<dyn Fn() -> V>` is both a view and a closure, so it needs its form named:
///
/// ```rust,compile_fail,E0283
/// use floem::prelude::*;
///
/// let boxed: Box<dyn Fn() -> Label> = Box::new(|| Label::new("x"));
/// Stack::new().children(boxed);
/// ```
///
/// Pass `boxed.into_any()` for one static view, or `move || boxed()` for reactive children:
///
/// ```rust,no_run
/// use floem::prelude::*;
///
/// let fixed: Box<dyn Fn() -> Label> = Box::new(|| Label::new("x"));
/// let rebuilt: Box<dyn Fn() -> Label> = Box::new(|| Label::new("y"));
/// Stack::new()
///     .children(fixed.into_any())
///     .children(move || rebuilt());
/// ```
pub trait IntoChildren<M>: 'static {
    #[doc(hidden)]
    fn into_children(self) -> ChildrenSource;
}

#[doc(hidden)]
pub enum ChildrenSource {
    Static(Box<dyn FnOnce() -> Vec<AnyView>>),
    Reactive(Box<dyn Fn() -> Vec<AnyView>>),
}

impl<C: IntoViewIter + 'static> IntoChildren<Static> for C {
    fn into_children(self) -> ChildrenSource {
        ChildrenSource::Static(Box::new(move || self.into_view_iter().collect()))
    }
}

impl<F, C> IntoChildren<Reactive> for F
where
    F: Fn() -> C + 'static,
    C: IntoViewIter + 'static,
{
    fn into_children(self) -> ChildrenSource {
        ChildrenSource::Reactive(Box::new(move || self().into_view_iter().collect()))
    }
}
