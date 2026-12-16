//! Where a handle's path starts: a store's root, or the path a `Field` or `RcField` names.

use std::{any::Any, marker::PhantomData, panic::Location, rc::Rc};

use floem_reactive::{ReactiveId, RwSignal, SignalWith};

use crate::{
    inner::Inner,
    node::Node,
    path::{Aliased, Cx, Found, Missing, Path, Reached, Through},
};

type Site = &'static Location<'static>;

mod sealed {
    pub trait Sealed {}
}

/// The start of a handle's path. Implemented by this crate's source types only.
pub trait Source: sealed::Sealed + Clone + 'static {
    #[doc(hidden)]
    type Root: 'static;
    /// The store's data, or `None` once it is disposed.
    #[doc(hidden)]
    fn inner(&self) -> Option<Rc<Inner>>;
    #[doc(hidden)]
    fn root<'a>(&self, inner: &Inner, store: &'a dyn Any) -> Result<&'a Self::Root, Missing>;
    #[doc(hidden)]
    /// The root value, recording keyed `Vec`s in `through` as [`Path::get_mut`] does.
    #[doc(hidden)]
    fn root_mut<'a>(
        &self,
        inner: &Inner,
        store: &'a mut dyn Any,
        through: Option<&mut Through>,
    ) -> Result<&'a mut Self::Root, Missing>;
    /// Makes the nodes a write through this source finds keyed items by.
    #[doc(hidden)]
    fn prepare(&self, inner: &Inner, store: &dyn Any);
    #[doc(hidden)]
    fn node(&self, inner: &Inner, store: &dyn Any) -> Rc<Node>;
    #[doc(hidden)]
    fn find(&self, inner: &Inner) -> Result<Rc<Node>, Rc<Node>>;
    /// The source's node if made, or the deepest node above it and the steps from there.
    #[doc(hidden)]
    fn found(&self, inner: &Inner) -> Found;
    /// This source's node and the made nodes of its aliases, as [`Path::aliases`] says.
    #[doc(hidden)]
    fn aliases(&self, inner: &Inner, store: &dyn Any, aliased: &mut Aliased) -> Reached;
    /// Whether the source's path goes through a `Vec` by index or by key.
    #[doc(hidden)]
    fn may_alias(&self) -> bool;
    #[doc(hidden)]
    fn id(&self) -> ReactiveId;
    /// Where the store was made.
    #[doc(hidden)]
    fn site(&self) -> Site;
    /// A source for the same path that no scope owns.
    #[doc(hidden)]
    type Owned: Source<Root = Self::Root>;
    /// This source as one no scope owns, or `None` once it is disposed.
    #[doc(hidden)]
    fn owned(&self) -> Option<Self::Owned>;
}

fn downcast<T: 'static>(store: &dyn Any) -> &T {
    store
        .downcast_ref::<T>()
        .expect("a store's root has the store's type")
}

fn downcast_mut<T: 'static>(store: &mut dyn Any) -> &mut T {
    store
        .downcast_mut::<T>()
        .expect("a store's root has the store's type")
}

/// A `Store`'s root: the data in a signal owned by the scope the store was made in.
pub struct StoreRoot<T> {
    cell: RwSignal<Rc<Inner>>,
    id: ReactiveId,
    site: Site,
    ty: PhantomData<fn() -> T>,
}

impl<T> StoreRoot<T> {
    pub(crate) fn new(inner: Rc<Inner>) -> Self {
        let (id, site) = (inner.id(), inner.site);
        StoreRoot {
            cell: RwSignal::new(inner),
            id,
            site,
            ty: PhantomData,
        }
    }
}

impl<T> Clone for StoreRoot<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for StoreRoot<T> {}

impl<T> sealed::Sealed for StoreRoot<T> {}

