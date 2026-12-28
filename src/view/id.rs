#![deny(missing_docs)]
//! # `ViewId`s
//!
//! [`ViewId`]s are unique identifiers for views.
//! They're used to identify views in the view tree.

use rustc_hash::FxHashSet;

use super::state::ChildCall;
use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};

use floem_reactive::Scope;
use peniko::kurbo::{Affine, Rect, RoundedRect, Size};
use smallvec::smallvec;
use taffy::{Layout, NodeId};
use winit::window::WindowId;

use ui_events::pointer::PointerId;

use super::{IntoView, StackOffset, VIEW_STORAGE, View, ViewState, ViewStorage};

thread_local! {
    /// Views that have scopes but couldn't find a parent scope when added.
    /// These need to be re-parented after the view tree is fully assembled.
    static PENDING_SCOPE_REPARENTS: RefCell<HashSet<ViewId>> = RefCell::new(HashSet::new());
}
use crate::box_tree::SemanticsMark;
use crate::event::EventCallbackConfig;
use crate::event::listener::{AnyPointer, EventListenerKey, EventListenerTrait};
use crate::event::{RouteKind, listener};
use crate::platform::Instant;
use crate::style::recalc::StyleReason;
use crate::view::LayoutTree;
use crate::window::clock::Clock;
use crate::window::current::{current_root, has_been_set, root_opened, root_removed};
use crate::{BoxTree, ElementId, FocusNavMeta};
use crate::{
    ScreenLayout,
    animate::{AnimStateCommand, Animation},
    context::EventCallback,
    message::{
        CENTRAL_DEFERRED_UPDATE_MESSAGES, CENTRAL_UPDATE_MESSAGES, DeferredReactiveSetup,
        UpdateMessage, tell_window,
    },
    platform::menu::Menu,
    style::{Focusable, PointerEvents, Style, StyleClassRef, StyleSelector},
    window::{Window, id::WindowUpdate},
};

#[allow(unused)]
pub struct NotThreadSafe(*const ());

/// A small unique identifier, and handle, for an instance of a [View](crate::View).
///
/// Through it a view asks floem for things, such as [`request_paint`](Self::request_paint), and
/// anything can ask where the view is, what style it has, and what its parent and children are.
///
/// This type is not thread safe and can only be used from the main thread.
#[derive(Copy, Clone, Default, Eq, PartialEq, Ord, PartialOrd, Hash)]
#[repr(transparent)]
pub struct ViewId(
    pub(crate) slotmap::KeyData,
    std::marker::PhantomData<NotThreadSafe>,
);
impl std::fmt::Debug for ViewId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let debug_name = self.debug_name();
        let mut start = f.debug_struct("ViewId");

        if !debug_name.is_empty() {
            start.field("id", &self.0).field("debug_name", &debug_name)
        } else {
            start.field("id", &self.0)
        }
        .finish()
    }
}
impl slotmap::__impl::From<slotmap::KeyData> for ViewId {
    fn from(k: slotmap::KeyData) -> Self {
        ViewId(k, std::marker::PhantomData)
    }
}
unsafe impl slotmap::Key for ViewId {
    fn data(&self) -> slotmap::KeyData {
        self.0
    }
}

pub(crate) fn request_structural_selector_restyle(children: &[ViewId]) {
    for child in children {
        if child.state().borrow().has_structural_rules {
            child.request_style(StyleReason::full_recalc());
        }
    }
}

impl ViewId {
    /// Create a new unique `Viewid`.
    pub fn new() -> ViewId {
        let root = current_root();
        VIEW_STORAGE.with_borrow_mut(|s| {
            // Before a thread's first window, as in a test that makes none, a view is one of no
            // window that can still be looked at.
            let root = root.or_else(|| (!has_been_set()).then_some(s.root_without_window()));
            let new = s.view_ids.insert(());
            match root {
                Some(root) => {
                    s.root.insert(new, root);
                }
                // In no window the view is one that has already been removed, so nothing it is
                // told or tells reaches a window.
                None => {
                    s.view_ids.remove(new);
                }
            }
            new
        })
    }

    /// The view with the number `accesskit_id` gives, removed or not.
    pub(crate) fn from_number(number: u64) -> ViewId {
        ViewId(slotmap::KeyData::from_ffi(number), std::marker::PhantomData)
    }

    pub(crate) fn new_root() -> ViewId {
        let root = VIEW_STORAGE.with_borrow_mut(|s| {
            let new = s.view_ids.insert(());
            s.root.insert(new, new);
            new
        });
        root_opened(root);
        root
    }

    /// Get the chain of debug names that have been applied to this view.
    ///
    /// This uses try_borrow on the view state so if the view state has already been borrowed when using this method, it won't crash and it will just return an empty string.
    pub fn debug_name(&self) -> String {
        let state_names = self
            .state()
            .try_borrow()
            .ok()
            .map(|state| state.debug_name.iter().rev().cloned().collect::<Vec<_>>())
            .unwrap_or_default();

        let view_name = self
            .view()
            .try_borrow()
            .ok()
            .map(|view| View::debug_name(view.as_ref()).to_string())
            .unwrap_or_default();

        state_names
            .into_iter()
            .chain(std::iter::once(view_name))
            .collect::<Vec<_>>()
            .join(" - ")
    }

    /// The id of this view's node in the window's semantics tree.
    ///
    /// See [`crate::accessibility`].
    pub fn accesskit_id(&self) -> accesskit::NodeId {
        accesskit::NodeId(self.0.as_ffi())
    }

    /// The view whose semantics node has `id`, or `None` when that view has been removed.
    pub fn from_accesskit_id(id: accesskit::NodeId) -> Option<ViewId> {
        let view = ViewId::from_number(id.0);
        view.is_valid().then_some(view)
    }

    /// Check if this ViewId is still valid (exists in VIEW_STORAGE).
    ///
    /// A ViewId becomes invalid when it has been removed from the view tree.
    /// This is useful for filtering out stale ViewIds from collections.
    pub fn is_valid(&self) -> bool {
        VIEW_STORAGE.with_borrow(|s| s.view_ids.contains_key(*self))
    }

    /// Remove this view id and all of its children from the `VIEW_STORAGE`.
    ///
    /// Note: For full cleanup including taffy nodes and cleanup listeners,
    /// use [`request_remove_views`](Self::request_remove_views) of the parent.
    pub fn remove(&self) {
        let element_id = self.element_id();
        let child_calls = std::mem::take(&mut self.state().borrow_mut().child_calls);
        for call in child_calls {
            // One already removed would be marked as leaving for good.
            for waiting in call.waiting.into_iter().filter(ViewId::is_valid) {
                waiting.run_cleanup();
            }
            if let Some(scope) = call.scope {
                scope.dispose();
            }
        }
        if self.try_root() == Some(*self) {
            root_removed(*self);
            crate::message::drop_held_states_of_window(*self);
        }
        // Get parent before removing, for stacking cache invalidation
        let parent = self.parent();
        VIEW_STORAGE.with_borrow_mut(|s| {
            // remove the reverse mapping for taffy nodes
            let taffy_node = s.state(*self).borrow().layout_id;
            s.taffy_to_view.remove(&taffy_node);

            // Remove the cached root, in the (unlikely) case that this view is
            // re-added to a different window
            s.root.remove(*self);
            // Remove from overlays if registered
            s.overlays.remove(*self);
            s.clocks.remove(*self);
            s.told.remove(*self);
            s.leaving.remove(self);
            // Remove self from parent's children list
            if let Some(Some(parent)) = s.parent.get(*self)
                && let Some(children) = s.children.get_mut(*parent)
            {
                children.retain(|c| c != self);
            }
            // Clean up all SecondaryMap entries for this view to prevent
            // stale data when slots are reused. SecondaryMaps don't auto-clean
            // when the primary SlotMap key is removed.
            s.children.remove(*self);
            s.parent.remove(*self);
            s.states.remove(*self);
            s.views.remove(*self);
            // Remove from primary SlotMap last
            s.view_ids.remove(*self);
        });
        crate::message::drop_held_states_of_view(*self);
        crate::accessibility::forget(*self);
        if let Some(parent) = parent {
            crate::accessibility::mark(parent, SemanticsMark::Children);
        }
        // Invalidate this view and parent cache entries. During removal, using
        // explicit IDs avoids relying on storage lookups that may already be detached.
        let parent_element_id = parent.map(|p| p.element_id());
        {
            let _element_id = element_id;
            let _parent_element_id = parent_element_id;
            // Hit testing now uses Understory ordering directly and caches the result in event/path.rs.
            // Any stacking-affecting change must invalidate both caches together.
            crate::event::clear_hit_test_cache();
        };
    }

    /// Register this view as an overlay.
    ///
    /// Overlays escape z-index constraints and are painted at the root level,
    /// above all other views. The root is determined at registration time.
    pub(crate) fn register_overlay(&self) {
        if !self.is_valid() {
            return;
        }
        let root_id = self.root();
        VIEW_STORAGE.with_borrow_mut(|s| {
            s.overlays.insert(*self, root_id);
            if let Some(logical_parent_id) = s.parent.get(*self).and_then(|p| *p) {
                let this_element_id = s.state(*self).borrow().element_id;
                let parent_element_id =
                    box_tree_parent_element_id_for_child(s, logical_parent_id, *self);
                let box_tree = s.box_tree(*self);
                box_tree
                    .borrow_mut()
                    .reparent(this_element_id.0, Some(parent_element_id.0));
            }
        });
    }

    /// Unregister this view as an overlay.
    #[expect(dead_code)] // Kept for API symmetry with register_overlay
    pub(crate) fn unregister_overlay(&self) {
        VIEW_STORAGE.with_borrow_mut(|s| {
            s.overlays.remove(*self);
            if let Some(logical_parent_id) = s.parent.get(*self).and_then(|p| *p) {
                let this_element_id = s.state(*self).borrow().element_id;
                let parent_element_id = s.state(logical_parent_id).borrow().element_id;
                let box_tree = s.box_tree(*self);
                box_tree
                    .borrow_mut()
                    .reparent(this_element_id.0, Some(parent_element_id.0));
            }
        });
    }

