//! A store's data, its reactive state and the access rules around them.

use std::{
    any::Any,
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    panic::Location,
    rc::Rc,
};

use floem_reactive::{RcRwSignal, ReactiveId, SignalTrack};

use crate::{
    node::{DynKey, Fire, Kept, Node, Pin, StepKey, release_unpinned},
    path::Aliased,
};

type Site = &'static Location<'static>;

/// What a write removed, for the paths it makes absent to keep.
pub(crate) enum Removal {
    /// Nothing was removed, or nothing under the written path has been read.
    None,
    /// The value `set` replaced.
    Set(Rc<dyn Any>),
    /// Elements a collection operation removed, each with the index that keeps it, in order.
    Elements(Vec<(usize, Rc<dyn Any>)>),
    /// Entries a map operation removed, each with its key.
    Entries(Vec<(Rc<dyn DynKey>, Rc<dyn Any>)>),
    /// The write ran an `update` closure, which keeps nothing.
    Update,
}

/// A write's [`Removal`], with its elements' or entries' places by the hash of their key.
struct Removed {
    removal: Removal,
    /// Made for the first path by key that asks. A hash lists its places in order.
    by_key: OnceCell<HashMap<u64, Vec<usize>>>,
}

impl Removed {
    /// The place of the first of `items` that `is` the one with `key`, given each one's hash.
    fn place<T>(
        &self,
        key: &dyn DynKey,
        items: &[T],
        hash: impl Fn(&T) -> Option<u64>,
        is: impl Fn(&T) -> bool,
    ) -> Option<usize> {
        let by_key = self.by_key.get_or_init(|| {
            let mut by_key: HashMap<u64, Vec<usize>> = HashMap::with_capacity(items.len());
            for (place, item) in items.iter().enumerate() {
                if let Some(hash) = hash(item) {
                    by_key.entry(hash).or_default().push(place);
                }
            }
            by_key
        });
        let places = by_key.get(&key.hash64())?;
        places.iter().copied().find(|&place| is(&items[place]))
    }
}

#[doc(hidden)]
pub struct Inner {
    value: RefCell<Box<dyn Any>>,
    pub(crate) root: Rc<Node>,
    marker: RcRwSignal<()>,
    pub(crate) site: Site,
    reads: Cell<usize>,
    read_at: Cell<Option<Site>>,
    update_at: Cell<Option<Site>>,
}