impl<T: 'static> Source for StoreRoot<T> {
    type Root = T;

    fn inner(&self) -> Option<Rc<Inner>> {
        self.cell.try_with_untracked(|inner| inner.cloned())
    }

    fn root<'a>(&self, _inner: &Inner, store: &'a dyn Any) -> Result<&'a T, Missing> {
        Ok(downcast(store))
    }

    fn root_mut<'a>(
        &self,
        _inner: &Inner,
        store: &'a mut dyn Any,
        _through: Option<&mut Through>,
    ) -> Result<&'a mut T, Missing> {
        Ok(downcast_mut(store))
    }

    fn prepare(&self, _inner: &Inner, _store: &dyn Any) {}

    fn node(&self, inner: &Inner, _store: &dyn Any) -> Rc<Node> {
        inner.root.clone()
    }

    fn find(&self, inner: &Inner) -> Result<Rc<Node>, Rc<Node>> {
        Ok(inner.root.clone())
    }

    fn found(&self, inner: &Inner) -> Found {
        Ok(inner.root.clone())
    }

    fn aliases(&self, inner: &Inner, _: &dyn Any, _: &mut Aliased) -> Reached {
        Ok(inner.root.clone())
    }

    fn may_alias(&self) -> bool {
        false
    }

    fn id(&self) -> ReactiveId {
        self.id
    }

    fn site(&self) -> Site {
        self.site
    }

    type Owned = RcStoreRoot<T>;

    fn owned(&self) -> Option<RcStoreRoot<T>> {
        self.inner().map(RcStoreRoot::new)
    }
}

/// An `RcStore`'s root: the data itself, kept alive by every handle that holds it.
pub struct RcStoreRoot<T> {
    inner: Rc<Inner>,
    id: ReactiveId,
    ty: PhantomData<fn() -> T>,
}

impl<T> RcStoreRoot<T> {
    pub(crate) fn new(inner: Rc<Inner>) -> Self {
        let id = inner.id();
        RcStoreRoot {
            inner,
            id,
            ty: PhantomData,
        }
    }

    pub(crate) fn data(&self) -> &Rc<Inner> {
        &self.inner
    }
}

impl<T> Clone for RcStoreRoot<T> {
    fn clone(&self) -> Self {
        RcStoreRoot {
            inner: self.inner.clone(),
            id: self.id,
            ty: PhantomData,
        }
    }
}

impl<T> sealed::Sealed for RcStoreRoot<T> {}

impl<T: 'static> Source for RcStoreRoot<T> {
    type Root = T;

    fn inner(&self) -> Option<Rc<Inner>> {
        Some(self.inner.clone())
    }

    fn root<'a>(&self, _inner: &Inner, store: &'a dyn Any) -> Result<&'a T, Missing> {
        Ok(downcast(store))
    }

    fn root_mut<'a>(
        &self,
        _inner: &Inner,
        store: &'a mut dyn Any,
        _through: Option<&mut Through>,
    ) -> Result<&'a mut T, Missing> {
        Ok(downcast_mut(store))
    }

    fn prepare(&self, _inner: &Inner, _store: &dyn Any) {}

    fn node(&self, inner: &Inner, _store: &dyn Any) -> Rc<Node> {
        inner.root.clone()
    }

    fn find(&self, inner: &Inner) -> Result<Rc<Node>, Rc<Node>> {
        Ok(inner.root.clone())
    }

    fn found(&self, inner: &Inner) -> Found {
        Ok(inner.root.clone())
    }

    fn aliases(&self, inner: &Inner, _: &dyn Any, _: &mut Aliased) -> Reached {
        Ok(inner.root.clone())
    }

    fn may_alias(&self) -> bool {
        false
    }

    fn id(&self) -> ReactiveId {
        self.id
    }

    fn site(&self) -> Site {
        self.inner.site
    }

    type Owned = Self;

    fn owned(&self) -> Option<Self> {
        Some(self.clone())
    }
}