    /// Get access to the layout tree tree
    /// TODO: rename layout tree
    pub fn taffy(&self) -> Rc<RefCell<LayoutTree>> {
        VIEW_STORAGE.with_borrow_mut(|s| s.taffy.clone())
    }

    /// Get access to the box tree
    pub fn box_tree(&self) -> Rc<RefCell<BoxTree>> {
        VIEW_STORAGE.with_borrow_mut(|s| s.box_tree(*self))
    }

    /// Create a new taffy layout node
    pub fn new_taffy_node(&self) -> NodeId {
        self.taffy()
            .borrow_mut()
            .new_leaf(taffy::style::Style::DEFAULT)
            .unwrap()
    }

    /// Set the layout properties on a taffy node
    pub fn set_taffy_style(&self, node: NodeId, style: taffy::Style) {
        // All removed views have the same layout node.
        if !self.is_valid() {
            return;
        }
        let _ = self.taffy().borrow_mut().set_style(node, style);
    }

    /// Get the layout for a taffy node. Its location is relative to its containing block: its
    /// parent, or for an absolute or fixed box, the ancestor taffy placed it against.
    pub fn taffy_layout(&self, node: NodeId) -> Option<taffy::Layout> {
        self.taffy().borrow().layout(node).cloned().ok()
    }

    /// Drops the size layout keeps for this view, so that the next layout asks for it again, by
    /// [`View::measure`](crate::View::measure) or a [`LayoutNodeCx`](super::LayoutNodeCx).
    ///
    /// Call it when the size of the content changes, and [`request_layout`](Self::request_layout)
    /// with it: this one asks for no layout.
    pub fn mark_view_layout_dirty(&self) -> taffy::TaffyResult<()> {
        let node = self.taffy_node();
        self.taffy().borrow_mut().mark_dirty(node)
    }
    /// Get the taffy node associated with this Id
    pub fn taffy_node(&self) -> NodeId {
        self.state().borrow().layout_id
    }

    /// set the transform on a view that is applied after style transforms
    pub fn set_transform(&self, transform: Affine) {
        self.state().borrow_mut().transform = transform;
        self.request_box_tree_update_for_view();
    }

    pub(crate) fn state(&self) -> Rc<RefCell<ViewState>> {
        VIEW_STORAGE.with_borrow_mut(|s| s.state(*self))
    }

    /// Get access to the View
    pub(crate) fn view(&self) -> Rc<RefCell<Box<dyn View>>> {
        VIEW_STORAGE.with_borrow(|s| {
            s.views.get(*self).cloned().unwrap_or_else(|| {
                // eprintln!("stale");
                s.stale_view.clone()
            })
        })
    }

    /// The view, once it has been put in under its parent or as a window's.
    pub(crate) fn view_put_in(&self) -> Option<Rc<RefCell<Box<dyn View>>>> {
        VIEW_STORAGE.with_borrow(|s| s.views.get(*self).cloned())
    }

    /// Add a child View to this Id's list of children
    pub fn add_child(&self, child: Box<dyn View>) {
        let child_id = child.id();
        assert_same_root(*self, child_id);
        if !self.is_valid() {
            return;
        }
        let child_element_id = child_id.element_id();
        VIEW_STORAGE.with_borrow_mut(|s| {
            s.children.entry(*self).unwrap().or_default().push(child_id);
            s.parent.insert(child_id, Some(*self));
            s.put_in(child_id, child);
            let parent_element_id = box_tree_parent_element_id_for_child(s, *self, child_id);
            s.box_tree(child_id)
                .borrow_mut()
                .reparent(child_element_id.0, Some(parent_element_id.0));
            let child_taffy_node = s.state(child_id).borrow().layout_id;
            let this_taffy_node = s.state(*self).borrow().layout_id;
            let _ = s
                .taffy
                .borrow_mut()
                .add_child(this_taffy_node, child_taffy_node);
        });
        // Re-parent child's scope under nearest ancestor's scope to match view hierarchy.
        // This ensures scope hierarchy matches view hierarchy for proper cleanup.
        reparent_scope_if_needed(child_id, *self);
        crate::accessibility::mark(*self, SemanticsMark::Children);
        request_structural_selector_restyle(&self.children());
    }

    /// Appends `children` to this view's children and returns their ids.
    fn push_children(&self, children: Vec<Box<dyn View>>) -> Vec<ViewId> {
        let child_ids: Vec<ViewId> = children.iter().map(|c| c.id()).collect();
        if !self.is_valid() {
            return child_ids;
        }
        VIEW_STORAGE.with_borrow_mut(|s| {
            let this_taffy_node = s.state(*self).borrow().layout_id;
            let child_element_ids: Vec<_> = children
                .iter()
                .map(|c| s.state(c.id()).borrow().element_id)
                .collect();
            let child_taffy_nodes: Vec<_> = children
                .iter()
                .map(|c| s.state(c.id()).borrow().layout_id)
                .collect();

            let box_tree = s.box_tree(*self);
            let layout_tree = s.taffy.clone();

            for ((child, child_element_id), child_taffy_node) in children
                .into_iter()
                .zip(child_element_ids)
                .zip(child_taffy_nodes)
            {
                let child_id = child.id();
                s.children.entry(*self).unwrap().or_default().push(child_id);
                s.parent.insert(child_id, Some(*self));
                s.put_in(child_id, child);
                let parent_element_id = box_tree_parent_element_id_for_child(s, *self, child_id);
                box_tree
                    .borrow_mut()
                    .reparent(child_element_id.0, Some(parent_element_id.0));
                let _ = layout_tree
                    .borrow_mut()
                    .add_child(this_taffy_node, child_taffy_node);
            }
        });
        crate::accessibility::mark(*self, SemanticsMark::Children);
        request_structural_selector_restyle(&self.children());
        child_ids
    }

    /// Set the children views of this Id
    /// See also [`Self::set_children_vec`]
    pub fn set_children<const N: usize, V: IntoView>(&self, children: [V; N]) {
        let children = children.map(|child| child.into_view());
        for child in &children {
            assert_same_root(*self, child.id());
        }
        if !self.is_valid() {
            return;
        }
        let children_ids: Vec<ViewId> = VIEW_STORAGE.with_borrow_mut(|s| {
            let mut children_ids = Vec::new();
            let mut children_nodes = Vec::with_capacity(children.len());
            let box_tree = s.box_tree(*self);
            let layout_tree = s.taffy.clone();
            for child_view in children {
                let child_view_id = child_view.id();
                let child_element_id = s.state(child_view_id).borrow().element_id;
                let child_taffy_node = s.state(child_view_id).borrow().layout_id;
                children_nodes.push(child_taffy_node);
                children_ids.push(child_view_id);
                s.parent.insert(child_view_id, Some(*self));
                s.put_in(child_view_id, child_view.into_any());
                let parent_element_id =
                    box_tree_parent_element_id_for_child(s, *self, child_view_id);

                box_tree
                    .borrow_mut()
                    .reparent(child_element_id.0, Some(parent_element_id.0));
            }
            s.children.insert(*self, children_ids.clone());
            let this_taffy_node = s.state(*self).borrow().layout_id;
            let _ = layout_tree
                .borrow_mut()
                .set_children(this_taffy_node, &children_nodes);
            children_ids
        });
        // Re-parent child scopes under nearest ancestor's scope
        for child_id in children_ids {
            reparent_scope_if_needed(child_id, *self);
        }
        crate::accessibility::mark(*self, SemanticsMark::Children);
        request_structural_selector_restyle(&self.children());
    }

    /// Set the children views of this Id using a Vector
    /// See also [`Self::set_children`] and [`Self::set_children_iter`]
    pub fn set_children_vec(&self, children: Vec<impl IntoView>) {
        self.set_children_iter(children.into_iter().map(|c| c.into_any()));
    }

    /// Set the children views of this Id using an iterator of boxed views.
    ///
    /// This is the most efficient way to set children when you already have
    /// an iterator of `Box<dyn View>`, as it avoids intermediate allocations.
    ///
    /// See also [`Self::set_children`] and [`Self::set_children_vec`]
    pub fn set_children_iter(&self, children: impl Iterator<Item = Box<dyn View>>) {
        let children: Vec<Box<dyn View>> = children.collect();
        for child in &children {
            assert_same_root(*self, child.id());
        }
        if !self.is_valid() {
            return;
        }
        let children_ids: Vec<ViewId> = VIEW_STORAGE.with_borrow_mut(|s| {
            let mut children_ids = Vec::new();
            let mut children_nodes = Vec::new();
            let box_tree = s.box_tree(*self);
            let layout_tree = s.taffy.clone();
            for child_view in children {
                let child_view_id = child_view.id();
                let child_element_id = s.state(child_view_id).borrow().element_id;
                let child_taffy_node = s.state(child_view_id).borrow().layout_id;
                children_ids.push(child_view_id);
                children_nodes.push(child_taffy_node);
                s.parent.insert(child_view_id, Some(*self));
                s.put_in(child_view_id, child_view);
                let parent_element_id =
                    box_tree_parent_element_id_for_child(s, *self, child_view_id);
                box_tree
                    .borrow_mut()
                    .reparent(child_element_id.0, Some(parent_element_id.0));
            }
            s.children.insert(*self, children_ids.clone());
            let this_taffy_node = s.state(*self).borrow().layout_id;
            let _ = layout_tree
                .borrow_mut()
                .set_children(this_taffy_node, &children_nodes);
            children_ids
        });
        // Re-parent child scopes under nearest ancestor's scope
        for child_id in children_ids {
            reparent_scope_if_needed(child_id, *self);
        }
        crate::accessibility::mark(*self, SemanticsMark::Children);
        request_structural_selector_restyle(&self.children());
    }

