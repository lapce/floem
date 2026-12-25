//! The paths a store keeps state for: one node per path that a tracked read reached, or that
//! holds a keyed `Vec`'s index, with the nodes above them.

use std::{
    any::{Any, type_name},
    cell::{Cell, RefCell, RefMut},
    collections::{BTreeMap, HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    rc::{Rc, Weak},
};

use floem_reactive::{RcTrigger, Trigger};

use crate::fields::Keyed;

thread_local! {
    /// Nodes a dropped redirect stopped pinning, to check for release at the next safe point.
    static UNPINNED: RefCell<Vec<Weak<Node>>> = const { RefCell::new(Vec::new()) };
}

/// One step from a value to a value inside it, as a node's key among its parent's children.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum StepKey {
    Field(u32),
    Inner,
    /// Keep last: [`Node::has_index_children`] reads only the greatest key.
    Index(usize),
}

/// From the parent's value to this node's value, or `None` where the step is absent.
pub(crate) type StepFn = Rc<dyn for<'a> Fn(&'a dyn Any) -> Option<&'a dyn Any>>;

/// The key of a keyed `Vec`'s item, given the item.
type KeyOfItem = fn(&dyn Any) -> Option<Rc<dyn DynKey>>;

/// The item at a position of a keyed `Vec`.
type ItemAt = for<'a> fn(&'a dyn Any, usize) -> Option<&'a dyn Any>;

/// Rebuilds a keyed `Vec`'s index from its value.
type Rebuild = fn(&Node, &dyn Any);

enum Step {
    Root,
    Fn(StepKey, StepFn),
    Key(Rc<dyn DynKey>),
}

/// A key of a keyed `Vec`'s item, with its type erased.
pub(crate) trait DynKey {
    fn hash64(&self) -> u64;
    /// Whether this is `key`, a `&K` of the key type.
    fn is(&self, key: &dyn Any) -> bool;
    /// Whether `item` has this key.
    fn matches(&self, item: &dyn Any) -> bool;
    /// The hash of `item`'s key, if `item` is of this key's item type.
    fn hash_of(&self, item: &dyn Any) -> Option<u64>;
    /// The item with this key in `vec`, the value of `vec_node`, found by its index.
    fn find<'a>(&self, vec_node: &Node, vec: &'a dyn Any) -> Option<&'a dyn Any>;
    /// The item with this key in `vec`, found by a scan: `vec` may be a kept value.
    fn scan<'a>(&self, vec: &'a dyn Any) -> Option<&'a dyn Any>;
    /// This key's position in `vec_node`'s index as it stands, which may be stale.
    fn indexed_at(&self, vec_node: &Node) -> Option<usize>;
    /// The key, a `&K` of the key type.
    fn key_any(&self) -> &dyn Any;
    /// Adds this key at `at` to `vec_node`'s index, unless it is there: then returns `false`.
    fn index_insert(&self, vec_node: &Node, at: usize) -> bool;
    /// Removes this key from `vec_node`'s index if it is indexed at `at`, returning whether it
    /// was.
    fn index_remove_at(&self, vec_node: &Node, at: usize) -> bool;
    /// The item type's name.
    fn item_type(&self) -> &'static str;
}

pub(crate) fn hash64<K: Hash + ?Sized>(key: &K) -> u64 {
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    h.finish()
}

struct KeyOf<U: Keyed>(U::Key);

/// `vec_node`'s index, for a `Vec<U>`.
fn index_of<U: Keyed>(vec_node: &Node) -> Option<RefMut<'_, HashMap<U::Key, usize>>> {
    RefMut::filter_map(vec_node.index.borrow_mut(), |i| {
        i.as_mut()?.downcast_mut::<HashMap<U::Key, usize>>()
    })
    .ok()
}

impl<U: Keyed> DynKey for KeyOf<U> {
    fn hash64(&self) -> u64 {
        hash64(&self.0)
    }

