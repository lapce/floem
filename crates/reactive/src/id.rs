use std::hash::{Hash, Hasher};
use std::panic::Location;
use std::sync::atomic::AtomicU64;

use crate::{
    effect::observer_clean_up,
    runtime::{RUNTIME, Runtime},
    signal::SignalState,
    sync_runtime::SYNC_RUNTIME,
};

/// An internal id which can reference a Signal/Effect/Scope.
#[derive(Clone, Copy)]
pub struct Id {
    id: u64,
    /// Where the signal, effect or scope with this id was created. Not part of its identity.
    #[cfg(debug_assertions)]
    created: &'static Location<'static>,
}

impl PartialEq for Id {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Id {}

impl PartialOrd for Id {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Id {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.id.cmp(&other.id)
    }
}

impl Hash for Id {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl std::fmt::Debug for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Id").field(&self.id).finish()
    }
}

impl Id {
    /// Create a new Id that's next in order
    #[cfg_attr(debug_assertions, track_caller)]
    pub(crate) fn next() -> Id {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        Id {
            id: COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            #[cfg(debug_assertions)]
            created: Location::caller(),
        }
    }

    /// The next Id, created at `site` rather than where this is called.
    #[cfg_attr(not(debug_assertions), allow(unused_variables))]
    pub(crate) fn next_at(site: &'static Location<'static>) -> Id {
        #[cfg_attr(not(debug_assertions), allow(unused_mut))]
        let mut id = Id::next();
        #[cfg(debug_assertions)]
        {
            id.created = site;
        }
        id
    }

    /// Where the signal, effect or scope with this id was created.
    #[cfg(debug_assertions)]
    pub(crate) fn created_at(&self) -> &'static Location<'static> {
        self.created
    }

    /// Try to get the Signal that links with this Id
    pub(crate) fn signal(&self) -> Option<SignalState> {
        if Runtime::is_ui_thread() {
            if let Some(sig) = RUNTIME.with(|runtime| runtime.signals.borrow().get(self).cloned()) {
                return Some(sig);
            }
            SYNC_RUNTIME.get_signal(self).map(Into::into)
        } else {
            SYNC_RUNTIME.get_signal(self).map(Into::into)
        }
    }

    /// Try to set the Signal to be linking with this Id
    pub(crate) fn add_signal(&self, signal: SignalState) {
        RUNTIME.with(|runtime| runtime.signals.borrow_mut().insert(*self, signal));
    }

    /// Make this Id a child of the current Scope
    pub(crate) fn set_scope(&self) {
        RUNTIME.with(|runtime| {
            let scope = *runtime.current_scope.borrow();
            runtime
                .children
                .borrow_mut()
                .entry(scope)
                .or_default()
                .insert(*self);
            runtime.parents.borrow_mut().insert(*self, scope);
        });
    }

    /// Dispose only the children of this Id without removing resources tied to the Id itself.
    pub(crate) fn dispose_children(&self) {
        crate::diagnostics::disposing(*self, || {
            if let Ok(subtree) = RUNTIME.try_with(|runtime| runtime.take_subtree(*self, false)) {
                dispose_in_order(subtree);
            }
        });
    }

    /// Dispose the relevant resources that's linking to this Id, and the all the children
    /// and grandchildren.
    pub(crate) fn dispose(&self) {
        if !Runtime::is_ui_thread() || self.held_by_another_thread() {
            // Bounce disposal work to the UI thread so we clean up the correct runtime.
            SYNC_RUNTIME.enqueue_disposals([*self]);
            return;
        }
        self.dispose_here();
    }

    /// Disposes this id on this thread's runtime, as a queued disposal does on the thread it
    /// was queued for; an id this runtime does not hold is left as it is.
    pub(crate) fn dispose_here(&self) {
        struct Disposing;
        impl Drop for Disposing {
            fn drop(&mut self) {
                let _ = RUNTIME.try_with(|runtime| {
                    runtime.disposing.set(runtime.disposing.get() - 1);
                    runtime.deliver_unobserved();
                });
            }
        }
        let _ = RUNTIME.try_with(|runtime| runtime.disposing.set(runtime.disposing.get() + 1));
        let _disposing = Disposing;
        crate::diagnostics::disposing(*self, || self.dispose_on_ui_thread());
    }

