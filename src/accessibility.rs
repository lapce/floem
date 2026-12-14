//! The semantics tree of a window, in AccessKit's types.
//!
//! [`tree_update`] builds a full [`accesskit::TreeUpdate`] for the window that holds a view, when
//! asked for. [`TreeUpdates`] streams a window's tree: the full tree, then only what changed.
//!
//! - One node per view whose element is visible, children in the view tree's order. A hidden view
//!   is left out with its subtree.
//! - The root is the window's root view: role [`Role::Window`], the window title as its label, and
//!   a `scale(effective scale)` transform.
//! - Every other node's transform maps its space into its parent node's space: its position, its
//!   own transform, and any scroll offset between the parent and it. Its bounds are its own rect in
//!   its own space. Composed through its ancestors' transforms below the root, a node's bounds are
//!   its unclipped rect in window logical coordinates; AccessKit composes the root's scale too.
//! - Each node starts with the generic fill: role [`Role::GenericContainer`], bounds, disabled,
//!   selected, the [`Action::Focus`] action when the view can take focus, the [`Action::Click`]
//!   action when it has a click listener, and `clips_children` when it clips. Then
//!   [`View::semantics`](crate::View::semantics) runs, then the
//!   [`semantics`](crate::views::Decorators::semantics) modifiers in the order they were applied.
//! - The update's focus is the focused view's node when that node is in the tree, else the root.
//!
//! A node's id is its view's id: see [`ViewId::accesskit_id`] and [`ViewId::from_accesskit_id`].
//!
//! [`perform_action`] delivers an [`accesskit::ActionRequest`] to its target view as an
//! [`AccessibilityAction`] event.

use std::cell::{Cell, RefCell};

use accesskit::{Action, ActionRequest, Node, NodeId, Rect, Role, TreeId, TreeInfo, TreeUpdate};
use floem_reactive::SignalTracker;
use peniko::kurbo;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::box_tree::{BoxTree, SemanticsMark, SemanticsMarks};
use crate::event::listener::{self, EventListenerTrait};
use crate::message::UpdateMessage;
use crate::{ElementId, ViewId};

/// What a window's semantics tree needs from its window state, kept current by the window.
#[derive(Clone)]
pub(crate) struct WindowSemantics {
    pub(crate) focus: Option<ElementId>,
    pub(crate) scale: f64,
    /// floem's own record: winit's X11 backend reports every title as empty.
    pub(crate) title: String,
}

thread_local! {
    static WINDOWS: RefCell<FxHashMap<ViewId, WindowSemantics>> = RefCell::default();
}

/// Records the window state of the window whose root view is `root`.
pub(crate) fn set_window_semantics(root: ViewId, semantics: WindowSemantics) {
    WINDOWS.with_borrow_mut(|windows| windows.insert(root, semantics));
}

/// Forgets the window whose root view is `root`.
pub(crate) fn remove_window_semantics(root: ViewId) {
    WINDOWS.with_borrow_mut(|windows| windows.remove(&root));
}

/// An AccessKit action request, delivered to its target view.
///
/// [`perform_action`] routes it at the target with capture, target and bubble phases. A handler
/// that stops it, or prevents its default, handles the request; otherwise floem's default runs
/// on the target:
///
/// - [`Action::Click`]: the click Space or Enter sends to a focused view.
/// - [`Action::Focus`]: focus the target. [`Action::Blur`]: clear focus if the target holds it.
/// - [`Action::ScrollIntoView`]: scroll the target into view.
/// - Any other action: nothing.
///
/// ```
/// use floem::accessibility::AccessibilityAction;
/// use floem::accesskit::{Action, ActionData};
/// use floem::prelude::*;
///
/// let level = RwSignal::new(0.0);
/// let slider = Empty::new().on_event_stop(
///     AccessibilityAction::listener(),
///     move |_cx, event: &AccessibilityAction| {
///         if let (Action::SetValue, Some(ActionData::NumericValue(value))) =
///             (event.request.action, &event.request.data)
///         {
///             level.set(*value);
///         }
///     },
/// );
/// ```
#[derive(Clone, Debug)]
pub struct AccessibilityAction {
    pub request: ActionRequest,
}