    fn is(&self, key: &dyn Any) -> bool {
        key.downcast_ref::<U::Key>() == Some(&self.0)
    }

    fn matches(&self, item: &dyn Any) -> bool {
        item.downcast_ref::<U>().is_some_and(|u| u.key() == &self.0)
    }

    fn hash_of(&self, item: &dyn Any) -> Option<u64> {
        item.downcast_ref::<U>().map(|u| hash64(u.key()))
    }

    fn find<'a>(&self, vec_node: &Node, vec: &'a dyn Any) -> Option<&'a dyn Any> {
        let vec = vec.downcast_ref::<Vec<U>>()?;
        let at = vec_node.key_lookup(vec, &self.0)?;
        Some(&vec[at])
    }

    fn scan<'a>(&self, vec: &'a dyn Any) -> Option<&'a dyn Any> {
        let vec = vec.downcast_ref::<Vec<U>>()?;
        vec.iter()
            .find(|u| u.key() == &self.0)
            .map(|u| u as &dyn Any)
    }

    fn indexed_at(&self, vec_node: &Node) -> Option<usize> {
        let index = vec_node.index.borrow();
        index
            .as_ref()?
            .downcast_ref::<HashMap<U::Key, usize>>()?
            .get(&self.0)
            .copied()
    }

    fn key_any(&self) -> &dyn Any {
        &self.0
    }

    fn index_insert(&self, vec_node: &Node, at: usize) -> bool {
        let Some(mut index) = index_of::<U>(vec_node) else {
            return true;
        };
        if index.contains_key(&self.0) {
            return false;
        }
        index.insert(self.0.clone(), at);
        true
    }

    fn index_remove_at(&self, vec_node: &Node, at: usize) -> bool {
        let Some(mut index) = index_of::<U>(vec_node) else {
            return false;
        };
        if index.get(&self.0) == Some(&at) {
            index.remove(&self.0);
            return true;
        }
        false
    }

    fn item_type(&self) -> &'static str {
        type_name::<U>()
    }
}

fn key_of_item<U: Keyed>(item: &dyn Any) -> Option<Rc<dyn DynKey>> {
    let item = item.downcast_ref::<U>()?;
    Some(Rc::new(KeyOf::<U>(item.key().clone())))
}

fn item_at<U: Keyed>(vec: &dyn Any, at: usize) -> Option<&dyn Any> {
    Some(vec.downcast_ref::<Vec<U>>()?.get(at)? as &dyn Any)
}

fn rebuild<U: Keyed>(node: &Node, vec: &dyn Any) {
    if let Some(vec) = vec.downcast_ref::<Vec<U>>() {
        node.rebuild_index(vec);
    }
}

/// What an absent path's plain reads return.
pub(crate) enum Kept {
    Nothing,
    /// The value the write removed: `base` is the value at `from`, this node or one above it.
    Value {
        base: Rc<dyn Any>,
        from: Weak<Node>,
    },
    /// Removed inside an `update` closure, which keeps no value.
    RemovedByUpdate,
    /// A keyed item whose key was written: reads follow the node of its new key.
    Rekeyed(Pin),
}

/// A redirect's hold on the node it points at, which is not released while held.
pub(crate) struct Pin(Rc<Node>);

impl Pin {
    pub(crate) fn new(to: Rc<Node>) -> Pin {
        to.pins.set(to.pins.get() + 1);
        Pin(to)
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        self.0.pins.set(self.0.pins.get() - 1);
        if self.0.pins.get() == 0 {
            let _ = UNPINNED.try_with(|u| u.borrow_mut().push(Rc::downgrade(&self.0)));
        }
    }
}

/// Releases the nodes dropped redirects stopped pinning, if nothing else holds them. Call
/// where no node's children are borrowed.
pub(crate) fn release_unpinned() {
    while let Some(next) = UNPINNED.with(|u| u.borrow_mut().pop()) {
        if let Some(node) = next.upgrade() {
            node.try_release();
        }
    }
}

