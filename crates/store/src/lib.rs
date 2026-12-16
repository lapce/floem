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
//! ([`Handle::inner`]) or an element of a `Vec` by index ([`Handle::at`]). [`macro@Store`] gives
//! a struct's handles a method per field; [`Handle::subfield`] reaches a field without it.
//! Reaching a path allocates nothing. A path is present when every step exists: the `Option`
//! is `Some` and the index is in range.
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
//!   [`iter`](Handle::iter), [`is_some`](Handle::is_some) and [`is_none`](Handle::is_none).
//!   On an absent path they act as plain reads: the kept value, else the panic.
//! - A read of a whole struct or collection depends on everything under it.
//!
//! ## Writes
//!
//! A write is `set`, `update` or `try_update` on a handle, or a `Vec` operation that adds,
//! removes or reorders elements. A write to an absent path does nothing and reruns nobody;
//! `try_update` returns `None`. After a write to a path P:
//!
//! 1. Readers of P rerun, and readers of every path under P that is present after the write,
//!    and whole readers of every path above P.
//! 2. Readers of P's siblings and the paths under them do not.
//! 3. A path that becomes absent reruns its `try_` readers, not its plain readers. If it or a
//!    path under it has been read, it keeps the value it removed, and plain reads there and
//!    below return it: an `Option`'s inner value keeps its last value, and indices dropped off
//!    a `Vec` keep the removed elements in order. `set` and the `Vec` operations keep values; a
//!    removal inside an `update` closure keeps nothing, and a plain read of such a path panics.
//!    A kept value goes when the path is present again or the store goes. A path that becomes
//!    absent because another element moved into its index (`swap`, `sort_by`, `insert`) keeps
//!    nothing, since a move removes no value.
//! 4. A path that becomes present reruns its plain and `try_` readers.
//! 5. Membership reads rerun on a change of membership or order and on a write to the
//!    collection or `Option` or above it, not on a write inside an element.
//! 6. A membership change of a `Vec` reruns the readers of every index.
//! 7. Every write reruns these readers even when the value is equal.
//! 8. Effects rerun by floem_reactive's flush rule, and a batch reruns each reader once.
//!
//! The `Vec` operations that remove elements return none of them, so that the indices they
//! leave can keep them: read an element before removing it to use it.
//!
//! ## Hazards
//!
//! The store is one value. A write while a `with` closure on the same store runs, or any access
//! while an `update` closure on it runs, panics naming where the store was made and the access
//! in progress.
//!
//! ## One floem_reactive
//!
//! Take floem_store from the same source and revision as floem. Two copies of floem_reactive
//! are two runtimes, and effects in one never rerun on store writes in the other.

#![deny(unsafe_code)]

mod fields;
mod handle;
mod inner;
mod node;
mod path;
mod source;

pub use floem_store_derive::Store;
pub use handle::{Field, Handle, RcField, RcStore, Store};
pub use path::{FieldStep, IndexStep, InnerStep, KeyStep, Path, RootPath};
pub use source::{FieldRoot, RcFieldRoot, RcStoreRoot, Source, StoreRoot};

pub(crate) use handle::disposed;

#[doc(hidden)]
pub mod __private {
    pub use crate::fields::{HasFields, Keyed};
}