crate::custom_event!(
    AccessibilityAction,
    debug_fmt = |event, f| std::fmt::Debug::fmt(event, f)
);

/// Sends `request` to the window that holds `view`. Returns whether it was delivered.
///
/// It is delivered when its `target_tree` is [`TreeId::ROOT`] and its `target_node` is a live
/// view of that window that is not disabled as of the last style pass. The target receives it
/// as an [`AccessibilityAction`] event in the window's next update pass, and the default, if
/// any, runs then; a target disabled by that time gets neither.
///
/// ```
/// use floem::accessibility::perform_action;
/// use floem::accesskit::{Action, ActionRequest, TreeId};
/// use floem::prelude::*;
///
/// let button = Empty::new().action(|| println!("pressed"));
/// let id = button.id();
/// let delivered = perform_action(
///     id,
///     ActionRequest {
///         action: Action::Click,
///         target_tree: TreeId::ROOT,
///         target_node: id.accesskit_id(),
///         data: None,
///     },
/// );
/// ```
pub fn perform_action(view: ViewId, request: ActionRequest) -> bool {
    if request.target_tree != TreeId::ROOT {
        return false;
    }
    let Some(target) = ViewId::from_accesskit_id(request.target_node) else {
        return false;
    };
    if target.root() != view.root() || target.is_disabled() {
        return false;
    }
    target.add_update_message(UpdateMessage::AccessibilityAction {
        id: target.get_element_id(),
        request: Box::new(request),
    });
    true
}

/// Builds the full semantics tree of the window that holds `view`.
pub fn tree_update(view: ViewId) -> TreeUpdate {
    let root = view.root();
    let window = window_semantics(root);
    let box_tree = root.box_tree();
    let mut box_tree = box_tree.borrow_mut();
    box_tree.commit_before_read();
    let mut nodes = Vec::new();
    add_subtree(&mut box_tree, &window, root, None, &mut nodes);
    drop(box_tree);
    let focus = focus(&window, root, |view| {
        nodes.iter().any(|(id, _)| *id == view.accesskit_id())
    });
    TreeUpdate {
        nodes,
        tree: Some(tree_info(root)),
        tree_id: TreeId::ROOT,
        focus,
    }
}

/// A window's semantics tree as a stream of updates, for a platform adapter or a test.
///
/// The first [`next_update`](Self::next_update) returns the full tree. Each later one returns
/// the nodes rebuilt since the call before, each node whose list of visible children changed,
/// and the focus; with no change it returns no nodes. A view that enters the tree, added or
/// shown again, is sent with its visible subtree. A view outside the tree is never sent, and a
/// view that leaves it drops out of its parent's children.
///
/// A window can have any number of streams, each returning the changes since its own last
/// call. While it has none, floem keeps no semantics state for its views and runs no semantics
/// code. See [`View::semantics`](crate::View::semantics) for what rebuilds a node.
pub struct TreeUpdates {
    id: u64,
    root: ViewId,
}

impl TreeUpdates {
    /// Starts a stream of the window that holds `view`.
    pub fn new(view: ViewId) -> Self {
        let root = view.root();
        let id = NEXT_STREAM.replace(NEXT_STREAM.get() + 1);
        STREAMS.with_borrow_mut(|streams| streams.insert(id, Stream::new(root)));
        TRACKING.set(true);
        root.box_tree().borrow_mut().track_semantics(true);
        Self { id, root }
    }

    /// The window's next update.
    pub fn next_update(&mut self) -> TreeUpdate {
        let Some(mut stream) = STREAMS.with_borrow_mut(|streams| streams.remove(&self.id)) else {
            return tree_update(self.root);
        };
        let update = stream.next_update();
        STREAMS.with_borrow_mut(|streams| streams.insert(self.id, stream));
        update
    }
}