impl Inner {
    pub(crate) fn new<T: 'static>(value: T, site: Site) -> Rc<Inner> {
        Rc::new(Inner {
            value: RefCell::new(Box::new(value)),
            root: Node::root(),
            marker: RcRwSignal::new(()),
            site,
            reads: Cell::new(0),
            read_at: Cell::new(None),
            update_at: Cell::new(None),
        })
    }

    pub(crate) fn id(&self) -> ReactiveId {
        SignalTrack::id(&self.marker)
    }

    /// Runs `f` on the store's value, as a read made at `at`.
    pub(crate) fn read<R>(&self, at: Site, f: impl FnOnce(&dyn Any) -> R) -> R {
        if let Some(update) = self.update_at.get() {
            panic!(
                "store created at {}: an access at {at} while an `update` closure on the same \
                 store, called at {update}, runs",
                self.site
            );
        }
        struct Reading<'a>(&'a Inner);
        impl Drop for Reading<'_> {
            fn drop(&mut self) {
                let n = self.0.reads.get() - 1;
                self.0.reads.set(n);
                if n == 0 {
                    self.0.read_at.set(None);
                }
            }
        }
        if self.reads.get() == 0 {
            self.read_at.set(Some(at));
        }
        self.reads.set(self.reads.get() + 1);
        let _reading = Reading(self);
        let value = self.value.borrow();
        f(&**value)
    }

    /// Runs `f` on the store's value mutably, as a write made at `at`.
    pub(crate) fn write<R>(&self, at: Site, f: impl FnOnce(&mut dyn Any) -> R) -> R {
        if let Some(update) = self.update_at.get() {
            panic!(
                "store created at {}: an access at {at} while an `update` closure on the same \
                 store, called at {update}, runs",
                self.site
            );
        }
        if let Some(read) = self.read_at.get() {
            panic!(
                "store created at {}: a write at {at} while a `with` closure on the same store, \
                 called at {read}, runs",
                self.site
            );
        }
        struct Updating<'a>(&'a Inner);
        impl Drop for Updating<'_> {
            fn drop(&mut self) {
                self.0.update_at.set(None);
            }
        }
        self.update_at.set(Some(at));
        let _updating = Updating(self);
        let mut value = self.value.borrow_mut();
        f(&mut **value)
    }

    /// Reruns the readers a write at `target` affects, or `Err` with the deepest node made above
    /// it when it has no node. `aliased`, for a write
    /// through a `Vec` by index or by key, holds the made nodes of the target's aliases and
    /// above them, and each indexed keyed `Vec` the write or an alias went through, with the
    /// position it went through, to find items whose key it wrote. An alias the write made
    /// absent, as a re-key does to the old key, is left to rule 6. `members` says how the
    /// write changed the target's items.
    pub(crate) fn written(
        &self,
        target: Result<Rc<Node>, Rc<Node>>,
        aliased: Option<&Aliased>,
        removal: Removal,
        members: Members,
    ) {
        let removed = Removed {
            removal,
            by_key: OnceCell::new(),
        };
        let mut fire = Fire::default();
        let mut gone = Vec::new();
        let value = self.value.borrow();
        let store = &**value;
        let (above, exact) = match target {
            Ok(node) => (node.parent(), Some(node)),
            Err(above) => (Some(above), None),
        };
        let rekeys = aliased.map_or_else(Vec::new, |a| rekeys(&a.through, store));
        let mut up = above;
        while let Some(node) = up {
            fire.value(&node);
            up = node.parent();
        }
        for node in aliased.iter().flat_map(|a| &a.above) {
            if node.resolve(store).is_some() {
                fire.value(node);
            }
        }
        let walk = |target: &Rc<Node>, fire: &mut Fire, gone: &mut Vec<Rc<Node>>| {
            fire.all(target);
            if let Some(v) = target.resolve(store) {
                let mut w = Walk {
                    target,
                    removed: &removed,
                    fire,
                    gone,
                };
                match &members {
                    Members::Push { at } => w.pushed(v, *at),
                    Members::Pop { at, item } => w.popped(v, *at, &**item),
                    Members::Indices(changed) => w.membership(v, changed),
                    Members::Keys(keys) => w.keys(v, keys),
                    Members::None => w.descend(target, v, false),
                    Members::All => w.descend(target, v, true),
                }
            }
        };
        if let Some(target) = &exact {
            walk(target, &mut fire, &mut gone);
        }
        for alias in aliased.iter().flat_map(|a| &a.nodes) {
            if alias.resolve(store).is_some() {
                walk(alias, &mut fire, &mut gone);
            }
        }
        for rekey in rekeys {
            rekey.apply(store, &mut fire, &mut gone);
        }
        drop(value);
        for node in gone {
            node.try_release();
        }
        release_unpinned();
        fire.notify();
    }
}

/// How a write changed the items of the collection it was made at.
pub(crate) enum Members {
    /// It changed no membership, or wrote no collection.
    None,
    /// It added, removed or reordered items.
    All,
    /// It pushed one item, now at `at`.
    Push { at: usize },
    /// It popped `item`, which was at `at`.
    Pop { at: usize, item: Rc<dyn Any> },
    /// It changed the values at these indices of a `Vec` only (rule 7).
    Indices(Changed),
    /// It added or removed these keys of a map only, of those with a node.
    Keys(Vec<Rc<dyn DynKey>>),
}

/// The indices of a `Vec` whose value a write changed: each of `at`, and every index from
/// `from` on.
#[derive(Default)]
pub(crate) struct Changed {
    pub(crate) at: Vec<usize>,
    pub(crate) from: Option<usize>,
}

