//! `HashMap` and `BTreeMap` values: their handles, reached by key.

use std::{
    any::{Any, type_name},
    collections::{BTreeMap, HashMap, HashSet},
    hash::{BuildHasher, Hash},
    panic::Location,
    rc::Rc,
};

use crate::{
    handle::Handle,
    inner::{Members, Removal},
    node::{DynKey, Node, hash64},
    patch::{Patch, PatchSeal},
    path::{EntryStep, Path},
    source::Source,
};

type Site = &'static Location<'static>;

mod sealed {
    pub trait Sealed {}
}

/// A map type whose handles reach its values by key: `HashMap` and `BTreeMap`. Only floem_store
/// implements it.
pub trait Map: sealed::Sealed + 'static {
    type Key: Clone + Eq + Hash + 'static;
    type Value: 'static;
    fn get(&self, key: &Self::Key) -> Option<&Self::Value>;
    fn get_mut(&mut self, key: &Self::Key) -> Option<&mut Self::Value>;
    fn insert(&mut self, key: Self::Key, value: Self::Value) -> Option<Self::Value>;
    fn remove(&mut self, key: &Self::Key) -> Option<Self::Value>;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The keys, in the map's order.
    fn keys(&self) -> Vec<Self::Key>;
    /// Removes the entries `keep` rejects, returning them.
    fn extract(
        &mut self,
        keep: &mut dyn FnMut(&Self::Key, &Self::Value) -> bool,
    ) -> Vec<(Self::Key, Self::Value)>;
    fn into_entries(self) -> Vec<(Self::Key, Self::Value)>;
}

impl<K, V, S> sealed::Sealed for HashMap<K, V, S> {}

impl<K, V, S> Map for HashMap<K, V, S>
where
    K: Clone + Eq + Hash + 'static,
    V: 'static,
    S: BuildHasher + Default + 'static,
{
    type Key = K;
    type Value = V;

    fn get(&self, key: &K) -> Option<&V> {
        HashMap::get(self, key)
    }

    fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        HashMap::get_mut(self, key)
    }

    fn insert(&mut self, key: K, value: V) -> Option<V> {
        HashMap::insert(self, key, value)
    }

    fn remove(&mut self, key: &K) -> Option<V> {
        HashMap::remove(self, key)
    }

    fn len(&self) -> usize {
        HashMap::len(self)
    }

    fn keys(&self) -> Vec<K> {
        HashMap::keys(self).cloned().collect()
    }

    fn extract(&mut self, keep: &mut dyn FnMut(&K, &V) -> bool) -> Vec<(K, V)> {
        self.extract_if(|k, v| !keep(k, v)).collect()
    }

    fn into_entries(self) -> Vec<(K, V)> {
        self.into_iter().collect()
    }
}

impl<K, V> sealed::Sealed for BTreeMap<K, V> {}

impl<K, V> Map for BTreeMap<K, V>
where
    K: Clone + Ord + Hash + 'static,
    V: 'static,
{
    type Key = K;
    type Value = V;

    fn get(&self, key: &K) -> Option<&V> {
        BTreeMap::get(self, key)
    }

    fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        BTreeMap::get_mut(self, key)
    }

    fn insert(&mut self, key: K, value: V) -> Option<V> {
        BTreeMap::insert(self, key, value)
    }

    fn remove(&mut self, key: &K) -> Option<V> {
        BTreeMap::remove(self, key)
    }

    fn len(&self) -> usize {
        BTreeMap::len(self)
    }

    fn keys(&self) -> Vec<K> {
        BTreeMap::keys(self).cloned().collect()
    }

    fn extract(&mut self, keep: &mut dyn FnMut(&K, &V) -> bool) -> Vec<(K, V)> {
        self.extract_if(.., |k, v| !keep(k, v)).collect()
    }

    fn into_entries(self) -> Vec<(K, V)> {
        self.into_iter().collect()
    }
}

/// A key of a map's entry, with its type erased.
pub(crate) struct EntryKey<M: Map>(pub(crate) M::Key);

impl<M: Map> DynKey for EntryKey<M> {
    fn hash64(&self) -> u64 {
        hash64(&self.0)
    }

