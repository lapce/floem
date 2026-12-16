//! Paths from a handle's source to its value, encoded in types so reaching one allocates nothing.

use std::{any::Any, cell::RefCell, fmt, marker::PhantomData, panic::Location, rc::Rc};

use crate::{
    fields::Keyed,
    node::{Node, StepFn, StepKey},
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

/// Each indexed keyed `Vec` a write went through, with the position it went through.
#[doc(hidden)]
#[derive(Default)]
pub struct Through(pub(crate) RefCell<Vec<(Rc<Node>, usize)>>);

/// A path's node if made, or the deepest node made above it and the steps from there down,
/// as they apply to a kept value.
#[doc(hidden)]
pub type Found = Result<Rc<Node>, (Rc<Node>, Vec<StepFn>)>;

/// Goes one step down from `parent`: to the child at `key` if made, else adds `step`.
fn found_child(parent: Found, key: StepKey, step: impl FnOnce() -> StepFn) -> Found {
    match parent {
        Ok(node) => match node.find(key) {
            Some(child) => Ok(child),
            None => Err((node, vec![step()])),
        },
        Err((node, mut steps)) => {
            steps.push(step());
            Err((node, steps))
        }
    }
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
    /// The value, finding keyed items through the nodes under `base` where they are made, and
    /// recording in `through` each indexed keyed `Vec` it goes through.
    #[doc(hidden)]
    fn get_mut<'a>(
        &self,
        root: &'a mut Self::Root,
        base: Option<&Rc<Node>>,
        through: &Through,
    ) -> Result<&'a mut Self::Value, Missing>;
    /// Makes the nodes a write through this path finds keyed items by.
    #[doc(hidden)]
    fn prepare(&self, cx: &Cx<'_>);
    /// This path's node under `base`, made with every node above it if missing.
    #[doc(hidden)]
    fn node(&self, base: &Rc<Node>, root: &dyn Any) -> Rc<Node>;
    /// This path's node under `base` if made, or else the deepest node made above it.
    #[doc(hidden)]
    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>>;
    /// As `find` from `base`, with the steps below the deepest node made.
    #[doc(hidden)]
    fn found(&self, base: Found) -> Found;
    /// The made nodes of this path and of its aliases (rule 2a) under `bases`: at each keyed
    /// `Vec` it goes through, the item's node by index and by key. Each indexed keyed `Vec`
    /// reached is recorded in `through` with the position it was reached at.
    #[doc(hidden)]
    fn aliases(
        &self,
        bases: Vec<Rc<Node>>,
        store: &dyn Any,
        through: &mut Aliased,
    ) -> Vec<Rc<Node>>;
}

/// What an alias lookup reached above its targets.
#[doc(hidden)]
#[derive(Default)]
pub struct Aliased {
    /// Each indexed keyed `Vec` reached, with the position it was reached at.
    pub(crate) through: Vec<(Rc<Node>, usize)>,
    /// The made nodes above the targets, each holding the targets' value.
    pub(crate) above: Vec<Rc<Node>>,
}

impl Aliased {
    /// The nodes a step's parent path reached, recorded as above the step.
    fn parents(&mut self, parents: Vec<Rc<Node>>) -> Vec<Rc<Node>> {
        self.above.extend(parents.iter().cloned());
        parents
    }
}

/// The made children at `key` of `parents`.
fn children_at(parents: Vec<Rc<Node>>, key: StepKey, through: &mut Aliased) -> Vec<Rc<Node>> {
    through
        .parents(parents)
        .into_iter()
        .filter_map(|p| p.find(key))
        .collect()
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

    fn get_mut<'a>(
        &self,
        root: &'a mut T,
        _base: Option<&Rc<Node>>,
        _through: &Through,
    ) -> Result<&'a mut T, Missing> {
        Ok(root)
    }

    fn prepare(&self, _cx: &Cx<'_>) {}

    fn node(&self, base: &Rc<Node>, _root: &dyn Any) -> Rc<Node> {
        base.clone()
    }

    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>> {
        Ok(base.clone())
    }

    fn found(&self, base: Found) -> Found {
        base
    }

    fn aliases(&self, bases: Vec<Rc<Node>>, _: &dyn Any, _: &mut Aliased) -> Vec<Rc<Node>> {
        bases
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

impl<P: Path, V: 'static> FieldStep<P, V> {
    fn step(&self) -> StepFn {
        let get = self.get;
        Rc::new(move |v: &dyn Any| v.downcast_ref::<P::Value>().map(|v| get(v) as &dyn Any))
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
        through: &Through,
    ) -> Result<&'a mut V, Missing> {
        self.parent.get_mut(root, base, through).map(self.get_mut)
    }

    fn prepare(&self, cx: &Cx<'_>) {
        self.parent.prepare(cx);
    }

    fn node(&self, base: &Rc<Node>, root: &dyn Any) -> Rc<Node> {
        self.parent
            .node(base, root)
            .child(StepKey::Field(self.index), || self.step(), root)
    }

    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>> {
        find_child(self.parent.find(base), StepKey::Field(self.index))
    }

    fn found(&self, base: Found) -> Found {
        found_child(self.parent.found(base), StepKey::Field(self.index), || {
            self.step()
        })
    }

    fn aliases(
        &self,
        bases: Vec<Rc<Node>>,
        store: &dyn Any,
        through: &mut Aliased,
    ) -> Vec<Rc<Node>> {
        let parents = self.parent.aliases(bases, store, through);
        children_at(parents, StepKey::Field(self.index), through)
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
        through: &Through,
    ) -> Result<&'a mut U, Missing> {
        let site = self.site;
        self.parent
            .get_mut(root, base, through)?
            .as_mut()
            .ok_or(Missing {
                site,
                step: MissingStep::InnerOfNone,
            })
    }

    fn prepare(&self, cx: &Cx<'_>) {
        self.parent.prepare(cx);
    }

    fn node(&self, base: &Rc<Node>, root: &dyn Any) -> Rc<Node> {
        self.parent
            .node(base, root)
            .child(StepKey::Inner, inner_step::<U>, root)
    }

    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>> {
        find_child(self.parent.find(base), StepKey::Inner)
    }

    fn found(&self, base: Found) -> Found {
        found_child(self.parent.found(base), StepKey::Inner, inner_step::<U>)
    }

    fn aliases(
        &self,
        bases: Vec<Rc<Node>>,
        store: &dyn Any,
        through: &mut Aliased,
    ) -> Vec<Rc<Node>> {
        let parents = self.parent.aliases(bases, store, through);
        children_at(parents, StepKey::Inner, through)
    }
}