impl Changed {
    pub(crate) fn from(from: usize) -> Members {
        Members::Indices(Changed {
            at: Vec::new(),
            from: Some(from),
        })
    }

    pub(crate) fn at(at: Vec<usize>) -> Members {
        Members::Indices(Changed { at, from: None })
    }
}

/// A keyed `Vec` whose keys a write changed, with its items' nodes that were present and where
/// the index placed them before the write.
struct Rekey {
    vec: Rc<Node>,
    items: Vec<(Rc<Node>, Option<usize>)>,
}

/// The keyed `Vec`s, among those a write went through, whose item at the position it went
/// through no longer has the key the index places there. Each index is marked for rebuilding.
/// Call before anything reads the new keys.
fn rekeys(through: &[(Rc<Node>, usize)], store: &dyn Any) -> Vec<Rekey> {
    let mut out: Vec<Rekey> = Vec::new();
    for (vec, at) in through {
        if out.iter().any(|r| Rc::ptr_eq(&r.vec, vec)) {
            continue;
        }
        let changed = match vec.resolve(store) {
            Some(v) => vec
                .key_at(v, *at)
                .is_none_or(|key| key.indexed_at(vec) != Some(*at)),
            None => true,
        };
        if !changed {
            continue;
        }
        let items = vec
            .keyed_children()
            .into_iter()
            .filter(|k| k.present.get())
            .map(|k| {
                let at = k.item_key().and_then(|key| key.indexed_at(vec));
                (k, at)
            })
            .collect();
        vec.index_dirty.set(true);
        out.push(Rekey {
            vec: vec.clone(),
            items,
        });
    }
    out
}

impl Rekey {
    /// An item whose key went keeps a redirect to the node of the key its position now holds;
    /// a key that came becomes present.
    fn apply(self, store: &dyn Any, fire: &mut Fire, gone: &mut Vec<Rc<Node>>) {
        let Some(vec) = self.vec.resolve(store) else {
            return;
        };
        for (item, at) in self.items {
            if item.step(vec).is_some() {
                continue;
            }
            let to = at.and_then(|at| self.vec.key_at(vec, at));
            absent(&item, fire, gone);
            if item.wants_kept()
                && let Some(key) = to
            {
                redirect(&item, &self.vec.child_dyn_key(key, store), store);
            }
        }
        let mut w = Walk {
            target: &self.vec,
            removed: &Removed {
                removal: Removal::None,
                by_key: OnceCell::new(),
            },
            fire,
            gone,
        };
        for item in self.vec.keyed_children() {
            if item.present.get() {
                continue;
            }
            if let Some(v) = item.step(vec) {
                present(&item, w.fire);
                w.descend(&item, v, false);
            }
        }
        w.fire.members(&self.vec);
    }
}

/// Points `old`, and each node under it that wants a kept value, at the node with the same
/// steps under `to`, so a reader of the old key keeps what a reader of the new key keeps.
fn redirect(old: &Rc<Node>, to: &Rc<Node>, store: &dyn Any) {
    *old.kept.borrow_mut() = Kept::Rekeyed(Pin::new(to.clone()));
    for child in old.children() {
        if child.wants_kept() {
            redirect(&child, &to.child_like(&child, store), store);
        }
    }
}

/// Drops the redirects `redirect` set under `node`, whose own redirect went.
fn drop_redirects_under(node: &Rc<Node>) {
    for child in node.children() {
        let kept = std::mem::replace(&mut *child.kept.borrow_mut(), Kept::Nothing);
        if matches!(kept, Kept::Rekeyed(_)) {
            drop(kept);
            drop_redirects_under(&child);
        } else {
            *child.kept.borrow_mut() = kept;
        }
    }
}

fn present(node: &Rc<Node>, fire: &mut Fire) {
    node.present.set(true);
    let kept = std::mem::replace(&mut *node.kept.borrow_mut(), Kept::Nothing);
    if matches!(kept, Kept::Rekeyed(_)) {
        drop_redirects_under(node);
    }
    drop(kept);
    fire.all(node);
}