    /// Set the view that should be associated with this Id
    pub fn set_view(&self, view: Box<dyn View>) {
        VIEW_STORAGE.with_borrow_mut(|s| {
            if s.view_ids.contains_key(*self) {
                s.put_in(*self, view);
            }
        });
    }

    /// Set the Id that should be used as the parent of this Id
    pub fn set_parent(&self, parent: ViewId) {
        assert_same_root(parent, *self);
        VIEW_STORAGE.with_borrow_mut(|s| {
            if s.view_ids.contains_key(*self) {
                let this_element_id = s.state(*self).borrow().element_id;
                s.parent.insert(*self, Some(parent));
                let parent_element_id = box_tree_parent_element_id_for_child(s, parent, *self);
                let box_tree = s.box_tree(*self);
                box_tree
                    .borrow_mut()
                    .reparent(this_element_id.0, Some(parent_element_id.0));
            }
        });
    }

    /// Set the Ids that should be used as the children of this Id
    pub fn set_children_ids(&self, children: Vec<ViewId>) {
        for &child_id in &children {
            assert_same_root(*self, child_id);
        }
        VIEW_STORAGE.with_borrow_mut(|s| {
            if !s.view_ids.contains_key(*self) {
                return;
            }

            let this_taffy_node = s.state(*self).borrow().layout_id;

            let child_element_ids: Vec<_> = children
                .iter()
                .map(|&child_id| s.state(child_id).borrow().element_id)
                .collect();
            let taffy_children: Vec<_> = children
                .iter()
                .map(|&child_id| s.state(child_id).borrow().layout_id)
                .collect();

            let box_tree = s.box_tree(*self);
            let layout_tree = s.taffy.clone();
            for (&child_id, child_element_id) in children.iter().zip(child_element_ids) {
                s.parent.insert(child_id, Some(*self));
                let parent_element_id = box_tree_parent_element_id_for_child(s, *self, child_id);
                box_tree
                    .borrow_mut()
                    .reparent(child_element_id.0, Some(parent_element_id.0));
            }

            let _ = layout_tree
                .borrow_mut()
                .set_children(this_taffy_node, &taffy_children);
            s.children.insert(*self, children);
        });
        crate::accessibility::mark(*self, SemanticsMark::Children);
        request_structural_selector_restyle(&self.children());
    }

    /// Get the list of `ViewId`s that are associated with the children views of this `ViewId`
    pub fn children(&self) -> Vec<ViewId> {
        VIEW_STORAGE.with_borrow(|s| s.children.get(*self).cloned().unwrap_or_default())
    }

    /// Get access to the list of `ViewId`s that are associated with the children views of this `ViewId`
    pub fn with_children<R>(&self, mut children: impl FnMut(&[ViewId]) -> R) -> R {
        VIEW_STORAGE.with_borrow(|s| children(s.children.get(*self).map_or(&[], |v| v)))
    }

    /// Get the `ViewId` that has been set as this `ViewId`'s parent
    pub fn parent(&self) -> Option<ViewId> {
        VIEW_STORAGE.with_borrow(|s| s.parent.get(*self).cloned().flatten())
    }

    /// Get the root view of the window that the given view is in
    pub fn root(&self) -> ViewId {
        VIEW_STORAGE.with_borrow(|s| s.root.get(*self).copied().unwrap_or(*self))
    }

    /// The clock this view's window reads animation and transition time from.
    pub(crate) fn clock(&self) -> Clock {
        VIEW_STORAGE.with_borrow(|s| {
            s.root
                .get(*self)
                .and_then(|root| s.clocks.get(*root))
                .copied()
                .unwrap_or_default()
        })
    }

    /// The time on the clock of this view's window, which floem's own animations and transitions
    /// run by.
    ///
    /// A view that moves something by itself reads the time here. In a
    /// [`HeadlessHarness`](crate::headless::HeadlessHarness) the clock stands still until the test
    /// moves it.
    ///
    /// In a frame every view of the window reads the same time, the frame's: in the action of a
    /// [`Timer::next_frame`](crate::Timer::next_frame), in a style pass, in a paint. Anywhere else,
    /// as in an event, it is the time of the call. It never goes back.
    pub fn now(&self) -> Instant {
        let clock = self.clock();
        let now = clock.now();
        if clock == Clock::System {
            VIEW_STORAGE.with_borrow(|s| {
                if let Some(told) = s.root.get(*self).and_then(|root| s.told.get(*root)) {
                    told.set(now);
                }
            });
        }
        now
    }

    /// Starts to keep the last time this view's window was told.
    pub(crate) fn keep_told_time(&self) {
        let now = Instant::now();
        VIEW_STORAGE.with_borrow_mut(|s| {
            let root = s.root.get(*self).copied().unwrap_or(*self);
            s.told.insert(root, Cell::new(now));
        });
    }

    /// The last time this view's window was told, if that is kept.
    pub(crate) fn told_time(&self) -> Option<Instant> {
        VIEW_STORAGE.with_borrow(|s| {
            let root = s.root.get(*self)?;
            s.told.get(*root).map(Cell::get)
        })
    }

    /// Sets the clock of this view's window.
    pub(crate) fn set_clock(&self, clock: Clock) {
        VIEW_STORAGE.with_borrow_mut(|s| {
            let root = *s
                .root
                .get(*self)
                .expect("all view ids are created with a root");
            s.clocks.insert(root, clock);
        });
    }

    /// try to get the root. use this if it is possible that the view has been deleted
    pub(crate) fn try_root(&self) -> Option<ViewId> {
        VIEW_STORAGE.with_borrow(|s| s.root.get(*self).copied())
    }

    /// The size of this view's box as last laid out, or `None` if it has no layout.
    pub fn size(&self) -> Option<Size> {
        self.layout()
            .map(|l| Size::new(l.size.width as f64, l.size.height as f64))
    }

    /// The old name of [`size`](Self::size).
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `ViewId::size`")]
    pub fn get_size(&self) -> Option<Size> {
        self.size()
    }

    /// The old name of [`layout`](Self::layout).
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `ViewId::layout`")]
    pub fn get_layout(&self) -> Option<Layout> {
        self.layout()
    }

    /// The old name of [`local_content_rect`](Self::local_content_rect).
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `ViewId::local_content_rect`")]
    pub fn get_content_rect(&self) -> Rect {
        self.local_content_rect()
    }

    /// The old name of [`combined_style`](Self::combined_style).
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `ViewId::combined_style`")]
    pub fn get_combined_style(&self) -> Style {
        self.combined_style()
    }

    /// The size of the box of the view that holds this one.
    pub fn parent_size(&self) -> Option<Size> {
        let parent_id = self.parent()?;
        parent_id.size()
    }

    /// The view's layout as taffy last computed it, with its place relative to the view that holds it.
    pub fn layout(&self) -> Option<Layout> {
        let widget_parent = self.parent().map(|id| id.state().borrow().layout_id);

        let taffy = self.taffy();
        let (mut node, containing_block) = {
            let state = self.state();
            let state = state.borrow();
            (state.layout_id, state.containing_block.as_deref().copied())
        };
        let mut layout = *taffy.borrow().layout(node).ok()?;
        if let Some(block) = containing_block {
            layout.location.x += block.offset_in_parent.x as f32;
            layout.location.y += block.offset_in_parent.y as f32;
            return Some(layout);
        }

        loop {
            let parent = taffy.borrow().parent(node);

            if parent == widget_parent {
                break;
            }

            node = parent?;

            layout.location = layout.location + taffy.borrow().layout(node).ok()?.location;
        }

        Some(layout)
    }

    /// The element the box tree and the events know this view by.
    pub fn element_id(&self) -> ElementId {
        self.state().borrow().element_id
    }

    /// The transform from this view's own coordinates to the window's: its place and every transform on
    /// the way, its own included.
    ///
    /// `visual_transform() * point` takes a point of the view to the window, and
    /// `visual_transform().inverse() * point` takes one of the window to the view.
    pub fn visual_transform(&self) -> peniko::kurbo::Affine {
        let element_id = self.element_id();
        VIEW_STORAGE.with_borrow_mut(|s| {
            s.box_tree(*self)
                .borrow_mut()
                .world_transform(element_id.0)
                .unwrap_or_default()
        })
    }

    /// Where the view shows in its window: the box around it after its transforms, cut by every clip.
    ///
    /// A rotated or rounded view can cover less than this rectangle.
    pub fn visual_rect(&self) -> Rect {
        let element_id = self.element_id();
        VIEW_STORAGE.with_borrow_mut(|s| {
            s.box_tree(*self)
                .borrow_mut()
                .world_bounds(element_id.0)
                .unwrap_or_default()
        })
    }

    /// The box around the view in its window after its transforms, with no clip applied.
    pub fn visual_rect_no_clip(&self) -> Rect {
        let element_id = self.element_id();
        let transform = self.visual_transform();
        VIEW_STORAGE.with_borrow_mut(|s| {
            let box_tree = s.box_tree(*self);

            transform.transform_rect_bbox(
                box_tree
                    .borrow()
                    .local_bounds(element_id.0)
                    .unwrap_or_default(),
            )
        })
    }

    /// The top left corner of [`visual_rect`](Self::visual_rect), in the window's coordinates.
    pub fn visual_origin(&self) -> peniko::kurbo::Point {
        let element_id = self.element_id();
        VIEW_STORAGE
            .with_borrow_mut(|s| {
                s.box_tree(*self)
                    .borrow_mut()
                    .world_bounds(element_id.0)
                    .unwrap_or_default()
            })
            .origin()
    }

