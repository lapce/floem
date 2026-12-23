//! # Floem Reactive
//!
//! [`RwSignal::new_split`](RwSignal::new_split) returns a separated [`ReadSignal`] and [`WriteSignal`] for a variable.
//! An existing `RwSignal` may be converted using [`RwSignal::read_only`](RwSignal::read_only)
//! and [`RwSignal::write_only`](RwSignal::write_only) where necessary, but the reverse is not possible.

#![allow(deprecated)]

mod arc_signal;
mod base;
mod context;
mod delivery_queue;
mod derived;
mod diagnostics;
pub use diagnostics::{Diagnostic, DiagnosticHook, DiagnosticKind, on_diagnostic};
mod effect;
mod effect_writes;
mod emitter;
mod id;
mod impls;
mod memo;
mod memo_counts;
#[doc(hidden)]
pub mod place;
mod rc;
mod read;
mod run_traces;
mod runtime;
mod scope;
mod signal;
mod storage;
mod sync_runtime;
mod trigger;
mod write;

pub use arc_signal::{ArcRwSignal, ArcRwSignalWriteGuard};
pub use base::{BaseSignal, create_base_signal};
pub use context::{Context, provide_context, use_context};
pub use delivery_queue::{ExtSendTrigger, register_ext_trigger};
pub use derived::{DerivedRwSignal, SyncDerivedRwSignal};
pub use effect::{
    Effect, EffectTrait, SignalTracker, UpdaterEffect, batch, create_effect,
    create_stateful_updater, create_updater, untrack,
};
pub use emitter::Emitter;
pub use id::Id as ReactiveId;
pub use memo::{Memo, create_memo};
pub use rc::{RcRwSignal, RcTrigger};
pub use read::{
    LocalReadRef, ReadRef, SignalGet, SignalRead, SignalTrack, SignalWith, SyncReadRef,
};
pub use runtime::Runtime;
pub use scope::{Scope, as_child_of_current_scope, with_scope};
pub use signal::{
    ReadSignal, RwSignal, SyncReadSignal, SyncRwSignal, SyncWriteSignal, WriteSignal,
    create_rw_signal, create_signal,
};
pub use storage::{SyncStorage, UnsyncStorage};
pub use trigger::{Trigger, create_trigger};
pub use write::{LocalWriteRef, SignalUpdate, SignalWrite, SyncWriteRef, WriteRef};

/// For whoever runs a thread's event loop: what other threads hand to the thread's runtime waits
/// here until the loop runs it.
///
/// [`Scope::create_sender`], [`ArcRwSignal`] and [`register_ext_trigger`] queue it. floem runs it
/// in an app. A program that uses this crate alone calls [`host`](deliveries::host) on the thread,
/// keeps what it gives, and calls [`run`](deliveries::run) whenever it is woken.
pub mod deliveries {
    pub use crate::delivery_queue::{Host, host, run, waiting};
}

/// What debug builds count and trace, for a test or a report of an app.
pub mod debug {
    pub use crate::effect_writes::{
        EffectWriteCount, effect_write_counts, write_effect_write_report,
    };
    pub use crate::memo_counts::{MemoCount, memo_counts, write_memo_count_report};
    pub use crate::run_traces::{ObserverKind, ObserverRun, run_trace, write_run_trace};
}

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
