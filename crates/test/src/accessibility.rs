//! Queries over a window's semantics tree, through [`kittest`].
//!
//! The queries see the nodes a screen reader would. Every
//! [`GenericContainer`](accesskit::Role::GenericContainer) node is skipped and its children take
//! its place, focused or not, so the plain layout views floem fills with that role never show up.
//! A focused view with no role of its own is therefore found through the tree's focus, not by a
//! query. Nodes outside a clipping ancestor, such as rows scrolled out of view, stay findable.
//!
//! ```rust
//! use floem_test::accesskit::Role;
//! use floem_test::kittest::Queryable;
//! use floem_test::prelude::*;
//! use floem_test::AccessibilityExt;
//!
//! let root = TestRoot::new();
//! let view = Stack::new().children((
//!     Empty::new().accessible_role(Role::Button).accessible_label("Save"),
//!     Empty::new().accessible_role(Role::Button).accessible_label("Open"),
//! ));
//! let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
//!
//! let tree = harness.accessibility_tree();
//! let save = tree.get_by_role_and_label(Role::Button, "Save");
//! assert_eq!(save.label().as_deref(), Some("Save"));
//! ```

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::{self, Write};
use std::ops::Deref;

use accesskit::{Node, NodeId, Role, TreeInfo, TreeUpdate};
use floem::ViewId;
use floem::accessibility::TreeUpdates;
use floem::headless::HeadlessHarness;
use kittest::{AccessKitNode, NodeT, Queryable, State};

/// Reads the semantics tree of a [`HeadlessHarness`].
pub trait AccessibilityExt {
    /// The window's semantics tree as of the harness's last update.
    ///
    /// The tree is the one the window's [`TreeUpdates`] stream has built: the first call makes
    /// the stream, and each call applies its next update.
    ///
    /// # Panics
    ///
    /// When the stream's tree differs from a full [`floem::accessibility::tree_update`], with the
    /// differing nodes in the message.
    fn accessibility_tree(&self) -> AccessibilityTree;

    /// Sends `request` to the window with [`floem::accessibility::perform_action`], then runs
    /// the harness's update passes, so the next [`Self::accessibility_tree`] shows the result.
    /// Returns whether the request was delivered.
    fn perform_action(&mut self, request: accesskit::ActionRequest) -> bool;
}

impl AccessibilityExt for HeadlessHarness {
    fn accessibility_tree(&self) -> AccessibilityTree {
        let root = self.root_id();
        let update = STREAMS.with_borrow_mut(|streams| {
            streams
                .entry(root)
                .or_insert_with(|| Stream::new(root))
                .next_tree()
        });
        update.into()
    }

    fn perform_action(&mut self, request: accesskit::ActionRequest) -> bool {
        let delivered = floem::accessibility::perform_action(self.root_id(), request);
        self.rebuild();
        delivered
    }
}

thread_local! {
    static STREAMS: RefCell<HashMap<ViewId, Stream>> = RefCell::default();
}

/// A window's [`TreeUpdates`] and the tree its updates have built.
struct Stream {
    updates: TreeUpdates,
    root: ViewId,
    tree: Option<TreeInfo>,
    nodes: HashMap<NodeId, Node>,
}

impl Stream {
    fn new(root: ViewId) -> Self {
        Self {
            updates: TreeUpdates::new(root),
            root,
            tree: None,
            nodes: HashMap::new(),
        }
    }

    /// Applies the next update and returns the tree it leaves, checked against a full build.
    fn next_tree(&mut self) -> TreeUpdate {
        let update = self.updates.next_update();
        if update.tree.is_some() {
            self.tree = update.tree;
        }
        let tree = self
            .tree
            .clone()
            .expect("the first update carries tree info");
        self.nodes.extend(update.nodes);
        let mut nodes = Vec::new();
        reachable(&mut self.nodes, tree.root, &mut nodes);
        self.nodes = nodes.iter().cloned().collect();
        let built = TreeUpdate {
            nodes,
            tree: Some(tree),
            tree_id: update.tree_id,
            focus: update.focus,
        };
        let full = floem::accessibility::tree_update(self.root);
        if let Some(difference) = difference(&built, &full) {
            panic!("the update stream's tree differs from a full build:\n{difference}");
        }
        built
    }
}

/// Moves the nodes reachable from `id` out of `from` into `into`, parents first.
fn reachable(from: &mut HashMap<NodeId, Node>, id: NodeId, into: &mut Vec<(NodeId, Node)>) {
    let Some(node) = from.remove(&id) else {
        return;
    };
    let children = node.children().to_vec();
    into.push((id, node));
    for child in children {
        reachable(from, child, into);
    }
}

