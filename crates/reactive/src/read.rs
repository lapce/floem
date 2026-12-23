use std::{ops::Deref, rc::Rc, sync::Arc};

use parking_lot::{Mutex, MutexGuard};

use crate::{
    diagnostics::disposed,
    id::Id,
    runtime::Runtime,
    signal::{SignalValue, TrackedRef, TrackedRefCell},
};

/// The value of a [`ReadRef`] to a signal any thread can use.
pub struct SyncReadRef<'a, T> {
    _handle: Arc<Mutex<T>>,
    pub(crate) guard: MutexGuard<'a, T>,
}

/// The value of a [`ReadRef`] to a signal of one thread.
pub struct LocalReadRef<'a, T> {
    _handle: Rc<TrackedRefCell<T>>,
    pub(crate) guard: TrackedRef<'a, T>,
}

/// A signal's value, borrowed. Writing to the signal while one is held panics or blocks.
pub enum ReadRef<'a, T> {
    Sync(SyncReadRef<'a, T>),
    Local(LocalReadRef<'a, T>),
}

impl<'a, T> Deref for SyncReadRef<'a, T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl<'a, T> Deref for LocalReadRef<'a, T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl<'a, T> Deref for ReadRef<'a, T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        match self {
            ReadRef::Sync(v) => &v.guard,
            ReadRef::Local(v) => &v.guard,
        }
    }
}

impl<'a, T> SyncReadRef<'a, T> {
    pub(crate) fn new(handle: Arc<Mutex<T>>) -> Self {
        let guard = handle.lock();
        // The Arc keeps the data alive for the lifetime of the guard.
        let guard = unsafe { std::mem::transmute::<MutexGuard<'_, T>, MutexGuard<'a, T>>(guard) };
        Self {
            _handle: handle,
            guard,
        }
    }
}

impl<'a, T> LocalReadRef<'a, T> {
    pub(crate) fn new(handle: Rc<TrackedRefCell<T>>) -> Self {
        let guard = handle.borrow();
        // The Rc keeps the data alive for the lifetime of the guard.
        let guard = unsafe { std::mem::transmute::<TrackedRef<'_, T>, TrackedRef<'a, T>>(guard) };
        Self {
            _handle: handle,
            guard,
        }
    }
}

pub trait SignalGet<T: Clone> {
    /// get the Signal Id
    fn id(&self) -> Id;

    #[cfg_attr(debug_assertions, track_caller)]
    fn get_untracked(&self) -> T
    where
        T: 'static,
    {
        match self.try_get_untracked() {
            Some(value) => value,
            None => disposed(self.id()),
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn get(&self) -> T
    where
        T: 'static,
    {
        match self.try_get() {
            Some(value) => value,
            None => disposed(self.id()),
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_get(&self) -> Option<T>
    where
        T: 'static,
    {
        self.id().signal().map(|signal| {
            if matches!(signal.value, SignalValue::Local(_)) {
                Runtime::assert_ui_thread();
            }
            signal.get()
        })
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_get_untracked(&self) -> Option<T>
    where
        T: 'static,
    {
        self.id().signal().map(|signal| {
            if matches!(signal.value, SignalValue::Local(_)) {
                Runtime::assert_ui_thread();
            }
            signal.get_untracked()
        })
    }
}

pub trait SignalTrack<T> {
    fn id(&self) -> Id;
    /// Only subscribes to the current running effect to this Signal.
    ///
    #[cfg_attr(debug_assertions, track_caller)]
    fn track(&self) {
        let Some(signal) = self.id().signal() else {
            disposed(self.id())
        };
        if matches!(signal.value, SignalValue::Local(_)) {
            Runtime::assert_ui_thread();
        }
        signal.subscribe();
    }

    /// If the signal isn't disposed,
    // subscribes to the current running effect to this Signal.
    #[cfg_attr(debug_assertions, track_caller)]
    fn try_track(&self) {
        if let Some(signal) = self.id().signal() {
            if matches!(signal.value, SignalValue::Local(_)) {
                Runtime::assert_ui_thread();
            }
            signal.subscribe();
        }
    }
}

pub trait SignalWith<T> {
    /// get the Signal Id
    fn id(&self) -> Id;

    #[cfg_attr(debug_assertions, track_caller)]
    fn with<O>(&self, f: impl FnOnce(&T) -> O) -> O
    where
        T: 'static,
    {
        let Some(signal) = self.id().signal() else {
            disposed(self.id())
        };
        if matches!(signal.value, SignalValue::Local(_)) {
            Runtime::assert_ui_thread();
        }
        signal.with(f)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn with_untracked<O>(&self, f: impl FnOnce(&T) -> O) -> O
    where
        T: 'static,
    {
        let Some(signal) = self.id().signal() else {
            disposed(self.id())
        };
        if matches!(signal.value, SignalValue::Local(_)) {
            Runtime::assert_ui_thread();
        }
        signal.with_untracked(f)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_with<O>(&self, f: impl FnOnce(Option<&T>) -> O) -> O
    where
        T: 'static,
    {
        if let Some(signal) = self.id().signal() {
            if matches!(signal.value, SignalValue::Local(_)) {
                Runtime::assert_ui_thread();
            }
            signal.with(|v| f(Some(v)))
        } else {
            f(None)
        }
    }

    fn try_with_untracked<O>(&self, f: impl FnOnce(Option<&T>) -> O) -> O
    where
        T: 'static,
    {
        if let Some(signal) = self.id().signal() {
            if matches!(signal.value, SignalValue::Local(_)) {
                Runtime::assert_ui_thread();
            }
            signal.with_untracked(|v| f(Some(v)))
        } else {
            f(None)
        }
    }
}

pub trait SignalRead<T> {
    /// get the Signal Id
    fn id(&self) -> Id;

    /// Reads the data stored in the Signal, subscribing the current running effect.
    #[cfg_attr(debug_assertions, track_caller)]
    fn read(&self) -> ReadRef<'_, T>
    where
        T: 'static,
    {
        match self.try_read() {
            Some(value) => value,
            None => disposed(self.id()),
        }
    }

    /// Reads the data stored in the Signal without subscribing.
    #[cfg_attr(debug_assertions, track_caller)]
    fn read_untracked(&self) -> ReadRef<'_, T>
    where
        T: 'static,
    {
        match self.try_read_untracked() {
            Some(value) => value,
            None => disposed(self.id()),
        }
    }

    /// If the signal isn't disposed,
    /// reads the data stored in the Signal and subscribes to the current running effect.
    fn try_read(&self) -> Option<ReadRef<'_, T>>
    where
        T: 'static;

    /// If the signal isn't disposed,
    /// reads the data stored in the Signal without subscribing.
    fn try_read_untracked(&self) -> Option<ReadRef<'_, T>>
    where
        T: 'static;
}
