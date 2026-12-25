//! # floem_store
//!
//! A store for structured app state: one value, read and written through handles that name a
//! path into it, where a write reruns the readers of what changed and not of its siblings.
//!
//! ```
//! use floem_reactive::{Effect, SignalGet, SignalUpdate};
//! use floem_store::Store;
//!
//! #[derive(Store)]
//! struct Settings {
//!     volume: u8,
//!     theme: Option<String>,
//! }
//!
//! let store = Store::new(Settings { volume: 3, theme: None });
//! let (volume, theme) = (store.volume(), store.theme());
//!
//! Effect::new(move |_| println!("volume {}", volume.get()));
//! theme.set(Some("dark".into())); // the volume effect does not rerun
//! volume.update(|v| *v += 1);
//! assert_eq!(theme.inner().get(), "dark");
//! ```
//!
//! ## Stores and handles
//!
//! [`Store::new`] makes a `Copy` store owned by the current scope and disposed with it, as an
//! `RwSignal` is. [`RcStore::new`] makes a `Clone` store that lives while any clone of it or
//! handle reached from it lives; [`RcStore::to_store`] gives a `Store` of the same data, owned
//! by the current scope, that keeps it alive at least as long as that scope.
//!
//! A handle names a path from the store's root: a struct field, the value inside an `Option`
//! ([`Handle::inner`]), an element of a `Vec` by index ([`Handle::at`]), an item of a keyed
//! `Vec` by its key ([`Handle::by_key`], see [Keys](#keys)) or a map's value by its key
//! ([`MapMethods::by_key`], see [Maps](#maps)). [`macro@Store`] gives
//! a struct's handles a method per field; [`Handle::subfield`] reaches a field without it.
//! Reaching a path allocates nothing. A path is present when every step exists: the `Option`
//! is `Some`, the index is in range and an item or map entry has the key.
//!
//! Handles reached from a `Store` are `Copy`; handles reached from an `RcStore` are `Clone`
//! and keep it alive. [`to_field`](Handle::to_field) gives a [`Field`], `Copy` and owned by the
//! current scope, and [`to_rc_field`](Handle::to_rc_field) an [`RcField`], `Clone` and keeping
//! the store alive: use them to name a handle's type. Floem's views that take a signal bound on
//! `Copy`, such as `Checkbox::new_rw`, take a `Store` handle directly, and an `RcStore` handle
//! after `to_field()`.
//!
//! Handles implement floem_reactive's `SignalGet`, `SignalWith`, `SignalTrack` and
//! `SignalUpdate`, each method acting on the handle's path; `id()` is one id per store. They do
//! not implement `SignalRead` or `SignalWrite`: a borrow guard held across other code would hold
//! the whole store.
//!
//! After the store is disposed or dropped, handles act as a disposed signal's: `try_` reads
//! return `None`, plain reads panic naming where the store was made, and writes do nothing.
//! Effects that read the store are disposed with it.
//!
//! ## Reads
//!
//! - Plain reads (`get`, `with`, `track`) depend on the path's value. On an absent path they
//!   return the value the path kept (rule 3 below), and panic where it kept none, naming the
//!   missing step and where it was reached.
//! - `try_get` and `try_with` depend on the value and on the path's presence, and return `None`
//!   when it is absent.
//! - Membership reads depend on which elements exist and in what order, or on the `Option`'s
//!   variant, not on element values: [`len`](Handle::len), [`is_empty`](Handle::is_empty),
//!   [`iter`](Handle::iter), [`keys`](Handle::keys), [`contains_key`](Handle::contains_key),
//!   [`is_some`](Handle::is_some) and [`is_none`](Handle::is_none), and a map's
//!   [`len`](MapMethods::len), [`is_empty`](MapMethods::is_empty), [`iter`](MapMethods::iter),
//!   [`keys`](MapMethods::keys) and [`contains_key`](MapMethods::contains_key).
//!   On an absent path they act as plain reads: the kept value, else the panic.
//! - A read of a whole struct or collection depends on everything under it.
//!
//! ## Writes
//!
//! A write is `set`, `update` or `try_update` on a handle, a `Vec` operation that adds, removes
//! or reorders elements, or a map operation that inserts or removes entries. A write to an
//! absent path does nothing and reruns nobody; `try_update` returns `None`. After a write to a
//! path P:
//!
//! 1. Readers of P rerun, and readers of every path under P that is present after the write,
//!    and whole readers of every path above P.
//! 2. Readers of P's siblings and the paths under them do not.
//! 3. A path that becomes absent reruns its `try_` readers, not its plain readers. If it or a
//!    path under it has been read, it keeps the value it removed, and plain reads there and
//!    below return it: an `Option`'s inner value, a removed key's item and a removed map key's
//!    value keep their last value, and indices dropped off a `Vec` keep the removed elements in
//!    order. `set` and the `Vec` and map operations keep values; a removal inside an `update`
//!    closure keeps nothing, and a plain read of such a path panics. A kept value goes when the
//!    path is present again, or when nothing reads the path or any path under it (see
//!    [Memory](#memory)). A path that becomes absent because another element moved into its
//!    index (`swap`, `sort_by`, `insert`) keeps nothing, since a move removes no value.
//! 4. A path that becomes present reruns its plain and `try_` readers.
//! 5. Membership reads rerun on a change of membership or order and on a write to the
//!    collection or `Option` or above it, not on a write inside an element.
//! 6. On a keyed `Vec`, adding, removing or reordering items reruns no reader of an item whose
//!    key stays present. Writing an item's key field re-keys it: the old key becomes absent,
//!    the new one present, and until nothing reads the old key its plain reads return the item
//!    under its new key. On a map, inserting or removing a key reruns no reader of another
//!    key, and `insert` at a present key is a write of that key's value.
//! 7. A membership change of a `Vec` reruns the readers of the indices whose value it changed,
//!    by operation: `push` the new index; `pop` and `truncate` the removed ones; `insert(i)`
//!    and `remove(i)` (and `remove_by_key`) index `i` to the end; `swap(i, j)` `i` and `j`;
//!    `sort_by` the indices whose element moved; `retain` the first removed index to the end;
//!    `clear`, `set` and `update` every index; `patch` the indices it changed. This holds for
//!    `at` handles on a keyed `Vec` too; its key handles follow rule 6.
//! 8. Every write reruns these readers even when the value is equal. [`patch`](Handle::patch)
//!    makes only the writes a change needs.
//! 9. Effects rerun by floem_reactive's flush rule, and a batch reruns each reader once.
//!
//! The `Vec` operations that remove elements return none of them, so that the indices they
//! leave can keep them: read an element before removing it to use it.
//!
//! ## Keys
//!
//! `#[store(key)]` on one field of a deriving struct makes it the type's key; the field's type
//! must be `Clone + Eq + Hash`. A `Vec` of that type, anywhere in a store, gains
//! [`by_key`](Handle::by_key), [`keys`](Handle::keys), [`contains_key`](Handle::contains_key)
//! and [`remove_by_key`](Handle::remove_by_key) beside the index operations. `by_key` finds
//! the item in constant time.
//!
//! An index names a position, so its handle reaches whatever element is there after a move. A
//! key names an item, so its handle follows the item across moves, and its readers rerun only
//! when the item itself changes (rule 6): reach list rows by key.
//!
//! While the item at an index is the one a key finds, the two handles, and the paths under
//! them, name one value: a write through either reruns the readers through both, at every
//! keyed level of a path. A write that re-keys the item leaves the old key to rule 6. Under
//! duplicate keys, a later duplicate's index is not an alias of its key.
//!
//! ```
//! use floem_reactive::{SignalGet, SignalUpdate};
//! use floem_store::Store;
//!
//! #[derive(Store, Clone)]
//! struct Todo {
//!     #[store(key, rename = key)]
//!     id: u32,
//!     title: String,
//! }
//!
//! let todos = Store::new(vec![
//!     Todo { id: 1, title: "one".into() },
//!     Todo { id: 2, title: "two".into() },
//! ]);
//! let two = todos.by_key(2);
//! todos.swap(0, 1);
//! assert_eq!(two.title().get(), "two");
//! assert!(todos.remove_by_key(&1));
//! assert_eq!(todos.keys(), vec![2]);
//! ```
//!
//! ## Maps
//!
//! A `HashMap` (with a hasher that is `Default`) or `BTreeMap` value, anywhere in a store,
//! gains [`by_key`](MapMethods::by_key), [`keys`](MapMethods::keys),
//! [`contains_key`](MapMethods::contains_key), [`len`](MapMethods::len),
//! [`is_empty`](MapMethods::is_empty), [`iter`](MapMethods::iter) (in the map's order),
//! [`insert`](MapMethods::insert), [`remove`](MapMethods::remove),
//! [`retain`](MapMethods::retain) and [`clear`](MapMethods::clear). The key type must be
//! `Clone + Eq + Hash`, and `Ord` for a `BTreeMap`. A map key is an item key for rules 3 and
//! 6: a removed value is kept for its readers, and its key's handles reach a value that
//! derives `Store` field by field, as a keyed `Vec`'s items do. `by_key` adds an [`EntryStep`],
//! as a keyed `Vec`'s adds a [`KeyStep`].
//!
//! ```
//! use std::collections::BTreeMap;
//!
//! use floem_reactive::{Effect, SignalGet};
//! use floem_store::Store;
//!
//! #[derive(Store, Clone)]
//! struct User {
//!     name: String,
//! }
//!
//! let users = Store::new(BTreeMap::from([(7, User { name: "ann".into() })]));
//! let ann = users.by_key(7);
//! Effect::new(move |_| println!("{}", ann.name().get()));
//! // Adds key 9; the effect does not rerun.
//! users.insert(9, User { name: "bo".into() });
//! assert_eq!(users.keys(), vec![7, 9]);
//! // Removes key 7, which keeps its value while the effect reads it.
//! assert!(users.remove(&7));
//! assert_eq!(ann.name().get(), "ann");
//! ```
//!
//! ## Patch
//!
//! [`patch`](Handle::patch) takes a new value for a path and writes only what differs from the
//! stored one, by the rules above for each path it writes, in one batch: a reader of several
//! changed paths reruns once, and patching an equal value reruns nobody. A patch of an absent
//! path does nothing.
//!
//! - Leaves compare with `PartialEq`. The leaf types are the integer and float types, `bool`,
//!   `char`, `String` and `()`. A float holding NaN is unequal to itself, so it is always
//!   written.
//! - A struct deriving `Store` patches field by field, each field by the first that applies:
//!   its own `patch`, else whole by `PartialEq`, else always written.
//! - An `Option` patches its inner value while both sides are `Some`. `Some` to `None` removes
//!   it, keeping it as rule 3 says, and `None` to `Some` makes it present.
//! - A keyed `Vec` patches the items both sides have by key, in place. If the keys or their
//!   order differ, one write then adds the new keys, removes the missing ones (kept, as rule 3
//!   says) and moves the rest, which rule 6 treats as a membership change.
//! - A map patches the values both sides have by key, in place. If the keys differ, one write
//!   then adds the new keys and removes the missing ones (kept, as rule 3 says).
//! - Any other `Vec` patches its common length by index, then adds or removes the tail in one
//!   write.
//!
//! - Types that hold themselves through a `Vec` or a map, directly or through other structs,
//!   patch the same way at any depth. `Box` is not compared part by part, so an
//!   `Option<Box<Self>>` field patches whole.
//!
//! These types implement [`Patch`], which only floem_store and the derive implement. A handle
//! to a value of another type has no `patch`; `set` it.
//!
//! ```
//! use floem_reactive::{Effect, SignalGet};
//! use floem_store::Store;
//!
//! #[derive(Store, Clone)]
//! struct Todo {
//!     #[store(key, rename = key)]
//!     id: u32,
//!     title: String,
//! }
//!
//! let todos = Store::new(vec![Todo { id: 1, title: "one".into() }]);
//! let one = todos.by_key(1);
//! Effect::new(move |_| println!("{}", one.title().get()));
//! // Adds item 2; item 1's title is equal, so its effect does not rerun.
//! todos.patch(vec![
//!     Todo { id: 1, title: "one".into() },
//!     Todo { id: 2, title: "two".into() },
//! ]);
//! ```
//!
//! ## Memory
//!
//! A path that nothing reads, at it or under it, is released once its last reader goes: its
//! reactive state, and for an absent path the value it kept. A present path's value stays in
//! the store, and a later read makes its reactive state again, so a path whose last reader went
//! while it was present keeps nothing when it later becomes absent. Writes and untracked reads
//! make no reactive state, so key churn does not grow the store. A write costs time in proportion
//! to the paths read under what it writes and to the length of a `Vec` it changes; the paths read
//! elsewhere cost it nothing.
//!
//! A keyed `Vec`'s key index is part of the `Vec`'s value: made on its first use by key and
//! kept while the `Vec` is present, read or not.
//!
//! ## Hazards
//!
//! The store is one value. A write while a `with` closure on the same store runs, or any access
//! while an `update` closure on it runs, panics naming where the store was made and the access
//! in progress.
//!
//! Two items with one key: access by that key finds the first, and debug builds log one error,
//! through `tracing`, naming the type. A reader of [`by_key`](Handle::by_key) may keep the item
//! it found until it reruns, while a write through a `by_key` handle goes to the item a fresh
//! lookup finds.
//!
//! ## One floem_reactive
//!
//! Take floem_store from the same source and revision as floem. Two copies of floem_reactive
//! are two runtimes, and effects in one never rerun on store writes in the other.

#![deny(unsafe_code)]

mod fields;
mod handle;
mod inner;
mod map;
mod node;
mod patch;
mod path;
mod source;

pub use floem_store_derive::Store;
pub use handle::{Field, Handle, RcField, RcStore, Store};
pub use map::MapMethods;
pub use patch::Patch;
pub use path::{EntryStep, FieldStep, IndexStep, InnerStep, KeyStep, Path, RootPath};
pub use source::{FieldRoot, RcFieldRoot, RcStoreRoot, Source, StoreRoot};

pub(crate) use handle::disposed;

#[doc(hidden)]
pub mod __private {
    pub use crate::fields::{HasFields, Keyed};
    pub use crate::map::Map;
    pub use crate::patch::{ByEq, ByPatch, ByWrite, Patch, PatchSeal, Tier, by_key};
}

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