    /// The view's box in the coordinates of the view that holds it, as laid out: with no transform and
    /// no scroll.
    pub fn layout_rect_in_parent(&self) -> Rect {
        self.layout()
            .map(|l| Rect {
                x0: f64::from(l.location.x),
                y0: f64::from(l.location.y),
                x1: f64::from(l.location.x + l.size.width),
                y1: f64::from(l.location.y + l.size.height),
            })
            .unwrap_or_default()
    }

    /// The view's content box, less border and padding, in the coordinates of the view that holds it.
    ///
    /// In the view's own coordinates it is [`local_content_rect`](Self::local_content_rect).
    pub fn content_rect_in_parent(&self) -> Rect {
        self.layout()
            .map(|l| Rect {
                x0: f64::from(l.content_box_x()),
                y0: f64::from(l.content_box_y()),
                x1: f64::from(l.content_box_x() + l.content_box_width()),
                y1: f64::from(l.content_box_y() + l.content_box_height()),
            })
            .unwrap_or_default()
    }

    /// The view's box in its own coordinates, those it paints and hears events in: it starts at zero.
    pub fn local_rect(&self) -> Rect {
        self.layout()
            .map(|l| Rect {
                x0: 0.0,
                y0: 0.0,
                x1: f64::from(l.size.width),
                y1: f64::from(l.size.height),
            })
            .unwrap_or_default()
    }

    /// The view's content box, less border and padding, in its own coordinates, those it paints and
    /// hears events in.
    pub fn local_content_rect(&self) -> Rect {
        self.layout()
            .map(|r| {
                let x0 = f64::from(r.border.left + r.padding.left);
                let y0 = f64::from(r.border.top + r.padding.top);
                let x1 = x0 + f64::from(r.content_box_width());
                let y1 = y0 + f64::from(r.content_box_height());
                Rect { x0, y0, x1, y1 }
            })
            .unwrap_or_default()
    }

    /// The view's box less its border, in its own coordinates.
    pub(crate) fn local_padding_rect(&self) -> Rect {
        let border = self.layout().map(|layout| layout.border);
        let border = border.unwrap_or(taffy::Rect::ZERO).map(f64::from);
        let rect = self.local_rect();
        Rect::new(
            rect.x0 + border.left,
            rect.y0 + border.top,
            rect.x1 - border.right,
            rect.y1 - border.bottom,
        )
    }

    /// The content box of the layout node `child_node`, in the coordinates of `parent_node`.
    ///
    /// `None` if either has no layout, or if `child_node` is not under `parent_node`. A view that lays
    /// out nodes of its own finds them by it.
    pub fn content_rect_relative(
        &self,
        child_node: taffy::NodeId,
        parent_node: taffy::NodeId,
    ) -> Option<Rect> {
        let taffy = self.taffy();
        let taffy = taffy.borrow();
        let mut node = child_node;
        let mut child_layout = *taffy.layout(node).ok()?;

        // Accumulate position offsets from child up to parent
        loop {
            let current_parent = taffy.parent(node);

            if current_parent == Some(parent_node) {
                break;
            }

            node = current_parent?;
            child_layout.location = child_layout.location + taffy.layout(node).ok()?.location;
        }

        // Build the content rect relative to the parent
        Some(Rect::from_origin_size(
            (
                f64::from(child_layout.content_box_x()),
                f64::from(child_layout.content_box_y()),
            ),
            (
                f64::from(child_layout.content_box_width()),
                f64::from(child_layout.content_box_height()),
            ),
        ))
    }

    /// Set a translation that will affect children.
    ///
    /// If you have a view that visually affects how far children should scroll, set it here.
    pub fn set_child_translation(&self, child_translation: peniko::kurbo::Vec2) -> bool {
        let state = self.state();
        let needs_box_tree_update = {
            let mut state = state.borrow_mut();
            if state.child_translation != child_translation {
                state.child_translation = child_translation;
                true
            } else {
                false
            }
        };
        if needs_box_tree_update {
            for child in self.children() {
                child.request_box_tree_update_for_view();
            }
            for placed in state.borrow().placed_here.clone() {
                placed.request_box_tree_update_for_view();
            }
        }
        needs_box_tree_update
    }

    /// How far this view, such as a scroll view, is scrolled. A child shows that much further up
    /// and to the left than layout placed it.
    ///
    /// A [`Scroll`](crate::views::Scroll) shows its content on whole pixels of the screen, but for
    /// the end of the content. [`ScrollChanged`](crate::views::scroll::ScrollChanged) tells the same
    /// place.
    pub fn child_translation(&self) -> peniko::kurbo::Vec2 {
        self.state().borrow().child_translation
    }

    /// set the clip rectange in local coordinates in the box tree
    pub fn set_box_tree_clip(&self, clip: Option<RoundedRect>) {
        let element_id = self.element_id();
        VIEW_STORAGE.with_borrow_mut(|s| {
            let box_tree = s.box_tree(*self);
            box_tree.borrow_mut().set_local_clip(element_id.0, clip);
        })
    }

    /// Returns true if this view is hidden.
    pub fn is_hidden(&self) -> bool {
        let state = self.state();
        let state = state.borrow();
        state.visibility.is_hidden()
    }

    /// if the view has pointer events none
    pub fn pointer_events_none(&self) -> bool {
        let state = self.state();
        let state = state.borrow();
        state
            .computed_style
            .builtin()
            .pointer_events()
            .map(|p| p == PointerEvents::None)
            .unwrap_or(false)
    }

    /// Returns true if the view is disabled
    ///
    /// This is done by checking if the style for this view has `Disabled` set to true.
    pub fn is_disabled(&self) -> bool {
        self.state().borrow_mut().style_interaction_cx.disabled
    }

    /// Returns true if the view is selected
    ///
    /// This is done by checking if the parent has set this view as selected
    /// via `parent_set_selected()`.
    pub fn is_selected(&self) -> bool {
        self.state().borrow().parent_set_style_interaction.selected
    }

    /// Check if this id can be focused.
    ///
    /// This is done by checking if the style for this view has `Focusable` set to `Focus::PointerAndProgrammatic` or `Focus::Keyboard`.
    pub fn can_focus(&self) -> bool {
        self.state()
            .borrow()
            .computed_style
            .get(Focusable)
            .is_focusable()
    }

    /// Request that this the `id` view be styled, laid out and painted again.
    /// This will recursively request this for all parents.
    pub fn request_all(&self) {
        self.add_update_message(UpdateMessage::RequestStyle(
            self.element_id(),
            StyleReason::full_recalc(),
        ));
        self.request_layout();
        self.request_box_tree_commit();
        self.add_update_message(UpdateMessage::RequestPaint);
    }

    /// Asks for this view's semantics node to be rebuilt at its window's next
    /// [`TreeUpdates`](crate::accessibility::TreeUpdates) call.
    ///
    /// A view whose [`View::semantics`](crate::View::semantics) reads state that changes
    /// outside signals and update messages calls this when that state changes.
    pub fn request_semantics(&self) {
        crate::accessibility::mark(*self, SemanticsMark::Rebuild);
    }

    /// Asks for a layout of the window in the next update, and for a paint after it. A view asks
    /// for it when what it shows has changed and may need another size, and needs no
    /// [`request_paint`](Self::request_paint) beside it. Asked for in a view's `paint` it paints
    /// again only if the layout moves something. What an effect asks for while a window of this
    /// thread paints counts as asked for there.
    ///
    /// Layout keeps the sizes of what has not changed. A view whose content has another size calls
    /// [`mark_view_layout_dirty`](Self::mark_view_layout_dirty) too, or it is not measured again.
    pub fn request_layout(&self) {
        self.add_update_message(match crate::paint::Painting::is_on() {
            // The window would paint for ever.
            true => UpdateMessage::RequestQuietLayout,
            false => UpdateMessage::RequestLayout,
        });
    }

    /// [`mark_view_layout_dirty`](Self::mark_view_layout_dirty) in the next update in place of now,
    /// for code that runs while the layout tree is in use, as a [`MeasureFn`](super::MeasureFn)
    /// does. It asks for no layout either.
    pub fn request_mark_view_layout_dirty(&self) {
        self.add_update_message(UpdateMessage::MarkViewLayoutDirty(*self));
    }

    /// Request that the box tree be updated from the layout tree (full walk) and committed.
    /// Use this after layout changes that affect the entire tree.
    pub fn request_box_tree_update(&self) {
        self.add_update_message(UpdateMessage::RequestBoxTreeUpdate);
    }

    /// Request that this specific view's box tree node be updated and committed.
    /// This is more efficient than a full tree update when only this view changed
    /// (e.g., after a transform or scroll offset change).
    pub fn request_box_tree_update_for_view(&self) {
        self.add_update_message(UpdateMessage::RequestBoxTreeUpdateForView(*self));
    }

    /// Request that the box tree be committed without updating from layout.
    /// Use this when you've manually updated box tree nodes and just need to commit.
    pub fn request_box_tree_commit(&self) {
        self.add_update_message(UpdateMessage::RequestBoxTreeCommit);
    }

    /// The window this view is in, or a handle to no window if it is in none.
    pub fn window(&self) -> Window {
        Window::of_root(self.root())
    }

    /// winit's id of the window this view is in, if there is one.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `ViewId::window`")]
    pub fn window_id(&self) -> Option<WindowId> {
        self.window().id()
    }

    /// Asks for a paint of the window, for a view that looks different at the size it has. One whose
    /// size may change asks for [`request_layout`](Self::request_layout), which paints too.
    pub fn request_paint(&self) {
        self.add_update_message(UpdateMessage::RequestPaint);
    }

    /// request that this node be styled again
    pub fn request_style(&self, reason: StyleReason) {
        self.add_update_message(UpdateMessage::RequestStyle(self.element_id(), reason));
    }

    /// Request that this view gain the window focus. The nearest view around it that can have the
    /// focus gets it if this one cannot, and with none the focus stays where it is.
    pub fn request_focus(&self) {
        self.add_update_message(UpdateMessage::Focus(self.element_id()));
    }