fn inner_step<U: 'static>() -> StepFn {
    Rc::new(|v: &dyn Any| {
        v.downcast_ref::<Option<U>>()
            .and_then(|v| v.as_ref().map(|v| v as &dyn Any))
    })
}

fn index_step<U: 'static>(index: usize) -> StepFn {
    Rc::new(move |v: &dyn Any| {
        v.downcast_ref::<Vec<U>>()
            .and_then(|v| v.get(index).map(|v| v as &dyn Any))
    })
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
        through: &Through,
    ) -> Result<&'a mut U, Missing> {
        let (index, site) = (self.index, self.site);
        if let Some(vec_node) = base.and_then(|b| self.parent.find(b).ok())
            && vec_node.is_indexed()
        {
            through.0.borrow_mut().push((vec_node, index));
        }
        let v = self.parent.get_mut(root, base, through)?;
        let len = v.len();
        v.get_mut(index).ok_or(Missing {
            site,
            step: MissingStep::Index { index, len },
        })
    }

    fn prepare(&self, cx: &Cx<'_>) {
        self.parent.prepare(cx);
    }

    fn node(&self, base: &Rc<Node>, root: &dyn Any) -> Rc<Node> {
        let index = self.index;
        self.parent
            .node(base, root)
            .child(StepKey::Index(index), || index_step::<U>(index), root)
    }

    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>> {
        find_child(self.parent.find(base), StepKey::Index(self.index))
    }

    fn found(&self, base: Found) -> Found {
        let index = self.index;
        found_child(self.parent.found(base), StepKey::Index(index), || {
            index_step::<U>(index)
        })
    }

    fn aliases(
        &self,
        bases: Vec<Rc<Node>>,
        store: &dyn Any,
        through: &mut Aliased,
    ) -> Vec<Rc<Node>> {
        let mut out = Vec::new();
        let parents = self.parent.aliases(bases, store, through);
        for vec in through.parents(parents) {
            out.extend(vec.find(StepKey::Index(self.index)));
            if !vec.is_indexed() {
                continue;
            }
            through.through.push((vec.clone(), self.index));
            let Some(v) = vec.resolve(store) else {
                continue;
            };
            vec.refresh_index(v);
            if let Some(key) = vec.key_at(v, self.index)
                && key.indexed_at(&vec) == Some(self.index)
            {
                out.extend(vec.find_dyn_key(&*key));
            }
        }
        out
    }
}