/// The readers under a write's target to rerun, and the nodes it made absent.
struct Walk<'a> {
    target: &'a Rc<Node>,
    removed: &'a Removed,
    fire: &'a mut Fire,
    gone: &'a mut Vec<Rc<Node>>,
}

impl Walk<'_> {
    /// Reruns the readers under `node`, whose value after the write is `value`, and records the
    /// paths that became absent. With `members`, items of a keyed `Vec` at `node` that stay
    /// present keep their readers (rule 6).
    fn descend(&mut self, node: &Rc<Node>, value: &dyn Any, members: bool) {
        if node.is_indexed() {
            node.index_dirty.set(true);
        }
        for child in node.children() {
            let stays = members && child.present.get() && child.item_key().is_some();
            self.child(child, value, stays);
        }
    }

    fn child(&mut self, child: Rc<Node>, value: &dyn Any, stays: bool) {
        match child.step(value) {
            Some(_) if stays => {}
            Some(v) => {
                present(&child, self.fire);
                self.descend(&child, v, false);
            }
            None if child.present.get() => {
                absent(&child, self.fire, self.gone);
                if child.wants_kept() {
                    *child.kept.borrow_mut() = kept_for(self.target, &child, self.removed);
                }
            }
            None => {}
        }
    }

    /// A membership change of `vec`, the target's value, that changed the values at `changed`:
    /// their readers rerun (rule 7), and the keyed items' as rule 6 says.
    fn membership(&mut self, vec: &dyn Any, changed: &Changed) {
        let target = self.target.clone();
        if target.is_indexed() {
            target.index_dirty.set(true);
        }
        let mut indices = changed
            .from
            .map_or_else(Vec::new, |from| target.index_children_from(from));
        indices.extend(
            changed
                .at
                .iter()
                .filter(|&&i| changed.from.is_none_or(|from| i < from))
                .filter_map(|&i| target.find(StepKey::Index(i))),
        );
        for child in indices {
            self.child(child, vec, false);
        }
        for child in target.keyed_children() {
            let stays = child.present.get();
            self.child(child, vec, stays);
        }
    }

    /// A membership change of `map`, the target's value, that added or removed `keys`: only
    /// their readers rerun (rule 6).
    fn keys(&mut self, map: &dyn Any, keys: &[Rc<dyn DynKey>]) {
        let target = self.target.clone();
        for key in keys {
            if let Some(child) = target.find_dyn_key(&**key) {
                self.child(child, map, false);
            }
        }
    }

    /// One item pushed at `at` of `vec`, the target's value: the index takes its key, the
    /// readers of index `at` rerun (rule 7), and of the keyed items only the pushed key's.
    fn pushed(&mut self, vec: &dyn Any, at: usize) {
        let target = self.target.clone();
        if let Some(child) = target.find(StepKey::Index(at)) {
            self.child(child, vec, false);
        }
        if !target.is_indexed() {
            return;
        }
        target.index_pushed(vec, at);
        let item = target
            .key_at(vec, at)
            .and_then(|key| target.find_dyn_key(&*key));
        if let Some(item) = item
            && !item.present.get()
            && let Some(v) = item.step(vec)
        {
            present(&item, self.fire);
            self.descend(&item, v, false);
        }
    }

    /// `item` popped from `at` of `vec`, the target's value: the index drops its key unless an
    /// earlier item has it, the readers of index `at` rerun (rule 7), and of the keyed items
    /// only the popped key's.
    fn popped(&mut self, vec: &dyn Any, at: usize, item: &dyn Any) {
        let target = self.target.clone();
        if let Some(child) = target.find(StepKey::Index(at)) {
            self.child(child, vec, false);
        }
        if !target.is_indexed() {
            return;
        }
        let Some(key) = target.key_of(item) else {
            return;
        };
        let gone = if target.index_dirty.get() {
            target.refresh_index(vec);
            key.indexed_at(&target).is_none()
        } else {
            key.index_remove_at(&target, at)
        };
        if !gone {
            return;
        }
        if let Some(node) = target.find_dyn_key(&*key)
            && node.present.get()
        {
            self.child(node, vec, false);
        }
    }
}