    /// Clear the focus from this window
    pub fn clear_focus(&self) {
        self.add_update_message(UpdateMessage::ClearFocus { on: Some(*self) });
    }

    /// Set the system context menu that should be shown when this view is right-clicked
    pub fn update_context_menu(&self, menu: impl Fn() -> Menu + 'static) {
        self.state().borrow_mut().context_menu = Some(Rc::new(menu));
    }

    /// Set the system popout menu that should be shown when this view is clicked
    ///
    /// Adds a primary-click context menu, which opens below the view.
    pub fn update_popout_menu(&self, menu: impl Fn() -> Menu + 'static) {
        self.state().borrow_mut().popout_menu = Some(Rc::new(menu));
    }

    // =========================================================================
    // Pointer Capture API (W3C Pointer Events)
    // =========================================================================
    //

    /// Set pointer capture for this view.
    ///
    /// When a view has pointer capture for a pointer, all subsequent pointer events
    /// for that pointer are dispatched directly to this view, regardless of where
    /// the pointer moves. This is useful for:
    /// - Drag operations that should continue even when the pointer leaves the view
    /// - Sliders and scrollbars that need to track pointer movement globally
    /// - Any interaction that requires reliable pointer tracking
    ///
    /// The capture will be applied on the next pointer event for this pointer ID.
    /// When capture is set:
    /// - `GainedPointerCapture` event is fired to this view
    /// - All subsequent pointer events for this pointer are routed here
    /// - When released, `LostPointerCapture` event is fired
    ///
    /// Capture is automatically released on `PointerUp` for the captured pointer.
    ///
    /// # Example
    /// ```rust
    /// use floem::ViewId;
    /// use floem::context::EventCx;
    /// use floem::event::{Event, EventPropagation};
    /// use floem::prelude::*;
    ///
    /// struct Handle {
    ///     id: ViewId,
    /// }
    ///
    /// impl View for Handle {
    ///     fn id(&self) -> ViewId {
    ///         self.id
    ///     }
    ///
    ///     fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
    ///         if let Event::Pointer(PointerEvent::Down(e)) = &cx.event {
    ///             if let Some(pointer_id) = e.pointer.pointer_id {
    ///                 self.id.set_pointer_capture(pointer_id);
    ///             }
    ///         }
    ///         EventPropagation::Continue
    ///     }
    /// }
    /// ```
    pub fn set_pointer_capture(&self, pointer_id: PointerId) {
        self.add_update_message(UpdateMessage::SetPointerCapture {
            element_id: self.element_id(),
            pointer_id,
        });
    }

    /// Release pointer capture from this view.
    ///
    /// If this view has capture for the specified pointer, the capture will be
    /// released on the next pointer event. A `LostPointerCapture` event will be
    /// fired when the release takes effect.
    ///
    /// Note: This only releases capture if this view currently has it.
    /// It's safe to call even if this view doesn't have capture.
    pub fn release_pointer_capture(&self, pointer_id: PointerId) {
        self.add_update_message(UpdateMessage::ReleasePointerCapture {
            element_id: self.element_id(),
            pointer_id,
        });
    }

    /// Send a message to the application to open the Inspector for this Window
    pub fn inspect(&self) {
        self.add_update_message(UpdateMessage::Inspect);
    }

    /// Scrolls the view and all direct and indirect children to bring the view to be
    /// visible. The optional rectangle can be used to add an additional offset and intersection.
    pub fn scroll_to(&self, rect: Option<Rect>) {
        self.add_update_message(UpdateMessage::ScrollTo {
            id: self.element_id(),
            rect,
            is_focus: false,
        });
    }

    pub(crate) fn transition_anim_complete(&self) {
        self.add_update_message(UpdateMessage::ViewTransitionAnimComplete(*self));
    }

    pub(crate) fn update_animation(
        &self,
        offset: StackOffset<Animation>,
        mut animation: Animation,
    ) {
        animation.anchor_start(self.now());
        let state = self.state();
        state.borrow_mut().animations.set(offset, animation);
        self.request_style(StyleReason::animation());
    }

    pub(crate) fn update_animation_state(
        &self,
        offset: StackOffset<Animation>,
        command: AnimStateCommand,
    ) {
        let now = self.now();
        let view_state = self.state();
        view_state
            .borrow_mut()
            .animations
            .update(offset, move |anim| anim.transition(command, now));
        self.request_style(StyleReason::animation());
    }

    /// Send a state update to the `update` method of the associated View
    pub fn update_state(&self, state: impl Any) {
        self.add_update_message(UpdateMessage::State {
            id: *self,
            state: Box::new(state),
        });
    }

    /// Add an callback on an action for a given `EventListener`
    pub(crate) fn add_event_listener(
        &self,
        listener: EventListenerKey,
        action: Box<EventCallback>,
        config: EventCallbackConfig,
    ) {
        self.add_update_message(crate::message::UpdateMessage::RegisterListener(
            listener, *self,
        ));
        let state = self.state();
        state
            .borrow_mut()
            .add_event_listener(listener, action, config);
        crate::accessibility::mark(*self, SemanticsMark::Fill);
    }

    /// Set a callback that should be run when the view is removed from the view tree
    pub fn add_cleanup_listener(&self, action: Rc<dyn Fn()>) {
        let state = self.state();
        state.borrow_mut().add_cleanup_listener(action);
    }

    /// Get the resolved style for this view (base + selectors + classes).
    ///
    /// This contains all style properties explicitly set on this view, including
    /// properties from applied classes and resolved selectors. It does NOT include
    /// inherited properties from ancestor views (like font_size, color, etc.).
    ///
    /// ## When to use
    /// Use `combined_style` when you need to know what this specific view defines:
    /// - Checking if THIS view explicitly sets a property
    /// - Computing what should propagate to children (class definitions)
    /// - Building cache keys for style resolution
    /// - Style resolution logic that shouldn't include inherited noise
    ///
    /// ## When NOT to use
    /// Do not use for rendering or layout - use `computed_style` instead (accessed
    /// via prop extractors in style_pass), which includes inherited properties and
    /// represents what the user will actually see.
    ///
    /// ## Warning
    /// The view styles do not store property transition states, only markers of which
    /// properties _should_ be transitioned over time on change.
    ///
    /// If you have a property that could be transitioned over time, make sure to use
    /// a [prop extractor](crate::prop_extractor) that is updated in a style method
    /// of the View to extract the property.
    pub fn combined_style(&self) -> Style {
        self.state().borrow().combined_style.clone()
    }

    /// Add a class to the list of style classes that are associated with this `ViewId`
    pub fn add_class(&self, class: StyleClassRef) {
        let state = self.state();
        state.borrow_mut().classes.push(class);
        self.request_style(StyleReason::class_cx(smallvec![class]));
    }

    /// Remove a class from the list of style classes that are associated with this `ViewId`
    pub fn remove_class(&self, class: StyleClassRef) {
        let state = self.state();
        state.borrow_mut().classes.retain_mut(|c| *c != class);
        self.request_style(StyleReason::class_cx(smallvec![class]));
    }

    /// Puts the class `new` where `old` stands among this view's classes, so that it keeps its
    /// order among those an app added.
    pub(crate) fn replace_class(&self, old: StyleClassRef, new: StyleClassRef) {
        let state = self.state();
        for class in &mut state.borrow_mut().classes {
            if *class == old {
                *class = new;
            }
        }
        self.request_style(StyleReason::class_cx(smallvec![old, new]));
    }

    pub(crate) fn update_style(&self, offset: StackOffset<Style>, style: Style) {
        let state = VIEW_STORAGE.with_borrow(|s| s.states.get(*self).cloned());
        if let Some(state) = state {
            state.borrow_mut().style.set(offset, style);
            self.request_style(StyleReason::full_recalc());
        }
    }

    /// Set the cursor.
    ///
    /// This will be overridden by any cursor set by view styles and will be overriden by cursors set on visual ids.
    pub fn set_cursor(&self, cursor: Option<crate::style::CursorStyle>) {
        self.state().borrow_mut().user_cursor = cursor;
    }

    /// Keeps an event from this view: from its [`View::event_capture`](crate::View::event_capture)
    /// and [`View::event`](crate::View::event), from the listeners on it, and from what floem does
    /// by itself. See
    /// [`Decorators::disable_default_event`](crate::views::Decorators::disable_default_event).
    pub fn disable_default_event(&self, event: EventListenerKey) {
        self.state()
            .borrow_mut()
            .disable_default_events
            .insert(event);
    }

    /// Lets the view have an event again that
    /// [`disable_default_event`](Self::disable_default_event) kept from it.
    pub fn remove_disable_default_event(&self, event: EventListenerKey) {
        self.state()
            .borrow_mut()
            .disable_default_events
            .remove(&event);
    }

    pub(crate) fn has_disabled_any(&self, keys: &[EventListenerKey]) -> bool {
        let state = self.state();
        let disabled = &state.borrow().disable_default_events;
        !disabled.is_empty() && keys.iter().any(|key| disabled.contains(key))
    }

    /// Whether this view has disabled the pointer event `L`, or every one.
    pub(crate) fn has_disabled_pointer<L: EventListenerTrait>(&self, _: L) -> bool {
        self.has_disabled_any(&[L::listener_key(), AnyPointer::listener_key()])
    }

    /// Alter the visibility of the current window the view represented by this ID
    /// is in.
    pub fn window_visible(&self, visible: bool) {
        if let Some(root) = self.try_root() {
            tell_window(
                root,
                UpdateMessage::Window(WindowUpdate::Visibility(visible)),
            );
        }
    }