    fn is(&self, key: &dyn Any) -> bool {
        key.downcast_ref::<M::Key>() == Some(&self.0)
    }

    fn matches(&self, _item: &dyn Any) -> bool {
        false
    }

    fn hash_of(&self, _item: &dyn Any) -> Option<u64> {
        None
    }

    fn find<'a>(&self, _map_node: &Node, map: &'a dyn Any) -> Option<&'a dyn Any> {
        self.scan(map)
    }

    fn scan<'a>(&self, map: &'a dyn Any) -> Option<&'a dyn Any> {
        Some(map.downcast_ref::<M>()?.get(&self.0)? as &dyn Any)
    }

    fn indexed_at(&self, _map_node: &Node) -> Option<usize> {
        None
    }

    fn key_any(&self) -> &dyn Any {
        &self.0
    }

    fn index_insert(&self, _map_node: &Node, _at: usize) -> bool {
        true
    }

    fn index_remove_at(&self, _map_node: &Node, _at: usize) -> bool {
        false
    }

    fn item_type(&self) -> &'static str {
        type_name::<M::Value>()
    }
}

/// The removed entries a write's walk visits, and what they keep when `keep`.
fn removed<M: Map>(entries: Vec<(M::Key, M::Value)>, keep: bool) -> (Removal, Vec<Rc<dyn DynKey>>) {
    if !keep {
        return (Removal::None, Vec::new());
    }
    let mut keys: Vec<Rc<dyn DynKey>> = Vec::with_capacity(entries.len());
    let mut kept = Vec::with_capacity(entries.len());
    for (k, v) in entries {
        let key: Rc<dyn DynKey> = Rc::new(EntryKey::<M>(k));
        keys.push(key.clone());
        kept.push((key, Rc::new(v) as Rc<dyn Any>));
    }
    (Removal::Entries(kept), keys)
}

/// The methods a map's handle gets, reached through `Deref`.
#[repr(transparent)]
pub struct MapMethods<H>(H);

// SAFETY: `MapMethods<H>` is `repr(transparent)` over its one field, an `H`.
#[allow(unsafe_code)]
unsafe impl<K, V, H> crate::fields::HasFields for HashMap<K, V, H> {
    type Fields<X> = MapMethods<X>;
}

// SAFETY: as above.
#[allow(unsafe_code)]
unsafe impl<K, V> crate::fields::HasFields for BTreeMap<K, V> {
    type Fields<X> = MapMethods<X>;
}

impl<S, P, M> MapMethods<Handle<S, P>>
where
    S: Source,
    P: Path<Root = S::Root, Value = M>,
    M: Map,
{
    /// A handle to the value at `key`, present while the map has that key.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn by_key(&self, key: M::Key) -> Handle<S, EntryStep<P, M>> {
        Handle {
            src: self.0.src.clone(),
            path: EntryStep::new(self.0.path.clone(), key, Location::caller()),
        }
    }

    /// The keys, in the map's order, rerunning on a change of membership or a write here or
    /// above.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn keys(&self) -> Vec<M::Key> {
        self.0
            .plain(Location::caller(), Some(Node::track_members), M::keys)
    }

    /// Whether the map has `key`, as [`keys`](Self::keys) tracks.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn contains_key(&self, key: &M::Key) -> bool {
        self.0
            .plain(Location::caller(), Some(Node::track_members), |m| {
                m.get(key).is_some()
            })
    }

    /// The number of entries, as [`keys`](Self::keys) tracks.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn len(&self) -> usize {
        self.0
            .plain(Location::caller(), Some(Node::track_members), M::len)
    }

    /// Whether the map is empty, as [`keys`](Self::keys) tracks.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// A handle to each value, in the map's order, as [`keys`](Self::keys) tracks.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn iter(&self) -> impl Iterator<Item = Handle<S, EntryStep<P, M>>> + use<S, P, M> {
        let this = self.0.clone();
        let site = Location::caller();
        self.keys().into_iter().map(move |key| Handle {
            src: this.src.clone(),
            path: EntryStep::new(this.path.clone(), key, site),
        })
    }

    /// Inserts `value` at `key`. At a new key, a change of membership; at a present key, a
    /// write of that key's value, as `by_key(key).set(value)`.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn insert(&self, key: M::Key, value: M::Value) {
        let at = Location::caller();
        match self
            .0
            .try_read(at, false, |m| m.map(|m| m.get(&key).is_some()))
        {
            Some(true) => self.by_key(key).set_at(value, at),
            Some(false) => {
                self.0.write_with(at, |m, keep| {
                    let keys: Vec<Rc<dyn DynKey>> = if keep {
                        vec![Rc::new(EntryKey::<M>(key.clone()))]
                    } else {
                        Vec::new()
                    };
                    m.insert(key, value);
                    ((), Removal::None, Members::Keys(keys))
                });
            }
            None => {}
        }
    }

    /// Removes the entry at `key`, returning whether there was one. Its key keeps it.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn remove(&self, key: &M::Key) -> bool {
        self.0
            .write_with(Location::caller(), |m, keep| {
                let entries: Vec<_> = m
                    .remove(key)
                    .map(|v| (key.clone(), v))
                    .into_iter()
                    .collect();
                let found = !entries.is_empty();
                let (removal, keys) = removed::<M>(entries, keep);
                (found, removal, Members::Keys(keys))
            })
            .unwrap_or(false)
    }

    /// Removes the entries `keep` rejects. Their keys keep them.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn retain(&self, mut keep: impl FnMut(&M::Key, &M::Value) -> bool) {
        self.0.write_with(Location::caller(), |m, keep_removed| {
            let (removal, keys) = removed::<M>(m.extract(&mut keep), keep_removed);
            ((), removal, Members::Keys(keys))
        });
    }

    /// Removes every entry. Their keys keep them.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn clear(&self) {
        self.retain(|_, _| false);
    }
}