/// A path's reactive state: what its plain, `try_` and membership readers track.
pub(crate) struct Triggers {
    pub(crate) plain: RcTrigger,
    pub(crate) try_: RcTrigger,
    pub(crate) members: RcTrigger,
}

#[doc(hidden)]
pub struct Node {
    parent: Option<Weak<Node>>,
    step: Step,
    /// Made by the first tracked read, dropped when nothing tracks it.
    triggers: RefCell<Option<Rc<Triggers>>>,
    pub(crate) present: Cell<bool>,
    pub(crate) kept: RefCell<Kept>,
    children: RefCell<BTreeMap<StepKey, Rc<Node>>>,
    /// Keyed items, by the hash of their key.
    keyed: RefCell<HashMap<u64, Vec<Rc<Node>>>>,
    /// For a keyed `Vec`: each key's first position, a `HashMap<K, usize>`. Part of the `Vec`'s
    /// value, kept while the `Vec` is present.
    index: RefCell<Option<Box<dyn Any>>>,
    /// Set by a write that may have changed the keys; the next lookup rebuilds the index.
    pub(crate) index_dirty: Cell<bool>,
    key_of: Cell<Option<KeyOfItem>>,
    item_at: Cell<Option<ItemAt>>,
    rebuild: Cell<Option<Rebuild>>,
    /// Whether duplicate keys were logged since the index last had none.
    duplicates_logged: Cell<bool>,
    /// How many redirects point at this node.
    pins: Cell<u32>,
}

impl Node {
    fn new(parent: Option<&Rc<Node>>, step: Step) -> Node {
        Node {
            parent: parent.map(Rc::downgrade),
            step,
            triggers: RefCell::new(None),
            present: Cell::new(parent.is_none()),
            kept: RefCell::new(Kept::Nothing),
            children: RefCell::default(),
            keyed: RefCell::default(),
            index: RefCell::new(None),
            index_dirty: Cell::new(false),
            key_of: Cell::new(None),
            item_at: Cell::new(None),
            rebuild: Cell::new(None),
            duplicates_logged: Cell::new(false),
            pins: Cell::new(0),
        }
    }

    pub(crate) fn root() -> Rc<Node> {
        Rc::new(Node::new(None, Step::Root))
    }

    /// The existing child at `key`.
    pub(crate) fn find(&self, key: StepKey) -> Option<Rc<Node>> {
        self.children.borrow().get(&key).cloned()
    }

