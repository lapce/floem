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
    /// path above the target when the target itself has no node.
    pub(crate) fn written(&self, target: Result<Rc<Node>, Rc<Node>>, removal: Removal) {
        let mut fire = Fire::default();
        let (above, exact) = match target {
            Ok(node) => (node.parent(), Some(node)),
            Err(above) => (Some(above), None),
        };
        let mut up = above;
        while let Some(node) = up {
            fire.push(&node.plain);
            fire.push(&node.try_);
            up = node.parent();
        }
        if let Some(target) = exact {
            fire.all(&target);
            let value = self.value.borrow();
            if let Some(v) = target.resolve(&**value) {
                descend(&target, &target, v, &removal, &mut fire);
            }
        }
        fire.notify();
    }
}

/// Reruns the readers under `node`, whose value after the write is `value`, and records the
/// paths that became absent. `target` is the node the write was made at.
fn descend(
    target: &Rc<Node>,
    node: &Rc<Node>,
    value: &dyn Any,
    removal: &Removal,
    fire: &mut Fire,
) {
    for child in node.children() {
        match child.step(value) {
            Some(v) => {
                child.present.set(true);
                *child.kept.borrow_mut() = Kept::Nothing;
                fire.all(&child);
                descend(target, &child, v, removal, fire);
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
        Removal::Elements(elements) => match child.key() {
            Some(StepKey::Index(i)) => elements
                .iter()
                .find(|(at, _)| *at == i)
                .map(|(_, e)| Kept::Value {
                    base: e.clone(),
                    from: Rc::downgrade(child),
                })
                .unwrap_or(Kept::Nothing),
            _ => Kept::Nothing,
        },
    }
}

/// Marks `node`, absent after a write, and every path under it absent, rerunning the `try_`
/// readers of those that were present. Paths under it read the value `node` kept, so their own
/// older kept values go.
fn absent(node: &Rc<Node>, fire: &mut Fire) {
    node.present.set(false);
    fire.push(&node.try_);
    for child in node.children() {
        *child.kept.borrow_mut() = Kept::Nothing;
        if child.present.get() {
            absent(&child, fire);
        } else {
            forget(&child);
        }
    }
}

/// Drops the kept values under `node`, already absent.
fn forget(node: &Rc<Node>) {
    for child in node.children() {
        *child.kept.borrow_mut() = Kept::Nothing;
        forget(&child);
    }
}
