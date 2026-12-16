use std::cell::RefCell;
use std::rc::{Rc, Weak};

use floem_reactive::{RwSignal, Scope, SignalUpdate, SignalWith};

use crate::animate::RepeatMode;
use crate::message::{drop_window_requests, hold_window_requests, release_window_requests};
use crate::style::recalc::StyleReason;
use crate::view::{AnyView, ViewId};

/// Replaces one `ParentView` call's children on each rerun: the views being replaced play their
/// remove animations and stay until those end, then the newest views go in and play their create
/// animations.
#[derive(Clone)]
pub(crate) struct ChildReplacer(Rc<RefCell<Replacement>>);

struct Replacement {
    parent: ViewId,
    call: usize,
    /// The scope of the views the call shows and that are not leaving.
    current: Option<Scope>,
    /// While the views the call shows are leaving: their scope and how many remove animations
    /// have yet to end.
    leaving: Option<(Scope, u16)>,
    /// Built while views were leaving, to go in when they have left.
    waiting: Option<Waiting>,
}

/// Views built while others were leaving, kept in view storage with no parent so the update
/// messages they send reach them. Their ids live in a signal of their own scope, so disposing that
/// scope, by a newer rerun or with the call, removes them unattached.
struct Waiting {
    views: RwSignal<UnattachedViews>,
    scope: Scope,
}

impl Waiting {
    fn new(owner: ViewId, views: Vec<AnyView>, scope: Scope) -> Self {
        let ids: Vec<ViewId> = views
            .into_iter()
            .map(|view| {
                let id = view.id();
                id.set_view(view);
                id
            })
            .collect();
        hold_window_requests(owner, &ids);
        Waiting {
            views: scope.create_local_rw_signal(UnattachedViews(ids)),
            scope,
        }
    }

    fn ids(&self) -> Vec<ViewId> {
        self.views
            .try_with_untracked(|v| v.map(|v| v.0.clone()).unwrap_or_default())
    }

    fn take(self) -> (Vec<ViewId>, Scope) {
        let views = self
            .views
            .try_update(|v| std::mem::take(&mut v.0))
            .unwrap_or_default();
        (views, self.scope)
    }
}

struct UnattachedViews(Vec<ViewId>);

impl Drop for UnattachedViews {
    fn drop(&mut self) {
        for id in self.0.drain(..) {
            drop_window_requests(id);
            id.request_remove_views(vec![id]);
        }
    }
}

impl ChildReplacer {
    pub(crate) fn new(parent: ViewId, call: usize) -> Self {
        ChildReplacer(Rc::new(RefCell::new(Replacement {
            parent,
            call,
            current: None,
            leaving: None,
            waiting: None,
        })))
    }

    /// The call's first build, shown at once with none of its animations played, was built in
    /// `scope`.
    pub(crate) fn first_built(&self, scope: Scope) {
        self.0.borrow_mut().current = Some(scope);
    }

    /// Replaces the call's views with `views`, built in `scope`.
    pub(crate) fn replace(&self, views: Vec<AnyView>, scope: Scope) {
        let mut this = self.0.borrow_mut();
        let waiting = Waiting::new(this.parent, views, scope);
        if this.leaving.is_some() {
            this.parent.set_child_call_waiting(this.call, waiting.ids());
            let replaced = this.waiting.replace(waiting);
            drop(this);
            if let Some(replaced) = replaced {
                for id in replaced.ids() {
                    id.run_cleanup();
                }
                replaced.scope.dispose();
            }
            return;
        }
        let shown = this.parent.child_call_children(this.call);
        let shown_scope = this.current.take();
        let remaining = match shown_scope {
            Some(shown_scope) => {
                let weak = Rc::downgrade(&self.0);
                shown.iter().fold(0, |n, &view| {
                    n + start_remove_animations(view, shown_scope, &weak)
                })
            }
            None => 0,
        };
        if remaining == 0 {
            drop(this);
            self.attach(shown_scope, waiting);
        } else {
            this.leaving = Some((shown_scope.expect("counted under a scope"), remaining));
            this.parent.set_child_call_waiting(this.call, waiting.ids());
            this.waiting = Some(waiting);
        }
    }

