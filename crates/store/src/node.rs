//! The reactive state of the paths that have been read: one node per path, made on first read.

use std::{
    any::{Any, type_name},
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    rc::{Rc, Weak},
};

use floem_reactive::{RcTrigger, Trigger};

use crate::fields::Keyed;

/// One step from a value to a value inside it, as a node's key among its parent's children.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum StepKey {
    Field(u32),
    Inner,
    Index(usize),
}

/// From the parent's value to this node's value, or `None` where the step is absent.
pub(crate) type StepFn = Box<dyn for<'a> Fn(&'a dyn Any) -> Option<&'a dyn Any>>;

/// The key of the item at a position of a keyed `Vec`.
type KeyAt = fn(&dyn Any, usize) -> Option<Rc<dyn DynKey>>;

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
    /// The item with this key in `vec`, the value of `vec_node`, found by its index.
    fn find<'a>(&self, vec_node: &Node, vec: &'a dyn Any) -> Option<&'a dyn Any>;
    /// The item with this key in `vec`, found by a scan: `vec` may be a kept value.
    fn scan<'a>(&self, vec: &'a dyn Any) -> Option<&'a dyn Any>;
    /// This key's position in `vec_node`'s index as it stands, which may be stale.
    fn indexed_at(&self, vec_node: &Node) -> Option<usize>;
}

fn hash64<K: Hash + ?Sized>(key: &K) -> u64 {
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    h.finish()
}

struct KeyOf<U: Keyed>(U::Key);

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
}

fn key_at<U: Keyed>(vec: &dyn Any, at: usize) -> Option<Rc<dyn DynKey>> {
    let item = vec.downcast_ref::<Vec<U>>()?.get(at)?;
    Some(Rc::new(KeyOf::<U>(item.key().clone())))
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
    /// A keyed item whose key was written: reads find the item under its new key.
    Rekeyed {
        vec: Weak<Node>,
        key: Rc<dyn DynKey>,
    },
}

/// The absent nodes a write outside any run may release, shared by a store's nodes.
type Queue = Rc<RefCell<Vec<Weak<Node>>>>;

#[doc(hidden)]
pub struct Node {
    parent: Option<Weak<Node>>,
    step: Step,
    /// Plain readers: `get`, `with`, `track`.
    pub(crate) plain: RcTrigger,
    /// `try_` readers: they also depend on the path's presence.
    pub(crate) try_: RcTrigger,
    /// Membership readers: which items exist and in what order, or the `Option`'s variant.
    pub(crate) members: RcTrigger,
    pub(crate) present: Cell<bool>,
    pub(crate) kept: RefCell<Kept>,
    children: RefCell<BTreeMap<StepKey, Rc<Node>>>,
    /// Keyed items, by the hash of their key.
    keyed: RefCell<HashMap<u64, Vec<Rc<Node>>>>,
    /// For a keyed `Vec`: each key's first position, a `HashMap<K, usize>`.
    index: RefCell<Option<Box<dyn Any>>>,
    /// Set by a write that may have changed the keys; the next lookup rebuilds the index.
    pub(crate) index_dirty: Cell<bool>,
    key_at: Cell<Option<KeyAt>>,
    /// Whether duplicate keys were logged since the index last had none.
    duplicates_logged: Cell<bool>,
    queue: Queue,
    queued: Cell<bool>,
}

impl Node {
    fn new(parent: Option<&Rc<Node>>, step: Step, queue: Queue) -> Node {
        Node {
            parent: parent.map(Rc::downgrade),
            step,
            plain: RcTrigger::new(),
            try_: RcTrigger::new(),
            members: RcTrigger::new(),
            present: Cell::new(parent.is_none()),
            kept: RefCell::new(Kept::Nothing),
            children: RefCell::default(),
            keyed: RefCell::default(),
            index: RefCell::new(None),
            index_dirty: Cell::new(false),
            key_at: Cell::new(None),
            duplicates_logged: Cell::new(false),
            queue,
            queued: Cell::new(false),
        }
    }

    pub(crate) fn root() -> Rc<Node> {
        Rc::new(Node::new(None, Step::Root, Queue::default()))
    }