fn kept_for(target: &Rc<Node>, child: &Rc<Node>, removed: &Removed) -> Kept {
    let item = match &removed.removal {
        Removal::None => None,
        Removal::Update => return Kept::RemovedByUpdate,
        Removal::Set(old) => {
            return Kept::Value {
                base: old.clone(),
                from: Rc::downgrade(target),
            };
        }
        // A path deeper down can have the index or the key of a removed item, and not be it.
        _ if !child.parent().is_some_and(|p| Rc::ptr_eq(&p, target)) => None,
        Removal::Elements(elements) => match (child.key(), child.item_key()) {
            (Some(StepKey::Index(i)), _) => elements.binary_search_by_key(&i, |(at, _)| *at).ok(),
            (_, Some(key)) => removed.place(
                &**key,
                elements,
                |(_, e)| key.hash_of(&**e),
                |(_, e)| key.matches(&**e),
            ),
            _ => None,
        }
        .map(|place| &elements[place].1),
        Removal::Entries(entries) => child
            .item_key()
            .and_then(|key| {
                removed.place(
                    &**key,
                    entries,
                    |(k, _)| Some(k.hash64()),
                    |(k, _)| key.is(k.key_any()),
                )
            })
            .map(|place| &entries[place].1),
    };
    item.map_or(Kept::Nothing, |item| Kept::Value {
        base: item.clone(),
        from: Rc::downgrade(child),
    })
}

