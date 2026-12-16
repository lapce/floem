//! A store's data, its reactive state and the access rules around them.

use std::{
    any::Any,
    cell::{Cell, RefCell},
    panic::Location,
    rc::Rc,
};

use floem_reactive::{RcRwSignal, ReactiveId, SignalTrack};

use crate::node::{Fire, Kept, Node, StepKey};

type Site = &'static Location<'static>;

/// What a write removed, for the paths it makes absent to keep.
pub(crate) enum Removal {
    /// Nothing was removed, or nothing under the written path has been read.
    None,
    /// The value `set` replaced.
    Set(Rc<dyn Any>),
    /// Elements a collection operation removed, each with the index that keeps it.
    Elements(Vec<(usize, Rc<dyn Any>)>),
    /// The write ran an `update` closure, which keeps nothing.
    Update,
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

    /// Reruns the readers a write at `target` affects. `above` is the deepest node made for a
    /// path above the target when the target itself has no node. With `members`, the write
    /// added, removed or reordered the target's items.
    pub(crate) fn written(
        &self,
        target: Result<Rc<Node>, Rc<Node>>,
        removal: Removal,
        members: bool,
    ) {
        let mut fire = Fire::default();
        let value = self.value.borrow();
        let store = &**value;
        let (above, exact) = match target {
            Ok(node) => (node.parent(), Some(node)),
            Err(above) => (Some(above), None),
        };
        let rekeys = exact.as_ref().map(|t| rekeys(t, store)).unwrap_or_default();
        let mut up = above;
        while let Some(node) = up {
            fire.push(&node.plain);
            fire.push(&node.try_);
            up = node.parent();
        }
        if let Some(target) = exact {
            fire.all(&target);
            if let Some(v) = target.resolve(store) {
                descend(&target, &target, v, &removal, members, &mut fire);
            }
        }
        for rekey in rekeys {
            rekey.apply(store, &mut fire);
        }
        drop(value);
        fire.notify();
    }

    /// Releases what nothing reads.
    pub(crate) fn release(&self) {
        self.root.release();
    }
}

/// A keyed `Vec` whose keys a write changed, with its items' nodes that were present and where
/// the index placed them before the write.
struct Rekey {
    vec: Rc<Node>,
    items: Vec<(Rc<Node>, Option<usize>)>,
}

/// The keyed `Vec`s above `target`, outermost first, whose keys a write at `target` changed,
/// each with its index marked for rebuilding. Call before anything reads the new keys.
fn rekeys(target: &Rc<Node>, store: &dyn Any) -> Vec<Rekey> {
    let mut chain = Vec::new();
    let mut cur = target.clone();
    while let Some(parent) = cur.parent() {
        if parent.is_indexed() {
            chain.push((parent.clone(), cur.clone()));
        }
        cur = parent;
    }
    let mut out = Vec::new();
    for (vec, item) in chain.into_iter().rev() {
        let at = match (item.key(), item.item_key()) {
            (Some(StepKey::Index(i)), _) => Some(i),
            (_, Some(key)) => key.indexed_at(&vec),
            _ => None,
        };
        let changed = match (at, vec.resolve(store)) {
            (Some(at), Some(v)) => vec
                .key_at(v, at)
                .is_none_or(|key| key.indexed_at(&vec) != Some(at)),
            _ => true,
        };
        if !changed {
            continue;
        }
        let items = vec
            .keyed_children()
            .into_iter()
            .filter(|k| k.present.get())
            .map(|k| {
                let at = k.item_key().and_then(|key| key.indexed_at(&vec));
                (k, at)
            })
            .collect();
        vec.index_dirty.set(true);
        out.push(Rekey { vec, items });
    }
    out
}

impl Rekey {
    /// An item whose key went keeps a redirect to the key its position now holds; a key that
    /// came becomes present.
    fn apply(self, store: &dyn Any, fire: &mut Fire) {
        let Some(vec) = self.vec.resolve(store) else {
            return;
        };
        for (item, at) in self.items {
            if item.step(vec).is_some() {
                continue;
            }
            let to = at.and_then(|at| self.vec.key_at(vec, at));
            absent(&item, fire);
            *item.kept.borrow_mut() = match to {
                Some(key) => Kept::Rekeyed {
                    vec: Rc::downgrade(&self.vec),
                    key,
                },
                None => Kept::Nothing,
            };
        }
        for item in self.vec.keyed_children() {
            if item.present.get() {
                continue;
            }
            if let Some(v) = item.step(vec) {
                present(&item, fire);
                descend(&item, &item, v, &Removal::None, false, fire);
            }
        }
        fire.push(&self.vec.members);
    }
}

fn present(node: &Rc<Node>, fire: &mut Fire) {
    node.present.set(true);
    *node.kept.borrow_mut() = Kept::Nothing;
    fire.all(node);
}

/// Reruns the readers under `node`, whose value after the write is `value`, and records the
/// paths that became absent. `target` is the node the write was made at. With `members`, items
/// of a keyed `Vec` at `node` that stay present keep their readers (rule 6).
fn descend(
    target: &Rc<Node>,
    node: &Rc<Node>,
    value: &dyn Any,
    removal: &Removal,
    members: bool,
    fire: &mut Fire,
) {
    if node.is_indexed() {
        node.index_dirty.set(true);
    }
    for child in node.children() {
        let stays = members && child.present.get() && child.item_key().is_some();
        match child.step(value) {
            Some(_) if stays => {}
            Some(v) => {
                present(&child, fire);
                descend(target, &child, v, removal, false, fire);
            }
            None if child.present.get() => {
                *child.kept.borrow_mut() = kept_for(target, &child, removal);
                absent(&child, fire);
            }
            None => {}
        }
    }
}

fn kept_for(target: &Rc<Node>, child: &Rc<Node>, removal: &Removal) -> Kept {
    match removal {
        Removal::None => Kept::Nothing,
        Removal::Update => Kept::RemovedByUpdate,
        Removal::Set(old) => Kept::Value {
            base: old.clone(),
            from: Rc::downgrade(target),
        },
        Removal::Elements(elements) => {
            let element = match (child.key(), child.item_key()) {
                (Some(StepKey::Index(i)), _) => {
                    elements.iter().find(|(at, _)| *at == i).map(|(_, e)| e)
                }
                (_, Some(key)) => elements
                    .iter()
                    .find(|(_, e)| key.matches(&**e))
                    .map(|(_, e)| e),
                _ => None,
            };
            element.map_or(Kept::Nothing, |e| Kept::Value {
                base: e.clone(),
                from: Rc::downgrade(child),
            })
        }
    }
}

/// Marks `node`, absent after a write, and every path under it absent, rerunning the `try_`
/// readers of those that were present. Paths under it read the value `node` kept, so their own
/// older kept values go. A path under an absent one keeps nothing, so the walk stops there.
fn absent(node: &Rc<Node>, fire: &mut Fire) {
    node.present.set(false);
    node.enqueue();
    fire.push(&node.try_);
    for child in node.children() {
        *child.kept.borrow_mut() = Kept::Nothing;
        if child.present.get() {
            absent(&child, fire);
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
        assert_eq!(start.reactive, 0, "an untracked read makes no reactive state");
    }
}
