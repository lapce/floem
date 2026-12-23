use std::any::Any;

use std::{marker::PhantomData, rc::Rc};

use crate::id::Id;

/// The storage of a signal of one thread, whose value can be of any type.
pub struct UnsyncStorage(PhantomData<Rc<()>>);

/// The storage of a signal any thread can use, such as a [`SyncRwSignal`](crate::SyncRwSignal).
pub struct SyncStorage;

/// Internal abstraction over how signals are stored.
pub(crate) trait Storage<T: Any + 'static> {
    #[cfg_attr(debug_assertions, track_caller)]
    fn create(value: T) -> Id;
    #[allow(dead_code)]
    fn get(id: Id) -> Option<Self::Signal>
    where
        Self: Sized;
    type Signal: Clone;
}