    /// The existing keyed item with the key `key`.
    pub(crate) fn find_key<K: Hash + 'static>(&self, key: &K) -> Option<Rc<Node>> {
        self.find_hashed(hash64(key), key)
    }

    fn find_hashed(&self, hash: u64, key: &dyn Any) -> Option<Rc<Node>> {
        self.keyed
            .borrow()
            .get(&hash)?
            .iter()
            .find(|c| matches!(&c.step, Step::Key(k) if k.is(key)))
            .cloned()
    }

    /// The existing keyed item with the key `key`.
    pub(crate) fn find_dyn_key(&self, key: &dyn DynKey) -> Option<Rc<Node>> {
        self.find_hashed(key.hash64(), key.key_any())
    }

    /// The child at `key`, made with `step` if it does not exist, its presence read from `root`.
    pub(crate) fn child(
        self: &Rc<Self>,
        key: StepKey,
        step: impl FnOnce() -> StepFn,
        root: &dyn Any,
    ) -> Rc<Node> {
        if let Some(child) = self.find(key) {
            return child;
        }
        let child = self.made(Step::Fn(key, step()), root);
        self.children.borrow_mut().insert(key, child.clone());
        child
    }

    /// The keyed item with the key `key`, made if it does not exist.
    pub(crate) fn child_key<U: Keyed>(self: &Rc<Self>, key: &U::Key, root: &dyn Any) -> Rc<Node> {
        self.child_dyn_key(Rc::new(KeyOf::<U>(key.clone())), root)
    }

    /// The keyed item with the key `key`, made if it does not exist.
    pub(crate) fn child_dyn_key(self: &Rc<Self>, key: Rc<dyn DynKey>, root: &dyn Any) -> Rc<Node> {
        if let Some(child) = self.find_dyn_key(&*key) {
            return child;
        }
        let hash = key.hash64();
        let child = self.made(Step::Key(key), root);
        self.keyed
            .borrow_mut()
            .entry(hash)
            .or_default()
            .push(child.clone());
        child
    }

    /// The child with `other`'s step, made if it does not exist.
    pub(crate) fn child_like(self: &Rc<Self>, other: &Node, root: &dyn Any) -> Rc<Node> {
        match &other.step {
            Step::Fn(key, step) => self.child(*key, || step.clone(), root),
            Step::Key(key) => self.child_dyn_key(key.clone(), root),
            Step::Root => unreachable!("the root is no node's child"),
        }
    }

    fn made(self: &Rc<Self>, step: Step, root: &dyn Any) -> Rc<Node> {
        let child = Rc::new(Node::new(Some(self), step));
        let present = child.resolve(root).is_some();
        child.present.set(present);
        child
    }

    /// The reactive state, if a tracked read made it and something still tracks it.
    pub(crate) fn triggers(&self) -> Option<Rc<Triggers>> {
        self.triggers.borrow().clone()
    }

    pub(crate) fn has_triggers(&self) -> bool {
        self.triggers.borrow().is_some()
    }

    /// The reactive state, made with callbacks that release it once nothing tracks it.
    fn tracked(self: &Rc<Self>) -> Rc<Triggers> {
        if let Some(t) = self.triggers() {
            return t;
        }
        let t = Rc::new(Triggers {
            plain: RcTrigger::new(),
            try_: RcTrigger::new(),
            members: RcTrigger::new(),
        });
        for trigger in [&t.plain, &t.try_, &t.members] {
            let node = Rc::downgrade(self);
            trigger.on_unobserved(move || {
                if let Some(node) = node.upgrade() {
                    node.unobserved();
                }
            });
        }
        *self.triggers.borrow_mut() = Some(t.clone());
        t
    }

    /// Drops the reactive state if nothing tracks any of it, then releases what that leaves.
    fn unobserved(self: &Rc<Self>) {
        let Some(t) = self.triggers() else {
            return;
        };
        if t.plain.is_tracked() || t.try_.is_tracked() || t.members.is_tracked() {
            return;
        }
        drop(t);
        let dropped = self.triggers.borrow_mut().take();
        drop(dropped);
        self.try_release();
        release_unpinned();
    }

    /// Whether an absent value should be kept here: something reads this path or one under
    /// it, or a redirect points at it.
    pub(crate) fn wants_kept(&self) -> bool {
        self.has_triggers() || self.has_children() || self.pins.get() > 0
    }

    /// Removes this node, with what it kept, if nothing needs it: no reactive state, no
    /// children, no redirect pointing at it, and no index for a present `Vec`. Then the same
    /// for its parent.
    pub(crate) fn try_release(self: &Rc<Self>) {
        let mut node = self.clone();
        loop {
            if node.has_triggers()
                || node.has_children()
                || node.pins.get() > 0
                || (node.present.get() && node.is_indexed())
            {
                return;
            }
            let Some(parent) = node.parent() else {
                return;
            };
            let removed = parent.remove_child(&node);
            let kept = std::mem::replace(&mut *node.kept.borrow_mut(), Kept::Nothing);
            drop(kept);
            drop(removed);
            node = parent;
        }
    }

    /// Takes `child` out of this node's children, returning it.
    fn remove_child(&self, child: &Rc<Node>) -> Option<Rc<Node>> {
        match &child.step {
            Step::Key(key) => {
                let mut keyed = self.keyed.borrow_mut();
                let hash = key.hash64();
                let bucket = keyed.get_mut(&hash)?;
                let at = bucket.iter().position(|c| Rc::ptr_eq(c, child))?;
                let removed = bucket.swap_remove(at);
                if bucket.is_empty() {
                    keyed.remove(&hash);
                }
                Some(removed)
            }
            Step::Fn(key, _) => {
                let mut children = self.children.borrow_mut();
                if children.get(key).is_some_and(|c| Rc::ptr_eq(c, child)) {
                    children.remove(key)
                } else {
                    None
                }
            }
            Step::Root => None,
        }
    }

    pub(crate) fn parent(&self) -> Option<Rc<Node>> {
        self.parent.as_ref().and_then(Weak::upgrade)
    }

    pub(crate) fn key(&self) -> Option<StepKey> {
        match self.step {
            Step::Fn(key, _) => Some(key),
            _ => None,
        }
    }

    pub(crate) fn children(&self) -> Vec<Rc<Node>> {
        let mut children = self.step_children();
        children.extend(self.keyed_children());
        children
    }

    /// The children reached by a field, `inner` or index step.
    pub(crate) fn step_children(&self) -> Vec<Rc<Node>> {
        self.children.borrow().values().cloned().collect()
    }

    /// The children at index `from` and after.
    pub(crate) fn index_children_from(&self, from: usize) -> Vec<Rc<Node>> {
        self.children
            .borrow()
            .range(StepKey::Index(from)..)
            .map(|(_, child)| child.clone())
            .collect()
    }

    pub(crate) fn keyed_children(&self) -> Vec<Rc<Node>> {
        self.keyed.borrow().values().flatten().cloned().collect()
    }

    pub(crate) fn has_children(&self) -> bool {
        !self.children.borrow().is_empty() || !self.keyed.borrow().is_empty()
    }

    /// The key of this keyed item.
    pub(crate) fn item_key(&self) -> Option<&Rc<dyn DynKey>> {
        match &self.step {
            Step::Key(key) => Some(key),
            _ => None,
        }
    }

    /// Whether this node has a child by index.
    pub(crate) fn has_index_children(&self) -> bool {
        matches!(
            self.children.borrow().last_key_value(),
            Some((StepKey::Index(_), _))
        )
    }

    /// Whether this node has a child by key.
    pub(crate) fn has_keyed_children(&self) -> bool {
        !self.keyed.borrow().is_empty()
    }

    /// The position of `key` in this keyed `Vec`'s index, or `None` when the key is not there
    /// or the index is missing or marked for rebuilding.
    pub(crate) fn fresh_index_of<U: Keyed>(&self, key: &U::Key) -> Option<usize> {
        if self.index_dirty.get() {
            return None;
        }
        self.index
            .borrow()
            .as_ref()?
            .downcast_ref::<HashMap<U::Key, usize>>()?
            .get(key)
            .copied()
    }

    /// Whether this node is a keyed `Vec` with an index.
    pub(crate) fn is_indexed(&self) -> bool {
        self.index.borrow().is_some()
    }

    /// Drops the index, for a `Vec` that is gone.
    pub(crate) fn drop_index(&self) {
        let index = self.index.borrow_mut().take();
        drop(index);
        self.index_dirty.set(false);
    }

    /// The key of `item`, an item of this keyed `Vec`.
    pub(crate) fn key_of(&self, item: &dyn Any) -> Option<Rc<dyn DynKey>> {
        self.key_of.get()?(item)
    }

    /// The key of the item at `at` of `vec`, this keyed `Vec`'s value.
    pub(crate) fn key_at(&self, vec: &dyn Any, at: usize) -> Option<Rc<dyn DynKey>> {
        let item = self.item_at.get()?(vec, at)?;
        self.key_of(item)
    }

    /// The first position of `key` in `vec`, the value of this node.
    pub(crate) fn key_lookup<U: Keyed>(&self, vec: &[U], key: &U::Key) -> Option<usize> {
        if self.index_dirty.get() || self.index.borrow().is_none() {
            self.rebuild_index(vec);
        }
        self.index
            .borrow()
            .as_ref()?
            .downcast_ref::<HashMap<U::Key, usize>>()?
            .get(key)
            .copied()
    }

    fn rebuild_index<U: Keyed>(&self, vec: &[U]) {
        let mut index = HashMap::with_capacity(vec.len());
        let mut duplicates = false;
        for (at, item) in vec.iter().enumerate() {
            if index.contains_key(item.key()) {
                duplicates = true;
            } else {
                index.insert(item.key().clone(), at);
            }
        }
        if duplicates {
            self.log_duplicates(type_name::<U>());
        } else {
            self.duplicates_logged.set(false);
        }
        *self.index.borrow_mut() = Some(Box::new(index));
        self.index_dirty.set(false);
        self.key_of.set(Some(key_of_item::<U>));
        self.item_at.set(Some(item_at::<U>));
        self.rebuild.set(Some(rebuild::<U>));
    }

    fn log_duplicates(&self, item_type: &str) {
        if !self.duplicates_logged.replace(true) && cfg!(debug_assertions) {
            tracing::error!(
                "two items of `{item_type}` in one `Vec` have the same key; access by that key \
                 finds the first"
            );
        }
    }

    /// Brings a marked index up to date with `vec`, this keyed `Vec`'s value.
    pub(crate) fn refresh_index(&self, vec: &dyn Any) {
        if self.index_dirty.get()
            && let Some(rebuild) = self.rebuild.get()
        {
            rebuild(self, vec);
        }
    }

    /// Adds the key of the item pushed at `at` of `vec` to the index. With the key already
    /// there, the index keeps the first and the duplicate is logged.
    pub(crate) fn index_pushed(&self, vec: &dyn Any, at: usize) {
        self.refresh_index(vec);
        let Some(key) = self.key_at(vec, at) else {
            return;
        };
        if !key.index_insert(self, at) {
            self.log_duplicates(key.item_type());
        }
    }

    /// This node's step applied to its parent's live value.
    pub(crate) fn step<'a>(&self, parent: &'a dyn Any) -> Option<&'a dyn Any> {
        match &self.step {
            Step::Root => Some(parent),
            Step::Fn(_, step) => step(parent),
            Step::Key(key) => key.find(&*self.parent()?, parent),
        }
    }

    /// This node's step applied to a kept value, which no index describes.
    pub(crate) fn step_kept<'a>(&self, parent: &'a dyn Any) -> Option<&'a dyn Any> {
        match &self.step {
            Step::Key(key) => key.scan(parent),
            _ => self.step(parent),
        }
    }

    /// This node's value in the store's root value.
    pub(crate) fn resolve<'a>(&self, root: &'a dyn Any) -> Option<&'a dyn Any> {
        match self.parent() {
            Some(parent) => parent.resolve(root).and_then(|v| self.step(v)),
            None => Some(root),
        }
    }

    /// The value a plain read of this absent path returns, through the `extra` steps below
    /// it: the kept value of the nearest node at or above it that kept one, followed down.
    pub(crate) fn kept_value(self: &Rc<Self>, extra: Vec<StepFn>) -> KeptLookup {
        let mut node = self.clone();
        loop {
            match &*node.kept.borrow() {
                Kept::Value { base, from } => {
                    return match from.upgrade().and_then(|from| self.below(&from)) {
                        Some(below) => KeptLookup::Value {
                            base: base.clone(),
                            below,
                            extra,
                        },
                        None => KeptLookup::Nothing,
                    };
                }
                Kept::Rekeyed(Pin(to)) => {
                    return match self.below(&node) {
                        Some(below) => KeptLookup::Rekeyed {
                            to: to.clone(),
                            below,
                            extra,
                        },
                        None => KeptLookup::Nothing,
                    };
                }
                Kept::RemovedByUpdate => return KeptLookup::RemovedByUpdate,
                Kept::Nothing => {}
            }
            match node.parent() {
                Some(parent) if !parent.present.get() => node = parent,
                _ => return KeptLookup::Nothing,
            }
        }
    }

    /// The nodes under `from` down to this one, in order.
    fn below(self: &Rc<Self>, from: &Rc<Node>) -> Option<Vec<Rc<Node>>> {
        let mut below = Vec::new();
        let mut cur = self.clone();
        while !Rc::ptr_eq(&cur, from) {
            below.push(cur.clone());
            cur = cur.parent()?;
        }
        below.reverse();
        Some(below)
    }

    /// Subscribes the running effect to plain reads of this path.
    pub(crate) fn track_plain(self: &Rc<Self>) {
        self.tracked().plain.track();
    }

    pub(crate) fn track_try(self: &Rc<Self>) {
        self.tracked().try_.track();
    }

    pub(crate) fn track_members(self: &Rc<Self>) {
        self.tracked().members.track();
    }
}

