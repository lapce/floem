use std::fmt::Write;

use accesskit_consumer::{FilterResult, NodeRef, Tree};
use floem::accesskit::{Affine, Rect, Role, Toggled, TreeUpdate};

/// The outline the crate docs describe, one line per node a screen reader would see.
pub(crate) fn render(update: TreeUpdate) -> String {
    let tree = Tree::new(update, true);
    let state = tree.state();
    let root = state.root();
    let clip = root.data().bounds().unwrap_or(Rect::new(
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::INFINITY,
    ));
    let mut out = String::new();
    walk(&root, 0, clip, Affine::IDENTITY, &mut out);
    out
}

/// Screen reader visibility without clip exclusion: a node outside its clip stays, marked
/// offscreen.
fn filter(node: &NodeRef) -> FilterResult {
    if node.is_focused() {
        FilterResult::Include
    } else if node.is_hidden() {
        FilterResult::ExcludeSubtree
    } else if matches!(node.role(), Role::GenericContainer | Role::TextRun) {
        FilterResult::ExcludeNode
    } else {
        FilterResult::Include
    }
}

/// `to_window` maps `node`'s space to window logical coordinates: the transforms of the node and
/// its ancestors below the root.
fn walk(node: &NodeRef, depth: usize, clip: Rect, to_window: Affine, out: &mut String) {
    let bounds = node
        .data()
        .bounds()
        .map(|bounds| to_window.transform_rect_bbox(bounds));
    let child_depth = match filter(node) {
        FilterResult::ExcludeSubtree => return,
        FilterResult::ExcludeNode => depth,
        FilterResult::Include => {
            let offscreen = bounds.is_some_and(|bounds| is_outside(bounds, clip));
            write_line(node, depth, bounds, offscreen, out);
            depth + 1
        }
    };
    let child_clip = match bounds {
        Some(bounds) if node.clips_children() => clip.intersect(bounds),
        _ => clip,
    };
    for child in node.children() {
        let child_to_window = to_window * child.direct_transform();
        walk(&child, child_depth, child_clip, child_to_window, out);
    }
}

fn is_outside(bounds: Rect, clip: Rect) -> bool {
    bounds.x1 <= clip.x0 || bounds.x0 >= clip.x1 || bounds.y1 <= clip.y0 || bounds.y0 >= clip.y1
}

fn write_line(
    node: &NodeRef,
    depth: usize,
    bounds: Option<Rect>,
    offscreen: bool,
    out: &mut String,
) {
    for _ in 0..depth {
        out.push_str("  ");
    }
    let _ = write!(out, "{:?}", node.role());
    if let Some(name) = node.label().filter(|name| !name.is_empty()) {
        let _ = write!(out, " {}", quote(&name));
    }
    if let Some(value) = node.value() {
        let _ = write!(out, " value={}", quote(&value));
    } else if let Some(value) = node.numeric_value() {
        let _ = write!(out, " value={}", number(value));
    }
    if let Some(description) = node.description().filter(|text| !text.is_empty()) {
        let _ = write!(out, " description={}", quote(&description));
    }
    let states = [
        // The root holds AccessKit's focus whenever no view does.
        (node.is_focused() && !node.is_root(), "focused"),
        (node.is_disabled(), "disabled"),
        (node.is_selected() == Some(true), "selected"),
        (node.toggled() == Some(Toggled::True), "checked"),
        (node.toggled() == Some(Toggled::Mixed), "mixed"),
        (node.data().is_expanded() == Some(true), "expanded"),
        (node.data().is_expanded() == Some(false), "collapsed"),
        (offscreen, "offscreen"),
    ];
    for (_, state) in states.iter().filter(|(on, _)| *on) {
        let _ = write!(out, " {state}");
    }
    let _ = write!(out, " #{}", node.locate().0.0);
    if let Some(bounds) = bounds {
        let _ = write!(
            out,
            " @{},{} {}x{}",
            number(bounds.x0),
            number(bounds.y0),
            number(bounds.width()),
            number(bounds.height())
        );
    }
    out.push('\n');
}

fn quote(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// Two decimals at most, and none for a whole number.
fn number(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if rounded == rounded.trunc() {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded}")
    }
}

#[cfg(test)]
mod tests {
    use super::{is_outside, number, render};
    use floem::accesskit::{Affine, Node, NodeId, Rect, Role, TreeId, TreeInfo, TreeUpdate};

    #[test]
    fn numbers_keep_two_decimals_and_drop_a_whole_numbers_point() {
        assert_eq!(number(40.0), "40");
        assert_eq!(number(-0.001), "0");
        assert_eq!(number(17.345), "17.35");
        assert_eq!(number(17.3), "17.3");
        assert_eq!(number(-2.5), "-2.5");
    }