    /// Disposes `old_scope`, removes the views the call shows and attaches `waiting`'s views in
    /// their place.
    fn attach(&self, old_scope: Option<Scope>, waiting: Waiting) {
        let (parent, call) = {
            let this = self.0.borrow();
            (this.parent, this.call)
        };
        if let Some(old_scope) = old_scope {
            for id in parent.child_call_children(call) {
                id.run_cleanup();
            }
            old_scope.dispose();
        }
        parent.set_child_call_waiting(call, Vec::new());
        let (ids, scope) = waiting.take();
        self.0.borrow_mut().current = Some(scope);
        let old = parent.set_child_call_children(call, ids.clone());
        parent.request_remove_views(old);
        release_window_requests(&ids);
        // Queued after the set-ups the new views queued when built, so their subtrees are
        // attached by the time it runs.
        parent.setup_reactive_children_deferred(move || {
            for id in ids.into_iter().filter(ViewId::is_valid) {
                start_create_animations(id);
            }
        });
        parent.request_all();
    }

    /// One remove animation of the leaving views has ended; after the last, the waiting views go
    /// in at the next update.
    fn animation_ended(this: &Rc<RefCell<Replacement>>) {
        let parent = {
            let mut state = this.borrow_mut();
            let Some((_, remaining)) = state.leaving.as_mut() else {
                return;
            };
            *remaining = remaining.saturating_sub(1);
            if *remaining > 0 {
                return;
            }
            state.parent
        };
        let weak = Rc::downgrade(this);
        parent.setup_reactive_children_deferred(move || {
            let Some(this) = weak.upgrade() else {
                return;
            };
            let replacer = ChildReplacer(this);
            let (leaving, waiting) = {
                let mut state = replacer.0.borrow_mut();
                match state.leaving {
                    Some((_, 0)) => (state.leaving.take(), state.waiting.take()),
                    _ => return,
                }
            };
            if let (Some((scope, _)), Some(waiting)) = (leaving, waiting) {
                let ids: Vec<ViewId> = waiting.ids();
                replacer.attach(Some(scope), waiting);
                for id in ids {
                    restyle_subtree(id);
                }
            }
        });
    }
}

/// Plays `view`'s remove animations and its subtree's, except those that loop forever, in
/// reverse, and returns how many it started. Each reports its end to `replacement`.
fn start_remove_animations(
    view: ViewId,
    scope: Scope,
    replacement: &Weak<RefCell<Replacement>>,
) -> u16 {
    let now = view.now();
    let mut started = 0;
    {
        let state = view.state();
        let mut state = state.borrow_mut();
        for anim in &mut state.animations.stack {
            if anim.run_on_remove && !matches!(anim.repeat_mode, RepeatMode::LoopForever) {
                anim.reverse_mut(now);
                started += 1;
                let trigger = anim.on_visual_complete;
                let replacement = replacement.clone();
                scope.create_updater(
                    move || trigger.track(),
                    move |_| {
                        if let Some(replacement) = replacement.upgrade() {
                            ChildReplacer::animation_ended(&replacement);
                        }
                    },
                );
            }
        }
    }
    if started > 0 {
        view.request_style(StyleReason::animation());
    }
    view.children().into_iter().fold(started, |n, child| {
        n + start_remove_animations(child, scope, replacement)
    })
}

/// Asks for a full style pass on `view` and each view under it. Views built while others were
/// leaving made that request when they were built, before the style pass could reach them.
fn restyle_subtree(view: ViewId) {
    view.request_style(StyleReason::full_recalc());
    for child in view.children() {
        restyle_subtree(child);
    }
}

/// Starts `view`'s create animations and its subtree's, except those that loop forever.
pub(crate) fn start_create_animations(view: ViewId) {
    let now = view.now();
    let mut started = false;
    {
        let state = view.state();
        let mut state = state.borrow_mut();
        for anim in &mut state.animations.stack {
            if anim.run_on_create && !matches!(anim.repeat_mode, RepeatMode::LoopForever) {
                anim.start_mut(now);
                started = true;
            }
        }
    }
    if started {
        view.request_style(StyleReason::animation());
    }
    for child in view.children() {
        start_create_animations(child);
    }
}
