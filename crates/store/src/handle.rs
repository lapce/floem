use std::{any::Any, panic::Location, rc::Rc};

use floem_reactive::{ReactiveId, SignalGet, SignalTrack, SignalUpdate, SignalWith};

use crate::{
    fields::Keyed,
    inner::{Changed, Inner, Members, Removal},
    node::{KeptLookup, Node},
    path::{Aliased, Cx, FieldStep, IndexStep, InnerStep, KeyStep, Missing, Path, RootPath},
    source::{Erased, FieldRoot, RcFieldRoot, RcStoreRoot, Source, StoreRoot},
};

type Site = &'static Location<'static>;

/// A path into a store: a source and the steps from it. Reached by method chains from a
/// [`Store`], an [`RcStore`], a [`Field`] or an [`RcField`]; see the [crate docs](crate).
pub struct Handle<S, P> {
    pub(crate) src: S,
    pub(crate) path: P,
}

impl<S: Clone, P: Clone> Clone for Handle<S, P> {
    fn clone(&self) -> Self {
        Handle {
            src: self.src.clone(),
            path: self.path.clone(),
        }
    }
}

impl<S: Copy, P: Copy> Copy for Handle<S, P> {}

/// A store owned by the scope it was made in, disposed with it. `Copy`.
pub type Store<T> = Handle<StoreRoot<T>, RootPath<T>>;
/// A store that lives while any clone of it, or any handle reached from it, lives. `Clone`.
pub type RcStore<T> = Handle<RcStoreRoot<T>, RootPath<T>>;
/// A named handle to a `T`, owned by the scope it was made in. `Copy`.
pub type Field<T> = Handle<FieldRoot<T>, RootPath<T>>;
/// A named handle to a `T` that keeps its store alive. `Clone`.
pub type RcField<T> = Handle<RcFieldRoot<T>, RootPath<T>>;

impl<T: 'static> Store<T> {
    /// Makes a store holding `value`, owned by the current scope.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(value: T) -> Self {
        let inner = Inner::new(value, Location::caller());
        Handle {
            src: StoreRoot::new(inner),
            path: RootPath::new(),
        }
    }
}

impl<T: 'static> RcStore<T> {
    /// Makes a store holding `value`, alive while any clone or handle of it is.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(value: T) -> Self {
        let inner = Inner::new(value, Location::caller());
        Handle {
            src: RcStoreRoot::new(inner),
            path: RootPath::new(),
        }
    }

    /// A `Store` of the same data, owned by the current scope, that keeps the data alive at least
    /// as long as that scope.
    pub fn to_store(&self) -> Store<T> {
        Handle {
            src: StoreRoot::new(self.src.data().clone()),
            path: RootPath::new(),
        }
    }
}

/// Why a read found no value.
enum Absent {
    Disposed,
    /// The missing step, and where a plain read finds the value the path kept.
    Missing(Missing, KeptLookup),
}

/// Subscribes the running effect to one kind of read of a node.
type Track = fn(&Rc<Node>);