    /// Whether another thread's runtime holds this id: it is owned there, or this thread's
    /// runtime does not know it while another app thread runs. With no app registering itself
    /// as the UI thread, every thread counts as one, so this decides where a disposal runs.
    fn held_by_another_thread(&self) -> bool {
        let here = std::thread::current().id();
        match SYNC_RUNTIME.owner(*self) {
            Some(owner) => owner != here,
            None => {
                let known_here = RUNTIME
                    .try_with(|runtime| {
                        runtime.parents.borrow().contains_key(self)
                            || runtime.children.borrow().contains_key(self)
                            || runtime.signals.borrow().contains_key(self)
                            || runtime.effects.borrow().contains_key(self)
                    })
                    .unwrap_or(false);
                !known_here && SYNC_RUNTIME.has_other_app_thread(here)
            }
        }
    }

    fn dispose_on_ui_thread(&self) {
        match RUNTIME.try_with(|runtime| runtime.take_subtree(*self, true)) {
            Ok(subtree) => dispose_in_order(subtree),
            Err(_) => {
                if let Some(signal) = SYNC_RUNTIME.remove_signal(self) {
                    Self::cleanup_signal(Some(signal.into()));
                }
            }
        }
    }

    /// Disposes what this id holds itself, leaving its children to the caller.
    fn dispose_node(&self) {
        let Ok((signal, effect, callback)) = RUNTIME.try_with(|runtime| {
            runtime.scope_contexts.borrow_mut().remove(self);
            runtime.parents.borrow_mut().remove(self);
            (
                runtime.signals.borrow_mut().remove(self),
                runtime.effects.borrow_mut().remove(self),
                runtime.unobserved_callbacks.borrow_mut().remove(self),
            )
        }) else {
            return;
        };
        drop(callback);
        if let Some(effect) = effect {
            let _ = RUNTIME.try_with(|runtime| {
                runtime.forget_observer(*self);
                #[cfg(debug_assertions)]
                runtime.run_traces.forget(*self);
            });
            SYNC_RUNTIME.remove_owner(*self);
            observer_clean_up(&effect.effect);
        }
        let signal = signal.or_else(|| SYNC_RUNTIME.remove_signal(self).map(Into::into));
        Self::cleanup_signal(signal);
    }

    fn cleanup_signal(signal: Option<SignalState>) {
        if let Some(signal) = signal {
            let sync = matches!(signal.value, crate::signal::SignalValue::Sync(_));
            let here = std::thread::current().id();
            for effect_id in signal.subscriber_ids() {
                if sync
                    && SYNC_RUNTIME
                        .owner(effect_id)
                        .is_some_and(|owner| owner != here)
                {
                    SYNC_RUNTIME.enqueue_reader_disposal(
                        effect_id,
                        crate::sync_runtime::ReaderOf {
                            signal: signal.id,
                            #[cfg(debug_assertions)]
                            binds_scope: signal.binds_scope,
                            #[cfg(not(debug_assertions))]
                            binds_scope: false,
                        },
                    );
                    continue;
                }
                crate::diagnostics::disposing_reader(&signal, effect_id);
                // Drop any effect that was subscribed to this signal so it can't linger
                // with dangling dependencies.
                effect_id.dispose_here();
            }
        }
    }
}

