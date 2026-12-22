//! # Floem Reactive
//!
//! [`RwSignal::new_split`](RwSignal::new_split) returns a separated [`ReadSignal`] and [`WriteSignal`] for a variable.
//! An existing `RwSignal` may be converted using [`RwSignal::read_only`](RwSignal::read_only)
//! and [`RwSignal::write_only`](RwSignal::write_only) where necessary, but the reverse is not possible.

#![allow(deprecated)]

mod base;
mod context;
mod derived;
mod diagnostics;
pub use diagnostics::{Diagnostic, DiagnosticHook, DiagnosticKind, on_diagnostic};
mod effect;
mod effect_writes;
pub use effect_writes::{EffectWriteCount, effect_write_counts, write_effect_write_report};
mod emitter;
mod id;
mod impls;
mod memo;
mod memo_counts;
#[doc(hidden)]
pub mod place;
pub use memo_counts::{MemoCount, memo_counts, write_memo_count_report};
mod rc;
mod read;
mod run_traces;
pub use run_traces::{ObserverKind, ObserverRun, run_trace, write_run_trace};
mod runtime;
mod scope;
mod signal;
mod storage;
mod sync_runtime;
mod trigger;
mod write;

pub use base::{BaseSignal, SyncBaseSignal, create_base_signal};
pub use context::{Context, provide_context, use_context};
pub use derived::{
    DerivedRwSignal, SyncDerivedRwSignal, create_derived_rw_signal, create_sync_derived_rw_signal,
};
pub use effect::{
    Effect, EffectTrait, SignalTracker, UpdaterEffect, batch, create_effect,
    create_stateful_updater, create_tracker, create_updater, untrack,
};
pub use emitter::Emitter;
pub use id::Id as ReactiveId;
pub use memo::{Memo, create_memo};
pub use rc::{RcRwSignal, RcTrigger};
pub use read::{ReadRef, SignalGet, SignalRead, SignalTrack, SignalWith};
pub use runtime::Runtime;
pub use scope::{Scope, as_child_of_current_scope, with_scope};
pub use signal::{
    ReadSignal, RwSignal, SyncReadSignal, SyncRwSignal, SyncWriteSignal, WriteSignal,
    create_rw_signal, create_signal,
};
pub use trigger::{Trigger, create_trigger};
pub use write::{SignalUpdate, SignalWrite, WriteRef};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