impl<S: Source, P: Path<Root = S::Root>> Handle<S, P> {
    /// A handle to the field at `index` of this struct, reached with `get` and `get_mut`. Two
    /// fields of one struct take different indices.
    pub fn subfield<V: 'static>(
        &self,
        index: u32,
        get: fn(&P::Value) -> &V,
        get_mut: fn(&mut P::Value) -> &mut V,
    ) -> Handle<S, FieldStep<P, V>> {
        Handle {
            src: self.src.clone(),
            path: FieldStep::new(self.path.clone(), index, get, get_mut),
        }
    }

    /// A `Copy` handle to this path, owned by the current scope.
    pub fn to_field(&self) -> Field<P::Value> {
        let erased: Rc<dyn Erased<P::Value>> = Rc::new(self.clone());
        Handle {
            src: FieldRoot::new(erased, self.src.id(), self.src.site()),
            path: RootPath::new(),
        }
    }

    /// A `Clone` handle to this path that keeps the store alive. Panics, naming the store and
    /// the caller, when the handle it is made from is already disposed.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn to_rc_field(&self) -> RcField<P::Value> {
        let Some(src) = self.src.owned() else {
            crate::disposed(self.src.site(), Location::caller())
        };
        let Some(data) = src.inner() else {
            crate::disposed(self.src.site(), Location::caller())
        };
        let erased: Rc<dyn Erased<P::Value>> = Rc::new(Handle {
            src,
            path: self.path.clone(),
        });
        Handle {
            src: RcFieldRoot::new(erased, data),
            path: RootPath::new(),
        }
    }

    fn node(&self, inner: &Inner, store: &dyn Any) -> Rc<Node> {
        self.path.node(&self.src.node(inner, store), store)
    }

    /// Runs `f` on the path's value, or on why it has none, subscribing with `track`. With
    /// `kept`, an absent path's kept value is looked up. Only a tracked read makes nodes.
    fn read<R>(
        &self,
        at: Site,
        track: Option<Track>,
        kept: bool,
        f: impl FnOnce(Result<&P::Value, Absent>) -> R,
    ) -> R {
        let Some(inner) = self.src.inner() else {
            return f(Err(Absent::Disposed));
        };
        inner.read(at, |store| {
            let base = || self.src.node(&inner, store);
            let cx = Cx { store, base: &base };
            let value = self
                .src
                .root(&inner, store)
                .and_then(|r| self.path.get(r, &cx));
            match (value, track) {
                (Ok(v), None) => f(Ok(v)),
                (Ok(v), Some(track)) => {
                    track(&self.node(&inner, store));
                    f(Ok(v))
                }
                (Err(missing), Some(track)) => {
                    let node = self.node(&inner, store);
                    track(&node);
                    let lookup = if kept {
                        node.kept_value(Vec::new())
                    } else {
                        KeptLookup::Nothing
                    };
                    f(Err(Absent::Missing(missing, lookup)))
                }
                (Err(missing), None) => {
                    let lookup = if !kept {
                        KeptLookup::Nothing
                    } else {
                        match self.path.found(self.src.found(&inner)) {
                            Ok(node) => node.kept_value(Vec::new()),
                            Err((node, _)) if node.present.get() => KeptLookup::Nothing,
                            Err((node, steps)) => node.kept_value(steps),
                        }
                    };
                    f(Err(Absent::Missing(missing, lookup)))
                }
            }
        })
    }

    /// A plain read: the value, or the value the path kept, or a panic.
    pub(crate) fn plain<R>(
        &self,
        at: Site,
        track: Option<Track>,
        f: impl FnOnce(&P::Value) -> R,
    ) -> R {
        let mut f = Some(f);
        let read = self.read(at, track, true, |value| match value {
            Ok(v) => Ok((f.take().expect("called once"))(v)),
            Err(absent) => Err(absent),
        });
        match read {
            Ok(r) => r,
            Err(Absent::Disposed) => crate::disposed(self.src.site(), at),
            Err(Absent::Missing(missing, kept)) => {
                if let KeptLookup::RemovedByUpdate = kept {
                    panic!(
                        "store created at {}: the path read at {at} was removed inside an \
                         `update` closure, which keeps no value for its readers; remove it with \
                         `set`, `pop`, `remove`, `truncate`, `retain` or `clear` to keep it",
                        self.src.site()
                    );
                }
                let f = f.take().expect("called once");
                let Some(inner) = self.src.inner() else {
                    crate::disposed(self.src.site(), at)
                };
                inner.read(at, |store| {
                    kept.with(store, |v| {
                        match v.and_then(|v| v.downcast_ref::<P::Value>()) {
                            Some(v) => f(v),
                            None => panic!(
                                "store created at {}: the path read at {at} is absent and kept no \
                             value: {missing}",
                                self.src.site()
                            ),
                        }
                    })
                })
            }
        }
    }

    /// A `set` made at `at`.
    pub(crate) fn set_at(&self, new_value: P::Value, at: Site) {
        self.write(at, false, |v, keep| {
            let old = std::mem::replace(v, new_value);
            let removal = if keep {
                Removal::Set(Rc::new(old))
            } else {
                Removal::None
            };
            ((), removal)
        });
    }

    /// A `try_` read: the value, or `None` when absent or disposed.
    pub(crate) fn try_read<R>(
        &self,
        at: Site,
        track: bool,
        f: impl FnOnce(Option<&P::Value>) -> R,
    ) -> R {
        let track = track.then_some(Node::track_try as Track);
        self.read(at, track, false, |value| f(value.ok()))
    }

    /// Writes with `op`, which gets whether the paths it removes will be kept, then reruns the
    /// readers the write affects; `members` says the write adds, removes or reorders items.
    /// Does nothing on an absent path or a disposed store.
    pub(crate) fn write<R>(
        &self,
        at: Site,
        members: bool,
        op: impl FnOnce(&mut P::Value, bool) -> (R, Removal),
    ) -> Option<R> {
        self.write_with(at, |v, keep| {
            let (r, removal) = op(v, keep);
            let members = if members { Members::All } else { Members::None };
            (r, removal, members)
        })
    }

    /// As [`Self::write`], with `op` saying how it changed the items.
    pub(crate) fn write_with<R>(
        &self,
        at: Site,
        op: impl FnOnce(&mut P::Value, bool) -> (R, Removal, Members),
    ) -> Option<R> {
        let inner = self.src.inner()?;
        let inner = &*inner;
        let may_alias = P::MAY_ALIAS || self.src.may_alias();
        let mut aliased = None;
        let reached = inner.read(at, |store| {
            self.src.prepare(inner, store);
            let base = || self.src.node(inner, store);
            self.path.prepare(&Cx { store, base: &base });
            may_alias.then(|| {
                let aliased = aliased.insert(Aliased::default());
                let base = self.src.aliases(inner, store, aliased);
                self.path.aliases(base, store, aliased)
            })
        });
        let base = self.src.find(inner).ok();
        let target = match (reached, &base) {
            (Some(reached), _) => reached,
            (None, Some(base)) => self.path.find(base),
            (None, None) => self.src.find(inner),
        };
        let keep = target.as_ref().is_ok_and(|node| node.has_children())
            || aliased
                .as_ref()
                .is_some_and(|a: &Aliased| a.nodes.iter().any(|node| node.has_children()));
        let (r, removal, members) = inner.write(at, |store| {
            let mut through = aliased.as_mut().map(|a| &mut a.through);
            let value = self
                .src
                .root_mut(inner, store, through.as_deref_mut())
                .and_then(|r| self.path.get_mut(r, base.as_ref(), through))
                .ok()?;
            Some(op(value, keep))
        })?;
        inner.written(target, aliased.as_ref(), removal, members);
        Some(r)
    }
}

