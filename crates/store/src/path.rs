//! Paths from a handle's source to its value, encoded in types so reaching one allocates nothing.

use std::{any::Any, fmt, marker::PhantomData, panic::Location, rc::Rc};

use crate::{
    fields::Keyed,
    node::{Node, StepKey},
};

type Site = &'static Location<'static>;

/// The step of a path that was absent.
#[derive(Clone, Copy, Debug)]
pub struct Missing {
    pub(crate) site: Site,
    pub(crate) step: MissingStep,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum MissingStep {
    InnerOfNone,
    Index { index: usize, len: usize },
    Key,
}

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.step {
            MissingStep::InnerOfNone => write!(f, "`inner()` at {} of a `None`", self.site),
            MissingStep::Index { index, len } => {
                write!(
                    f,
                    "`at({index})` at {} of a `Vec` of length {len}",
                    self.site
                )
            }
            MissingStep::Key => {
                write!(
                    f,
                    "`by_key` at {} of a `Vec` with no item of that key",
                    self.site
                )
            }
        }
    }
}

mod sealed {
    pub trait Sealed {}
}

/// What a read needs to find keyed items by their index: the store's value and the node its
/// source starts at.
#[doc(hidden)]
pub struct Cx<'s> {
    pub(crate) store: &'s dyn Any,
    pub(crate) base: &'s dyn Fn() -> Rc<Node>,
}

/// A path from a source's root value to a value under it. Implemented by the step types a handle
/// chain builds; not for implementing outside this crate.
pub trait Path: sealed::Sealed + Clone + 'static {
    #[doc(hidden)]
    type Root: 'static;
    #[doc(hidden)]
    type Value: 'static;
    #[doc(hidden)]
    fn get<'a>(&self, root: &'a Self::Root, cx: &Cx<'_>) -> Result<&'a Self::Value, Missing>;
    /// The value, finding keyed items through the nodes under `base` where they are made.
    #[doc(hidden)]
    fn get_mut<'a>(
        &self,
        root: &'a mut Self::Root,
        base: Option<&Rc<Node>>,
    ) -> Result<&'a mut Self::Value, Missing>;
    /// Makes the nodes a write through this path finds keyed items by.
    #[doc(hidden)]
    fn prepare(&self, base: &Rc<Node>, store: &dyn Any);
    /// This path's node under `base`, made with every node above it if missing.
    #[doc(hidden)]
    fn node(&self, base: &Rc<Node>, root: &dyn Any) -> Rc<Node>;
    /// This path's node under `base` if made, or else the deepest node made above it.
    #[doc(hidden)]
    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>>;
}

/// The empty path: a source's own value.
pub struct RootPath<T>(PhantomData<fn() -> T>);

impl<T> RootPath<T> {
    pub(crate) fn new() -> Self {
        RootPath(PhantomData)
    }
}

impl<T> Clone for RootPath<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for RootPath<T> {}

impl<T> sealed::Sealed for RootPath<T> {}

impl<T: 'static> Path for RootPath<T> {
    type Root = T;
    type Value = T;

    fn get<'a>(&self, root: &'a T, _cx: &Cx<'_>) -> Result<&'a T, Missing> {
        Ok(root)
    }

    fn get_mut<'a>(&self, root: &'a mut T, _base: Option<&Rc<Node>>) -> Result<&'a mut T, Missing> {
        Ok(root)
    }

    fn prepare(&self, _base: &Rc<Node>, _store: &dyn Any) {}

    fn node(&self, base: &Rc<Node>, _root: &dyn Any) -> Rc<Node> {
        base.clone()
    }

    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>> {
        Ok(base.clone())
    }
}

/// Finds the child at `key` of the node `parent` found, or the deepest node made above it.
fn find_child(parent: Result<Rc<Node>, Rc<Node>>, key: StepKey) -> Result<Rc<Node>, Rc<Node>> {
    let parent = parent?;
    parent.find(key).ok_or(parent)
}

/// A struct field: its position in the struct and two accessor functions.
pub struct FieldStep<P: Path, V> {
    parent: P,
    index: u32,
    get: fn(&P::Value) -> &V,
    get_mut: fn(&mut P::Value) -> &mut V,
}