    #[test]
    fn a_node_touching_its_clip_only_at_an_edge_is_outside() {
        let clip = Rect::new(0.0, 0.0, 100.0, 50.0);
        assert!(is_outside(Rect::new(0.0, 50.0, 100.0, 70.0), clip));
        assert!(is_outside(Rect::new(100.0, 0.0, 120.0, 50.0), clip));
        assert!(is_outside(Rect::new(-20.0, 0.0, 0.0, 50.0), clip));
        assert!(is_outside(Rect::new(0.0, -20.0, 100.0, 0.0), clip));
        assert!(!is_outside(Rect::new(0.0, 49.0, 100.0, 70.0), clip));
        assert!(!is_outside(Rect::new(10.0, 10.0, 10.0, 10.0), clip));
    }

    #[test]
    fn bounds_are_composed_through_the_transforms_below_the_root() {
        let mut root = Node::new(Role::Window);
        root.set_bounds(Rect::new(0.0, 0.0, 100.0, 200.0));
        root.set_transform(Affine::scale(2.0));
        root.set_children(vec![NodeId(1)]);
        let mut parent = Node::new(Role::Group);
        parent.set_bounds(Rect::new(0.0, 0.0, 50.0, 50.0));
        parent.set_transform(Affine::translate((10.0, 0.0)));
        parent.set_children(vec![NodeId(2)]);
        let mut child = Node::new(Role::Label);
        child.set_bounds(Rect::new(0.0, 0.0, 10.0, 10.0));
        child.set_transform(Affine::translate((0.0, 5.0)));
        let outline = render(TreeUpdate {
            nodes: vec![(NodeId(0), root), (NodeId(1), parent), (NodeId(2), child)],
            tree: Some(TreeInfo::new(NodeId(0))),
            tree_id: TreeId::ROOT,
            focus: NodeId(0),
        });
        assert_eq!(
            outline,
            "Window #0 @0,0 100x200\n  Group #1 @10,0 50x50\n    Label #2 @10,5 10x10\n"
        );
    }

    #[test]
    fn a_parent_that_does_not_clip_leaves_an_overflowing_child_on_screen() {
        let mut root = Node::new(Role::Window);
        root.set_bounds(Rect::new(0.0, 0.0, 100.0, 200.0));
        root.set_children(vec![NodeId(1)]);
        let mut parent = Node::new(Role::Group);
        parent.set_bounds(Rect::new(0.0, 0.0, 100.0, 20.0));
        parent.set_children(vec![NodeId(2)]);
        let mut child = Node::new(Role::Label);
        child.set_bounds(Rect::new(0.0, 40.0, 100.0, 60.0));
        let outline = render(TreeUpdate {
            nodes: vec![(NodeId(0), root), (NodeId(1), parent), (NodeId(2), child)],
            tree: Some(TreeInfo::new(NodeId(0))),
            tree_id: TreeId::ROOT,
            focus: NodeId(0),
        });
        assert_eq!(
            outline,
            "Window #0 @0,0 100x200\n  Group #1 @0,0 100x20\n    Label #2 @0,40 100x20\n"
        );
    }

    #[test]
    fn a_clipping_generic_container_clips_and_a_hidden_subtree_is_left_out() {
        let bounds = |y0, y1| Rect::new(0.0, y0, 100.0, y1);
        let mut root = Node::new(Role::Window);
        root.set_bounds(bounds(0.0, 200.0));
        root.set_children(vec![NodeId(1), NodeId(4)]);
        let mut clipper = Node::new(Role::GenericContainer);
        clipper.set_bounds(bounds(0.0, 20.0));
        clipper.set_clips_children();
        clipper.set_children(vec![NodeId(2), NodeId(3)]);
        let mut inside = Node::new(Role::Label);
        inside.set_value("in");
        inside.set_bounds(bounds(0.0, 20.0));
        let mut outside = Node::new(Role::Label);
        outside.set_value("out");
        outside.set_bounds(bounds(20.0, 40.0));
        let mut hidden = Node::new(Role::Group);
        hidden.set_hidden();
        hidden.set_children(vec![NodeId(5)]);
        let child_of_hidden = Node::new(Role::Button);
        let outline = render(TreeUpdate {
            nodes: vec![
                (NodeId(0), root),
                (NodeId(1), clipper),
                (NodeId(2), inside),
                (NodeId(3), outside),
                (NodeId(4), hidden),
                (NodeId(5), child_of_hidden),
            ],
            tree: Some(TreeInfo::new(NodeId(0))),
            tree_id: TreeId::ROOT,
            focus: NodeId(0),
        });
        assert_eq!(
            outline,
            "Window #0 @0,0 100x200\n  Label value=\"in\" #2 @0,0 100x20\n  Label value=\"out\" offscreen #3 @0,20 100x20\n"
        );
    }
}