impl<S, P, U> Handle<S, P>
where
    S: Source,
    P: Path<Root = S::Root, Value = Vec<U>>,
    U: Keyed,
{
    /// A handle to the item with the key `key`, present while the `Vec` has one. Found in
    /// constant time; with two items of one key, the first.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn by_key(&self, key: U::Key) -> Handle<S, KeyStep<P, U>> {
        Handle {
            src: self.src.clone(),
            path: KeyStep::new(self.path.clone(), key, Location::caller()),
        }
    }

    /// The items' keys, in order, as [`len`](Self::len) tracks.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn keys(&self) -> Vec<U::Key> {
        self.plain(Location::caller(), Some(Node::track_members), |v| {
            v.iter().map(|u| u.key().clone()).collect()
        })
    }

    /// Whether an item has the key `key`, as [`len`](Self::len) tracks.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn contains_key(&self, key: &U::Key) -> bool {
        self.plain(Location::caller(), Some(Node::track_members), |v| {
            v.iter().any(|u| u.key() == key)
        })
    }

    /// Removes the item with the key `key`, returning whether there was one. Its key keeps it.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn remove_by_key(&self, key: &U::Key) -> bool {
        self.write_with(Location::caller(), |v, keep| {
            let Some(at) = v.iter().position(|u| u.key() == key) else {
                return (false, Removal::None, Changed::at(Vec::new()));
            };
            let removed = v.remove(at);
            let removal = if keep {
                Removal::Elements(vec![(v.len(), Rc::new(removed) as Rc<dyn Any>)])
            } else {
                Removal::None
            };
            (true, removal, Changed::from(at))
        })
        .unwrap_or(false)
    }
}

/// Panics for an access at `at` to a disposed store made at `site`.
#[track_caller]
pub(crate) fn disposed(site: Site, at: Site) -> ! {
    panic!("store created at {site} was disposed: accessed at {at}")
}

impl<S: Source, P: Path<Root = S::Root>> SignalWith<P::Value> for Handle<S, P> {
    fn id(&self) -> ReactiveId {
        self.src.id()
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn with<O>(&self, f: impl FnOnce(&P::Value) -> O) -> O {
        self.plain(Location::caller(), Some(Node::track_plain), f)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn with_untracked<O>(&self, f: impl FnOnce(&P::Value) -> O) -> O {
        self.plain(Location::caller(), None, f)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_with<O>(&self, f: impl FnOnce(Option<&P::Value>) -> O) -> O {
        self.try_read(Location::caller(), true, f)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_with_untracked<O>(&self, f: impl FnOnce(Option<&P::Value>) -> O) -> O {
        self.try_read(Location::caller(), false, f)
    }
}

impl<S: Source, P: Path<Root = S::Root>> SignalGet<P::Value> for Handle<S, P>
where
    P::Value: Clone,
{
    fn id(&self) -> ReactiveId {
        self.src.id()
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn get(&self) -> P::Value {
        self.plain(Location::caller(), Some(Node::track_plain), Clone::clone)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn get_untracked(&self) -> P::Value {
        self.plain(Location::caller(), None, Clone::clone)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_get(&self) -> Option<P::Value> {
        self.try_read(Location::caller(), true, |v| v.cloned())
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_get_untracked(&self) -> Option<P::Value> {
        self.try_read(Location::caller(), false, |v| v.cloned())
    }
}

impl<S: Source, P: Path<Root = S::Root>> SignalTrack<P::Value> for Handle<S, P> {
    fn id(&self) -> ReactiveId {
        self.src.id()
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn track(&self) {
        self.plain(Location::caller(), Some(Node::track_plain), |_| ())
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_track(&self) {
        self.try_read(Location::caller(), true, |_| ())
    }
}

impl<S: Source, P: Path<Root = S::Root>> SignalUpdate<P::Value> for Handle<S, P> {
    fn id(&self) -> ReactiveId {
        self.src.id()
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn set(&self, new_value: P::Value) {
        self.set_at(new_value, Location::caller());
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn update(&self, f: impl FnOnce(&mut P::Value)) {
        self.write(Location::caller(), false, |v, _| (f(v), Removal::Update));
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_update<O>(&self, f: impl FnOnce(&mut P::Value) -> O) -> Option<O> {
        self.write(Location::caller(), false, |v, _| (f(v), Removal::Update))
    }
}

impl<S, P, U> Handle<S, P>
where
    S: Source,
    P: Path<Root = S::Root, Value = Option<U>>,
    U: 'static,
{
    /// A handle to the value inside this `Option`, present while it is `Some`.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn inner(&self) -> Handle<S, InnerStep<P>> {
        Handle {
            src: self.src.clone(),
            path: InnerStep::new(self.path.clone(), Location::caller()),
        }
    }

    /// Whether this `Option` is `Some`, rerunning only when that changes or on a write here or
    /// above.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn is_some(&self) -> bool {
        self.plain(
            Location::caller(),
            Some(Node::track_members),
            Option::is_some,
        )
    }

    /// Whether this `Option` is `None`, as [`is_some`](Self::is_some) tracks.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn is_none(&self) -> bool {
        !self.is_some()
    }
}

/// The removed elements of `v` from `from` on, each with the index that keeps it.
pub(crate) fn drained<U: 'static>(v: &mut Vec<U>, from: usize, keep: bool) -> Removal {
    let removed = v.drain(from..);
    if keep {
        Removal::Elements(
            removed
                .enumerate()
                .map(|(i, e)| (from + i, Rc::new(e) as Rc<dyn Any>))
                .collect(),
        )
    } else {
        drop(removed);
        Removal::None
    }
}

impl<S, P, U> Handle<S, P>
where
    S: Source,
    P: Path<Root = S::Root, Value = Vec<U>>,
    U: 'static,
{
    /// A handle to the element at `index`, present while the `Vec` is longer than `index`.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn at(&self, index: usize) -> Handle<S, IndexStep<P>> {
        Handle {
            src: self.src.clone(),
            path: IndexStep::new(self.path.clone(), index, Location::caller()),
        }
    }

    /// The length, rerunning on a change of membership or order, or a write here or above.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn len(&self) -> usize {
        self.plain(Location::caller(), Some(Node::track_members), Vec::len)
    }

    /// Whether the `Vec` is empty, as [`len`](Self::len) tracks.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// A handle to each element, as [`len`](Self::len) tracks.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn iter(&self) -> impl Iterator<Item = Handle<S, IndexStep<P>>> + use<S, P, U> {
        let this = self.clone();
        let site = Location::caller();
        (0..self.len()).map(move |i| Handle {
            src: this.src.clone(),
            path: IndexStep::new(this.path.clone(), i, site),
        })
    }

    /// Appends `value`.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn push(&self, value: U) {
        self.write_with(Location::caller(), |v, _| {
            v.push(value);
            let at = v.len() - 1;
            ((), Removal::None, Members::Push { at })
        });
    }

    /// Removes the last element, returning whether there was one. The index it leaves keeps it.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn pop(&self) -> bool {
        self.write_with(Location::caller(), |v, keep| {
            let Some(item) = v.pop() else {
                return (false, Removal::None, Members::All);
            };
            let at = v.len();
            let item = Rc::new(item) as Rc<dyn Any>;
            let removal = if keep {
                Removal::Elements(vec![(at, item.clone())])
            } else {
                Removal::None
            };
            (true, removal, Members::Pop { at, item })
        })
        .unwrap_or(false)
    }

    /// Inserts `value` at `index`, panicking as `Vec::insert` does when `index > len`.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn insert(&self, index: usize, value: U) {
        self.write_with(Location::caller(), |v, _| {
            (v.insert(index, value), Removal::None, Changed::from(index))
        });
    }

    /// Removes the element at `index`, panicking as `Vec::remove` does when it is out of range.
    /// The index the `Vec` no longer reaches keeps the removed element.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn remove(&self, index: usize) {
        self.write_with(Location::caller(), |v, keep| {
            let removed = v.remove(index);
            let removal = if keep {
                Removal::Elements(vec![(v.len(), Rc::new(removed) as Rc<dyn Any>)])
            } else {
                Removal::None
            };
            ((), removal, Changed::from(index))
        });
    }

    /// Shortens the `Vec` to `len`. The indices it no longer reaches keep the removed elements.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn truncate(&self, len: usize) {
        self.write_with(Location::caller(), |v, keep| {
            let from = len.min(v.len());
            ((), drained(v, from, keep), Changed::from(from))
        });
    }

    /// Keeps the elements `f` returns `true` for. The indices the `Vec` no longer reaches keep
    /// the removed elements, in order.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn retain(&self, mut f: impl FnMut(&U) -> bool) {
        self.write_with(Location::caller(), |v, keep| {
            let mut first = None;
            let mut seen = 0;
            let mut removed = Vec::new();
            let drops = v.extract_if(.., |e| {
                let drop = !f(e);
                if drop {
                    first.get_or_insert(seen);
                }
                seen += 1;
                drop
            });
            for e in drops {
                if keep {
                    removed.push(e);
                }
            }
            let changed = match first {
                Some(first) => Changed::from(first),
                None => Changed::at(Vec::new()),
            };
            if !keep {
                return ((), Removal::None, changed);
            }
            let from = v.len();
            let removal = Removal::Elements(
                removed
                    .into_iter()
                    .enumerate()
                    .map(|(i, e)| (from + i, Rc::new(e) as Rc<dyn Any>))
                    .collect(),
            );
            ((), removal, changed)
        });
    }