    /// Request removal of views during the update phase.
    ///
    /// This schedules the views to be removed with proper cleanup
    /// (cleanup listeners, taffy nodes, recursive children removal).
    /// Used by `keyed_children` for efficient keyed diffing.
    pub fn request_remove_views(&self, view_ids: Vec<ViewId>) {
        if !view_ids.is_empty() {
            self.add_update_message(UpdateMessage::RemoveViews(view_ids));
        }
    }

    /// Queue a reactive children setup to run during the next update cycle.
    ///
    /// The setup function is called when the message is processed, in the scope this was called
    /// in or in that of the nearest view around this one that has one, whichever is the inner.
    /// Every `ParentView` call sets up its children this way.
    #[doc(hidden)]
    pub fn setup_reactive_children_deferred(&self, setup: impl FnOnce() + 'static) {
        self.add_update_message(UpdateMessage::SetupReactiveChildren {
            setup: DeferredReactiveSetup::new(*self, setup),
        });
    }

    /// Queues `msg` for this view's window, found by its root when messages are processed.
    pub(crate) fn add_update_message(&self, msg: UpdateMessage) {
        let _ = CENTRAL_UPDATE_MESSAGES.try_with(|msgs| {
            let mut msgs = msgs.borrow_mut();
            msgs.push((*self, msg));
        });
    }

    /// Send a state update that will be placed in deferred messages
    // TODO: what is the difference?
    pub fn update_state_deferred(&self, state: impl Any) {
        CENTRAL_DEFERRED_UPDATE_MESSAGES.with_borrow_mut(|msgs| {
            msgs.push((*self, Box::new(state)));
        });
    }

    /// Get a layout in screen-coordinates for this view, if possible.
    pub fn screen_layout(&self) -> Option<ScreenLayout> {
        crate::layout::try_create_screen_layout(self)
    }

    /// Set the custom style parent to make it so that a view will pull it's style context from a different parent.
    /// This is useful for overlays that are children of the window root but should pull their style cx from the creating view
    ///
    /// Tab goes by it too: an overlay of the window comes right behind its style parent and what is
    /// in that, and one without a style parent behind the app's view.
    pub fn set_style_parent(&self, parent_id: ViewId) {
        self.state().borrow_mut().style_cx_parent = Some(parent_id);
        crate::bump_focus_nav_meta_revision();
    }

    /// Clear the custom style parent
    pub fn clear_style_parent(&self) {
        self.state().borrow_mut().style_cx_parent = None;
        crate::bump_focus_nav_meta_revision();
    }

    /// Registers a `ParentView` call on this view and returns its index. Its children keep its
    /// place: after the children no call holds, then in call order.
    pub(crate) fn add_child_call(&self) -> usize {
        let state = self.state();
        let mut state = state.borrow_mut();
        state.child_calls.push(ChildCall::default());
        state.child_calls.len() - 1
    }

    /// Runs `setup` in a new scope that call `call` owns, disposed with this view.
    pub(crate) fn in_child_call_scope(&self, call: usize, setup: impl FnOnce()) {
        let scope = Scope::current().create_child();
        self.state().borrow_mut().child_calls[call].scope = Some(scope);
        scope.enter(setup);
    }

    /// A new child of the scope found from this view's place in the tree, disposed with this
    /// view.
    pub(crate) fn owned_child_scope(&self) -> Scope {
        let call = self.add_child_call();
        let mut owned = None;
        self.find_scope()
            .unwrap_or_else(Scope::current)
            .enter(|| self.in_child_call_scope(call, || owned = Some(Scope::current())));
        owned.expect("the setup ran in the new scope")
    }

    /// Has `scope` disposed with this view, once its cleanup has run.
    pub(crate) fn own_scope(&self, scope: Scope) {
        let call = self.add_child_call();
        self.state().borrow_mut().child_calls[call].scope = Some(scope);
    }

    /// Records `views`, built for call `call`, as waiting to go in.
    pub(crate) fn set_child_call_waiting(&self, call: usize, views: Vec<ViewId>) {
        // A view built in no window has no state of its own, and no call in it.
        if let Some(call) = self.state().borrow_mut().child_calls.get_mut(call) {
            call.waiting = views;
        }
    }

    /// The views built for this one that are not among its children yet.
    pub(crate) fn waiting_children(&self) -> Vec<ViewId> {
        self.state()
            .borrow()
            .child_calls
            .iter()
            .flat_map(|call| call.waiting.iter().copied())
            .collect()
    }

    /// Runs the cleanup actions of this view and of the views under it, children first and
    /// untracked, and drops them, so the view's later removal does not run them again. Call
    /// before disposing the scope the view was built in.
    ///
    /// From here on the view and those under it [take nothing more](Self::takes_messages).
    pub(crate) fn run_cleanup(&self) {
        VIEW_STORAGE.with_borrow_mut(|s| s.leaving.insert(*self));
        for child in self.children().into_iter().chain(self.waiting_children()) {
            child.run_cleanup();
        }
        let listeners = std::mem::take(&mut *self.state().borrow().cleanup_listeners.borrow_mut());
        floem_reactive::Effect::untrack(|| {
            for action in listeners {
                action();
            }
        });
    }

    /// Whether the view is there and its code can run: its cleanup has not run ahead of its
    /// removal. Once it has, the scope the code was made in may be gone.
    pub(crate) fn takes_messages(&self) -> bool {
        VIEW_STORAGE.with_borrow(|s| s.view_ids.contains_key(*self) && !s.is_leaving(*self))
    }

    /// The children call `call` holds.
    pub(crate) fn child_call_children(&self, call: usize) -> Vec<ViewId> {
        self.state().borrow().child_calls[call].children.clone()
    }

    /// Makes `children` call `call`'s children, in its place among this view's children, and
    /// returns the ones it held before. Nothing else in the list moves.
    pub(crate) fn set_child_call_children(
        &self,
        call: usize,
        children: Vec<ViewId>,
    ) -> Vec<ViewId> {
        let current = self.children();
        let (old, list) = {
            let state = self.state();
            let mut state = state.borrow_mut();
            let calls = &mut state.child_calls;
            let held: FxHashSet<ViewId> = calls
                .iter()
                .flat_map(|c| c.children.iter().copied())
                .collect();
            let old = std::mem::replace(&mut calls[call].children, children);
            let mut list: Vec<ViewId> = current.into_iter().filter(|c| !held.contains(c)).collect();
            list.extend(calls.iter().flat_map(|c| c.children.iter().copied()));
            (old, list)
        };
        self.set_children_ids(list.into_iter().filter(ViewId::is_valid).collect());
        old
    }

    /// [`Self::set_child_call_children`] for views not yet in the tree.
    pub(crate) fn set_child_call_views(
        &self,
        call: usize,
        views: Vec<Box<dyn View>>,
    ) -> Vec<ViewId> {
        let ids: Vec<ViewId> = views.iter().map(|v| v.id()).collect();
        for &child_id in &ids {
            assert_same_root(*self, child_id);
        }
        {
            let state = self.state();
            let mut state = state.borrow_mut();
            // A call set up in call order lands at the end: append, as `add_child` does, so a
            // view with n `child` calls builds in O(n) rather than rebuilding its list n times.
            if state.child_calls[call..]
                .iter()
                .all(|c| c.children.is_empty())
            {
                state.child_calls[call].children = ids;
                drop(state);
                self.push_children(views);
                return Vec::new();
            }
        }
        for view in views {
            view.id().set_view(view);
        }
        self.set_child_call_children(call, ids)
    }

    /// [`Self::set_child_call_views`], then each child's own scope re-parented under this view's,
    /// as [`Self::add_child`] and [`Self::set_children_vec`] do. Only for children built before
    /// the call: a reactive call's children keep their scopes under the run that disposes them.
    pub(crate) fn attach_child_call_views(
        &self,
        call: usize,
        views: Vec<Box<dyn View>>,
    ) -> Vec<ViewId> {
        let ids: Vec<ViewId> = views.iter().map(|v| v.id()).collect();
        let old = self.set_child_call_views(call, views);
        for child in ids {
            reparent_scope_if_needed(child, *self);
        }
        old
    }

    /// Set the scope for this view.
    ///
    /// Views that provide context to children (like Combobox, Dialog, etc.) should
    /// call this in their `into_view()` to store their scope. This scope is then
    /// used when processing deferred children so they have access to the context.
    ///
    /// The scope hierarchy is kept in sync with the view hierarchy, so when
    /// a parent scope is disposed, all child scopes are also disposed.
    pub fn set_scope(&self, scope: Scope) {
        self.state().borrow_mut().scope = Some(scope);
    }

    /// Get the scope for this view, if one was set.
    pub fn scope(&self) -> Option<Scope> {
        self.state().borrow().scope
    }

    /// Find the nearest ancestor (including self) that has a scope.
    ///
    /// This walks up the view tree to find the first view with a scope,
    /// which should be used when building deferred children. A view waiting to go in, while
    /// others play their remove animations, continues at the view it will go in under.
    pub fn find_scope(&self) -> Option<Scope> {
        let mut current = Some(*self);
        while let Some(id) = current {
            if let Some(scope) = id.scope() {
                return Some(scope);
            }
            current = id.parent().or_else(|| crate::message::waiting_under(id));
        }
        None
    }

    /// The clip of this view in the box tree, in its own coordinates.
    pub fn local_clip(&self) -> Option<RoundedRect> {
        let element_id = self.element_id();
        VIEW_STORAGE
            .with_borrow_mut(|s| {
                let box_tree = s.box_tree(*self);
                box_tree.borrow().local_clip(element_id.0)
            })
            .flatten()
    }

    /// Create a visual that is a child of the current view.
    ///
    /// This will make it so that the visual id can receive events through the `ViewID`
    pub fn create_child_element_id(&self, z_index: i32) -> ElementId {
        let parent_box_node = self.element_id();
        VIEW_STORAGE.with_borrow_mut(|s| {
            let box_tree = s.box_tree(*self);
            let child_element_id = box_tree.borrow_mut().insert(
                Some(parent_box_node.0),
                understory_box_tree::LocalNode::default(),
            );
            let element_id = ElementId(child_element_id, *self, false);
            box_tree
                .borrow_mut()
                .set_element_meta(child_element_id, Some(crate::ElementMeta::new(element_id)));
            box_tree.borrow_mut().set_z_index(child_element_id, z_index);
            element_id
        })
    }

