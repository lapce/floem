//! Helpers shared by the accessibility test modules.

use std::collections::HashMap;

use floem_test::accesskit::{Affine, Node, NodeId, Rect, TreeUpdate};

/// The bounds of node `id` in window logical coordinates: its own bounds through its own and its
/// ancestors' transforms, up to and not including the root's.
pub fn composed_bounds(update: &TreeUpdate, id: NodeId) -> Option<Rect> {
    let root = update.tree.as_ref().expect("a full update").root;
    let nodes: HashMap<NodeId, &Node> = update.nodes.iter().map(|(id, n)| (*id, n)).collect();
    let mut parents = HashMap::new();
    for (parent, node) in &update.nodes {
        for child in node.children() {
            parents.insert(*child, *parent);
        }
    }
    let bounds = nodes.get(&id)?.bounds()?;
    let mut transform = Affine::IDENTITY;
    let mut current = id;
    while current != root {
        if let Some(own) = nodes[&current].transform() {
            transform = *own * transform;
        }
        current = *parents.get(&current)?;
    }
    Some(transform.transform_rect_bbox(bounds))
}