impl Drop for TreeUpdates {
    // Runs at thread exit when the stream is held in a thread local, so every thread local is
    // reached with `try_with`.
    fn drop(&mut self) {
        let root = self.root;
        let Ok((stream, any_left, window_left)) = STREAMS.try_with(|streams| {
            let mut streams = streams.borrow_mut();
            let stream = streams.remove(&self.id);
            let window_left = streams.values().any(|stream| stream.root == root);
            (stream, !streams.is_empty(), window_left)
        }) else {
            return;
        };
        let _ = TRACKING.try_with(|tracking| tracking.set(any_left));
        if !any_left {
            let _ = MARKS.try_with(|marks| *marks.borrow_mut() = SemanticsMarks::default());
        }
        let _ = crate::view::VIEW_STORAGE.try_with(|storage| {
            let mut storage = storage.borrow_mut();
            if !window_left && storage.view_ids.contains_key(root) {
                storage.box_tree(root).borrow_mut().track_semantics(false);
            }
        });
        drop(stream);
    }
}

thread_local! {
    static STREAMS: RefCell<FxHashMap<u64, Stream>> = RefCell::default();
    static NEXT_STREAM: Cell<u64> = const { Cell::new(0) };
    /// Whether any window has a stream; marks are dropped while none does.
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    /// Marks made outside a window's box tree, for every stream of the mark's window.
    static MARKS: RefCell<SemanticsMarks> = RefCell::default();
}

/// Records that `view`'s semantics may have changed, for its window's stream.
pub(crate) fn mark(view: ViewId, mark: SemanticsMark) {
    if TRACKING.get() {
        MARKS.with_borrow_mut(|marks| marks.insert(view, mark));
        // A mark made outside an update pass, as when only a semantics modifier reads the signal
        // that changed, needs one to reach the stream.
        crate::app::Application::request_update();
    }
}

/// Drops the marks held for `view`, which is being removed, so that a stream read rarely or never
/// holds marks only for live views.
pub(crate) fn forget(view: ViewId) {
    let _ = MARKS.try_with(|marks| {
        if let Ok(mut marks) = marks.try_borrow_mut() {
            marks.forget(view);
        }
    });
    let _ = STREAMS.try_with(|streams| {
        if let Ok(mut streams) = streams.try_borrow_mut() {
            for stream in streams.values_mut() {
                stream.pending.forget(view);
            }
        }
    });
}

/// The marks for a stream of `root`'s window, read while that stream is out of [`STREAMS`]:
/// `pending`, those its box tree recorded, and those made elsewhere. Every other stream gets its
/// own copy of each mark for its window, so no stream takes another's.
fn take_marks(root: ViewId, box_tree: &mut BoxTree, pending: SemanticsMarks) -> SemanticsMarks {
    let mut marks = pending;
    let recorded = box_tree.take_semantics_marks();
    let elsewhere = MARKS.with_borrow_mut(std::mem::take);
    STREAMS.with_borrow_mut(|streams| {
        for stream in streams.values_mut() {
            if stream.root == root {
                stream.pending.extend(recorded.clone());
            }
        }
        for (view, kind) in elsewhere.into_entries() {
            if !view.is_valid() {
                continue;
            }
            let window = view.root();
            if window == root {
                marks.insert(view, kind);
            }
            for stream in streams.values_mut() {
                if stream.root == window {
                    stream.pending.insert(view, kind);
                }
            }
        }
    });
    marks.extend(recorded);
    marks
}

/// What a window's stream has sent: the nodes in the tree its updates have built.
struct Stream {
    root: ViewId,
    sent: FxHashMap<ViewId, Sent>,
    /// Nodes whose box is placed under another box than their parent view's. Their transform
    /// can change with no change of their own, so each update checks them.
    displaced: FxHashSet<ViewId>,
    /// Marks for this stream taken by another stream's update.
    pending: SemanticsMarks,
}