    /// Read focus navigation metadata for a specific element owned by this view.
    pub fn focus_nav_meta_for_element(&self, element_id: ElementId) -> Option<FocusNavMeta> {
        let box_tree = self.box_tree();
        box_tree.borrow().focus_nav_meta(element_id.0)
    }

    /// Replace focus navigation metadata for a specific element.
    ///
    /// Returns `false` when the element is stale and no metadata was written.
    pub fn set_focus_nav_meta_for_element(
        &self,
        element_id: ElementId,
        focus: FocusNavMeta,
    ) -> bool {
        debug_assert_eq!(
            element_id.owning_id(),
            *self,
            "element must be owned by this view"
        );
        let box_tree = self.box_tree();
        let mut box_tree = box_tree.borrow_mut();
        if !box_tree.set_focus_nav_meta(element_id.0, focus) {
            return false;
        }
        crate::bump_focus_nav_meta_revision();
        true
    }

    /// Set whether an owned element can receive focus at all.
    ///
    /// Clearing focusability also clears keyboard navigation.
    pub fn set_focusable_for_element(&self, element_id: ElementId, focusable: bool) -> bool {
        debug_assert_eq!(
            element_id.owning_id(),
            *self,
            "element must be owned by this view"
        );
        let box_tree = self.box_tree();
        let mut box_tree = box_tree.borrow_mut();
        if !box_tree.set_focusable(element_id.0, focusable) {
            return false;
        }
        crate::bump_focus_nav_meta_revision();
        true
    }

    /// Set whether an owned element participates in keyboard traversal.
    ///
    /// Enabling keyboard navigation also enables focusability.
    pub fn set_keyboard_navigable_for_element(
        &self,
        element_id: ElementId,
        keyboard_navigable: bool,
    ) -> bool {
        debug_assert_eq!(
            element_id.owning_id(),
            *self,
            "element must be owned by this view"
        );
        let box_tree = self.box_tree();
        let mut box_tree = box_tree.borrow_mut();
        if !box_tree.set_keyboard_navigable(element_id.0, keyboard_navigable) {
            return false;
        }
        crate::bump_focus_nav_meta_revision();
        true
    }

    /// Set or clear group membership used by keyboard focus traversal policies.
    pub fn set_focus_group_for_element(
        &self,
        element_id: ElementId,
        group: Option<understory_focus::FocusSymbol>,
    ) -> bool {
        let Some(mut focus) = self.focus_nav_meta_for_element(element_id) else {
            return false;
        };
        focus.group = group;
        self.set_focus_nav_meta_for_element(element_id, focus)
    }

    /// Register this view to receive a specific event type.
    ///
    /// Views must register for events they want to receive through the broadcast
    /// dispatch system, such as [`LayoutChanged`](crate::event::LayoutChanged)
    /// or [`VisualChanged`](crate::event::VisualChanged).
    pub fn register_listener(&self, key: listener::EventListenerKey) {
        self.add_update_message(UpdateMessage::RegisterListener(key, *self));
    }

    /// Unregister this view from receiving a specific event type.
    pub fn remove_listener(&self, key: listener::EventListenerKey) {
        self.add_update_message(UpdateMessage::RemoveListener(key, *self));
    }

    /// Dispatch an event to this view using the specified routing strategy.
    ///
    /// This queues an event to be dispatched during the next event processing cycle.
    /// The event will be routed according to `route_kind`.
    ///
    /// # Arguments
    ///
    /// * `event` - The event to dispatch
    /// * `route_kind` - The routing strategy to use:
    ///   - `RouteKind::Directed { target, phases }` - Routes to target with specified phases
    ///     - Use `Phases::all()` for full capture/bubble
    ///     - Use `Phases::TARGET` for direct dispatch only
    ///     - Use `Phases::BUBBLE` for bubble-only dispatch
    ///   - `RouteKind::Spatial { point, phases }` - Routes based on hit testing at a point
    ///   - `RouteKind::Subtree { target, respect_propagation }` - Routes to target and all descendants
    ///   - `RouteKind::Focused { phases }` - Routes to currently focused view
    ///   - `RouteKind::Broadcast { respect_propagation }` - Broadcasts to all views
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use floem::event::Phases;
    /// # use floem::event::{Event, InteractionEvent, RouteKind};
    /// # use floem::ViewId;
    /// # let view_id = ViewId::new();
    /// # let focused_view = view_id.element_id();
    /// // Dispatch a click directly to a specific view (target only, no propagation)
    /// view_id.route_event(
    ///     Event::Interaction(InteractionEvent::Click),
    ///     RouteKind::Directed {
    ///         target: view_id.element_id(),
    ///         phases: Phases::TARGET
    ///     }
    /// );
    ///
    /// // Dispatch a key event with full capture/bubble phases
    /// # if false {
    /// # let key_event = unimplemented!();
    /// # view_id.route_event(
    /// #     Event::Key(key_event),
    /// #     RouteKind::Directed {
    /// #         target: focused_view,
    /// #         phases: Phases::all()
    /// #     }
    /// # );
    /// # }
    /// ```
    pub fn route_event(&self, event: crate::event::Event, route_kind: RouteKind) {
        self.route_event_with_caused_by(event, route_kind, None);
    }

    /// Dispatch an event with an optional causing event.
    ///
    /// This is [`route_event`](Self::route_event) with an event that caused this one, which is in
    /// [`EventCx::triggered_by`](crate::context::EventCx::triggered_by).
    ///
    /// # Arguments
    ///
    /// * `event` - The event to dispatch
    /// * `route_kind` - The routing strategy to use
    /// * `caused_by` - An optional event that caused this dispatch (e.g., a PointerDown that caused a Click)
    pub fn route_event_with_caused_by(
        &self,
        event: crate::event::Event,
        route_kind: RouteKind,
        caused_by: Option<crate::event::Event>,
    ) {
        self.add_update_message(UpdateMessage::RouteEvent {
            id: self.element_id(),
            event: Box::new(event),
            route_kind,
            triggered_by: caused_by.map(Box::new),
        });
    }
}

impl From<ViewId> for ElementId {
    fn from(value: ViewId) -> Self {
        value.element_id()
    }
}

/// Has the scope of a view end with `around`, the nearest scope of the views around it.
///
/// A scope already within `around` stays where it was made: under an item of a list, which has a
/// scope that no view tells of. One that `around` is within stays too, or the two would form a
/// cycle.
fn put_scope_under(scope: Scope, around: Scope) {
    if !scope.is_within(around) && !around.is_within(scope) {
        scope.set_parent(around);
    }
}

/// Re-parent a child view's scope under the nearest ancestor's scope.
///
/// This ensures that the Scope hierarchy matches the View hierarchy, which is
/// important for proper cleanup - when a parent scope is disposed, all child
/// scopes (and their signals/effects) are also disposed.
///
/// This handles the case where views are constructed eagerly (children created
/// before parents) - the scopes may have been created in the wrong order, so
/// we fix up the hierarchy when the view tree is assembled.
///
/// If the parent scope can't be found yet (because the view tree isn't fully
/// assembled), the child is added to a pending list and will be re-parented
/// later via `process_pending_scope_reparents`.
fn reparent_scope_if_needed(child_id: ViewId, parent_id: ViewId) {
    // Get child's scope (if it has one)
    let child_scope = child_id.scope();
    if let Some(child_scope) = child_scope {
        // Find the nearest ancestor with a scope
        if let Some(parent_scope) = parent_id.find_scope() {
            put_scope_under(child_scope, parent_scope);
        } else {
            // Parent scope not found yet - the view tree might not be fully assembled.
            // Add to pending list for later processing.
            PENDING_SCOPE_REPARENTS.with_borrow_mut(|pending| {
                pending.insert(child_id);
            });
        }
    }
}

/// Process any views that had scope re-parenting deferred.
///
/// This should be called after the view tree is fully assembled (e.g., after
/// processing all update messages). It attempts to re-parent scopes that
/// couldn't find a parent scope when they were first added.
pub(crate) fn process_pending_scope_reparents() {
    // Fast path: skip if nothing pending (common case)
    let has_pending = PENDING_SCOPE_REPARENTS.with_borrow(|pending| !pending.is_empty());
    if !has_pending {
        return;
    }

    PENDING_SCOPE_REPARENTS.with_borrow_mut(|pending| {
        pending.retain(|child_id| {
            // First check if this ViewId is still valid (not from a disposed view/window)
            // This is important for parallel test isolation
            if !child_id.is_valid() {
                return false; // Remove stale ViewId from pending
            }

            // Check if view still exists and has a scope
            let child_scope = child_id.scope();
            if let Some(child_scope) = child_scope {
                // Try to find a parent scope by walking up from the parent
                if let Some(parent_id) = child_id.parent()
                    && let Some(parent_scope) = parent_id.find_scope()
                {
                    put_scope_under(child_scope, parent_scope);
                    return false; // Successfully handled, remove from pending
                }
                true // Still pending, keep in the set
            } else {
                false // No scope, remove from pending
            }
        });
    });
}

/// Panics when `child` was built under a window root other than `parent`'s. A view's boxes live
/// in the box tree of the window it was built under, and attaching it elsewhere would reparent
/// its box ids in a tree where they name other boxes.
pub(crate) fn assert_same_root(parent: ViewId, child: ViewId) {
    let (parent_root, child_root) =
        VIEW_STORAGE.with_borrow(|s| (s.root.get(parent).copied(), s.root.get(child).copied()));
    if parent_root != child_root {
        panic!(
            "view {child:?} ({}) was built under window root {child_root:?} but is being attached \
             to view {parent:?} ({}) under window root {parent_root:?}: a view must be built under \
             the window it is shown in",
            child.debug_name(),
            parent.debug_name(),
        );
    }
}

