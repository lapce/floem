//! The semantics tree of a window, in AccessKit's types.
//!
//! [`tree_update`] builds a full [`accesskit::TreeUpdate`] for the window that holds a view. It is
//! built only when asked for.
//!
//! - One node per view whose element is visible, children in the view tree's order. A hidden view
//!   is left out with its subtree.
//! - The root is the window's root view: role [`Role::Window`], the window title as its label, and
//!   a `scale(effective scale)` transform. Every other node has no transform, and its bounds are its
//!   unclipped transformed rect in window logical coordinates.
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

use std::cell::RefCell;

use accesskit::{Action, ActionRequest, Node, NodeId, Rect, Role, TreeId, TreeInfo, TreeUpdate};
use rustc_hash::FxHashMap;

use crate::event::listener::{self, EventListenerTrait};
use crate::message::UpdateMessage;
use crate::window::tracking::with_window;
use crate::{ElementId, ViewId};

/// What a window's semantics tree needs from its window state, kept current by the window.
#[derive(Clone, Copy)]
pub(crate) struct WindowSemantics {
    pub(crate) focus: Option<ElementId>,
    pub(crate) scale: f64,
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
    let window = WINDOWS
        .with_borrow(|windows| windows.get(&root).copied())
        .unwrap_or(WindowSemantics {
            focus: None,
            scale: 1.0,
        });
    let focused = window.focus.map(|element| element.owning_id());

    let mut builder = Builder {
        nodes: Vec::new(),
        focused,
        focus_in_tree: false,
    };
    builder.add(root, Some(&window));

    let root_id = root.accesskit_id();
    TreeUpdate {
        nodes: builder.nodes,
        tree: Some(TreeInfo {
            root: root_id,
            toolkit_name: Some("floem".to_string()),
            toolkit_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        }),
        tree_id: TreeId::ROOT,
        focus: match focused {
            Some(view) if builder.focus_in_tree => view.accesskit_id(),
            _ => root_id,
        },
    }
}

/// A window's semantics tree as a stream of updates.
pub struct TreeUpdates {
    root: ViewId,
}

impl TreeUpdates {
    /// A stream for the window that holds `view`.
    pub fn new(view: ViewId) -> Self {
        Self { root: view.root() }
    }

    /// The next update of the window's tree.
    pub fn next_update(&mut self) -> TreeUpdate {
        tree_update(self.root)
    }
}

struct Builder {
    nodes: Vec<(NodeId, Node)>,
    focused: Option<ViewId>,
    focus_in_tree: bool,
}

impl Builder {
    /// Adds `view` and its visible subtree. `window` is set for the root only.
    fn add(&mut self, view: ViewId, window: Option<&WindowSemantics>) {
        let mut node = generic_fill(view);
        if let Some(window) = window {
            node.set_role(Role::Window);
            node.set_transform(accesskit::Affine::scale(window.scale));
            let title = view
                .window_id()
                .and_then(|id| with_window(&id, |w| w.title()))
                .filter(|title| !title.is_empty());
            if let Some(title) = title {
                node.set_label(title);
            }
        } else {
            node.add_action(Action::ScrollIntoView);
        }
        view.view().borrow().semantics(&mut node);
        let modifiers = view.state().borrow().semantics.clone();
        for modifier in modifiers {
            modifier(&mut node);
        }

        let slot = self.nodes.len();
        self.nodes.push((view.accesskit_id(), Node::default()));
        if self.focused == Some(view) {
            self.focus_in_tree = true;
        }

        let mut children = Vec::new();
        for child in view.children() {
            if is_visible(child) {
                children.push(child.accesskit_id());
                self.add(child, None);
            }
        }
        node.set_children(children);
        self.nodes[slot].1 = node;
    }
}

fn is_visible(view: ViewId) -> bool {
    let element = view.get_element_id();
    let box_tree = view.box_tree();
    let box_tree = box_tree.borrow();
    box_tree
        .flags(element.0)
        .is_some_and(|flags| flags.contains(understory_box_tree::NodeFlags::VISIBLE))
}

fn generic_fill(view: ViewId) -> Node {
    let mut node = Node::new(Role::GenericContainer);
    let rect = view.get_visual_rect_no_clip();
    node.set_bounds(Rect::new(rect.x0, rect.y0, rect.x1, rect.y1));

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
    if view.get_local_clip().is_some() {
        node.set_clips_children();
    }
    node
}
