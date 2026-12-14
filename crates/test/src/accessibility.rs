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
//! let view = Stack::new((
//!     Empty::new().accessible_role(Role::Button).accessible_label("Save"),
//!     Empty::new().accessible_role(Role::Button).accessible_label("Open"),
//! ));
//! let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
//!
//! let tree = harness.accessibility_tree();
//! let save = tree.get_by_role_and_label(Role::Button, "Save");
//! assert_eq!(save.label().as_deref(), Some("Save"));
//! ```

use std::fmt;
use std::ops::Deref;

use accesskit::Role;
use floem::headless::HeadlessHarness;
use kittest::{AccessKitNode, NodeT, Queryable, State};

/// Reads the semantics tree of a [`HeadlessHarness`].
pub trait AccessibilityExt {
    /// The window's semantics tree as of the harness's last update.
    fn accessibility_tree(&self) -> AccessibilityTree;

    /// Sends `request` to the window with [`floem::accessibility::perform_action`], then runs
    /// the harness's update passes, so the next [`Self::accessibility_tree`] shows the result.
    /// Returns whether the request was delivered.
    fn perform_action(&mut self, request: accesskit::ActionRequest) -> bool;
}

impl AccessibilityExt for HeadlessHarness {
    fn accessibility_tree(&self) -> AccessibilityTree {
        AccessibilityTree {
            state: State::new(floem::accessibility::tree_update(self.root_id())),
        }
    }

    fn perform_action(&mut self, request: accesskit::ActionRequest) -> bool {
        let delivered = floem::accessibility::perform_action(self.root_id(), request);
        self.rebuild();
        delivered
    }
}

/// A window's semantics tree, queried from its root.
///
/// See the [module docs](self) for which nodes the queries see.
pub struct AccessibilityTree {
    state: State,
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