impl<P: Path, V: 'static> FieldStep<P, V> {
    pub(crate) fn new(
        parent: P,
        index: u32,
        get: fn(&P::Value) -> &V,
        get_mut: fn(&mut P::Value) -> &mut V,
    ) -> Self {
        FieldStep {
            parent,
            index,
            get,
            get_mut,
        }
    }
}

impl<P: Path, V> Clone for FieldStep<P, V> {
    fn clone(&self) -> Self {
        FieldStep {
            parent: self.parent.clone(),
            index: self.index,
            get: self.get,
            get_mut: self.get_mut,
        }
    }
}

impl<P: Path + Copy, V> Copy for FieldStep<P, V> {}

impl<P: Path, V> sealed::Sealed for FieldStep<P, V> {}

impl<P: Path, V: 'static> Path for FieldStep<P, V> {
    type Root = P::Root;
    type Value = V;

    fn get<'a>(&self, root: &'a P::Root, cx: &Cx<'_>) -> Result<&'a V, Missing> {
        self.parent.get(root, cx).map(self.get)
    }

    fn get_mut<'a>(
        &self,
        root: &'a mut P::Root,
        base: Option<&Rc<Node>>,
    ) -> Result<&'a mut V, Missing> {
        self.parent.get_mut(root, base).map(self.get_mut)
    }

    fn prepare(&self, base: &Rc<Node>, store: &dyn Any) {
        self.parent.prepare(base, store);
    }

    fn node(&self, base: &Rc<Node>, root: &dyn Any) -> Rc<Node> {
        let get = self.get;
        self.parent.node(base, root).child(
            StepKey::Field(self.index),
            || {
                Box::new(move |v: &dyn Any| {
                    v.downcast_ref::<P::Value>().map(|v| get(v) as &dyn Any)
                })
            },
            root,
        )
    }

    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>> {
        find_child(self.parent.find(base), StepKey::Field(self.index))
    }
}

/// The value inside an `Option`.
pub struct InnerStep<P> {
    parent: P,
    site: Site,
}

impl<P> InnerStep<P> {
    pub(crate) fn new(parent: P, site: Site) -> Self {
        InnerStep { parent, site }
    }
}

impl<P: Clone> Clone for InnerStep<P> {
    fn clone(&self) -> Self {
        InnerStep {
            parent: self.parent.clone(),
            site: self.site,
        }
    }
}

impl<P: Copy> Copy for InnerStep<P> {}

impl<P> sealed::Sealed for InnerStep<P> {}

impl<P: Path<Value = Option<U>>, U: 'static> Path for InnerStep<P> {
    type Root = P::Root;
    type Value = U;

    fn get<'a>(&self, root: &'a P::Root, cx: &Cx<'_>) -> Result<&'a U, Missing> {
        self.parent.get(root, cx)?.as_ref().ok_or(Missing {
            site: self.site,
            step: MissingStep::InnerOfNone,
        })
    }

    fn get_mut<'a>(
        &self,
        root: &'a mut P::Root,
        base: Option<&Rc<Node>>,
    ) -> Result<&'a mut U, Missing> {
        let site = self.site;
        self.parent.get_mut(root, base)?.as_mut().ok_or(Missing {
            site,
            step: MissingStep::InnerOfNone,
        })
    }

    fn prepare(&self, base: &Rc<Node>, store: &dyn Any) {
        self.parent.prepare(base, store);
    }

    fn node(&self, base: &Rc<Node>, root: &dyn Any) -> Rc<Node> {
        self.parent.node(base, root).child(
            StepKey::Inner,
            || {
                Box::new(|v: &dyn Any| {
                    v.downcast_ref::<Option<U>>()
                        .and_then(|v| v.as_ref().map(|v| v as &dyn Any))
                })
            },
            root,
        )
    }

    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>> {
        find_child(self.parent.find(base), StepKey::Inner)
    }
}

/// An element of a `Vec`, by index.
pub struct IndexStep<P> {
    parent: P,
    index: usize,
    site: Site,
}

impl<P> IndexStep<P> {
    pub(crate) fn new(parent: P, index: usize, site: Site) -> Self {
        IndexStep {
            parent,
            index,
            site,
        }
    }
}

impl<P: Clone> Clone for IndexStep<P> {
    fn clone(&self) -> Self {
        IndexStep {
            parent: self.parent.clone(),
            index: self.index,
            site: self.site,
        }
    }
}

impl<P: Copy> Copy for IndexStep<P> {}