fn difference(built: &TreeUpdate, full: &TreeUpdate) -> Option<String> {
    let mut out = String::new();
    if built.focus != full.focus {
        writeln!(
            out,
            "focus: stream {:?}, full {:?}",
            built.focus, full.focus
        )
        .unwrap();
    }
    let built_nodes: HashMap<_, _> = built.nodes.iter().map(|(id, n)| (*id, n)).collect();
    let full_nodes: HashMap<_, _> = full.nodes.iter().map(|(id, n)| (*id, n)).collect();
    for (id, full_node) in &full.nodes {
        match built_nodes.get(id) {
            None => writeln!(out, "{id:?} missing from the stream: {full_node:?}").unwrap(),
            Some(node) if *node != full_node => {
                writeln!(out, "{id:?}\n  stream: {node:?}\n  full:   {full_node:?}").unwrap()
            }
            Some(_) => {}
        }
    }
    for (id, node) in &built.nodes {
        if !full_nodes.contains_key(id) {
            writeln!(out, "{id:?} only in the stream: {node:?}").unwrap();
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A window's semantics tree, queried from its root.
///
/// See the [module docs](self) for which nodes the queries see.
pub struct AccessibilityTree {
    state: State,
}

/// The tree of a full update, such as the one
/// [`AutomationHandle::tree`](floem::automation::AutomationHandle::tree) returns.
///
/// ```rust
/// use floem_test::accesskit::{Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};
/// use floem_test::{AccessibilityTree, kittest::Queryable};
///
/// let mut root = Node::new(Role::Window);
/// root.set_children([NodeId(1)]);
/// let mut save = Node::new(Role::Button);
/// save.set_label("Save");
/// let tree = AccessibilityTree::from(TreeUpdate {
///     nodes: vec![(NodeId(0), root), (NodeId(1), save)],
///     tree: Some(TreeInfo::new(NodeId(0))),
///     tree_id: TreeId::ROOT,
///     focus: NodeId(0),
/// });
/// tree.get_by_role_and_label(Role::Button, "Save");
/// ```
///
/// # Panics
///
/// If the update is not a full one: it has no tree info, or lacks a node its tree names.
impl From<TreeUpdate> for AccessibilityTree {
    fn from(update: TreeUpdate) -> Self {
        Self {
            state: State::new(update),
        }
    }
}

impl fmt::Debug for AccessibilityTree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.queryable_node().fmt(f)
    }
}

impl<'tree, 'node> Queryable<'tree, 'node, AccessibilityNode<'tree>> for AccessibilityTree
where
    'node: 'tree,
{
    fn queryable_node(&'node self) -> AccessibilityNode<'tree> {
        AccessibilityNode {
            node: self.state.root(),
        }
    }
}

/// A node of an [`AccessibilityTree`].
///
/// Derefs to AccessKit's read side ([`AccessKitNode`]): role, label (including one taken from
/// descendant `Label` nodes), value, states and bounds.
#[derive(Clone, Copy)]
pub struct AccessibilityNode<'tree> {
    node: AccessKitNode<'tree>,
}

impl<'tree> Deref for AccessibilityNode<'tree> {
    type Target = AccessKitNode<'tree>;

    fn deref(&self) -> &Self::Target {
        &self.node
    }
}

impl fmt::Debug for AccessibilityNode<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        kittest::debug_fmt_node(self, f)
    }
}

fn is_skipped(node: &AccessKitNode<'_>) -> bool {
    node.role() == Role::GenericContainer
}

/// The children of `node`, with each skipped node replaced by its own children.
fn shown_children<'tree>(node: AccessKitNode<'tree>, into: &mut Vec<AccessKitNode<'tree>>) {
    for child in node.children() {
        if is_skipped(&child) {
            shown_children(child, into);
        } else {
            into.push(child);
        }
    }
}

impl<'tree> NodeT<'tree> for AccessibilityNode<'tree> {
    fn accesskit_node(&self) -> AccessKitNode<'tree> {
        self.node
    }

    fn new_related(&self, node: AccessKitNode<'tree>) -> Self {
        Self { node }
    }

    fn children(&self) -> impl Iterator<Item = Self> + 'tree
    where
        Self: 'tree,
    {
        let mut children = Vec::new();
        shown_children(self.node, &mut children);
        children.into_iter().map(|node| Self { node })
    }

    fn children_recursive(&self) -> Box<dyn Iterator<Item = Self> + 'tree>
    where
        Self: 'tree,
    {
        Box::new(
            self.children()
                .flat_map(|child| std::iter::once(child).chain(child.children_recursive())),
        )
    }

    fn parent(&self) -> Option<Self> {
        let mut parent = self.node.parent()?;
        while is_skipped(&parent) {
            parent = parent.parent()?;
        }
        Some(Self { node: parent })
    }
}