impl<K, V, H> PatchSeal for HashMap<K, V, H> {}

impl<K, V, H> Patch for HashMap<K, V, H>
where
    K: Clone + Eq + Hash + 'static,
    V: Patch,
    H: BuildHasher + Default + 'static,
{
    fn patch_at<S, P>(h: &Handle<S, P>, new: Self, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = Self>,
    {
        by_map_key(h, new, at);
    }
}

impl<K, V> PatchSeal for BTreeMap<K, V> {}

impl<K, V> Patch for BTreeMap<K, V>
where
    K: Clone + Ord + Hash + 'static,
    V: Patch,
{
    fn patch_at<S, P>(h: &Handle<S, P>, new: Self, at: Site)
    where
        S: Source,
        P: Path<Root = S::Root, Value = Self>,
    {
        by_map_key(h, new, at);
    }
}

/// Patches the values both sides have by key, then, if the keys differ, writes the membership
/// in one write: new keys added, missing keys removed and kept.
fn by_map_key<S, P, M>(h: &Handle<S, P>, new: M, at: Site)
where
    S: Source,
    P: Path<Root = S::Root, Value = M>,
    M: Map,
    M::Value: Patch,
{
    let Some(old_keys) = h.try_read(at, false, |old| old.map(M::keys)) else {
        return;
    };
    let old_set: HashSet<&M::Key> = old_keys.iter().collect();
    let mut fresh = Vec::new();
    let mut kept = HashSet::new();
    for (key, value) in new.into_entries() {
        if old_set.contains(&key) {
            let entry = Handle {
                src: h.src.clone(),
                path: EntryStep::new(h.path.clone(), key.clone(), at),
            };
            M::Value::patch_at(&entry.to_rc_field(), value, at);
            kept.insert(key);
        } else {
            fresh.push((key, value));
        }
    }
    let gone: Vec<M::Key> = old_keys
        .iter()
        .filter(|k| !kept.contains(*k))
        .cloned()
        .collect();
    if fresh.is_empty() && gone.is_empty() {
        return;
    }
    h.write_with(at, |m, keep| {
        let mut added: Vec<Rc<dyn DynKey>> = Vec::new();
        for (key, value) in fresh {
            if keep {
                added.push(Rc::new(EntryKey::<M>(key.clone())));
            }
            m.insert(key, value);
        }
        let entries = gone
            .into_iter()
            .filter_map(|k| m.remove(&k).map(|v| (k, v)))
            .collect();
        let (removal, mut keys) = removed::<M>(entries, keep);
        keys.extend(added);
        ((), removal, Members::Keys(keys))
    });
}
