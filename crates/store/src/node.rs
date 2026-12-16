//! The reactive state of the paths that have been read: one node per path, made on first read.

use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
};

use floem_reactive::{RcTrigger, Trigger};

/// One step from a value to a value inside it, as a node's key among its parent's children.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum StepKey {
    Field(u32),
    Inner,
    Index(usize),
}

/// From the parent's value to this node's value, or `None` where the step is absent.
pub(crate) type StepFn = Box<dyn for<'a> Fn(&'a dyn Any) -> Option<&'a dyn Any>>;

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
}

#[doc(hidden)]
pub struct Node {
    parent: Option<Weak<Node>>,
    key: Option<StepKey>,
    step: Option<StepFn>,
    /// Plain readers: `get`, `with`, `track`.
    pub(crate) plain: RcTrigger,
    /// `try_` readers: they also depend on the path's presence.
    pub(crate) try_: RcTrigger,
    /// Membership readers: which items exist and in what order, or the `Option`'s variant.
    pub(crate) members: RcTrigger,
    pub(crate) present: Cell<bool>,
    pub(crate) kept: RefCell<Kept>,
    children: RefCell<BTreeMap<StepKey, Rc<Node>>>,
}

impl Node {
    pub(crate) fn root() -> Rc<Node> {
        Rc::new(Node {
            parent: None,
            key: None,
            step: None,
            plain: RcTrigger::new(),
            try_: RcTrigger::new(),
            members: RcTrigger::new(),
            present: Cell::new(true),
            kept: RefCell::new(Kept::Nothing),
            children: RefCell::default(),
        })
    }

    /// The existing child at `key`.
    pub(crate) fn find(&self, key: StepKey) -> Option<Rc<Node>> {
        self.children.borrow().get(&key).cloned()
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
        let child = Rc::new(Node {
            parent: Some(Rc::downgrade(self)),
            key: Some(key),
            step: Some(step()),
            plain: RcTrigger::new(),
            try_: RcTrigger::new(),
            members: RcTrigger::new(),
            present: Cell::new(false),
            kept: RefCell::new(Kept::Nothing),
            children: RefCell::default(),
        });
        child.present.set(child.resolve(root).is_some());
        self.children.borrow_mut().insert(key, child.clone());
        child
    }

    pub(crate) fn parent(&self) -> Option<Rc<Node>> {
        self.parent.as_ref().and_then(Weak::upgrade)
    }

    pub(crate) fn key(&self) -> Option<StepKey> {
        self.key
    }

    pub(crate) fn children(&self) -> Vec<Rc<Node>> {
        self.children.borrow().values().cloned().collect()
    }

    pub(crate) fn has_children(&self) -> bool {
        !self.children.borrow().is_empty()
    }

    /// This node's step applied to its parent's value.
    pub(crate) fn step<'a>(&self, parent: &'a dyn Any) -> Option<&'a dyn Any> {
        match &self.step {
            Some(step) => step(parent),
            None => Some(parent),
        }
    }

    /// This node's value in the store's root value.
    pub(crate) fn resolve<'a>(&self, root: &'a dyn Any) -> Option<&'a dyn Any> {
        match self.parent() {
            Some(parent) => parent.resolve(root).and_then(|v| self.step(v)),
            None => Some(root),
        }
    }

    /// The value a plain read of this absent path returns: the kept value of the nearest node at
    /// or above it that kept one, followed down to it.
    pub(crate) fn kept_value(self: &Rc<Self>) -> KeptLookup {
        let mut chain = vec![self.clone()];
        loop {
            let node = chain.last().expect("starts with self").clone();
            match &*node.kept.borrow() {
                Kept::Value { base, from } => {
                    let base = base.clone();
                    let Some(from) = from.upgrade() else {
                        return KeptLookup::Nothing;
                    };
                    // `chain` runs from self up to `node`; the steps below `from` lead to self.
                    let mut below = Vec::new();
                    let mut cur = self.clone();
                    while !Rc::ptr_eq(&cur, &from) {
                        below.push(cur.clone());
                        match cur.parent() {
                            Some(p) => cur = p,
                            None => return KeptLookup::Nothing,
                        }
                    }
                    below.reverse();
                    return KeptLookup::Value { base, below };
                }
                Kept::RemovedByUpdate => return KeptLookup::RemovedByUpdate,
                Kept::Nothing => {}
            }
            match node.parent() {
                Some(parent) if !parent.present.get() => chain.push(parent),
                _ => return KeptLookup::Nothing,
            }
        }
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
}

impl KeptLookup {
    pub(crate) fn is_nothing(&self) -> bool {
        matches!(self, KeptLookup::Nothing)
    }

    /// Runs `f` on the kept value, if the steps reach one.
    pub(crate) fn with<R>(&self, f: impl FnOnce(Option<&dyn Any>) -> R) -> R {
        match self {
            KeptLookup::Value { base, below } => {
                let mut value: Option<&dyn Any> = Some(&**base);
                for node in below {
                    value = value.and_then(|v| node.step(v));
                }
                f(value)
            }
            _ => f(None),
        }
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