struct Sent {
    parent: Option<ViewId>,
    children: Vec<ViewId>,
    /// The generic fill the node was last built from.
    fill: Node,
    /// Reruns nothing: marks the node when a signal its semantics read changes.
    _tracker: SignalTracker,
}

impl Stream {
    fn new(root: ViewId) -> Self {
        Self {
            root,
            sent: FxHashMap::default(),
            displaced: FxHashSet::default(),
            pending: SemanticsMarks::default(),
        }
    }

    fn next_update(&mut self) -> TreeUpdate {
        let root = self.root;
        let window = window_semantics(root);
        let box_tree_rc = root.box_tree();
        let mut box_tree = box_tree_rc.borrow_mut();
        box_tree.commit_before_read();
        let pending = std::mem::take(&mut self.pending);
        let marks = take_marks(root, &mut box_tree, pending);

        let mut nodes = Vec::new();
        let first = self.sent.is_empty();
        if first {
            self.add(&mut box_tree, &window, root, None, &mut nodes);
        } else {
            self.update(&mut box_tree, &window, root, marks, &mut nodes);
        }
        drop(box_tree);
        let focus = focus(&window, root, |view| self.sent.contains_key(&view));
        TreeUpdate {
            nodes,
            tree: first.then(|| tree_info(root)),
            tree_id: TreeId::ROOT,
            focus,
        }
    }

    /// Builds `view` and its visible subtree, records them as sent, and adds them to `nodes`.
    fn add(
        &mut self,
        box_tree: &mut BoxTree,
        window: &WindowSemantics,
        view: ViewId,
        parent: Option<ViewId>,
        nodes: &mut Vec<(NodeId, Node)>,
    ) {
        let mut record = |view: ViewId, built: Built| {
            if built.displaced {
                self.displaced.insert(view);
            } else {
                self.displaced.remove(&view);
            }
            self.sent.insert(
                view,
                Sent {
                    parent: built.parent,
                    children: built.children,
                    fill: built.fill,
                    _tracker: built.tracker,
                },
            );
        };
        add_subtree_tracked(box_tree, window, view, parent, nodes, &mut record);
    }

    fn update(
        &mut self,
        box_tree: &mut BoxTree,
        window: &WindowSemantics,
        root: ViewId,
        marks: SemanticsMarks,
        nodes: &mut Vec<(NodeId, Node)>,
    ) {
        let SemanticsMarks {
            mut rebuild,
            mut fill,
            mut children,
            visibility,
        } = marks;
        for view in visibility {
            if view.is_valid()
                && let Some(parent) = view.parent()
            {
                children.insert(parent);
            }
        }
        fill.insert(root);
        fill.extend(self.displaced.iter().copied());

        // Parents whose visible children changed, with their new lists.
        let mut new_children: FxHashMap<ViewId, Vec<ViewId>> = FxHashMap::default();
        for parent in children {
            let Some(sent) = self.sent.get(&parent) else {
                continue;
            };
            if !parent.is_valid() {
                continue;
            }
            let now = visible_children(box_tree, parent);
            if now != sent.children {
                new_children.insert(parent, now);
                rebuild.insert(parent);
            }
        }
        for view in fill {
            if rebuild.contains(&view) || !view.is_valid() {
                continue;
            }
            let Some(sent) = self.sent.get(&view) else {
                continue;
            };
            let (now, _) = generic_fill(box_tree, window, view, sent.parent);
            if now != sent.fill {
                rebuild.insert(view);
            }
        }

        // Children dropped from every list leave with their subtrees; moved ones rebuild.
        let adopted: FxHashMap<ViewId, ViewId> = new_children
            .iter()
            .flat_map(|(parent, list)| list.iter().map(|child| (*child, *parent)))
            .collect();
        for parent in new_children.keys() {
            // A parent inside a subtree dropped earlier in this loop is gone already.
            let Some(sent) = self.sent.get(parent) else {
                continue;
            };
            let dropped: Vec<ViewId> = sent
                .children
                .iter()
                .filter(|child| !adopted.contains_key(child))
                .copied()
                .collect();
            for child in dropped {
                if self
                    .sent
                    .get(&child)
                    .is_some_and(|c| c.parent == Some(*parent))
                {
                    self.remove_subtree(child);
                }
            }
        }
        for (child, parent) in &adopted {
            if let Some(sent) = self.sent.get_mut(child)
                && sent.parent != Some(*parent)
            {
                sent.parent = Some(*parent);
                rebuild.insert(*child);
            }
        }
        rebuild.retain(|view| self.sent.contains_key(view) && view.is_valid());

        for view in rebuild {
            if !self.sent.contains_key(&view) {
                continue;
            }
            let parent = self.sent[&view].parent;
            let built = build_tracked(box_tree, window, view, parent);
            let children = new_children
                .remove(&view)
                .unwrap_or_else(|| self.sent[&view].children.clone());
            let mut node = built.node;
            node.set_children(
                children
                    .iter()
                    .map(ViewId::accesskit_id)
                    .collect::<Vec<_>>(),
            );
            for child in &children {
                if !self.sent.contains_key(child) {
                    self.add(box_tree, window, *child, Some(view), nodes);
                }
            }
            if built.displaced {
                self.displaced.insert(view);
            } else {
                self.displaced.remove(&view);
            }
            let sent = self.sent.get_mut(&view).expect("checked above");
            sent.children = children;
            sent.fill = built.fill;
            sent._tracker = built.tracker;
            nodes.push((view.accesskit_id(), node));
        }
    }

