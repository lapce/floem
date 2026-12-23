//! What view constructors take for the data a view shows or follows.

use std::fmt::Display;

use floem_reactive::UpdaterEffect;

use super::marker::{Reactive, Static};

/// A constructor argument of type `T`: anything that converts into `T`, or a closure returning
/// `T`.
///
/// A value is used as given. A closure (or a function) is read when the view is built and again
/// whenever what it read changes. The form is chosen by the argument's type, as
/// [`IntoChildren`](super::IntoChildren) chooses it for children.
///
/// A closure returns `T` itself, so its body can take its type from the parameter:
///
/// ```rust,no_run
/// use floem::prelude::*;
/// use floem::views::Checkbox;
///
/// let on = RwSignal::new(false);
///
/// Checkbox::new(true);
/// Checkbox::new(move || on.get());
/// Checkbox::new(|| Default::default());
/// ```
///
/// What converts into a `T` is what has `Into<T>`: a `&str` where a `String` is wanted, or `50.pct()`
/// where a slider wants its place. A signal is not a value. Read it in a closure:
///
/// ```rust,no_run
/// use floem::prelude::*;
///
/// let place = RwSignal::new(0.5);
///
/// slider::Slider::new(50.pct());
/// slider::Slider::new(move || place.get() * 100.0);
/// ```
///
/// A closure must be able to run more than once, so one that moves out of what it captures does
/// not compile:
///
/// ```rust,compile_fail,E0525
/// use floem::views::Img;
///
/// let bytes: Vec<u8> = Vec::new();
/// Img::new(move || bytes);
/// ```
pub trait IntoValue<T, M> {
    #[doc(hidden)]
    fn into_value(self) -> ValueSource<T>;
}

/// Label text: anything that implements [`Display`], or a closure returning anything that does.
///
/// A value is shown as given. A closure (or a function) is read when the view is built and again
/// whenever what it read changes, as for [`IntoValue`].
///
/// ```rust,no_run
/// use floem::prelude::*;
///
/// let count = RwSignal::new(0);
///
/// Label::new("Count");
/// Label::new(42);
/// Label::new(move || format!("Count: {}", count.get()));
/// ```
pub trait IntoText<M> {
    #[doc(hidden)]
    fn into_text(self) -> ValueSource<String>;
}

#[doc(hidden)]
pub enum ValueSource<T> {
    Static(T),
    Reactive(Box<dyn Fn() -> T>),
}

impl<T: 'static> ValueSource<T> {
    /// The value now, with `on_change` called with each new value a closure returns.
    #[cfg_attr(debug_assertions, track_caller)]
    pub(crate) fn follow(self, on_change: impl Fn(T) + 'static) -> T {
        match self {
            ValueSource::Static(value) => value,
            ValueSource::Reactive(f) => UpdaterEffect::new(f, on_change),
        }
    }

    pub(crate) fn map<U>(self, f: impl Fn(T) -> U + 'static) -> ValueSource<U> {
        match self {
            ValueSource::Static(value) => ValueSource::Static(f(value)),
            ValueSource::Reactive(g) => ValueSource::Reactive(Box::new(move || f(g()))),
        }
    }

    pub(crate) fn into_fn(self) -> Box<dyn Fn() -> T>
    where
        T: Clone,
    {
        match self {
            ValueSource::Static(value) => Box::new(move || value.clone()),
            ValueSource::Reactive(f) => f,
        }
    }
}

impl<T, V: Into<T>> IntoValue<T, Static> for V {
    fn into_value(self) -> ValueSource<T> {
        ValueSource::Static(self.into())
    }
}

impl<T, F> IntoValue<T, Reactive> for F
where
    F: Fn() -> T + 'static,
{
    fn into_value(self) -> ValueSource<T> {
        ValueSource::Reactive(Box::new(self))
    }
}

impl<S: Display> IntoText<Static> for S {
    fn into_text(self) -> ValueSource<String> {
        ValueSource::Static(self.to_string())
    }
}

impl<F, S> IntoText<Reactive> for F
where
    F: Fn() -> S + 'static,
    S: Display,
{
    fn into_text(self) -> ValueSource<String> {
        ValueSource::Reactive(Box::new(move || self().to_string()))
    }
}