/// Marks `node`, absent after a write, and every path under it absent, rerunning the `try_`
/// readers of those that were present. Paths under it read the value `node` keeps, so their
/// own older kept values go, and a `Vec` under it loses its index. Each is recorded in `gone`
/// for release once the write is done.
fn absent(node: &Rc<Node>, fire: &mut Fire, gone: &mut Vec<Rc<Node>>) {
    node.present.set(false);
    node.drop_index();
    fire.try_(node);
    gone.push(node.clone());
    for child in node.children() {
        let kept = std::mem::replace(&mut *child.kept.borrow_mut(), Kept::Nothing);
        if matches!(kept, Kept::Rekeyed(_)) {
            drop_redirects_under(&child);
        }
        drop(kept);
        if child.present.get() {
            absent(&child, fire, gone);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use floem_reactive::{Effect, Scope, SignalGet, SignalTrack, SignalUpdate};

    use crate::{
        Store,
        fields::Keyed,
        node::{Kept, Node},
        source::Source,
    };

    struct Row {
        id: u32,
        v: u32,
    }

    impl Keyed for Row {
        type Key = u32;

        fn key(&self) -> &u32 {
            &self.id
        }
    }

    /// An item holding a keyed `Vec` of its own.
    struct Group {
        id: u32,
        rows: Vec<Row>,
    }

    impl Keyed for Group {
        type Key = u32;

        fn key(&self) -> &u32 {
            &self.id
        }
    }

    /// Under `node` and itself: the nodes, those with reactive state, those keeping a value, and
    /// the key indexes.
    #[derive(Clone, Copy, Debug, PartialEq, Default)]
    struct Census {
        nodes: usize,
        reactive: usize,
        kept: usize,
        indexes: usize,
    }

    fn census(node: &Rc<Node>) -> Census {
        let own = Census {
            nodes: 1,
            reactive: usize::from(node.has_triggers()),
            kept: usize::from(!matches!(*node.kept.borrow(), Kept::Nothing)),
            indexes: usize::from(node.is_indexed()),
        };
        node.children().iter().map(census).fold(own, |a, c| Census {
            nodes: a.nodes + c.nodes,
            reactive: a.reactive + c.reactive,
            kept: a.kept + c.kept,
            indexes: a.indexes + c.indexes,
        })
    }

    #[test]
    fn key_churn_with_readers_made_and_disposed_leaves_the_store_as_it_started() {
        let s = Store::new(vec![Row { id: 0, v: 0 }]);
        let inner = s.src.inner().expect("alive");
        let cycle = |k: u32, remove_first: bool| {
            s.push(Row { id: k, v: k });
            let scope = Scope::new();
            let v = s.by_key(k).subfield(1, |r: &Row| &r.v, |r| &mut r.v);
            let never = s.by_key(u32::MAX - k);
            scope.enter(|| {
                Effect::new(move |_| {
                    v.track();
                    never.try_track();
                })
            });
            if remove_first {
                assert!(s.remove_by_key(&k));
                scope.dispose();
            } else {
                scope.dispose();
                assert!(s.remove_by_key(&k));
            }
        };
        cycle(1, true);
        let start = census(&inner.root);
        for k in 2..10_002 {
            cycle(k, k % 2 == 0);
        }
        assert_eq!(census(&inner.root), start);
    }

    #[test]
    fn a_present_vec_keeps_its_index_after_its_last_reader_goes() {
        let s = Store::new(Group {
            id: 0,
            rows: vec![Row { id: 1, v: 1 }],
        });
        let inner = s.src.inner().expect("alive");
        let v = s
            .subfield(1, |g: &Group| &g.rows, |g| &mut g.rows)
            .by_key(1)
            .subfield(1, |r: &Row| &r.v, |r| &mut r.v);
        let scope = Scope::new();
        scope.enter(|| Effect::new(move |_| v.track()));
        scope.dispose();
        let left = census(&inner.root);
        assert_eq!((left.indexes, left.reactive), (1, 0), "{left:?}");
    }

    #[test]
    fn a_vec_that_goes_while_its_node_is_read_drops_its_index() {
        let s = Store::new(Some(vec![Row { id: 1, v: 1 }]));
        let inner = s.src.inner().expect("alive");
        let rows = s.inner();
        Effect::new(move |_| {
            rows.by_key(1)
                .subfield(1, |r: &Row| &r.v, |r| &mut r.v)
                .try_track();
        });
        assert_eq!(census(&inner.root).indexes, 1);
        s.set(None);
        assert_eq!(census(&inner.root).indexes, 0);
    }

    #[test]
    fn a_write_by_key_through_an_absent_vec_leaves_no_node() {
        let s = Store::new(None::<Vec<Row>>);
        let inner = s.src.inner().expect("alive");
        let start = census(&inner.root);
        let v = s
            .inner()
            .by_key(1)
            .subfield(1, |r: &Row| &r.v, |r| &mut r.v);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| v.set(2)));
        assert_eq!(census(&inner.root), start);
    }

    #[test]
    fn a_write_that_ends_a_redirect_releases_the_nodes_it_pinned() {
        let s = Store::new(vec![Row { id: 1, v: 1 }]);
        let inner = s.src.inner().expect("alive");
        let one = s.by_key(1);
        let v = one.subfield(1, |r: &Row| &r.v, |r| &mut r.v);
        Effect::new(move |_| v.track());
        one.subfield(0, |r: &Row| &r.id, |r| &mut r.id).set(10);
        assert!(
            inner.root.find_key(&10u32).is_some(),
            "the redirect pins key 10"
        );
        s.push(Row { id: 1, v: 2 });
        assert!(inner.root.find_key(&10u32).is_none());
    }

    #[test]
    fn writes_by_key_with_no_reader_leave_the_store_as_it_started() {
        let s = Store::new(vec![Row { id: 0, v: 0 }]);
        let inner = s.src.inner().expect("alive");
        let cycle = |k: u32| {
            s.push(Row { id: k, v: k });
            s.by_key(k)
                .subfield(1, |r: &Row| &r.v, |r| &mut r.v)
                .set(k + 1);
            assert!(s.remove_by_key(&k));
        };
        cycle(1);
        let start = census(&inner.root);
        for k in 2..10_002 {
            cycle(k);
        }
        assert_eq!(census(&inner.root), start);
        assert_eq!(start.reactive, 0, "a write makes no reactive state");
    }

    #[test]
    fn untracked_reads_through_a_nested_keyed_vec_leave_no_index_behind() {
        let s = Store::new(vec![Group {
            id: 0,
            rows: vec![],
        }]);
        let inner = s.src.inner().expect("alive");
        let cycle = |k: u32| {
            s.push(Group {
                id: k,
                rows: vec![Row { id: 1, v: k }],
            });
            let rows = s
                .by_key(k)
                .subfield(1, |g: &Group| &g.rows, |g| &mut g.rows);
            let v = rows
                .by_key(1)
                .subfield(1, |r: &Row| &r.v, |r| &mut r.v)
                .get_untracked();
            assert_eq!(v, k);
            assert!(s.remove_by_key(&k));
        };
        cycle(1);
        let start = census(&inner.root);
        assert_eq!(start.indexes, 1, "the outer Vec's index");
        for k in 2..10_002 {
            cycle(k);
        }
        assert_eq!(census(&inner.root), start);
        assert_eq!(
            start.reactive, 0,
            "an untracked read makes no reactive state"
        );
    }

    /// Inserts and removes a key 10,000 times, its reader disposed before the removal, after it,
    /// or never made (a write, then an untracked read), and checks the census comes back.
    macro_rules! map_key_churn {
        ($map:ty) => {{
            let s = Store::new(<$map>::new());
            let inner = s.src.inner().expect("alive");
            let cycle = |k: u32, mode: u32| {
                s.insert(k, Row { id: k, v: k });
                let v = s.by_key(k).subfield(1, |r: &Row| &r.v, |r| &mut r.v);
                match mode {
                    0 | 1 => {
                        let scope = Scope::new();
                        let never = s.by_key(u32::MAX - k);
                        scope.enter(|| {
                            Effect::new(move |_| {
                                v.track();
                                never.try_track();
                            })
                        });
                        if mode == 0 {
                            assert!(s.remove(&k));
                            scope.dispose();
                        } else {
                            scope.dispose();
                            assert!(s.remove(&k));
                        }
                    }
                    2 => {
                        v.set(k + 1);
                        assert!(s.remove(&k));
                    }
                    _ => {
                        assert_eq!(v.get_untracked(), k);
                        assert!(s.remove(&k));
                    }
                }
            };
            for mode in 0..4 {
                cycle(1, mode);
            }
            let start = census(&inner.root);
            for k in 2..10_002 {
                cycle(k, k % 4);
            }
            assert_eq!(census(&inner.root), start);
        }};
    }

    #[test]
    fn hash_map_key_churn_leaves_the_store_as_it_started() {
        map_key_churn!(std::collections::HashMap<u32, Row>);
    }

    #[test]
    fn btree_map_key_churn_leaves_the_store_as_it_started() {
        map_key_churn!(std::collections::BTreeMap<u32, Row>);
    }

    #[test]
    fn map_keys_cleared_and_retained_away_with_readers_leave_the_store_as_it_started() {
        let s = Store::new(std::collections::HashMap::<u32, Row>::new());
        let inner = s.src.inner().expect("alive");
        let start = census(&inner.root);
        for round in 0..100u32 {
            let scope = Scope::new();
            for k in 0..10 {
                s.insert(k, Row { id: k, v: round });
                let v = s.by_key(k).subfield(1, |r: &Row| &r.v, |r| &mut r.v);
                scope.enter(|| Effect::new(move |_| v.track()));
            }
            match round % 4 {
                0 => {
                    s.clear();
                    scope.dispose();
                }
                1 => {
                    scope.dispose();
                    s.clear();
                }
                2 => {
                    s.retain(|_, _| false);
                    scope.dispose();
                }
                _ => {
                    scope.dispose();
                    s.retain(|_, _| false);
                }
            }
        }
        assert_eq!(census(&inner.root), start);
    }
}