    fn remove_subtree(&mut self, view: ViewId) {
        let mut pending = vec![view];
        while let Some(view) = pending.pop() {
            if let Some(sent) = self.sent.remove(&view) {
                pending.extend(sent.children);
            }
            self.displaced.remove(&view);
        }
    }
}

/// A node built for a stream, with what the stream keeps of it.
struct Built {
    node: Node,
    parent: Option<ViewId>,
    children: Vec<ViewId>,
    fill: Node,
    displaced: bool,
    tracker: SignalTracker,
}

/// Builds `view`'s node without children, its semantics run under a tracker that marks it.
fn build_tracked(
    box_tree: &mut BoxTree,
    window: &WindowSemantics,
    view: ViewId,
    parent: Option<ViewId>,
) -> Built {
    let (fill, displaced) = generic_fill(box_tree, window, view, parent);
    let mut node = fill.clone();
    let tracker = SignalTracker::new(move || mark(view, SemanticsMark::Rebuild));
    tracker.track(|| run_semantics(view, &mut node));
    Built {
        node,
        parent,
        children: Vec::new(),
        fill,
        displaced,
        tracker,
    }
}

fn add_subtree_tracked(
    box_tree: &mut BoxTree,
    window: &WindowSemantics,
    view: ViewId,
    parent: Option<ViewId>,
    nodes: &mut Vec<(NodeId, Node)>,
    record: &mut impl FnMut(ViewId, Built),
) {
    let mut built = build_tracked(box_tree, window, view, parent);
    let slot = nodes.len();
    nodes.push((view.accesskit_id(), Node::default()));
    let children = visible_children(box_tree, view);
    for child in &children {
        add_subtree_tracked(box_tree, window, *child, Some(view), nodes, record);
    }
    let mut node = std::mem::take(&mut built.node);
    node.set_children(
        children
            .iter()
            .map(ViewId::accesskit_id)
            .collect::<Vec<_>>(),
    );
    nodes[slot].1 = node;
    built.children = children;
    record(view, built);
}