fn box_tree_parent_element_id_for_child(
    storage: &mut ViewStorage,
    logical_parent_id: ViewId,
    child_id: ViewId,
) -> ElementId {
    if storage.overlays.contains_key(child_id) {
        let root_id = *storage
            .root
            .get(child_id)
            .expect("all view ids are created with a root");
        storage.state(root_id).borrow().element_id
    } else {
        storage.state(logical_parent_id).borrow().element_id
    }
}

impl ViewId {
    /// Set the selected state for child views during styling.
    /// This should be used by parent views to propagate selected state to their children.
    /// Only requests a style update if the state actually changes.
    pub fn parent_set_selected(&self) {
        let changed = {
            let state = self.state();
            let mut state = state.borrow_mut();
            if !state.parent_set_style_interaction.selected {
                state.parent_set_style_interaction.selected = true;
                true
            } else {
                false
            }
        };
        if changed {
            self.request_style(StyleReason::with_selector(StyleSelector::Selected));
        }
    }

    /// Clear the selected state for child views during styling.
    /// This should be used by parent views to clear selected state propagation to their children.
    /// Only requests a style update if the state actually changes.
    pub fn parent_clear_selected(&self) {
        let changed = {
            let state = self.state();
            let mut state = state.borrow_mut();
            if state.parent_set_style_interaction.selected {
                state.parent_set_style_interaction.selected = false;
                true
            } else {
                false
            }
        };
        if changed {
            self.request_style(StyleReason::with_selector(StyleSelector::Selected));
        }
    }

    /// Set the disabled state for child views during styling.
    /// This should be used by parent views to propagate disabled state to their children.
    /// Only requests a style update if the state actually changes.
    pub fn parent_set_disabled(&self) {
        let changed = {
            let state = self.state();
            let mut state = state.borrow_mut();
            if !state.parent_set_style_interaction.disabled {
                state.parent_set_style_interaction.disabled = true;
                true
            } else {
                false
            }
        };
        if changed {
            self.request_style(StyleReason::with_selector(StyleSelector::Disabled));
        }
    }

    /// Clear the disabled state for child views during styling.
    /// This should be used by parent views to clear disabled state propagation to their children.
    /// Only requests a style update if the state actually changes.
    pub fn parent_clear_disabled(&self) {
        let changed = {
            let state = self.state();
            let mut state = state.borrow_mut();
            if state.parent_set_style_interaction.disabled {
                state.parent_set_style_interaction.disabled = false;
                true
            } else {
                false
            }
        };
        if changed {
            self.request_style(StyleReason::with_selector(StyleSelector::Disabled));
        }
    }

    /// Hide this view from layout. Sets the parent set visibility state directly.
    /// Skips the normal transition animation logic.
    /// This should be used by parent views to set hidden state propagation to their children.
    /// Only requests a style update if the state actually changes.
    pub fn set_hidden(&self) {
        use crate::view::state::VisibilityPhase;
        let changed = {
            let state = self.state();
            let mut state = state.borrow_mut();
            if !state.parent_set_style_interaction.hidden {
                state.parent_set_style_interaction.hidden = true;
                state.visibility.phase = VisibilityPhase::Hidden;
                true
            } else {
                false
            }
        };
        if changed {
            self.request_style(StyleReason::visibility());
        }
    }

    /// Show this view in layout. Clears the parent set hidden state.
    /// This should be used by parent views to clear hidden state propagation to their children.
    /// Only requests a style update if the state actually changes.
    pub fn set_visible(&self) {
        use crate::view::state::VisibilityPhase;
        let changed = {
            let state = self.state();
            let mut state = state.borrow_mut();
            if state.parent_set_style_interaction.hidden {
                state.parent_set_style_interaction.hidden = false;
                // Reset phase to Initial so the normal transition logic can run
                state.visibility.phase = VisibilityPhase::Initial;
                true
            } else {
                false
            }
        };
        if changed {
            self.request_style(StyleReason::visibility());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ViewId;
    use crate::HasViewId;
    use crate::event::listener::{self, EventListenerTrait};
    use crate::{
        event::EventCallbackConfig,
        headless::{HeadlessHarness, TestRoot},
        message::{CENTRAL_UPDATE_MESSAGES, UPDATE_MESSAGES},
        views::Empty,
    };

    fn set_current(view: Option<ViewId>) {
        crate::window::current::set_or_unset(view);
    }

    /// A window holding one empty view, built and laid out.
    fn laid_out() -> (ViewId, HeadlessHarness) {
        let root = TestRoot::new();
        let view = Empty::new();
        let id = view.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.rebuild();
        assert!(
            !harness.with_window(|window| window.window_state.needs_layout),
            "no layout is pending after the first build"
        );
        (id, harness)
    }

    #[test]
    fn a_layout_request_with_no_current_view_lays_out_the_views_window() {
        let (id, mut harness) = laid_out();

        set_current(None);
        id.request_layout();
        harness.process_update_messages();

        assert!(
            harness.with_window(|window| window.window_state.needs_layout),
            "the view's window lays out again"
        );
    }

    #[test]
    fn a_layout_request_goes_to_the_views_window_while_another_is_current() {
        let (id_a, mut harness_a) = laid_out();
        let (_, mut harness_b) = laid_out();

        set_current(Some(harness_b.root_id()));
        id_a.request_layout();
        harness_b.process_update_messages();
        harness_a.process_update_messages();

        assert!(
            harness_a.with_window(|window| window.window_state.needs_layout),
            "window A, the view's, lays out again"
        );
        assert!(
            !harness_b.with_window(|window| window.window_state.needs_layout),
            "window B, current at the request, does not"
        );
    }

    /// A view sized only by its own `view_style`, so nothing but its state's first request
    /// asks for its style pass.
    struct SelfStyled(ViewId);

    impl crate::View for SelfStyled {
        fn id(&self) -> ViewId {
            self.0
        }

        fn view_style(&self) -> Option<crate::style::Style> {
            Some(crate::style::Style::new().size(37.0, 11.0))
        }
    }

    #[test]
    fn a_view_whose_state_is_first_made_with_no_current_view_gets_its_first_style_pass() {
        let root = TestRoot::new();
        let id = ViewId::new();

        set_current(None);
        let _ = id.state();
        set_current(Some(root.id()));

        let mut harness = HeadlessHarness::new_with_size(root, SelfStyled(id), 100.0, 100.0);
        harness.rebuild();

        let rect = harness.layout_rect_in_parent(id);
        assert_eq!(
            (rect.width(), rect.height()),
            (37.0, 11.0),
            "the view is styled 37 by 11"
        );
    }

    /// A view request, by name.
    type ViewRequest = (&'static str, fn(ViewId));

    /// Each view request the window runs for the view.
    fn view_requests() -> Vec<ViewRequest> {
        vec![
            ("request_layout", |id| id.request_layout()),
            ("request_mark_view_layout_dirty", |id| {
                id.request_mark_view_layout_dirty()
            }),
            ("request_box_tree_update", |id| id.request_box_tree_update()),
            ("request_box_tree_update_for_view", |id| {
                id.request_box_tree_update_for_view()
            }),
            ("request_box_tree_commit", |id| id.request_box_tree_commit()),
            ("request_all", |id| id.request_all()),
            ("register_listener", |id| {
                id.register_listener(listener::PointerDown::listener_key())
            }),
            ("add_event_listener", |id| {
                id.add_event_listener(
                    listener::PointerDown::listener_key(),
                    Box::new(|_| crate::event::EventPropagation::Continue),
                    EventCallbackConfig::default(),
                )
            }),
        ]
    }

    /// How many update messages are queued for the window whose root is `root`.
    fn queued_for(root: ViewId) -> usize {
        let direct = UPDATE_MESSAGES.with_borrow(|msgs| msgs.get(&root).map(Vec::len).unwrap_or(0));
        let central = CENTRAL_UPDATE_MESSAGES
            .with_borrow(|msgs| msgs.iter().filter(|(id, _)| id.root() == root).count());
        direct + central
    }

    fn clear_queues() {
        UPDATE_MESSAGES.with_borrow_mut(|msgs| msgs.clear());
        CENTRAL_UPDATE_MESSAGES.with_borrow_mut(|msgs| msgs.clear());
    }

    #[test]
    fn a_views_requests_queue_for_its_window_whichever_is_current() {
        let (id_a, harness_a) = laid_out();
        let (_, harness_b) = laid_out();
        let (root_a, root_b) = (harness_a.root_id(), harness_b.root_id());

        for (name, request) in view_requests() {
            for current in [Some(root_b), None] {
                clear_queues();
                set_current(current);
                request(id_a);
                set_current(Some(root_a));

                assert!(
                    queued_for(root_a) > 0,
                    "{name} with {current:?} current queues for the view's window"
                );
                assert_eq!(
                    queued_for(root_b),
                    0,
                    "{name} with {current:?} current queues nothing for window B"
                );
            }
        }
    }

    #[test]
    fn what_a_view_in_no_window_is_given_leaves_nothing_behind() {
        use crate::prelude::*;
        use crate::view::VIEW_STORAGE;

        fn kept() -> [usize; 6] {
            VIEW_STORAGE.with_borrow(|s| {
                [
                    s.children.len(),
                    s.parent.len(),
                    s.root.len(),
                    s.views.len(),
                    s.states.len(),
                    s.overlays.len(),
                ]
            })
        }

        let before = kept();
        crate::window::current::outside_windows(|| {
            Empty::new().id().add_child(Empty::new().into_any());
            Empty::new().id().register_overlay();
        });
        assert_eq!(kept(), before);
    }
}
