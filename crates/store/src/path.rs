//! Paths from a handle's source to its value, encoded in types so reaching one allocates nothing.

use std::{any::Any, fmt, marker::PhantomData, panic::Location, rc::Rc};

use crate::node::{Node, StepKey};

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
        }
    }
}

mod sealed {
    pub trait Sealed {}
}

/// A path from a source's root value to a value under it. Implemented by the step types a handle
/// chain builds; not for implementing outside this crate.
pub trait Path: sealed::Sealed + Clone + 'static {
    #[doc(hidden)]
    type Root: 'static;
    #[doc(hidden)]
    type Value: 'static;
    #[doc(hidden)]
    fn get<'a>(&self, root: &'a Self::Root) -> Result<&'a Self::Value, Missing>;
    #[doc(hidden)]
    fn get_mut<'a>(&self, root: &'a mut Self::Root) -> Result<&'a mut Self::Value, Missing>;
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

    fn get<'a>(&self, root: &'a T) -> Result<&'a T, Missing> {
        Ok(root)
    }

    fn get_mut<'a>(&self, root: &'a mut T) -> Result<&'a mut T, Missing> {
        Ok(root)
    }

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

    fn get<'a>(&self, root: &'a P::Root) -> Result<&'a V, Missing> {
        self.parent.get(root).map(self.get)
    }

    fn get_mut<'a>(&self, root: &'a mut P::Root) -> Result<&'a mut V, Missing> {
        self.parent.get_mut(root).map(self.get_mut)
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

    fn get<'a>(&self, root: &'a P::Root) -> Result<&'a U, Missing> {
        self.parent.get(root)?.as_ref().ok_or(Missing {
            site: self.site,
            step: MissingStep::InnerOfNone,
        })
    }

    fn get_mut<'a>(&self, root: &'a mut P::Root) -> Result<&'a mut U, Missing> {
        let site = self.site;
        self.parent.get_mut(root)?.as_mut().ok_or(Missing {
            site,
            step: MissingStep::InnerOfNone,
        })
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

    fn get<'a>(&self, root: &'a P::Root) -> Result<&'a U, Missing> {
        let v = self.parent.get(root)?;
        let len = v.len();
        v.get(self.index).ok_or(Missing {
            site: self.site,
            step: MissingStep::Index {
                index: self.index,
                len,
            },
        })
    }

    fn get_mut<'a>(&self, root: &'a mut P::Root) -> Result<&'a mut U, Missing> {
        let (index, site) = (self.index, self.site);
        let v = self.parent.get_mut(root)?;
        let len = v.len();
        v.get_mut(index).ok_or(Missing {
            site,
            step: MissingStep::Index { index, len },
        })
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
pub struct KeyStep<P, U: crate::fields::Keyed> {
    parent: P,
    key: U::Key,
    site: Site,
}

impl<P, U: crate::fields::Keyed> KeyStep<P, U> {
    pub(crate) fn new(parent: P, key: U::Key, site: Site) -> Self {
        KeyStep { parent, key, site }
    }
}

impl<P: Clone, U: crate::fields::Keyed> Clone for KeyStep<P, U> {
    fn clone(&self) -> Self {
        KeyStep {
            parent: self.parent.clone(),
            key: self.key.clone(),
            site: self.site,
        }
    }
}

impl<P: Copy, U: crate::fields::Keyed> Copy for KeyStep<P, U> where U::Key: Copy {}

impl<P, U: crate::fields::Keyed> sealed::Sealed for KeyStep<P, U> {}

impl<P: Path<Value = Vec<U>>, U: crate::fields::Keyed> Path for KeyStep<P, U> {
    type Root = P::Root;
    type Value = U;

    fn get<'a>(&self, _root: &'a P::Root) -> Result<&'a U, Missing> {
        let _ = (&self.parent, &self.key, self.site);
        todo!()
    }

    fn get_mut<'a>(&self, _root: &'a mut P::Root) -> Result<&'a mut U, Missing> {
        todo!()
    }

    fn node(&self, _base: &Rc<Node>, _root: &dyn Any) -> Rc<Node> {
        todo!()
    }

    fn find(&self, _base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>> {
        todo!()
    }
}