/// Adds `view` and its visible subtree to `nodes`, parents first.
fn add_subtree(
    box_tree: &mut BoxTree,
    window: &WindowSemantics,
    view: ViewId,
    parent: Option<ViewId>,
    nodes: &mut Vec<(NodeId, Node)>,
) {
    let (mut node, _) = generic_fill(box_tree, window, view, parent);
    run_semantics(view, &mut node);
    let slot = nodes.len();
    nodes.push((view.accesskit_id(), Node::default()));
    let children = visible_children(box_tree, view);
    for child in &children {
        add_subtree(box_tree, window, *child, Some(view), nodes);
    }
    node.set_children(
        children
            .iter()
            .map(ViewId::accesskit_id)
            .collect::<Vec<_>>(),
    );
    nodes[slot].1 = node;
}

fn run_semantics(view: ViewId, node: &mut Node) {
    view.view().borrow().semantics(node);
    let modifiers = view.state().borrow().semantics.clone();
    for modifier in modifiers {
        modifier(node);
    }
}

fn window_semantics(root: ViewId) -> WindowSemantics {
    WINDOWS
        .with_borrow(|windows| windows.get(&root).cloned())
        .unwrap_or(WindowSemantics {
            focus: None,
            scale: 1.0,
            title: String::new(),
        })
}

fn tree_info(root: ViewId) -> TreeInfo {
    TreeInfo {
        root: root.accesskit_id(),
        toolkit_name: Some("floem".to_string()),
        toolkit_version: Some(env!("CARGO_PKG_VERSION").to_string()),
    }
}

/// The focused view's node when it is in the tree, else the root's.
fn focus(window: &WindowSemantics, root: ViewId, in_tree: impl Fn(ViewId) -> bool) -> NodeId {
    match window.focus.map(|element| element.owning_id()) {
        Some(view) if in_tree(view) => view.accesskit_id(),
        _ => root.accesskit_id(),
    }
}

fn visible_children(box_tree: &BoxTree, view: ViewId) -> Vec<ViewId> {
    view.children()
        .into_iter()
        .filter(|child| {
            box_tree
                .flags(child.get_element_id().0)
                .is_some_and(|flags| flags.contains(understory_box_tree::NodeFlags::VISIBLE))
        })
        .collect()
}

