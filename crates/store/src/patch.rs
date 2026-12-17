//! `patch`: writes only what differs between a path's value and a new one.

use std::{
    any::Any,
    collections::{HashMap, HashSet, VecDeque},
    marker::PhantomData,
    panic::Location,
    rc::Rc,
};

use crate::{
    fields::Keyed,
    handle::{Handle, drained},
    inner::{Changed, Members, Removal},
    path::{IndexStep, InnerStep, KeyStep, Path},
    source::Source,
};

type Site = &'static Location<'static>;

/// A type [`Handle::patch`] compares part by part: the std leaf types listed in the
/// [crate docs](crate#patch), `Option`, `Vec`, `HashMap` and `BTreeMap` of a `Patch` type, and
/// every struct that derives `Store`. Only floem_store and the derive implement it.
///
/// ```compile_fail,E0277
/// use floem_store::{Handle, Patch, Path, Source};
///
/// struct Mine;
///
/// impl Patch for Mine {
///     fn patch_at<S, P>(_: &Handle<S, P>, _: Self, _: &'static std::panic::Location<'static>)
///     where
///         S: Source,
///         P: Path<Root = S::Root, Value = Self>,
///     {
///     }
/// }
/// ```
pub trait Patch: PatchSeal + Sized + 'static {
    /// Writes, at `h`, what differs between its value and `new`; nothing where `h` is absent.
    #[doc(hidden)]
    fn patch_at<S, P>(h: &Handle<S, P>, new: Self, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = Self>;

    /// Patches a `Vec` of this type. By index, unless the type is keyed.
    #[doc(hidden)]
    fn patch_vec<S, P>(h: &Handle<S, P>, new: Vec<Self>, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = Vec<Self>>,
    {
        by_index(h, new, at);
    }
}

/// Keeps [`Patch`] to floem_store and the derive.
#[doc(hidden)]
pub trait PatchSeal {}

impl<S: Source, P: Path<Root = S::Root>> Handle<S, P>
where
    P::Value: Patch,
{
    /// Writes only what differs between this path's value and `new`, in one batch, so each
    /// reader of a changed path reruns once and readers of unchanged paths do not. See
    /// [Patch](crate#patch).
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn patch(&self, new: P::Value) {
        let at = Location::caller();
        floem_reactive::Effect::batch(|| P::Value::patch_at(self, new, at));
    }
}

/// Sets `new` where it differs from the value by `PartialEq`.
fn by_eq<S, P>(h: &Handle<S, P>, new: P::Value, at: Site)
where
    S: Source,
    P: Path<Root = S::Root>,
    P::Value: PartialEq,
{
    if h.try_read(at, false, |old| old.map(|old| *old != new)) == Some(true) {
        h.set_at(new, at);
    }
}

macro_rules! leaves {
    ($($t:ty),* $(,)?) => {$(
        impl PatchSeal for $t {}

        impl Patch for $t {
            fn patch_at<S, P>(h: &Handle<S, P>, new: Self, at: Site)
            where
                S: Source,
                P: Path<Root = S::Root, Value = Self>,
            {
                by_eq(h, new, at);
            }
        }
    )*};
}

leaves!(
    u8,
    u16,
    u32,
    u64,
    u128,
    usize,
    i8,
    i16,
    i32,
    i64,
    i128,
    isize,
    f32,
    f64,
    bool,
    char,
    String,
    (),
);

impl<U: Patch> PatchSeal for Option<U> {}

impl<U: Patch> Patch for Option<U> {
    fn patch_at<S, P>(h: &Handle<S, P>, new: Self, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = Self>,
    {
        let Some(was_some) = h.try_read(at, false, |old| old.map(Option::is_some)) else {
            return;
        };
        match (was_some, new) {
            (true, Some(new)) => {
                let inner = Handle {
                    src: h.src.clone(),
                    path: InnerStep::new(h.path.clone(), at),
                };
                U::patch_at(&inner, new, at);
            }
            (false, None) => {}
            (_, new) => h.set_at(new, at),
        }
    }
}

impl<U: Patch> PatchSeal for Vec<U> {}

impl<U: Patch> Patch for Vec<U> {
    fn patch_at<S, P>(h: &Handle<S, P>, new: Self, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = Self>,
    {
        U::patch_vec(h, new, at);
    }
}

/// Patches the common length by index, then adds or removes the tail in one write.
fn by_index<S, P, U>(h: &Handle<S, P>, mut new: Vec<U>, at: Site)
where
    S: Source,
    P: Path<Root = S::Root, Value = Vec<U>>,
    U: Patch,
{
    let Some(len) = h.try_read(at, false, |old| old.map(Vec::len)) else {
        return;
    };
    let common = len.min(new.len());
    let tail = new.split_off(common);
    for (index, new) in new.into_iter().enumerate() {
        let element = Handle {
            src: h.src.clone(),
            path: IndexStep::new(h.path.clone(), index, at),
        };
        U::patch_at(&element.to_rc_field(), new, at);
    }
    if !tail.is_empty() {
        h.write_with(at, |v, _| {
            (v.extend(tail), Removal::None, Changed::from(common))
        });
    } else if len > common {
        h.write_with(at, |v, keep| {
            ((), drained(v, common, keep), Changed::from(common))
        });
    }
}

/// Patches the items both sides have by key, then, if the keys or their order differ, writes
/// the membership in one write: new keys added, missing keys removed and kept.
#[doc(hidden)]
pub fn by_key<S, P, U>(h: &Handle<S, P>, new: Vec<U>, at: Site)
where
    S: Source,
    P: Path<Root = S::Root, Value = Vec<U>>,
    U: Patch + Keyed,
{
    let Some(old_keys) = h.try_read(at, false, |old| {
        old.map(|v| v.iter().map(|u| u.key().clone()).collect::<Vec<_>>())
    }) else {
        return;
    };
    let new_keys: Vec<U::Key> = new.iter().map(|u| u.key().clone()).collect();
    let old_set: HashSet<&U::Key> = old_keys.iter().collect();
    let mut matched = HashSet::new();
    // Each new item, or `None` where it patched the old item of its key in place.
    let mut fresh: Vec<Option<U>> = Vec::with_capacity(new.len());
    for item in new {
        let key = item.key();
        if old_set.contains(key) && matched.insert(key.clone()) {
            let old = Handle {
                src: h.src.clone(),
                path: KeyStep::new(h.path.clone(), key.clone(), at),
            };
            U::patch_at(&old.to_rc_field(), item, at);
            fresh.push(None);
        } else {
            fresh.push(Some(item));
        }
    }
    if old_keys == new_keys && fresh.iter().all(Option::is_none) {
        return;
    }
    let common = old_keys.len().min(new_keys.len());
    let moved = (0..common)
        .filter(|&i| old_keys[i] != new_keys[i] || fresh[i].is_some())
        .collect();
    let changed = Changed {
        at: moved,
        from: (old_keys.len() != new_keys.len()).then_some(common),
    };
    h.write_with(at, |v, keep| {
        let mut olds: HashMap<U::Key, VecDeque<(usize, U)>> = HashMap::new();
        for (index, item) in std::mem::take(v).into_iter().enumerate() {
            olds.entry(item.key().clone())
                .or_default()
                .push_back((index, item));
        }
        for (key, item) in new_keys.iter().zip(fresh) {
            let item = match item {
                Some(item) => item,
                None => {
                    let (_, item) = olds
                        .get_mut(key)
                        .and_then(VecDeque::pop_front)
                        .expect("a matched key has its old item");
                    item
                }
            };
            v.push(item);
        }
        if !keep {
            return ((), Removal::None, Members::Indices(changed));
        }
        let mut removed: Vec<(usize, U)> = olds.into_values().flatten().collect();
        removed.sort_by_key(|(index, _)| *index);
        let from = v.len();
        let removal = Removal::Elements(
            removed
                .into_iter()
                .enumerate()
                .map(|(i, (_, item))| (from + i, Rc::new(item) as Rc<dyn Any>))
                .collect(),
        );
        ((), removal, Members::Indices(changed))
    });
}

/// Picks how a derived struct's field patches, by the first that applies: the field's type is
/// [`Patch`], else `PartialEq`, else always written. The derive calls
/// `(&&&Tier::<T>(PhantomData)).patch_field(..)`, so method lookup tries [`ByPatch`] on
/// `&&Tier<T>`, then [`ByEq`] on `&Tier<T>`, then [`ByWrite`] on `Tier<T>`.
#[doc(hidden)]
pub struct Tier<T>(pub PhantomData<T>);

#[doc(hidden)]
pub trait ByPatch<T> {
    fn patch_field<S, P>(&self, h: &Handle<S, P>, new: T, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = T>;
}

impl<T: Patch> ByPatch<T> for &&Tier<T> {
    fn patch_field<S, P>(&self, h: &Handle<S, P>, new: T, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = T>,
    {
        T::patch_at(h, new, at);
    }
}

#[doc(hidden)]
pub trait ByEq<T> {
    fn patch_field<S, P>(&self, h: &Handle<S, P>, new: T, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = T>;
}

impl<T: PartialEq + 'static> ByEq<T> for &Tier<T> {
    fn patch_field<S, P>(&self, h: &Handle<S, P>, new: T, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = T>,
    {
        by_eq(h, new, at);
    }
}

#[doc(hidden)]
pub trait ByWrite<T> {
    fn patch_field<S, P>(&self, h: &Handle<S, P>, new: T, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = T>;
}

impl<T: 'static> ByWrite<T> for Tier<T> {
    fn patch_field<S, P>(&self, h: &Handle<S, P>, new: T, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = T>,
    {
        h.set_at(new, at);
    }
}