/// An item of a `Vec` of a keyed type, by its key: the step [`by_key`](crate::Handle::by_key)
/// adds, as [`FieldStep`] is for a field.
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
        through: &Through,
    ) -> Result<&'a mut U, Missing> {
        let vec_node = base.and_then(|b| self.parent.find(b).ok());
        let vec = self.parent.get_mut(root, base, through)?;
        let node = vec_node.expect("`prepare` makes the node of a present `Vec` before a write");
        let at = node.key_lookup(vec, &self.key);
        if let Some(at) = at {
            through.0.borrow_mut().push((node, at));
        }
        let missing = self.missing();
        at.and_then(|at| vec.get_mut(at)).ok_or(missing)
    }

    fn prepare(&self, cx: &Cx<'_>) {
        self.parent.prepare(cx);
        let vec_node = self.parent.node(&(cx.base)(), cx.store);
        match vec_node
            .resolve(cx.store)
            .and_then(|v| v.downcast_ref::<Vec<U>>())
        {
            Some(vec) => {
                vec_node.key_lookup(vec, &self.key);
            }
            None => vec_node.try_release(),
        }
    }

    fn node(&self, base: &Rc<Node>, root: &dyn Any) -> Rc<Node> {
        self.parent.node(base, root).child_key::<U>(&self.key, root)
    }

    fn find(&self, base: &Rc<Node>) -> Result<Rc<Node>, Rc<Node>> {
        let parent = self.parent.find(base)?;
        parent.find_key(&self.key).ok_or(parent)
    }

    fn found(&self, base: Found) -> Found {
        let scan = || -> StepFn {
            let key = self.key.clone();
            Rc::new(move |v: &dyn Any| {
                v.downcast_ref::<Vec<U>>()?
                    .iter()
                    .find(|u| u.key() == &key)
                    .map(|u| u as &dyn Any)
            })
        };
        match self.parent.found(base) {
            Ok(node) => match node.find_key(&self.key) {
                Some(child) => Ok(child),
                None => Err((node, vec![scan()])),
            },
            Err((node, mut steps)) => {
                steps.push(scan());
                Err((node, steps))
            }
        }
    }

    fn aliases(
        &self,
        bases: Vec<Rc<Node>>,
        store: &dyn Any,
        through: &mut Aliased,
    ) -> Vec<Rc<Node>> {
        let mut out = Vec::new();
        let parents = self.parent.aliases(bases, store, through);
        for vec in through.parents(parents) {
            out.extend(vec.find_key(&self.key));
            let Some(v) = vec.resolve(store).and_then(|v| v.downcast_ref::<Vec<U>>()) else {
                continue;
            };
            if let Some(at) = vec.key_lookup(v, &self.key) {
                through.through.push((vec.clone(), at));
                out.extend(vec.find(StepKey::Index(at)));
            }
        }
        out
    }
}