pub(crate) enum KeptLookup {
    Nothing,
    RemovedByUpdate,
    /// `base`, then each node's step in `below`, then each of `extra`.
    Value {
        base: Rc<dyn Any>,
        below: Vec<Rc<Node>>,
        extra: Vec<StepFn>,
    },
    /// The value of `to`, live or kept, then each node's step in `below`, then each of
    /// `extra`.
    Rekeyed {
        to: Rc<Node>,
        below: Vec<Rc<Node>>,
        extra: Vec<StepFn>,
    },
}

impl KeptLookup {
    /// Runs `f` on the kept value, if the steps reach one. `store` is the store's value, where
    /// a redirect's node is found.
    pub(crate) fn with<R>(&self, store: &dyn Any, f: impl FnOnce(Option<&dyn Any>) -> R) -> R {
        let mut f = Some(f);
        let mut out = None;
        self.with_dyn(store, &mut |v| out = f.take().map(|f| f(v)));
        out.expect("with_dyn calls its callback once")
    }

    fn with_dyn(&self, store: &dyn Any, f: &mut dyn FnMut(Option<&dyn Any>)) {
        fn walk<'a>(
            start: Option<&'a dyn Any>,
            below: &[Rc<Node>],
            extra: &[StepFn],
        ) -> Option<&'a dyn Any> {
            let mut value = start;
            for node in below {
                value = value.and_then(|v| node.step_kept(v));
            }
            for step in extra {
                value = value.and_then(|v| step(v));
            }
            value
        }
        match self {
            KeptLookup::Value { base, below, extra } => f(walk(Some(&**base), below, extra)),
            KeptLookup::Rekeyed { to, below, extra } => {
                if to.present.get() {
                    f(walk(to.resolve(store), below, extra))
                } else {
                    to.kept_value(Vec::new())
                        .with_dyn(store, &mut |v| f(walk(v, below, extra)))
                }
            }
            _ => f(None),
        }
    }
}

/// The triggers one write fires, each once.
#[derive(Default)]
pub(crate) struct Fire(Vec<Trigger>);

impl Fire {
    fn push(&mut self, trigger: &RcTrigger) {
        self.0.push(trigger.trigger());
    }

    /// The node's plain and `try_` readers, where it has any.
    pub(crate) fn value(&mut self, node: &Node) {
        if let Some(t) = node.triggers() {
            self.push(&t.plain);
            self.push(&t.try_);
        }
    }

    /// The node's `try_` readers, where it has any.
    pub(crate) fn try_(&mut self, node: &Node) {
        if let Some(t) = node.triggers() {
            self.push(&t.try_);
        }
    }

    /// The node's membership readers, where it has any.
    pub(crate) fn members(&mut self, node: &Node) {
        if let Some(t) = node.triggers() {
            self.push(&t.members);
        }
    }

    pub(crate) fn all(&mut self, node: &Node) {
        if let Some(t) = node.triggers() {
            self.push(&t.plain);
            self.push(&t.try_);
            self.push(&t.members);
        }
    }

    pub(crate) fn notify(self) {
        floem_reactive::Effect::batch(|| {
            for trigger in self.0 {
                trigger.notify();
            }
        });
    }
}
