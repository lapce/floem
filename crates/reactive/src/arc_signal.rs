use std::{fmt, ops, sync::Arc};

use parking_lot::{RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::{ExtSendTrigger, Scope, register_ext_trigger, scope::CurrentScope};

/// A read-write signal for a value that any thread reads and writes, owned by its clones rather
/// than by a scope.
///
/// Make it on the thread its effects are to run on, in an app the UI thread, and send clones to
/// the others. It goes when its last clone does. The effects of that thread that read it run
/// soon after a write from any thread, and see the newest value. For a value that stays on the
/// UI thread use [`RcRwSignal`](crate::RcRwSignal).
pub struct ArcRwSignal<T> {
    inner: Arc<ArcRwSignalInner<T>>,
}

impl<T> Clone for ArcRwSignal<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T: fmt::Debug> fmt::Debug for ArcRwSignal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ArcRwSignal")
            .field(&self.inner.data)
            .finish()
    }
}

struct ArcRwSignalInner<T> {
    data: RwLock<T>,
    trigger: ExtSendTrigger,
    _owner: Owner,
}

/// Disposes what the signal has in the runtime when the last clone drops it, on any thread.
struct Owner(Scope);

impl Drop for Owner {
    fn drop(&mut self) {
        self.0.dispose();
    }
}

impl<T> ArcRwSignal<T> {
    /// A signal of `value` for the effects of this thread.
    ///
    /// # Panics
    ///
    /// In an app, on a thread other than the UI thread.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(value: T) -> Self {
        let owner = Scope::new();
        let trigger = {
            let _current = CurrentScope::set(owner.0);
            ExtSendTrigger::new()
        };
        Self {
            inner: Arc::new(ArcRwSignalInner {
                data: RwLock::new(value),
                trigger,
                _owner: Owner(owner),
            }),
        }
    }

    /// Get a read guard to the data (like `Arc<RwLock<T>>::read()`)
    /// This does NOT subscribe to reactive effects.
    pub fn read(&self) -> RwLockReadGuard<'_, T> {
        self.inner.data.read()
    }

    /// Get a write guard to the data (like `Arc<RwLock<T>>::write()`)
    /// This will notify reactive effects when the guard is dropped.
    pub fn write(&self) -> ArcRwSignalWriteGuard<'_, T> {
        let guard = self.inner.data.write();
        ArcRwSignalWriteGuard {
            guard,
            trigger: self.inner.trigger,
        }
    }

    /// Try to get a read guard without blocking
    pub fn try_read(&self) -> Option<RwLockReadGuard<'_, T>> {
        self.inner.data.try_read()
    }

    /// Try to get a write guard without blocking
    pub fn try_write(&self) -> Option<ArcRwSignalWriteGuard<'_, T>> {
        self.inner
            .data
            .try_write()
            .map(|guard| ArcRwSignalWriteGuard {
                guard,
                trigger: self.inner.trigger,
            })
    }
}

impl<T: Clone> ArcRwSignal<T> {
    /// Get a clone of the current value and subscribe to changes in reactive contexts
    pub fn get(&self) -> T {
        self.track();
        self.inner.data.read().clone()
    }

    /// Get a clone of the current value without subscribing to changes
    pub fn get_untracked(&self) -> T {
        self.inner.data.read().clone()
    }
}

impl<T> ArcRwSignal<T> {
    /// Set the value, notifying all reactive subscribers
    pub fn set(&self, value: T) {
        *self.inner.data.write() = value;
        self.notify();
    }

    /// Update the value using a closure, notifying all reactive subscribers
    pub fn update<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let result = f(&mut *self.inner.data.write());
        self.notify();
        result
    }

    /// Apply a closure to the current value, subscribing to changes in reactive contexts
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        self.track();
        f(&*self.inner.data.read())
    }

    /// Apply a closure to the current value without subscribing to changes
    pub fn with_untracked<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&*self.inner.data.read())
    }

    /// Subscribe to changes in reactive contexts (like signal.track())
    pub fn track(&self) {
        self.inner.trigger.track();
    }

    /// Manually notify reactive subscribers of changes
    pub fn notify(&self) {
        register_ext_trigger(self.inner.trigger);
    }
}

/// A write guard that notifies reactive subscribers when dropped
pub struct ArcRwSignalWriteGuard<'a, T> {
    guard: RwLockWriteGuard<'a, T>,
    trigger: ExtSendTrigger,
}

impl<T> Drop for ArcRwSignalWriteGuard<'_, T> {
    fn drop(&mut self) {
        register_ext_trigger(self.trigger);
    }
}

impl<T> ops::Deref for ArcRwSignalWriteGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl<T> ops::DerefMut for ArcRwSignalWriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.guard
    }
}
