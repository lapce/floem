use floem_reactive::{Scope, UpdaterEffect};

use crate::{
    view::ViewId,
    view::{IntoView, View},
    window::handle::with_root_current,
};

/// A container for a dynamically updating View. Use [`ParentView::children`](crate::ParentView::children) with a closure.
pub struct DynamicView {
    id: ViewId,
    child_scope: Scope,
}

/// A container for a dynamically updating View
#[deprecated(
    since = "0.3.0",
    note = "use `Stack::new().children(..)` with a closure"
)]
#[cfg_attr(debug_assertions, track_caller)]
pub fn dyn_view<VF, IV>(view_fn: VF) -> DynamicView
where
    VF: Fn() -> IV + 'static,
    IV: IntoView,
{
    create_dyn_view(view_fn)
}

#[cfg_attr(debug_assertions, track_caller)]
pub(crate) fn create_dyn_view<VF, IV>(view_fn: VF) -> DynamicView
where
    VF: Fn() -> IV + 'static,
    IV: IntoView,
{
    let id = ViewId::new();
    let view_fn = Box::new(
        Scope::current().enter_child(move |_| with_root_current(id, || view_fn().into_any())),
    );

    let (child, child_scope) = UpdaterEffect::new(
        move || view_fn(()),
        move |(new_view, new_scope)| {
            let current_children = id.children();
            id.set_children([new_view]);
            id.update_state((current_children, new_scope));
        },
    );

    id.set_children([child]);
    DynamicView { id, child_scope }
}

impl View for DynamicView {
    fn id(&self) -> ViewId {
        self.id
    }

    fn update(&mut self, cx: &mut crate::context::UpdateCx, state: Box<dyn std::any::Any>) {
        if let Ok(val) = state.downcast::<(Vec<ViewId>, Scope)>() {
            let old_child_scope = self.child_scope;
            let (old_children, child_scope) = *val;
            self.child_scope = child_scope;
            for child in old_children {
                cx.window_state.remove_view(child);
            }
            old_child_scope.dispose();
            self.id.request_all();
        }
    }
}

#[cfg(test)]
#[allow(deprecated)]
mod tests {
    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

    use super::dyn_view;
    use crate::{
        ext_event::{EXT_EVENT_HANDLER, update_signal_from_channel},
        headless::{HeadlessHarness, LeakOnPanic, TestRoot},
        message::CURRENT_RUNNING_VIEW_HANDLE,
        view::ViewId,
        views::{Decorators, Empty},
    };

    fn set_current(view: Option<ViewId>) {
        CURRENT_RUNNING_VIEW_HANDLE.with_borrow_mut(|current| *current = view);
    }

    /// A window holding a dyn_view whose child is `size` square, rebuilt when `size` changes.
    fn sized_dyn_view(size: RwSignal<f64>) -> (ViewId, LeakOnPanic) {
        let root = TestRoot::new();
        let view = dyn_view(move || {
            let size = size.get();
            Empty::new().style(move |s| s.size(size, size))
        });
        let id = view.id;
        let mut harness =
            LeakOnPanic::new(HeadlessHarness::new_with_size(root, view, 100.0, 100.0));
        harness.rebuild();
        (id, harness)
    }

    /// The dyn_view's child is in `harness`'s window and laid out `size` square there.
    fn assert_child_laid_out_in(dyn_id: ViewId, harness: &mut HeadlessHarness, size: f64) {
        let child = dyn_id.children()[0];
        assert_eq!(
            child.root(),
            harness.root_id(),
            "the rebuilt child belongs to the dyn_view's window"
        );
        harness.rebuild();
        let rect = harness.get_layout_rect(child);
        assert_eq!(
            (rect.width(), rect.height()),
            (size, size),
            "the rebuilt child is laid out in the dyn_view's window"
        );
    }

    #[test]
    fn a_channel_signal_sent_with_no_current_view_rebuilds_a_dyn_view_in_its_window() {
        let size = RwSignal::new(10.0);
        let (dyn_id, mut harness) = sized_dyn_view(size);
        let received = RwSignal::new(None);
        #[cfg(not(feature = "crossbeam"))]
        let (tx, rx) = std::sync::mpsc::channel();
        #[cfg(feature = "crossbeam")]
        let (tx, rx) = crossbeam::channel::unbounded();
        update_signal_from_channel(received.write_only(), rx);
        floem_reactive::Effect::new(move |_| {
            if let Some(value) = received.get() {
                size.set(value);
            }
        });

        set_current(None);
        tx.send(20.0).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while EXT_EVENT_HANDLER.queue.lock().is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "the channel never delivered"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let triggers = std::mem::take(&mut *EXT_EVENT_HANDLER.queue.lock());
        for trigger in triggers {
            trigger.notify();
        }

        assert_eq!(size.get_untracked(), 20.0, "the sent value arrived");
        assert_child_laid_out_in(dyn_id, &mut harness, 20.0);
    }

    #[test]
    fn a_dyn_view_rebuilt_while_another_window_is_current_builds_into_its_own() {
        let size = RwSignal::new(10.0);
        let (dyn_id, mut harness_a) = sized_dyn_view(size);
        let root_b = TestRoot::new();
        let mut harness_b = LeakOnPanic::new(HeadlessHarness::new_with_size(
            root_b,
            Empty::new(),
            100.0,
            100.0,
        ));
        harness_b.rebuild();

        set_current(Some(harness_b.root_id()));
        size.set(20.0);

        assert_child_laid_out_in(dyn_id, &mut harness_a, 20.0);
    }
}