    /// Removes every element. Each index read before keeps its element.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn clear(&self) {
        self.write(Location::caller(), true, |v, keep| {
            ((), drained(v, 0, keep))
        });
    }

    /// Swaps the elements at `a` and `b`, panicking as `slice::swap` does when either is out of
    /// range.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn swap(&self, a: usize, b: usize) {
        self.write_with(Location::caller(), |v, _| {
            (v.swap(a, b), Removal::None, Changed::at(vec![a, b]))
        });
    }

    /// Sorts the elements with `compare`, as `slice::sort_by` does.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn sort_by(&self, mut compare: impl FnMut(&U, &U) -> std::cmp::Ordering) {
        self.write_with(Location::caller(), |v, _| {
            let mut order: Vec<usize> = (0..v.len()).collect();
            order.sort_by(|&a, &b| compare(&v[a], &v[b]));
            let moved = order
                .iter()
                .enumerate()
                .filter(|(to, from)| to != *from)
                .map(|(to, _)| to)
                .collect();
            let mut old: Vec<Option<U>> = std::mem::take(v).into_iter().map(Some).collect();
            v.extend(
                order
                    .iter()
                    .map(|&from| old[from].take().expect("each index once")),
            );
            ((), Removal::None, Changed::at(moved))
        });
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::Cell,
        panic::{AssertUnwindSafe, catch_unwind},
        rc::{Rc, Weak},
    };

    use floem_reactive::{
        Effect, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
    };

    use super::{Handle, RcStore, Store};
    use crate::{
        path::{FieldStep, Path},
        source::Source,
    };

    #[derive(Clone, Debug, PartialEq)]
    struct Row {
        name: String,
        tag: Option<u32>,
    }

    #[derive(Clone, Debug, PartialEq)]
    struct App {
        a: u32,
        b: u32,
        row: Row,
        opt: Option<Row>,
        list: Vec<u32>,
        maybe_list: Option<Vec<u32>>,
    }

    fn app() -> App {
        App {
            a: 1,
            b: 2,
            row: Row {
                name: "row".into(),
                tag: Some(7),
            },
            opt: Some(Row {
                name: "opt".into(),
                tag: None,
            }),
            list: vec![10, 20, 30],
            maybe_list: None,
        }
    }

    type F<S, P, V> = Handle<S, FieldStep<P, V>>;

    fn a<S: Source, P: Path<Root = S::Root, Value = App>>(h: &Handle<S, P>) -> F<S, P, u32> {
        h.subfield(0, |v| &v.a, |v| &mut v.a)
    }
    fn b<S: Source, P: Path<Root = S::Root, Value = App>>(h: &Handle<S, P>) -> F<S, P, u32> {
        h.subfield(1, |v| &v.b, |v| &mut v.b)
    }
    fn row<S: Source, P: Path<Root = S::Root, Value = App>>(h: &Handle<S, P>) -> F<S, P, Row> {
        h.subfield(2, |v| &v.row, |v| &mut v.row)
    }
    fn opt<S: Source, P: Path<Root = S::Root, Value = App>>(
        h: &Handle<S, P>,
    ) -> F<S, P, Option<Row>> {
        h.subfield(3, |v| &v.opt, |v| &mut v.opt)
    }
    fn list<S: Source, P: Path<Root = S::Root, Value = App>>(
        h: &Handle<S, P>,
    ) -> F<S, P, Vec<u32>> {
        h.subfield(4, |v| &v.list, |v| &mut v.list)
    }
    fn maybe_list<S: Source, P: Path<Root = S::Root, Value = App>>(
        h: &Handle<S, P>,
    ) -> F<S, P, Option<Vec<u32>>> {
        h.subfield(5, |v| &v.maybe_list, |v| &mut v.maybe_list)
    }
    fn name<S: Source, P: Path<Root = S::Root, Value = Row>>(h: &Handle<S, P>) -> F<S, P, String> {
        h.subfield(0, |v| &v.name, |v| &mut v.name)
    }
    fn tag<S: Source, P: Path<Root = S::Root, Value = Row>>(
        h: &Handle<S, P>,
    ) -> F<S, P, Option<u32>> {
        h.subfield(1, |v| &v.tag, |v| &mut v.tag)
    }

    /// An effect running `f`, and how many times it has rerun.
    fn reruns(f: impl Fn() + 'static) -> Rc<Cell<i32>> {
        let n = Rc::new(Cell::new(-1));
        let m = n.clone();
        Effect::new(move |_| {
            f();
            m.set(m.get() + 1);
        });
        n
    }

    /// The message of the panic `f` makes.
    fn panic_message(f: impl FnOnce()) -> String {
        let panic = catch_unwind(AssertUnwindSafe(f)).expect_err("panics");
        panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()
    }

    /// Sets its flag when dropped, so an effect that captures it shows when it is disposed.
    struct DropFlag(Rc<Cell<bool>>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }

    /// An effect running `f`, and whether it has been disposed.
    fn disposable(f: impl Fn() + 'static) -> Rc<Cell<bool>> {
        let disposed = Rc::new(Cell::new(false));
        let flag = DropFlag(disposed.clone());
        Effect::new(move |_| {
            let _ = &flag;
            f();
        });
        disposed
    }

    #[test]
    fn a_write_reruns_its_path_the_paths_under_it_and_whole_readers_above() {
        let s = Store::new(app());
        let (r, n, root) = (row(&s), name(&row(&s)), s);
        let at_row = reruns(move || r.track());
        let under = reruns(move || n.track());
        let above = reruns(move || root.track());
        r.set(Row {
            name: "new".into(),
            tag: None,
        });
        assert_eq!(
            (at_row.get(), under.get(), above.get()),
            (1, 1, 1),
            "a set on row reruns row, row.name and the root"
        );
        n.set("again".into());
        assert_eq!(
            (at_row.get(), under.get(), above.get()),
            (2, 2, 2),
            "a set on row.name reruns it and its whole readers above"
        );
    }

    #[test]
    fn a_write_does_not_rerun_its_siblings_or_the_paths_under_them() {
        let s = Store::new(app());
        let (x, y, n) = (b(&s), opt(&s), name(&row(&s)));
        let sibling = reruns(move || x.track());
        let sibling_opt = reruns(move || y.track());
        let under_sibling = reruns(move || n.track());
        a(&s).set(5);
        tag(&row(&s)).set(None);
        assert_eq!(
            (sibling.get(), sibling_opt.get(), under_sibling.get()),
            (0, 0, 0)
        );
    }

    #[test]
    fn a_path_that_becomes_absent_reruns_its_try_readers_and_membership_above_not_its_plain_readers()
     {
        let s = Store::new(app());
        let (o, inner) = (opt(&s), name(&opt(&s).inner()));
        let plain = reruns(move || inner.track());
        let tried = reruns(move || inner.try_track());
        let members = reruns(move || {
            o.is_some();
        });
        o.set(None);
        assert_eq!((plain.get(), tried.get(), members.get()), (0, 1, 1));
        assert_eq!(inner.try_get_untracked(), None);
        assert_eq!(
            inner.get_untracked(),
            "opt",
            "a plain read returns the removed value"
        );
    }

    #[test]
    fn a_path_that_becomes_present_reruns_its_plain_and_try_readers() {
        let s = Store::new(app());
        let o = opt(&s);
        o.set(None);
        let inner = tag(&row(&s));
        inner.set(None);
        let n = name(&o.inner());
        let plain = reruns(move || {
            n.try_get();
        });
        let t = inner.inner();
        let plain_tag = reruns(move || {
            t.try_get();
        });
        let plain_inner = o.inner();
        let plain_reader = reruns(move || {
            plain_inner.try_with(|_| ());
        });
        o.set(Some(Row {
            name: "back".into(),
            tag: None,
        }));
        inner.set(Some(3));
        assert_eq!(
            (plain.get(), plain_tag.get(), plain_reader.get()),
            (1, 1, 1)
        );
        let read = name(&o.inner());
        let plain_after = reruns(move || read.track());
        o.set(None);
        o.set(Some(Row {
            name: "twice".into(),
            tag: None,
        }));
        assert_eq!(
            plain_after.get(),
            1,
            "plain readers rerun when the path comes back"
        );
        assert_eq!(read.get_untracked(), "twice");
    }

    #[test]
    fn membership_reads_rerun_on_membership_and_writes_above_not_inside_an_element() {
        let s = Store::new(app());
        let (l, o) = (list(&s), opt(&s));
        let len = reruns(move || {
            l.len();
        });
        let some = reruns(move || {
            o.is_some();
        });
        l.at(0).set(11);
        name(&o.inner()).set("inside".into());
        assert_eq!((len.get(), some.get()), (0, 0), "a write inside an element");
        l.push(40);
        o.set(None);
        assert_eq!((len.get(), some.get()), (1, 1), "a change of membership");
        s.update(|_| ());
        assert_eq!((len.get(), some.get()), (2, 2), "a write above");
        l.update(|_| ());
        assert_eq!(len.get(), 3, "a write to the collection itself");
    }

    #[test]
    fn a_membership_change_reruns_the_readers_of_the_indices_it_changes() {
        let s = Store::new(app());
        let l = list(&s);
        let (first, second) = (l.at(0), l.at(1));
        let at0 = reruns(move || first.track());
        let at1 = reruns(move || second.track());
        l.push(40);
        assert_eq!((at0.get(), at1.get()), (0, 0), "a push changes neither");
        l.insert(1, 15);
        assert_eq!(
            (at0.get(), at1.get()),
            (0, 1),
            "an insert at 1 changes index 1 on"
        );
    }

    #[test]
    fn every_write_reruns_its_readers_even_when_equal() {
        let s = Store::new(app());
        let x = a(&s);
        let reader = reruns(move || x.track());
        x.set(1);
        assert_eq!(reader.get(), 1);
    }

    #[test]
    fn a_batch_reruns_each_reader_once() {
        let s = Store::new(app());
        let (x, y) = (a(&s), b(&s));
        let both = reruns(move || {
            x.track();
            y.track();
        });
        Effect::batch(|| {
            x.set(5);
            x.set(6);
            y.set(7);
        });
        assert_eq!(both.get(), 1);
    }

    /// A plain reader of `h` that also reruns when `poke` is set, and the values it read.
    fn kept_reader<H: SignalGet<u32> + 'static>(
        h: H,
        poke: RwSignal<u32>,
    ) -> Rc<std::cell::RefCell<Vec<u32>>> {
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let s = seen.clone();
        Effect::new(move |_| {
            poke.track();
            s.borrow_mut().push(h.get());
        });
        seen
    }

    type ListHandle = Handle<crate::StoreRoot<App>, FieldStep<crate::RootPath<App>, Vec<u32>>>;
    /// An operation on [10, 20, 30], and what indices 1 and 2 read after it.
    type ListOp = (&'static str, fn(&ListHandle), [u32; 2]);

    #[test]
    fn removed_paths_keep_their_values_for_readers_that_rerun_for_another_reason() {
        // From [10, 20, 30], with plain readers of indices 1 and 2: what each reads after the
        // operation, when it reruns for another reason.
        let ops: [ListOp; 5] = [
            ("pop", |l| assert!(l.pop()), [20, 30]),
            ("truncate", |l| l.truncate(1), [20, 30]),
            ("remove", |l| l.remove(0), [30, 10]),
            ("retain", |l| l.retain(|v| *v == 30), [10, 20]),
            ("a shorter set", |l| l.set(vec![10]), [20, 30]),
        ];
        for (op, apply, expected) in ops {
            let s = Store::new(app());
            let l = list(&s);
            let poke = RwSignal::new(0);
            let at1 = kept_reader(l.at(1), poke);
            let at2 = kept_reader(l.at(2), poke);
            apply(&l);
            poke.set(1);
            let last = |seen: &Rc<std::cell::RefCell<Vec<u32>>>| *seen.borrow().last().unwrap();
            assert_eq!([last(&at1), last(&at2)], expected, "{op}");
            assert_eq!(
                l.at(2).try_get_untracked(),
                None,
                "{op}: a try_ read is None"
            );
        }

        let s = Store::new(app());
        let poke = RwSignal::new(0);
        let t = tag(&row(&s));
        let at_tag = kept_reader(t.inner(), poke);
        t.set(None);
        poke.set(1);
        assert_eq!(
            *at_tag.borrow(),
            [7, 7],
            "an Option's inner value keeps its last value"
        );
        assert_eq!(t.inner().try_get_untracked(), None);
    }

    #[test]
    fn presence_again_drops_the_kept_value() {
        let held: Rc<()> = Rc::new(());
        let weak: Weak<()> = Rc::downgrade(&held);
        let s = Store::new(vec![Rc::new(()), held]);
        drop(s.at(1).get_untracked());
        let at1 = s.at(1);
        let _reader = reruns(move || {
            at1.try_get();
        });
        assert!(s.pop());
        assert!(
            weak.upgrade().is_some(),
            "index 1 keeps the removed element"
        );
        s.push(Rc::new(()));
        assert!(
            weak.upgrade().is_none(),
            "its kept value goes when it is present again"
        );
    }

    #[test]
    fn clearing_keeps_nothing_for_an_index_nobody_read() {
        let s = Store::new(vec![1u32, 2, 3]);
        let at0 = s.at(0);
        let _reader = reruns(move || at0.track());
        s.clear();
        assert_eq!(
            s.at(0).get_untracked(),
            1,
            "the index read keeps its element"
        );
        let message = panic_message(|| {
            s.at(1).get_untracked();
        });
        assert!(message.contains("kept no value"), "{message}");
    }

    #[test]
    fn writes_to_an_absent_path_rerun_nobody_and_change_nothing() {
        let s = Store::new(app());
        let (o, ml) = (opt(&s), maybe_list(&s));
        o.set(None);
        let root = reruns(move || s.track());
        let at_opt = reruns(move || o.try_track());
        name(&o.inner()).set("ghost".into());
        o.inner().update(|r| r.name.clear());
        assert_eq!(o.inner().try_update(|r| r.tag = Some(1)), None);
        ml.inner().push(1);
        assert_eq!((root.get(), at_opt.get()), (0, 0));
        let mut expected = app();
        expected.opt = None;
        assert_eq!(s.get_untracked(), expected);
    }

    #[test]
    fn a_write_in_a_with_closure_on_the_same_store_panics() {
        let made = line!() + 1;
        let s = Store::new(app());
        let with = line!() + 2;
        let message = panic_message(|| {
            s.with(|_| {
                a(&s).set(3);
            })
        });
        let file = file!();
        assert!(
            message.contains(&format!("store created at {file}:{made}:")),
            "{message}"
        );
        assert!(
            message.contains(&format!("a write at {file}:{}:", with + 1)),
            "{message}"
        );
        assert!(
            message.contains(&format!(
                "while a `with` closure on the same store, called at {file}:{with}:"
            )),
            "{message}"
        );
        a(&s).set(4);
        assert_eq!(
            a(&s).get_untracked(),
            4,
            "the store is usable after the panic"
        );
    }

    #[test]
    fn an_access_in_an_update_closure_on_the_same_store_panics() {
        let made = line!() + 1;
        let s = Store::new(app());
        let update = line!() + 2;
        let message = panic_message(|| {
            a(&s).update(|_| {
                b(&s).get_untracked();
            })
        });
        let file = file!();
        assert!(
            message.contains(&format!("store created at {file}:{made}:")),
            "{message}"
        );
        assert!(
            message.contains(&format!("an access at {file}:{}:", update + 1)),
            "{message}"
        );
        assert!(
            message.contains(&format!(
                "while an `update` closure on the same store, called at {file}:{update}:"
            )),
            "{message}"
        );
        assert_eq!(
            b(&s).get_untracked(),
            2,
            "the store is usable after the panic"
        );
    }

    #[test]
    fn a_plain_read_of_a_path_an_update_closure_removed_names_the_operations_that_keep_it() {
        let s = Store::new(app());
        let inner = opt(&s).inner();
        let _reader = reruns(move || inner.try_track());
        opt(&s).update(|o| *o = None);
        let message = panic_message(|| {
            inner.get_untracked();
        });
        assert!(
            message.contains("`set`, `pop`, `remove`, `truncate`, `retain` or `clear`"),
            "{message}"
        );
    }

    #[test]
    fn a_plain_read_of_an_absent_path_that_kept_nothing_names_the_missing_step() {
        let s = Store::new(app());
        let line = line!() + 1;
        let at5 = list(&s).at(5);
        let message = panic_message(|| {
            at5.get();
        });
        assert!(message.contains("`at(5)`"), "{message}");
        assert!(
            message.contains(&format!("{}:{line}:", file!())),
            "{message}"
        );
        assert!(message.contains("length 3"), "{message}");

        let line = line!() + 1;
        let none = maybe_list(&s).inner();
        let message = panic_message(|| {
            none.get();
        });
        assert!(message.contains("`inner()`"), "{message}");
        assert!(
            message.contains(&format!("{}:{line}:", file!())),
            "{message}"
        );
    }

    #[test]
    fn a_store_goes_with_its_scope() {
        let scope = Scope::new();
        let s = scope.enter(|| Store::new(app()));
        let x = a(&s);
        let disposed = disposable(move || x.track());
        scope.dispose();
        assert!(
            disposed.get(),
            "an effect that read the store is disposed with it"
        );
        assert_eq!(x.try_get(), None);
        x.set(9);
        let message = panic_message(|| {
            x.get();
        });
        assert!(message.contains("was disposed"), "{message}");
        assert!(
            message.contains(file!()),
            "names where the store was made: {message}"
        );
    }

    #[test]
    fn an_rc_store_goes_with_its_last_handle() {
        let s = RcStore::new(app());
        let x = a(&s);
        let reader = x.clone();
        let disposed = disposable(move || reader.to_field().track());
        let scope = Scope::new();
        let field = scope.enter(|| x.to_field());
        drop((s, x));
        assert!(
            !disposed.get(),
            "a handle held by the effect keeps it alive"
        );
        assert_eq!(field.get(), 1, "a field keeps it alive");
        scope.dispose();
        assert_eq!(field.try_get(), None, "a field goes with its scope");
    }

    #[test]
    fn to_store_keeps_the_data_while_its_scope_lives() {
        let rc = RcStore::new(app());
        let scope = Scope::new();
        let s = scope.enter(|| rc.to_store());
        let x = a(&s);
        let disposed = disposable(move || x.track());
        drop(rc);
        assert_eq!(x.get_untracked(), 1, "the scope's store keeps the data");
        assert!(!disposed.get());
        scope.dispose();
        assert_eq!(x.try_get(), None);
        assert!(disposed.get(), "an effect that read it is disposed with it");
    }

    #[test]
    fn an_rc_field_keeps_a_scoped_store_alive() {
        let scope = Scope::new();
        let s = scope.enter(|| Store::new(app()));
        let field = a(&s).to_rc_field();
        scope.dispose();
        assert_eq!(field.get(), 1);
        field.set(2);
        assert_eq!(field.get(), 2);
        assert_eq!(
            a(&s).try_get(),
            None,
            "the store's own handles act as disposed"
        );
    }

    #[test]
    fn rc_fields_made_from_an_rc_store_and_from_an_rc_field_read_and_write() {
        let s = RcStore::new(app());
        let from_store = a(&s).to_rc_field();
        let from_rc_field = from_store.to_rc_field();
        drop(s);
        assert_eq!(from_store.get(), 1);
        from_rc_field.set(5);
        assert_eq!(from_store.get(), 5);
        from_store.set(6);
        assert_eq!(from_rc_field.get(), 6);
    }

    #[test]
    fn an_rc_field_made_from_a_field_works_after_the_fields_scope_goes() {
        let s = Store::new(app());
        let scope = Scope::new();
        let field = scope.enter(|| a(&s).to_field());
        let rc = field.to_rc_field();
        scope.dispose();
        assert_eq!(field.try_get(), None, "the field acts as disposed");
        assert_eq!(rc.try_get(), Some(1));
        rc.set(5);
        assert_eq!(a(&s).get_untracked(), 5, "the write reached the store");
    }

    #[cfg(debug_assertions)]
    #[test]
    fn to_rc_field_on_a_disposed_store_names_its_caller() {
        let scope = Scope::new();
        let s = scope.enter(|| Store::new(app()));
        scope.dispose();
        let line = line!() + 2;
        let message = panic_message(|| {
            a(&s).to_rc_field();
        });
        let at = format!("accessed at {}:{line}:", file!());
        assert!(message.contains(&at), "{message} names {at}");
    }

    #[test]
    fn is_none_is_empty_and_iter_read_membership() {
        let s = Store::new(app());
        let (l, o) = (list(&s), opt(&s));
        assert!(!o.is_none());
        assert!(!l.is_empty());
        let values = |l: F<_, _, Vec<u32>>| l.iter().map(|h| h.get_untracked()).collect::<Vec<_>>();
        assert_eq!(values(l), vec![10, 20, 30]);
        let none = reruns(move || {
            o.is_none();
        });
        let empty = reruns(move || {
            l.is_empty();
        });
        let items = reruns(move || {
            l.iter().count();
        });
        l.at(0).set(11);
        name(&o.inner()).set("inside".into());
        assert_eq!(
            (none.get(), empty.get(), items.get()),
            (0, 0, 0),
            "a write inside an element"
        );
        l.clear();
        o.set(None);
        assert!(o.is_none());
        assert!(l.is_empty());
        assert_eq!(values(l), Vec::<u32>::new());
        assert_eq!(
            (none.get(), empty.get(), items.get()),
            (1, 1, 1),
            "a change of membership"
        );
    }

    #[test]
    fn an_untracked_read_under_a_kept_value_reaches_a_path_never_read() {
        let s = Store::new(app());
        let inner = opt(&s).inner();
        let _reader = reruns(move || name(&inner).track());
        opt(&s).set(None);
        assert_eq!(tag(&opt(&s).inner()).get_untracked(), None);
        assert_eq!(name(&opt(&s).inner()).get_untracked(), "opt");
    }

    #[test]
    fn every_trait_method_acts_on_the_handles_path() {
        let s = Store::new(app());
        let other = Store::new(app());
        let x = name(&row(&s));
        assert_eq!(SignalGet::id(&x), SignalGet::id(&a(&s)), "one id per store");
        assert_eq!(SignalWith::id(&x), SignalTrack::id(&s));
        assert_eq!(SignalUpdate::id(&x), SignalGet::id(&s));
        assert_ne!(SignalGet::id(&x), SignalGet::id(&other));

        assert_eq!(x.get(), "row");
        assert_eq!(x.get_untracked(), "row");
        assert_eq!(x.try_get(), Some("row".to_string()));
        assert_eq!(x.try_get_untracked(), Some("row".to_string()));
        assert_eq!(x.with(|v| v.len()), 3);
        assert_eq!(x.with_untracked(|v| v.len()), 3);
        assert_eq!(x.try_with(|v| v.map(|v| v.len())), Some(3));
        assert_eq!(x.try_with_untracked(|v| v.map(|v| v.len())), Some(3));

        let tracked = reruns(move || x.track());
        let tried = reruns(move || x.try_track());
        let gets = reruns(move || {
            x.get();
            x.try_get();
            x.with(|_| ());
            x.try_with(|_| ());
        });
        let untracked = reruns(move || {
            x.get_untracked();
            x.try_get_untracked();
            x.with_untracked(|_| ());
            x.try_with_untracked(|_| ());
        });
        a(&s).set(9);
        assert_eq!(
            (tracked.get(), tried.get(), gets.get(), untracked.get()),
            (0, 0, 0, 0),
            "a sibling's write reruns none of them"
        );
        x.set("set".into());
        assert_eq!(
            (tracked.get(), tried.get(), gets.get(), untracked.get()),
            (1, 1, 1, 0)
        );
        x.update(|v| v.push('!'));
        assert_eq!(x.try_update(|v| v.len()), Some(4));
        assert_eq!(x.get_untracked(), "set!");
        assert_eq!(a(&s).get_untracked(), 9);
        assert_eq!(
            name(&opt(&s).inner()).get_untracked(),
            "opt",
            "nothing else changed"
        );
    }
}