impl<P> sealed::Sealed for IndexStep<P> {}

impl<P: Path<Value = Vec<U>>, U: 'static> Path for IndexStep<P> {
    type Root = P::Root;
    type Value = U;

    fn get<'a>(&self, root: &'a P::Root, cx: &Cx<'_>) -> Result<&'a U, Missing> {
        let v = self.parent.get(root, cx)?;
        let len = v.len();
        v.get(self.index).ok_or(Missing {
            site: self.site,
            step: MissingStep::Index {
                index: self.index,
                len,
            },
        })
    }

    fn get_mut<'a>(
        &self,
        root: &'a mut P::Root,
        base: Option<&Rc<Node>>,
    ) -> Result<&'a mut U, Missing> {
        let (index, site) = (self.index, self.site);
        let v = self.parent.get_mut(root, base)?;
        let len = v.len();
        v.get_mut(index).ok_or(Missing {
            site,
            step: MissingStep::Index { index, len },
        })
    }

    fn prepare(&self, base: &Rc<Node>, store: &dyn Any) {
        self.parent.prepare(base, store);
    }

    fn node(&self, base: &Rc<Node>, root: &dyn Any) -> Rc<Node> {
        let index = self.index;
        self.parent.node(base, root).child(
            StepKey::Index(index),
            || {
                Box::new(move |v: &dyn Any| {
                    v.downcast_ref::<Vec<U>>()
                        .and_then(|v| v.get(index).map(|v| v as &dyn Any))
                })
            },
            root,
        )
    }

    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>> {
        find_child(self.parent.find(base), StepKey::Index(self.index))
    }
}

/// An item of a `Vec` of a keyed type, by its key.
pub struct KeyStep<P, U: Keyed> {
    parent: P,
    key: U::Key,
    site: Site,
}

impl<P, U: Keyed> KeyStep<P, U> {
    pub(crate) fn new(parent: P, key: U::Key, site: Site) -> Self {
        KeyStep { parent, key, site }
    }

    fn missing(&self) -> Missing {
        Missing {
            site: self.site,
            step: MissingStep::Key,
        }
    }
}

impl<P: Clone, U: Keyed> Clone for KeyStep<P, U> {
    fn clone(&self) -> Self {
        KeyStep {
            parent: self.parent.clone(),
            key: self.key.clone(),
            site: self.site,
        }
    }
}

impl<P: Copy, U: Keyed> Copy for KeyStep<P, U> where U::Key: Copy {}

impl<P, U: Keyed> sealed::Sealed for KeyStep<P, U> {}

impl<P: Path<Value = Vec<U>>, U: Keyed> Path for KeyStep<P, U> {
    type Root = P::Root;
    type Value = U;

    fn get<'a>(&self, root: &'a P::Root, cx: &Cx<'_>) -> Result<&'a U, Missing> {
        let vec = self.parent.get(root, cx)?;
        let vec_node = self.parent.node(&(cx.base)(), cx.store);
        let at = vec_node.key_lookup(vec, &self.key).ok_or(self.missing())?;
        Ok(&vec[at])
    }

    fn get_mut<'a>(
        &self,
        root: &'a mut P::Root,
        base: Option<&Rc<Node>>,
    ) -> Result<&'a mut U, Missing> {
        let vec_node = base.and_then(|b| self.parent.find(b).ok());
        let vec = self.parent.get_mut(root, base)?;
        let at = match vec_node {
            Some(node) => node.key_lookup(vec, &self.key),
            None => vec.iter().position(|u| u.key() == &self.key),
        };
        let missing = self.missing();
        at.and_then(|at| vec.get_mut(at)).ok_or(missing)
    }

    fn prepare(&self, base: &Rc<Node>, store: &dyn Any) {
        self.parent.prepare(base, store);
        let vec_node = self.parent.node(base, store);
        if let Some(vec) = vec_node
            .resolve(store)
            .and_then(|v| v.downcast_ref::<Vec<U>>())
        {
            vec_node.key_lookup(vec, &self.key);
        }
    }

    fn node(&self, base: &Rc<Node>, root: &dyn Any) -> Rc<Node> {
        self.parent.node(base, root).child_key::<U>(&self.key, root)
    }

    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>> {
        let parent = self.parent.find(base)?;
        parent.find_key(&self.key).ok_or(parent)
    }
}