    /// The existing child at `key`.
    pub(crate) fn find(&self, key: StepKey) -> Option<Rc<Node>> {
        self.children.borrow().get(&key).cloned()
    }

    /// The existing keyed item with the key `key`.
    pub(crate) fn find_key<K: Hash + 'static>(&self, key: &K) -> Option<Rc<Node>> {
        self.keyed
            .borrow()
            .get(&hash64(key))?
            .iter()
            .find(|c| matches!(&c.step, Step::Key(k) if k.is(key)))
            .cloned()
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
        if let Some(child) = self.find_key(key) {
            return child;
        }
        let child = self.made(Step::Key(Rc::new(KeyOf::<U>(key.clone()))), root);
        self.keyed
            .borrow_mut()
            .entry(hash64(key))
            .or_default()
            .push(child.clone());
        child
    }

    fn made(self: &Rc<Self>, step: Step, root: &dyn Any) -> Rc<Node> {
        let child = Rc::new(Node::new(Some(self), step, self.queue.clone()));
        let present = child.resolve(root).is_some();
        child.present.set(present);
        if !present {
            child.enqueue();
        }
        child
    }

    /// Queues this absent node to be released once nothing reads it.
    pub(crate) fn enqueue(self: &Rc<Self>) {
        if !self.queued.replace(true) {
            self.queue.borrow_mut().push(Rc::downgrade(self));
        }
    }

    /// Releases the queued nodes that are absent, unread and have no children, with what they
    /// kept. Call only outside any run: a running effect has dropped its subscriptions until
    /// it reads again.
    pub(crate) fn release(&self) {
        let mut work = std::mem::take(&mut *self.queue.borrow_mut());
        let mut held = Vec::new();
        while let Some(weak) = work.pop() {
            let Some(node) = weak.upgrade() else {
                continue;
            };
            if !node.queued.get() {
                continue;
            }
            if node.present.get() {
                node.queued.set(false);
                continue;
            }
            if node.is_read() || node.has_children() {
                held.push(weak);
                continue;
            }
            node.queued.set(false);
            if let Some(parent) = node.parent() {
                parent.remove_child(&node);
                if !parent.present.get() && parent.queued.get() {
                    work.push(Rc::downgrade(&parent));
                }
            }
        }
        held.retain(|w| w.upgrade().is_some_and(|n| n.queued.get()));
        held.sort_by_key(Weak::as_ptr);
        held.dedup_by(|a, b| Weak::ptr_eq(a, b));
        self.queue.borrow_mut().extend(held);
    }

    fn is_read(&self) -> bool {
        self.plain.is_tracked() || self.try_.is_tracked() || self.members.is_tracked()
    }

    fn remove_child(&self, child: &Rc<Node>) {
        match &child.step {
            Step::Key(key) => {
                let mut keyed = self.keyed.borrow_mut();
                let hash = key.hash64();
                if let Some(bucket) = keyed.get_mut(&hash) {
                    bucket.retain(|c| !Rc::ptr_eq(c, child));
                    if bucket.is_empty() {
                        keyed.remove(&hash);
                    }
                }
            }
            Step::Fn(key, _) => {
                let mut children = self.children.borrow_mut();
                if children.get(key).is_some_and(|c| Rc::ptr_eq(c, child)) {
                    children.remove(key);
                }
            }
            Step::Root => {}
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
        let mut children: Vec<Rc<Node>> = self.children.borrow().values().cloned().collect();
        children.extend(self.keyed_children());
        children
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

    /// Whether this node is a keyed `Vec` with an index.
    pub(crate) fn is_indexed(&self) -> bool {
        self.index.borrow().is_some()
    }

    /// The key of the item at `at` of `vec`, this keyed `Vec`'s value.
    pub(crate) fn key_at(&self, vec: &dyn Any, at: usize) -> Option<Rc<dyn DynKey>> {
        self.key_at.get()?(vec, at)
    }

    /// The first position of `key` in `vec`, the value of this node.
    pub(crate) fn key_lookup<U: Keyed>(&self, vec: &[U], key: &U::Key) -> Option<usize> {
        if self.index_dirty.get() || self.index.borrow().is_none() {
            self.rebuild_index(vec);
        }
        let at = self.indexed::<U>(key)?;
        if vec.get(at).is_some_and(|u| u.key() == key) {
            return Some(at);
        }
        self.rebuild_index(vec);
        self.indexed::<U>(key)
    }

    fn indexed<U: Keyed>(&self, key: &U::Key) -> Option<usize> {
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
        if duplicates && !self.duplicates_logged.replace(true) && cfg!(debug_assertions) {
            tracing::error!(
                "two items of `{}` in one `Vec` have the same key; access by that key finds \
                 the first",
                type_name::<U>()
            );
        }
        if !duplicates {
            self.duplicates_logged.set(false);
        }
        *self.index.borrow_mut() = Some(Box::new(index));
        self.index_dirty.set(false);
        self.key_at.set(Some(key_at::<U>));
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
    fn step_kept<'a>(&self, parent: &'a dyn Any) -> Option<&'a dyn Any> {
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

    /// Whether this node or one above it is a keyed `Vec` with an index.
    pub(crate) fn under_index(self: &Rc<Self>) -> bool {
        let mut cur = Some(self.clone());
        while let Some(node) = cur {
            if node.is_indexed() {
                return true;
            }
            cur = node.parent();
        }
        false
    }

    /// The value a plain read of this absent path returns: the kept value of the nearest node at
    /// or above it that kept one, followed down to it.
    pub(crate) fn kept_value(self: &Rc<Self>) -> KeptLookup {
        let mut node = self.clone();
        loop {
            match &*node.kept.borrow() {
                Kept::Value { base, from } => {
                    return match from.upgrade().and_then(|from| self.below(&from)) {
                        Some(below) => KeptLookup::Value {
                            base: base.clone(),
                            below,
                        },
                        None => KeptLookup::Nothing,
                    };
                }
                Kept::Rekeyed { vec, key } => {
                    return match (vec.upgrade(), self.below(&node)) {
                        (Some(vec), Some(below)) => KeptLookup::Rekeyed {
                            vec,
                            key: key.clone(),
                            below,
                        },
                        _ => KeptLookup::Nothing,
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
    pub(crate) fn track_plain(&self) {
        self.plain.track();
    }

    pub(crate) fn track_try(&self) {
        self.try_.track();
    }

    pub(crate) fn track_members(&self) {
        self.members.track();
    }
}

pub(crate) enum KeptLookup {
    Nothing,
    RemovedByUpdate,
    /// `base`, then each node's step in `below`.
    Value {
        base: Rc<dyn Any>,
        below: Vec<Rc<Node>>,
    },
    /// The item with the key `key` in `vec`'s value, then each node's step in `below`.
    Rekeyed {
        vec: Rc<Node>,
        key: Rc<dyn DynKey>,
        below: Vec<Rc<Node>>,
    },
}

impl KeptLookup {
    pub(crate) fn is_nothing(&self) -> bool {
        matches!(self, KeptLookup::Nothing)
    }

    /// Runs `f` on the kept value, if the steps reach one. `store` is the store's value, where
    /// a re-keyed item is found.
    pub(crate) fn with<R>(&self, store: &dyn Any, f: impl FnOnce(Option<&dyn Any>) -> R) -> R {
        let (start, below) = match self {
            KeptLookup::Value { base, below } => (Some(&**base), below),
            KeptLookup::Rekeyed { vec, key, below } => {
                (vec.resolve(store).and_then(|v| key.find(vec, v)), below)
            }
            _ => return f(None),
        };
        let mut value = start;
        for node in below {
            value = value.and_then(|v| node.step_kept(v));
        }
        f(value)
    }
}

/// The triggers one write fires, each once.
#[derive(Default)]
pub(crate) struct Fire(Vec<Trigger>);

impl Fire {
    pub(crate) fn push(&mut self, trigger: &RcTrigger) {
        self.0.push(trigger.trigger());
    }

    pub(crate) fn all(&mut self, node: &Node) {
        self.push(&node.plain);
        self.push(&node.try_);
        self.push(&node.members);
    }

    pub(crate) fn notify(self) {
        floem_reactive::Effect::batch(|| {
            for trigger in self.0 {
                trigger.notify();
            }
        });
    }
}