/// A handle with its source and path types erased to the value it names.
#[doc(hidden)]
pub trait Erased<V> {
    fn inner(&self) -> Option<Rc<Inner>>;
    fn value<'a>(&self, inner: &Inner, store: &'a dyn Any) -> Result<&'a V, Missing>;
    fn value_mut<'a>(
        &self,
        inner: &Inner,
        store: &'a mut dyn Any,
        through: Option<&mut Through>,
    ) -> Result<&'a mut V, Missing>;
    fn prepare(&self, inner: &Inner, store: &dyn Any);
    fn node(&self, inner: &Inner, store: &dyn Any) -> Rc<Node>;
    fn find(&self, inner: &Inner) -> Result<Rc<Node>, Rc<Node>>;
    fn found(&self, inner: &Inner) -> Found;
    fn aliases(&self, inner: &Inner, store: &dyn Any, aliased: &mut Aliased) -> Reached;
    fn may_alias(&self) -> bool;
    /// This handle with a source no scope owns, or `None` once it is disposed.
    fn owned(&self) -> Option<Rc<dyn Erased<V>>>;
}

impl<S: Source, P: Path<Root = S::Root>> Erased<P::Value> for crate::Handle<S, P> {
    fn inner(&self) -> Option<Rc<Inner>> {
        self.src.inner()
    }

    fn value<'a>(&self, inner: &Inner, store: &'a dyn Any) -> Result<&'a P::Value, Missing> {
        let base = || self.src.node(inner, store);
        let cx = Cx { store, base: &base };
        self.path.get(self.src.root(inner, store)?, &cx)
    }

    fn value_mut<'a>(
        &self,
        inner: &Inner,
        store: &'a mut dyn Any,
        mut through: Option<&mut Through>,
    ) -> Result<&'a mut P::Value, Missing> {
        let base = self.src.find(inner).ok();
        let root = self.src.root_mut(inner, store, through.as_deref_mut())?;
        self.path.get_mut(root, base.as_ref(), through)
    }

    fn prepare(&self, inner: &Inner, store: &dyn Any) {
        self.src.prepare(inner, store);
        let base = || self.src.node(inner, store);
        self.path.prepare(&Cx { store, base: &base });
    }

    fn node(&self, inner: &Inner, store: &dyn Any) -> Rc<Node> {
        self.path.node(&self.src.node(inner, store), store)
    }

    fn find(&self, inner: &Inner) -> Result<Rc<Node>, Rc<Node>> {
        match self.src.find(inner) {
            Ok(base) => self.path.find(&base),
            Err(above) => Err(above),
        }
    }

    fn found(&self, inner: &Inner) -> Found {
        self.path.found(self.src.found(inner))
    }

    fn aliases(&self, inner: &Inner, store: &dyn Any, aliased: &mut Aliased) -> Reached {
        let base = self.src.aliases(inner, store, aliased);
        self.path.aliases(base, store, aliased)
    }

    fn may_alias(&self) -> bool {
        P::MAY_ALIAS || self.src.may_alias()
    }

    fn owned(&self) -> Option<Rc<dyn Erased<P::Value>>> {
        Some(Rc::new(crate::Handle {
            src: self.src.owned()?,
            path: self.path.clone(),
        }))
    }
}

/// A `Field`'s root: the erased handle, in a signal owned by the scope it was made in.
pub struct FieldRoot<V> {
    cell: RwSignal<Rc<dyn Erased<V>>>,
    id: ReactiveId,
    site: Site,
}

impl<V: 'static> FieldRoot<V> {
    pub(crate) fn new(erased: Rc<dyn Erased<V>>, id: ReactiveId, site: Site) -> Self {
        FieldRoot {
            cell: RwSignal::new(erased),
            id,
            site,
        }
    }

    fn erased(&self) -> Option<Rc<dyn Erased<V>>> {
        self.cell.try_with_untracked(|e| e.cloned())
    }
}

impl<V> Clone for FieldRoot<V> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<V> Copy for FieldRoot<V> {}

impl<V> sealed::Sealed for FieldRoot<V> {}

