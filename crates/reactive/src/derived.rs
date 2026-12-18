use std::marker::PhantomData;

use crate::{
    RwSignal, SignalGet, SignalTrack, SignalUpdate, SignalWith,
    diagnostics::disposed,
    storage::{SyncStorage, UnsyncStorage},
};

/// A derived signal backed by a local [`RwSignal`] (UI-thread only).
pub struct DerivedRwSignal<
    T: 'static,
    O,
    GF: Fn(&T) -> O + Clone + 'static,
    UF: Fn(&O) -> T + Clone + 'static,
> {
    signal: RwSignal<T, UnsyncStorage>,
    getter: RwSignal<Box<GF>, UnsyncStorage>,
    setter: RwSignal<Box<UF>, UnsyncStorage>,
    ty: PhantomData<T>,
    ts: PhantomData<()>,
}

impl<T, O, GF, UF> Clone for DerivedRwSignal<T, O, GF, UF>
where
    GF: Fn(&T) -> O + Copy,
    UF: Fn(&O) -> T + Copy,
{
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, O, GF, UF> Copy for DerivedRwSignal<T, O, GF, UF>
where
    GF: Fn(&T) -> O + Copy,
    UF: Fn(&O) -> T + Copy,
{
}

impl<T, O, GF, UF> SignalGet<O> for DerivedRwSignal<T, O, GF, UF>
where
    T: Clone + 'static,
    O: Clone + 'static,
    GF: Fn(&T) -> O + Copy + 'static,
    UF: Fn(&O) -> T + Copy + 'static,
{
    fn id(&self) -> crate::id::Id {
        self.signal.id
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn get_untracked(&self) -> O
    where
        O: 'static,
    {
        match self.try_get_untracked() {
            Some(value) => value,
            None => disposed(if self.signal.id.signal().is_none() {
                self.signal.id
            } else {
                self.getter.id
            }),
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn get(&self) -> O
    where
        O: 'static,
    {
        match self.try_get() {
            Some(value) => value,
            None => disposed(if self.signal.id.signal().is_none() {
                self.signal.id
            } else {
                self.getter.id
            }),
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_get(&self) -> Option<O>
    where
        O: 'static,
    {
        let signal = self.signal.id.signal()?;
        let func = self.getter.try_get_untracked()?;
        Some(func(&signal.get()).clone())
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_get_untracked(&self) -> Option<O>
    where
        O: 'static,
    {
        let signal = self.signal.id.signal()?;
        let func = self.getter.try_get_untracked()?;
        Some(func(&signal.get_untracked()).clone())
    }
}

impl<T, O, GF, UF> SignalWith<O> for DerivedRwSignal<T, O, GF, UF>
where
    T: Clone + 'static,
    O: Clone,
    GF: Fn(&T) -> O + Copy,
    UF: Fn(&O) -> T + Copy,
{
    fn id(&self) -> crate::id::Id {
        self.signal.id
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn with<O2>(&self, f: impl FnOnce(&O) -> O2) -> O2
    where
        T: 'static,
    {
        let Some(signal) = self.signal.id.signal() else {
            disposed(self.signal.id)
        };
        let func = self.getter.get_untracked();
        signal.with(|t| f(&func(t)))
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn with_untracked<O2>(&self, f: impl FnOnce(&O) -> O2) -> O2
    where
        T: 'static,
    {
        let Some(signal) = self.signal.id.signal() else {
            disposed(self.signal.id)
        };
        let func = self.getter.get_untracked();
        signal.with_untracked(|t| f(&func(t)))
    }

    fn try_with<O2>(&self, f: impl FnOnce(Option<&O>) -> O2) -> O2
    where
        T: 'static,
    {
        if let (Some(signal), Some(func)) =
            (self.signal.id.signal(), self.getter.try_get_untracked())
        {
            signal.with(|v| f(Some(&func(v))))
        } else {
            f(None)
        }
    }

    fn try_with_untracked<O2>(&self, f: impl FnOnce(Option<&O>) -> O2) -> O2
    where
        T: 'static,
    {
        if let (Some(signal), Some(func)) =
            (self.signal.id.signal(), self.getter.try_get_untracked())
        {
            signal.with_untracked(|v| f(Some(&func(v))))
        } else {
            f(None)
        }
    }
}

impl<T, O, GF, UF> SignalTrack<O> for DerivedRwSignal<T, O, GF, UF>
where
    T: Clone + 'static,
    O: Clone,
    GF: Fn(&T) -> O + Copy,
    UF: Fn(&O) -> T + Copy,
{
    fn id(&self) -> crate::id::Id {
        self.signal.id
    }
}

impl<T, O, GF, UF> SignalUpdate<O> for DerivedRwSignal<T, O, GF, UF>
where
    T: 'static,
    O: 'static,
    GF: Fn(&T) -> O + Copy + 'static,
    UF: Fn(&O) -> T + Copy + 'static,
{
    fn id(&self) -> crate::id::Id {
        self.signal.id
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn set(&self, new_value: O)
    where
        O: 'static,
    {
        if let (Some(signal), Some(func)) = (self.id().signal(), self.setter.try_get_untracked()) {
            signal.update_value_local::<_, T>(|v| {
                let new = func(&new_value);
                *v = new;
            });
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn update(&self, f: impl FnOnce(&mut O))
    where
        O: 'static,
    {
        if let (Some(signal), Some(get_func), Some(set_func)) = (
            self.id().signal(),
            self.getter.try_get_untracked(),
            self.setter.try_get_untracked(),
        ) {
            signal.update_value_local::<_, T>(|cv| {
                let mut new = get_func(cv);
                f(&mut new);
                let new = set_func(&new);
                *cv = new;
            });
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_update<O2>(&self, f: impl FnOnce(&mut O) -> O2) -> Option<O2>
    where
        O: 'static,
    {
        let signal = self.id().signal()?;
        let get_func = self.getter.try_get_untracked()?;
        let set_func = self.setter.try_get_untracked()?;
        Some(signal.update_value_local::<_, T>(|cv| {
            let mut new = get_func(cv);
            let ret = f(&mut new);
            let new = set_func(&new);
            *cv = new;
            ret
        }))
    }
}

impl<T, O, GF, UF> DerivedRwSignal<T, O, GF, UF>
where
    T: 'static,
    O: 'static,
    GF: Fn(&T) -> O + Clone + 'static,
    UF: Fn(&O) -> T + Clone + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(signal: RwSignal<T, UnsyncStorage>, getter: GF, setter: UF) -> Self {
        let getter = RwSignal::<Box<GF>, UnsyncStorage>::new(Box::new(getter));
        let setter = RwSignal::<Box<UF>, UnsyncStorage>::new(Box::new(setter));
        DerivedRwSignal {
            signal,
            getter,
            setter,
            ty: PhantomData,
            ts: PhantomData,
        }
    }
}

#[cfg_attr(debug_assertions, track_caller)]
pub fn create_derived_rw_signal<T, O, GF, UF>(
    signal: RwSignal<T, UnsyncStorage>,
    getter: GF,
    setter: UF,
) -> DerivedRwSignal<T, O, GF, UF>
where
    T: 'static,
    O: 'static,
    GF: Fn(&T) -> O + Clone + 'static,
    UF: Fn(&O) -> T + Clone + 'static,
{
    DerivedRwSignal::new(signal, getter, setter)
}

/// A derived signal backed by a thread-safe [`RwSignal`].
pub struct SyncDerivedRwSignal<
    T: Send + Sync + 'static,
    O: Send + Sync,
    GF: Fn(&T) -> O + Clone + Send + Sync + 'static,
    UF: Fn(&O) -> T + Clone + Send + Sync + 'static,
> {
    signal: RwSignal<T, SyncStorage>,
    getter: RwSignal<Box<GF>, SyncStorage>,
    setter: RwSignal<Box<UF>, SyncStorage>,
    ty: PhantomData<T>,
    ts: PhantomData<()>,
}

impl<T, O, GF, UF> Clone for SyncDerivedRwSignal<T, O, GF, UF>
where
    T: Send + Sync,
    O: Send + Sync,
    GF: Fn(&T) -> O + Copy + Send + Sync,
    UF: Fn(&O) -> T + Copy + Send + Sync,
{
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, O, GF, UF> Copy for SyncDerivedRwSignal<T, O, GF, UF>
where
    T: Send + Sync,
    O: Send + Sync,
    GF: Fn(&T) -> O + Copy + Send + Sync,
    UF: Fn(&O) -> T + Copy + Send + Sync,
{
}

impl<T, O, GF, UF> SignalGet<O> for SyncDerivedRwSignal<T, O, GF, UF>
where
    T: Clone + Send + Sync + 'static,
    O: Clone + Send + Sync + 'static,
    GF: Fn(&T) -> O + Copy + Send + Sync,
    UF: Fn(&O) -> T + Copy + Send + Sync,
{
    fn id(&self) -> crate::id::Id {
        self.signal.id
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn get_untracked(&self) -> O
    where
        O: 'static,
    {
        match self.try_get_untracked() {
            Some(value) => value,
            None => disposed(if self.signal.id.signal().is_none() {
                self.signal.id
            } else {
                self.getter.id
            }),
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn get(&self) -> O
    where
        O: 'static,
    {
        match self.try_get() {
            Some(value) => value,
            None => disposed(if self.signal.id.signal().is_none() {
                self.signal.id
            } else {
                self.getter.id
            }),
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_get(&self) -> Option<O>
    where
        O: 'static,
    {
        let signal = self.signal.id.signal()?;
        let func = self.getter.try_get_untracked()?;
        Some(func(&signal.get()).clone())
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_get_untracked(&self) -> Option<O>
    where
        O: 'static,
    {
        let signal = self.signal.id.signal()?;
        let func = self.getter.try_get_untracked()?;
        Some(func(&signal.get_untracked()).clone())
    }
}

impl<T, O, GF, UF> SignalWith<O> for SyncDerivedRwSignal<T, O, GF, UF>
where
    T: Clone + Send + Sync + 'static,
    O: Clone + Send + Sync,
    GF: Fn(&T) -> O + Copy + Send + Sync,
    UF: Fn(&O) -> T + Copy + Send + Sync,
{
    fn id(&self) -> crate::id::Id {
        self.signal.id
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn with<O2>(&self, f: impl FnOnce(&O) -> O2) -> O2
    where
        T: 'static,
    {
        let Some(signal) = self.signal.id.signal() else {
            disposed(self.signal.id)
        };
        let func = self.getter.get_untracked();
        signal.with(|t| f(&func(t)))
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn with_untracked<O2>(&self, f: impl FnOnce(&O) -> O2) -> O2
    where
        T: 'static,
    {
        let Some(signal) = self.signal.id.signal() else {
            disposed(self.signal.id)
        };
        let func = self.getter.get_untracked();
        signal.with_untracked(|t| f(&func(t)))
    }

    fn try_with<O2>(&self, f: impl FnOnce(Option<&O>) -> O2) -> O2
    where
        T: 'static,
    {
        if let (Some(signal), Some(func)) =
            (self.signal.id.signal(), self.getter.try_get_untracked())
        {
            signal.with(|v| f(Some(&func(v))))
        } else {
            f(None)
        }
    }

    fn try_with_untracked<O2>(&self, f: impl FnOnce(Option<&O>) -> O2) -> O2
    where
        T: 'static,
    {
        if let (Some(signal), Some(func)) =
            (self.signal.id.signal(), self.getter.try_get_untracked())
        {
            signal.with_untracked(|v| f(Some(&func(v))))
        } else {
            f(None)
        }
    }
}

impl<T, O, GF, UF> SignalTrack<O> for SyncDerivedRwSignal<T, O, GF, UF>
where
    T: Clone + Send + Sync + 'static,
    O: Clone + Send + Sync,
    GF: Fn(&T) -> O + Copy + Send + Sync,
    UF: Fn(&O) -> T + Copy + Send + Sync,
{
    fn id(&self) -> crate::id::Id {
        self.signal.id
    }
}

impl<T, O, GF, UF> SignalUpdate<O> for SyncDerivedRwSignal<T, O, GF, UF>
where
    T: Send + Sync + 'static,
    O: Send + Sync + 'static,
    GF: Fn(&T) -> O + Copy + Send + Sync,
    UF: Fn(&O) -> T + Copy + Send + Sync,
{
    fn id(&self) -> crate::id::Id {
        self.signal.id
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn set(&self, new_value: O)
    where
        O: 'static,
    {
        if let (Some(signal), Some(func)) = (self.id().signal(), self.setter.try_get_untracked()) {
            signal.update_value_sync::<_, T>(|v| {
                let new = func(&new_value);
                *v = new;
            });
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn update(&self, f: impl FnOnce(&mut O))
    where
        O: 'static,
    {
        if let (Some(signal), Some(get_func), Some(set_func)) = (
            self.id().signal(),
            self.getter.try_get_untracked(),
            self.setter.try_get_untracked(),
        ) {
            signal.update_value_sync::<_, T>(|cv| {
                let mut new = get_func(cv);
                f(&mut new);
                let new = set_func(&new);
                *cv = new;
            });
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_update<O2>(&self, f: impl FnOnce(&mut O) -> O2) -> Option<O2>
    where
        O: 'static,
    {
        let signal = self.id().signal()?;
        let get_func = self.getter.try_get_untracked()?;
        let set_func = self.setter.try_get_untracked()?;
        Some(signal.update_value_sync::<_, T>(|cv| {
            let mut new = get_func(cv);
            let ret = f(&mut new);
            let new = set_func(&new);
            *cv = new;
            ret
        }))
    }
}

impl<T, O, GF, UF> SyncDerivedRwSignal<T, O, GF, UF>
where
    T: Send + Sync + 'static,
    O: Send + Sync,
    GF: Fn(&T) -> O + Clone + Send + Sync + 'static,
    UF: Fn(&O) -> T + Clone + Send + Sync + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(signal: RwSignal<T, SyncStorage>, getter: GF, setter: UF) -> Self {
        let getter = RwSignal::<Box<GF>, SyncStorage>::new_sync(Box::new(getter));
        let setter = RwSignal::<Box<UF>, SyncStorage>::new_sync(Box::new(setter));
        SyncDerivedRwSignal {
            signal,
            getter,
            setter,
            ty: PhantomData,
            ts: PhantomData,
        }
    }
}

#[cfg_attr(debug_assertions, track_caller)]
pub fn create_sync_derived_rw_signal<T, O, GF, UF>(
    signal: RwSignal<T, SyncStorage>,
    getter: GF,
    setter: UF,
) -> SyncDerivedRwSignal<T, O, GF, UF>
where
    T: Send + Sync + 'static,
    O: Send + Sync,
    GF: Fn(&T) -> O + Clone + Send + Sync + 'static,
    UF: Fn(&O) -> T + Clone + Send + Sync + 'static,
{
    SyncDerivedRwSignal::new(signal, getter, setter)
}