/// Disposes a subtree readers first: every effect and memo in it newest first, then every
/// signal and scope newest first, so each reader is dropped while the signals it read are alive.
fn dispose_in_order(subtree: Vec<Id>) {
    let (mut readers, mut rest): (Vec<Id>, Vec<Id>) = RUNTIME
        .try_with(|runtime| {
            let effects = runtime.effects.borrow();
            subtree.iter().partition(|id| effects.contains_key(id))
        })
        .unwrap_or_else(|_| (Vec::new(), subtree));
    readers.sort_unstable_by(|a, b| b.cmp(a));
    rest.sort_unstable_by(|a, b| b.cmp(a));
    for id in readers.into_iter().chain(rest) {
        id.dispose_node();
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use crate::{
        SignalTrack, SignalUpdate, create_effect, create_rw_signal,
        runtime::{RUNTIME, Runtime},
        scope::Scope,
    };

    #[test]
    fn effect_disposed_when_dependency_signal_disposed() {
        let parent = Scope::new();
        let signal_scope = parent.create_child();
        let (signal, setter) = signal_scope.create_signal(0);

        let count = Rc::new(Cell::new(0));
        parent.enter(|| {
            let count = count.clone();
            create_effect(move |_| {
                signal.track();
                count.set(count.get() + 1);
            });
        });

        assert_eq!(count.get(), 1);

        // Disposing the signal's scope should clean up the subscribing effect.
        signal_scope.dispose();

        // Mutations after disposal should not rerun the effect.
        setter.set(1);
        Runtime::drain_pending_work();
        assert_eq!(count.get(), 1);

        // The effect should be removed from the runtime.
        RUNTIME.with(|runtime| assert!(runtime.effects.borrow().is_empty()));
    }

    #[test]
    fn a_disposed_effect_that_read_a_sync_signal_leaves_no_owner_entry() {
        let scope = Scope::new();
        let signal = crate::SyncRwSignal::new_sync(0);
        let effect = Rc::new(Cell::new(None));
        scope.enter(|| {
            let effect = effect.clone();
            create_effect(move |_| {
                signal.track();
                effect.set(RUNTIME.with(|r| r.current_effect.borrow().as_ref().map(|e| e.id())));
            });
        });
        let effect = effect.get().expect("the effect ran");
        assert!(
            crate::sync_runtime::SYNC_RUNTIME.owner(effect).is_some(),
            "no owner entry while the effect lives"
        );
        scope.dispose();
        assert_eq!(
            crate::sync_runtime::SYNC_RUNTIME.owner(effect),
            None,
            "the effect's owner entry after its scope was disposed"
        );
    }

    #[test]
    fn signals_created_by_effect_are_disposed_with_effect() {
        let parent = Scope::new();
        let dep_scope = parent.create_child();
        let (dep_signal, dep_setter) = dep_scope.create_signal(0);

        let created_signal = Rc::new(std::cell::RefCell::new(None));
        let run_count = Rc::new(Cell::new(0));

        parent.enter(|| {
            let created_signal = created_signal.clone();
            let run_count = run_count.clone();
            create_effect(move |_| {
                dep_signal.track();
                run_count.set(run_count.get() + 1);
                if created_signal.borrow().is_none() {
                    created_signal.replace(Some(create_rw_signal(0)));
                }
            });
        });

        assert_eq!(run_count.get(), 1);
        let inner_signal = created_signal.borrow().expect("signal created");
        assert!(inner_signal.id().signal().is_some());

        // Dispose the dependency scope; the effect should be disposed and clean up its children.
        dep_scope.dispose();
        Runtime::drain_pending_work();

        // Mutating the dependency after disposal should do nothing.
        dep_setter.set(1);
        Runtime::drain_pending_work();
        assert_eq!(run_count.get(), 1);

        assert!(inner_signal.id().signal().is_none());
        RUNTIME.with(|runtime| assert!(runtime.effects.borrow().is_empty()));
    }

    #[test]
    fn disposing_scope_drops_signals_and_effects() {
        let scope = Scope::new();
        let (signal, setter) = scope.create_signal(0);
        let signal_id = signal.id();

        let run_count = Rc::new(Cell::new(0));
        scope.enter(|| {
            let run_count = run_count.clone();
            create_effect(move |_| {
                signal.track();
                run_count.set(run_count.get() + 1);
            });
        });

        // Sanity: effect ran and runtime holds signal/effect.
        assert_eq!(run_count.get(), 1);
        RUNTIME.with(|runtime| {
            assert!(runtime.signals.borrow().contains_key(&signal_id));
            assert_eq!(runtime.effects.borrow().len(), 1);
            assert!(runtime.children.borrow().get(&scope.0).is_some());
        });

        // Dispose the scope; both signal and effect should be cleaned up.
        scope.dispose();
        Runtime::drain_pending_work();

        setter.set(1);
        Runtime::drain_pending_work();
        assert_eq!(run_count.get(), 1);

        RUNTIME.with(|runtime| {
            assert!(runtime.signals.borrow().get(&signal_id).is_none());
            assert!(runtime.effects.borrow().is_empty());
            assert!(runtime.children.borrow().get(&scope.0).is_none());
        });
    }

    #[test]
    fn set_parent_reparents_scope() {
        // Create two independent scopes (simulating eager construction)
        let parent = Scope::new();
        let child = Scope::new();

        // Initially child has no parent
        assert!(child.parent().is_none());

        // Re-parent child under parent
        child.set_parent(parent);

        // Verify parent relationship
        assert_eq!(child.parent().map(|s| s.0), Some(parent.0));

        // Verify child is in parent's children set
        RUNTIME.with(|runtime| {
            let children = runtime.children.borrow();
            let parent_children = children
                .get(&parent.0)
                .expect("parent should have children");
            assert!(parent_children.contains(&child.0));
        });
    }

    #[test]
    fn set_parent_disposes_with_new_parent() {
        let parent = Scope::new();
        let child = Scope::new();

        // Create a signal in the child scope
        let signal = child.create_rw_signal(42);
        let signal_id = signal.id();

        // Re-parent child under parent
        child.set_parent(parent);

        // Signal should still exist
        assert!(signal_id.signal().is_some());

        // Dispose parent - should also dispose child and its signal
        parent.dispose();
        Runtime::drain_pending_work();

        // Signal should be cleaned up
        assert!(signal_id.signal().is_none());
    }

    #[test]
    fn set_parent_removes_from_old_parent() {
        let old_parent = Scope::new();
        let new_parent = Scope::new();
        let child = old_parent.create_child();

        // Verify initial parent
        assert_eq!(child.parent().map(|s| s.0), Some(old_parent.0));

        // Re-parent to new parent
        child.set_parent(new_parent);

        // Verify new parent
        assert_eq!(child.parent().map(|s| s.0), Some(new_parent.0));

        // Verify removed from old parent's children
        RUNTIME.with(|runtime| {
            let children = runtime.children.borrow();
            if let Some(old_children) = children.get(&old_parent.0) {
                assert!(!old_children.contains(&child.0));
            }
        });

        // Verify added to new parent's children
        RUNTIME.with(|runtime| {
            let children = runtime.children.borrow();
            let new_children = children
                .get(&new_parent.0)
                .expect("new parent should have children");
            assert!(new_children.contains(&child.0));
        });
    }

    #[test]
    fn an_effects_cleanup_reads_the_signal_created_before_it_in_its_scope() {
        use crate::{Effect, RwSignal, SignalGet};

        struct ReadsOnDrop(RwSignal<u32>, Rc<Cell<u32>>);
        impl Drop for ReadsOnDrop {
            fn drop(&mut self) {
                if self.0.try_get_untracked().is_none() {
                    self.1.set(self.1.get() + 1);
                }
            }
        }

        let missed = Rc::new(Cell::new(0));
        let scope = Scope::new();
        scope.enter(|| {
            for i in 0..200 {
                let signal = RwSignal::new(i);
                let missed = missed.clone();
                Effect::new(move |_| {
                    signal.track();
                    ReadsOnDrop(signal, missed.clone())
                });
            }
        });
        scope.dispose();
        assert_eq!(
            missed.get(),
            0,
            "cleanups that found their signal already disposed"
        );
    }

    #[test]
    fn an_effect_in_a_child_scope_reads_a_signal_its_parent_made_later_until_it_is_dropped() {
        use crate::{Effect, RwSignal, SignalGet};

        struct ReadsOnDrop(RwSignal<u32>, Rc<Cell<Option<bool>>>);
        impl Drop for ReadsOnDrop {
            fn drop(&mut self) {
                self.1.set(Some(self.0.try_get_untracked().is_some()));
            }
        }

        let alive = Rc::new(Cell::new(None));
        let parent = Scope::new();
        let child = parent.create_child();
        let signal = parent.enter(|| RwSignal::new(1));
        child.enter(|| {
            let alive = alive.clone();
            Effect::new(move |_| {
                signal.track();
                ReadsOnDrop(signal, alive.clone())
            });
        });
        parent.dispose();
        assert_eq!(
            alive.get(),
            Some(true),
            "the signal when the effect's value dropped"
        );
    }

    /// Checks, when dropped, that every signal it holds is still alive.
    struct ChecksOnDrop(Vec<crate::RwSignal<u32>>, Rc<Cell<u32>>);
    impl Drop for ChecksOnDrop {
        fn drop(&mut self) {
            use crate::SignalGet;
            let dead = self
                .0
                .iter()
                .filter(|signal| signal.try_get_untracked().is_none())
                .count();
            self.1.set(self.1.get() + dead as u32);
        }
    }

    /// A small deterministic generator, so each seed builds the same tree every run.
    struct XorShift(u64);
    impl XorShift {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    /// Builds a random tree under `root`, adding each node to a random scope made so far, so a
    /// scope can gain readers after its parent made more signals. Each reader reads a random few
    /// of the signals made so far in its scope and its ancestors, and checks them when its value
    /// or closure drops.
    fn build(root: Scope, rng: &mut XorShift, dead: &Rc<Cell<u32>>) {
        use crate::{Effect, Memo, RwSignal};
        // Each scope, with its parent's index and depth, and the signals made in it.
        let mut scopes = vec![(root, None::<usize>, 0u32)];
        let mut signals: Vec<Vec<RwSignal<u32>>> = vec![Vec::new()];
        for _ in 0..rng.below(40) {
            let at = rng.below(scopes.len() as u64) as usize;
            let (scope, _, depth) = scopes[at];
            let mut visible = Vec::new();
            let mut current = Some(at);
            while let Some(i) = current {
                visible.extend(signals[i].iter().copied());
                current = scopes[i].1;
            }
            let mut read = Vec::new();
            for _ in 0..rng.below(4) {
                if !visible.is_empty() {
                    read.push(visible[rng.below(visible.len() as u64) as usize]);
                }
            }
            match if depth < 3 {
                rng.below(4)
            } else {
                rng.below(3)
            } {
                0 => {
                    let dead = dead.clone();
                    scope.enter(|| {
                        Effect::new(move |_| {
                            for signal in &read {
                                signal.track();
                            }
                            ChecksOnDrop(read.clone(), dead.clone())
                        })
                    });
                }
                1 => {
                    let guard = ChecksOnDrop(read.clone(), dead.clone());
                    scope.enter(|| {
                        Memo::new(move |_| {
                            let _ = &guard;
                            for signal in &read {
                                signal.track();
                            }
                            0
                        })
                    });
                }
                2 => signals[at].push(scope.enter(|| RwSignal::new(0))),
                _ => {
                    scopes.push((scope.create_child(), Some(at), depth + 1));
                    signals.push(Vec::new());
                }
            }
        }
    }

    #[test]
    fn disposing_a_scope_drops_every_reader_while_the_signals_it_read_are_alive() {
        for seed in 1..=1000u64 {
            let dead = Rc::new(Cell::new(0));
            let mut rng = XorShift(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let root = Scope::new();
            build(root, &mut rng, &dead);
            root.dispose();
            assert_eq!(dead.get(), 0, "reads of disposed signals, seed {seed}");
        }
    }

    #[test]
    fn disposing_a_scope_drops_its_readers_newest_first_then_its_signals_newest_first() {
        use crate::{Effect, Memo, RwSignal};

        struct Recorded(&'static str, Rc<std::cell::RefCell<Vec<&'static str>>>);
        impl Drop for Recorded {
            fn drop(&mut self) {
                self.1.borrow_mut().push(self.0);
            }
        }

        let dropped = Rc::new(std::cell::RefCell::new(Vec::new()));
        let recorded = |name| Recorded(name, dropped.clone());
        let parent = Scope::new();
        let child = parent.create_child();
        let effect = |scope: Scope, name: &'static str| {
            let value = std::cell::Cell::new(Some(recorded(name)));
            scope.enter(|| Effect::new(move |_| value.take()));
        };
        parent.enter(|| RwSignal::new(recorded("parent signal 1")));
        effect(parent, "parent effect 1");
        child.enter(|| RwSignal::new(recorded("child signal")));
        child.enter(|| {
            let guard = recorded("child memo");
            Memo::new(move |_| {
                let _ = &guard;
                0
            })
        });
        effect(child, "child effect");
        parent.enter(|| RwSignal::new(recorded("parent signal 2")));
        effect(parent, "parent effect 2");
        parent.dispose();
        assert_eq!(
            *dropped.borrow(),
            [
                "parent effect 2",
                "child effect",
                "child memo",
                "parent effect 1",
                "parent signal 2",
                "child signal",
                "parent signal 1",
            ]
        );
    }

    #[test]
    fn disposing_a_signal_tears_its_readers_down_in_creation_order() {
        use crate::{Effect, RwSignal};

        struct Recorded(u32, Rc<std::cell::RefCell<Vec<u32>>>);
        impl Drop for Recorded {
            fn drop(&mut self) {
                self.1.borrow_mut().push(self.0);
            }
        }

        for seed in 1..=100u64 {
            let mut rng = XorShift(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let dropped = Rc::new(std::cell::RefCell::new(Vec::new()));
            let owner = Scope::new();
            let signal = owner.enter(|| RwSignal::new(0));
            let readers = Scope::new();
            let count = 2 + rng.below(30) as u32;
            for label in 0..count {
                if rng.below(2) == 0 {
                    Scope::new().enter(|| RwSignal::new(0));
                }
                let dropped = dropped.clone();
                readers.enter(|| {
                    Effect::new(move |_| {
                        signal.track();
                        Recorded(label, dropped.clone())
                    })
                });
            }
            owner.dispose();
            assert_eq!(
                *dropped.borrow(),
                (0..count).collect::<Vec<_>>(),
                "seed {seed}"
            );
            readers.dispose();
        }
    }
}