impl<V: 'static> Source for FieldRoot<V> {
    type Root = V;

    fn inner(&self) -> Option<Rc<Inner>> {
        self.erased()?.inner()
    }

    fn root<'a>(&self, inner: &Inner, store: &'a dyn Any) -> Result<&'a V, Missing> {
        self.erased()
            .expect("read only while the field's store is alive")
            .value(inner, store)
    }

    fn root_mut<'a>(
        &self,
        inner: &Inner,
        store: &'a mut dyn Any,
        through: Option<&mut Through>,
    ) -> Result<&'a mut V, Missing> {
        self.erased()
            .expect("written only while the field's store is alive")
            .value_mut(inner, store, through)
    }

    fn prepare(&self, inner: &Inner, store: &dyn Any) {
        self.erased()
            .expect("written only while the field's store is alive")
            .prepare(inner, store);
    }

    fn node(&self, inner: &Inner, store: &dyn Any) -> Rc<Node> {
        self.erased()
            .expect("reached only while the field's store is alive")
            .node(inner, store)
    }

    fn find(&self, inner: &Inner) -> Result<Rc<Node>, Rc<Node>> {
        self.erased()
            .expect("reached only while the field's store is alive")
            .find(inner)
    }

    fn found(&self, inner: &Inner) -> Found {
        self.erased()
            .expect("reached only while the field's store is alive")
            .found(inner)
    }

    fn aliases(&self, inner: &Inner, store: &dyn Any, aliased: &mut Aliased) -> Reached {
        self.erased()
            .expect("reached only while the field's store is alive")
            .aliases(inner, store, aliased)
    }

    fn may_alias(&self) -> bool {
        self.erased().is_some_and(|e| e.may_alias())
    }

    fn id(&self) -> ReactiveId {
        self.id
    }

    fn site(&self) -> Site {
        self.site
    }

    type Owned = RcFieldRoot<V>;

    fn owned(&self) -> Option<RcFieldRoot<V>> {
        let erased = self.erased()?.owned()?;
        let data = erased.inner()?;
        Some(RcFieldRoot::new(erased, data))
    }
}

/// An `RcField`'s root: the erased handle and the store's data, which it keeps alive.
pub struct RcFieldRoot<V> {
    erased: Rc<dyn Erased<V>>,
    data: Rc<Inner>,
}

impl<V> RcFieldRoot<V> {
    pub(crate) fn new(erased: Rc<dyn Erased<V>>, data: Rc<Inner>) -> Self {
        RcFieldRoot { erased, data }
    }
}

impl<V> Clone for RcFieldRoot<V> {
    fn clone(&self) -> Self {
        RcFieldRoot {
            erased: self.erased.clone(),
            data: self.data.clone(),
        }
    }
}

impl<V> sealed::Sealed for RcFieldRoot<V> {}

impl<V: 'static> Source for RcFieldRoot<V> {
    type Root = V;

    fn inner(&self) -> Option<Rc<Inner>> {
        Some(self.data.clone())
    }

    fn root<'a>(&self, inner: &Inner, store: &'a dyn Any) -> Result<&'a V, Missing> {
        self.erased.value(inner, store)
    }

    fn root_mut<'a>(
        &self,
        inner: &Inner,
        store: &'a mut dyn Any,
        through: Option<&mut Through>,
    ) -> Result<&'a mut V, Missing> {
        self.erased.value_mut(inner, store, through)
    }

    fn prepare(&self, inner: &Inner, store: &dyn Any) {
        self.erased.prepare(inner, store);
    }

    fn node(&self, inner: &Inner, store: &dyn Any) -> Rc<Node> {
        self.erased.node(inner, store)
    }

    fn find(&self, inner: &Inner) -> Result<Rc<Node>, Rc<Node>> {
        self.erased.find(inner)
    }

    fn found(&self, inner: &Inner) -> Found {
        self.erased.found(inner)
    }

    fn aliases(&self, inner: &Inner, store: &dyn Any, aliased: &mut Aliased) -> Reached {
        self.erased.aliases(inner, store, aliased)
    }

    fn may_alias(&self) -> bool {
        self.erased.may_alias()
    }

    fn id(&self) -> ReactiveId {
        self.data.id()
    }

    fn site(&self) -> Site {
        self.data.site
    }

    type Owned = Self;

    fn owned(&self) -> Option<Self> {
        Some(self.clone())
    }
}