/// The generic fill of `view`'s node, the root's window parts included, and whether its box
/// sits under another box than its parent view's.
fn generic_fill(
    box_tree: &mut BoxTree,
    window: &WindowSemantics,
    view: ViewId,
    parent: Option<ViewId>,
) -> (Node, bool) {
    let element = view.get_element_id().0;
    let mut node = Node::new(Role::GenericContainer);
    if let Some(bounds) = box_tree.local_bounds(element) {
        node.set_bounds(Rect::new(bounds.x0, bounds.y0, bounds.x1, bounds.y1));
    }

    let state = view.state();
    let state = state.borrow();
    if state.style_interaction_cx.disabled {
        node.set_disabled();
    }
    if state.style_interaction_cx.selected {
        node.set_selected(true);
    }
    if state
        .computed_style
        .get(crate::style::Focusable)
        .is_focusable()
    {
        node.add_action(Action::Focus);
    }
    if state
        .event_listeners
        .get(&listener::Click::listener_key())
        .is_some_and(|listeners| !listeners.is_empty())
    {
        node.add_action(Action::Click);
    }
    drop(state);
    if box_tree.local_clip(element).flatten().is_some() {
        node.set_clips_children();
    }

    let mut displaced = false;
    match parent {
        None => {
            node.set_role(Role::Window);
            node.set_transform(accesskit::Affine::scale(window.scale));
            if !window.title.is_empty() {
                node.set_label(window.title.clone());
            }
        }
        Some(parent) => {
            let parent_element = parent.get_element_id().0;
            let transform = if box_tree.parent_of(element) == Some(parent_element) {
                box_tree.placed_local_transform(element)
            } else {
                displaced = true;
                box_tree
                    .world_transform(parent_element)
                    .zip(box_tree.world_transform(element))
                    .map(|(parent, own)| parent.inverse() * own)
            };
            if let Some(transform) = transform.filter(|t| *t != kurbo::Affine::IDENTITY) {
                node.set_transform(accesskit::Affine::new(transform.as_coeffs()));
            }
            node.add_action(Action::ScrollIntoView);
        }
    }
    (node, displaced)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn streams_of(root: ViewId) -> usize {
        STREAMS.with_borrow(|streams| streams.values().filter(|s| s.root == root).count())
    }

    /// Records a box tree mark and a queued mark for `view`, and returns whether each was kept.
    fn marks_kept(root: ViewId, view: ViewId) -> (bool, bool) {
        let box_tree = root.box_tree();
        box_tree
            .borrow_mut()
            .mark_semantics(view, SemanticsMark::Rebuild);
        let recorded = box_tree
            .borrow_mut()
            .take_semantics_marks()
            .rebuild
            .contains(&view);
        mark(view, SemanticsMark::Rebuild);
        let queued = queued().iter().any(|(id, _)| *id == view);
        MARKS.with_borrow_mut(std::mem::take);
        (recorded, queued)
    }

    /// The marks queued for any stream, by view and kind.
    fn queued() -> Vec<(ViewId, SemanticsMark)> {
        MARKS.with_borrow(|marks| marks.clone().into_entries().collect())
    }

    fn held_by(root: ViewId, view: ViewId) -> usize {
        let queued = queued().iter().filter(|(id, _)| *id == view).count();
        let pending = STREAMS.with_borrow(|streams| {
            streams
                .values()
                .filter(|stream| stream.root == root)
                .map(|stream| {
                    [
                        &stream.pending.rebuild,
                        &stream.pending.fill,
                        &stream.pending.children,
                        &stream.pending.visibility,
                    ]
                    .iter()
                    .filter(|set| set.contains(&view))
                    .count()
                })
                .sum::<usize>()
        });
        queued + pending
    }

    #[test]
    fn changes_held_for_an_unread_stream_stay_one_per_live_view_and_kind() {
        let kept = ViewId::new();
        let removed = ViewId::new();
        let root = kept.root();
        assert_eq!(removed.root(), root);
        let _unread = TreeUpdates::new(root);

        let mark_all = || {
            for _ in 0..100 {
                for view in [kept, removed] {
                    mark(view, SemanticsMark::Rebuild);
                    mark(view, SemanticsMark::Fill);
                }
            }
        };
        mark_all();
        assert_eq!(held_by(root, kept), 2, "queued: one per kind");
        // Another reader of the window moves the queue into the unread stream's pending.
        take_marks(
            root,
            &mut root.box_tree().borrow_mut(),
            SemanticsMarks::default(),
        );
        mark_all();
        assert_eq!(
            held_by(root, kept),
            4,
            "one per kind pending and one per kind queued"
        );

        let box_tree = root.box_tree();
        box_tree
            .borrow_mut()
            .mark_semantics(removed, SemanticsMark::Fill);
        let element = removed.get_element_id();
        box_tree.borrow_mut().remove(element.0);
        removed.remove();
        assert_eq!(
            held_by(root, removed),
            0,
            "nothing queued or pending for a removed view"
        );
        assert!(
            !box_tree
                .borrow_mut()
                .take_semantics_marks()
                .fill
                .contains(&removed),
            "nothing recorded for it"
        );
        assert_eq!(held_by(root, kept), 4, "the live view's marks stay");
    }

    #[test]
    fn dropping_a_windows_last_stream_stops_tracking_it() {
        let root = ViewId::new_root();
        let first = TreeUpdates::new(root);
        let second = TreeUpdates::new(root);
        assert_eq!(streams_of(root), 2);

        drop(first);
        assert_eq!(streams_of(root), 1, "one stream dropped, one left");
        assert!(TRACKING.get());
        assert_eq!(
            marks_kept(root, root),
            (true, true),
            "the left stream still gets marks"
        );

        drop(second);
        assert_eq!(streams_of(root), 0, "no stream left for the window");
        assert!(!TRACKING.get(), "no stream left at all");
        assert_eq!(
            marks_kept(root, root),
            (false, false),
            "nothing recorded or queued"
        );
    }
}
