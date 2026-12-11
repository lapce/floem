use std::ops::{Deref, DerefMut};

use peniko::kurbo::{Point, Shape};

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use crate::ViewId;

/// A visual identifier that represents a rectangle in the box tree.
///
/// # ViewId vs ElementId Relationship
///
/// **ViewId** represents a logical view in the view tree (1:1 with View instances).
/// **ElementId** represents a visual rectangle in the box tree (can be many per View).
///
/// ## Key Relationships:
/// - Each **View** has exactly one primary **ViewId** (1:1)
/// - Each **View** can create multiple **ElementIds** for sub-widget rectangles (1:many)
///   - Example: A scroll view creates VisualIds for content area, vertical scrollbar, horizontal scrollbar
/// - Each **VisualId** maps back to exactly one **ViewId** for event routing (many:1)
///   - Call `element_id.view_id()` to get the owning ViewId
///
/// ## Usage:
/// - **Hit testing** operates on VisualIds (tests against individual rectangles in box tree)
/// - **Event handling** happens on ViewIds (the view receives events with target VisualId)
/// - **Painting** iterates through VisualIds in z-index order from the box tree
/// - **View hierarchy** uses ViewIds for parent/child relationships
///
/// ## Structure:
/// - `.0`: The box tree NodeId (identifies the rectangle in the spatial index)
/// - `.1`: The owning ViewId (identifies which view this rectangle belongs to)
///
/// ## Example:
/// ```ignore
/// // A scroll view might create these VisualIds:
/// let scroll_view_id = ViewId::new();
/// let content_element_id = VisualId(node_id_1, scroll_view_id);     // content area
/// let vscroll_element_id = VisualId(node_id_2, scroll_view_id);     // vertical scrollbar
/// let hscroll_element_id = VisualId(node_id_3, scroll_view_id);     // horizontal scrollbar
///
/// // All three VisualIds route events to the same scroll_view_id:
/// assert_eq!(content_element_id.view_id(), scroll_view_id);
/// assert_eq!(vscroll_element_id.view_id(), scroll_view_id);
/// assert_eq!(hscroll_element_id.view_id(), scroll_view_id);
///
/// // But hit testing can distinguish which specific rectangle was hit
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ElementId(
    pub(crate) understory_box_tree::NodeId,
    pub(crate) ViewId,
    pub(crate) bool,
);

impl ElementId {
    pub fn owning_id(&self) -> crate::ViewId {
        self.1
    }

    /// Returns true if the element id is the primary element for a view.
    pub fn is_view(&self) -> bool {
        self.2
    }
}

/// Per-element focus navigation metadata kept in the box tree.
///
/// Focus eligibility lives here rather than on raw box-tree flags so focus
/// policy remains owned by Floem. `keyboard_navigable` always implies
/// `focusable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusNavMeta {
    /// Whether the element can receive focus by any means.
    pub focusable: bool,
    /// Whether the element participates in keyboard traversal.
    ///
    /// This always implies `focusable`.
    pub keyboard_navigable: bool,
    /// Optional explicit linear order key (used for tab traversal).
    pub order: Option<i32>,
    /// Optional logical group for policy-aware navigation.
    pub group: Option<understory_focus::FocusSymbol>,
    /// Optional policy selection hint for host-level policy switching.
    pub policy_hint: Option<understory_focus::FocusSymbol>,
    /// Depth within an app-defined focus scope.
    pub scope_depth: u8,
    /// Preferred initial focus candidate for a scope.
    pub autofocus: bool,
    /// Additional enable/disable gate independent of focusability.
    pub enabled: bool,
}

impl Default for FocusNavMeta {
    fn default() -> Self {
        Self {
            focusable: false,
            keyboard_navigable: false,
            order: None,
            group: None,
            policy_hint: None,
            scope_depth: 0,
            autofocus: false,
            enabled: true,
        }
    }
}

impl FocusNavMeta {
    /// Returns `true` when the element can be focused at all.
    #[inline]
    pub const fn is_focusable(self) -> bool {
        self.focusable || self.keyboard_navigable
    }

    /// Returns `true` when the element participates in keyboard focus traversal.
    #[inline]
    pub const fn is_keyboard_navigable(self) -> bool {
        self.keyboard_navigable
    }

    /// Sets whether the element can receive focus.
    ///
    /// Clearing focusable also clears keyboard navigation because keyboard
    /// navigation is a stricter form of focusability.
    #[inline]
    pub fn with_focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        if !focusable {
            self.keyboard_navigable = false;
        }
        self
    }

    /// Sets whether the element participates in keyboard traversal.
    ///
    /// Enabling keyboard navigation also enables focusability.
    #[inline]
    pub fn with_keyboard_navigable(mut self, keyboard_navigable: bool) -> Self {
        self.keyboard_navigable = keyboard_navigable;
        if keyboard_navigable {
            self.focusable = true;
        }
        self
    }

    /// Mutates focusability in place.
    #[inline]
    pub fn set_focusable(&mut self, focusable: bool) {
        *self = self.with_focusable(focusable);
    }

    /// Mutates keyboard navigation in place.
    #[inline]
    pub fn set_keyboard_navigable(&mut self, keyboard_navigable: bool) {
        *self = self.with_keyboard_navigable(keyboard_navigable);
    }
}

/// Metadata stored per box tree node.
///
/// Keeps the `ElementId` used by hit-testing/event routing plus optional
/// navigation hints for high-quality keyboard focus behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElementMeta {
    pub element_id: ElementId,
    pub focus: FocusNavMeta,
}

impl ElementMeta {
    pub const fn new(element_id: ElementId) -> Self {
        Self {
            element_id,
            focus: FocusNavMeta {
                focusable: false,
                keyboard_navigable: false,
                order: None,
                group: None,
                policy_hint: None,
                scope_depth: 0,
                autofocus: false,
                enabled: true,
            },
        }
    }
}

type RawBoxTree = understory_box_tree::Tree<understory_index::backends::GridF64>;

#[derive(Debug)]
pub struct BoxTree {
    tree: RawBoxTree,
    metadata: FxHashMap<understory_box_tree::NodeId, ElementMeta>,
}

impl BoxTree {
    pub fn with_backend(backend: understory_index::backends::GridF64) -> Self {
        Self {
            tree: RawBoxTree::with_backend(backend),
            metadata: FxHashMap::default(),
        }
    }

    pub fn element_meta(&self, id: understory_box_tree::NodeId) -> Option<ElementMeta> {
        self.tree
            .is_alive(id)
            .then(|| self.metadata.get(&id).copied())
            .flatten()
    }

    pub fn set_element_meta(
        &mut self,
        id: understory_box_tree::NodeId,
        meta: Option<ElementMeta>,
    ) -> bool {
        if !self.tree.is_alive(id) {
            return false;
        }
        if let Some(meta) = meta {
            self.metadata.insert(id, meta);
        } else {
            self.metadata.remove(&id);
        }
        true
    }

    pub fn element_id_of(&self, id: understory_box_tree::NodeId) -> Option<ElementId> {
        self.element_meta(id).map(|meta| meta.element_id)
    }

    pub fn focus_nav_meta(&self, id: understory_box_tree::NodeId) -> Option<FocusNavMeta> {
        self.element_meta(id).map(|meta| meta.focus)
    }

    pub fn set_focus_nav_meta(
        &mut self,
        id: understory_box_tree::NodeId,
        focus: FocusNavMeta,
    ) -> bool {
        let Some(mut meta) = self.element_meta(id) else {
            return false;
        };
        meta.focus = focus.with_keyboard_navigable(focus.keyboard_navigable);
        self.metadata.insert(id, meta);
        true
    }

    /// Returns `true` when this node can receive focus by any means.
    #[inline]
    pub fn is_focusable(&self, id: understory_box_tree::NodeId) -> bool {
        self.focus_nav_meta(id)
            .is_some_and(FocusNavMeta::is_focusable)
    }

    /// Returns `true` when this node participates in keyboard traversal.
    #[inline]
    pub fn is_keyboard_navigable(&self, id: understory_box_tree::NodeId) -> bool {
        self.focus_nav_meta(id)
            .is_some_and(FocusNavMeta::is_keyboard_navigable)
    }

    /// Sets whether this node can receive focus at all.
    ///
    /// Clearing focusability also clears keyboard navigation.
    pub fn set_focusable(&mut self, id: understory_box_tree::NodeId, focusable: bool) -> bool {
        let Some(mut meta) = self.element_meta(id) else {
            return false;
        };
        meta.focus.set_focusable(focusable);
        self.metadata.insert(id, meta);
        true
    }

    /// Sets whether this node participates in keyboard traversal.
    ///
    /// Enabling keyboard navigation also enables focusability.
    pub fn set_keyboard_navigable(
        &mut self,
        id: understory_box_tree::NodeId,
        keyboard_navigable: bool,
    ) -> bool {
        let Some(mut meta) = self.element_meta(id) else {
            return false;
        };
        meta.focus.set_keyboard_navigable(keyboard_navigable);
        self.metadata.insert(id, meta);
        true
    }

    pub fn reparent(
        &mut self,
        id: understory_box_tree::NodeId,
        new_parent: Option<understory_box_tree::NodeId>,
    ) {
        self.tree.reparent(id, new_parent);
    }

    /// Every node of `root`'s tree under `point` that passes `filter`, bottom to top: the last
    /// is the topmost.
    ///
    /// A node is hit when `point` is inside its local bounds, its own clip and every ancestor's
    /// clip. The order is the paint order: z-index at the branch below the lowest common
    /// ancestor, then child order, then the deeper node.
    pub fn hit_test_visual_stack(
        &self,
        root: understory_box_tree::NodeId,
        point: Point,
        filter: understory_box_tree::QueryFilter,
    ) -> Vec<understory_box_tree::NodeId> {
        let mut ancestors = ClipMemo::new();
        let hits: Vec<understory_box_tree::NodeId> = self
            .tree
            .containing_point(point, filter)
            .filter_map(|id| self.precise_hit(root, id, point, &mut ancestors))
            .map(|(id, _)| id)
            .collect();
        // Only a stack of many hits can have many siblings to place, so only then are wide
        // parents' children indexed.
        let mut child_indices = (hits.len() > SCANNED_SIBLINGS).then(FxHashMap::default);
        let mut hits: Vec<(PaintKey, understory_box_tree::NodeId)> = hits
            .into_iter()
            .map(|id| (self.paint_key(id, child_indices.as_mut()), id))
            .collect();
        // Keys are distinct paths, so an unstable sort gives the one paint order.
        hits.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        hits.into_iter().map(|(_, id)| id).collect()
    }

    /// The node's depth below `root` when `point` is inside its bounds and every clip on its
    /// path, or `None`. `ancestors` holds [`BoxTree::clips_pass`] answers for this point.
    fn precise_hit(
        &self,
        root: understory_box_tree::NodeId,
        id: understory_box_tree::NodeId,
        point: Point,
        ancestors: &mut ClipMemo,
    ) -> Option<(understory_box_tree::NodeId, u16)> {
        let local_point = self.tree.world_transform(id)?.inverse() * point;
        if !self.tree.local_bounds(id)?.contains(local_point) {
            return None;
        }
        if let Some(clip) = self.tree.local_clip(id)?
            && !clip.contains(local_point)
        {
            return None;
        }
        let depth = match self.tree.parent_of(id) {
            Some(parent) => self.clips_pass(root, parent, point, ancestors)? + 1,
            None => (id == root).then_some(0)?,
        };
        Some((id, depth))
    }

    /// The depth of `id` below `root` when `point` is inside `id`'s clip and every ancestor's
    /// clip, or `None`; answers are kept in `memo` so each node is tested once per point.
    fn clips_pass(
        &self,
        root: understory_box_tree::NodeId,
        id: understory_box_tree::NodeId,
        point: Point,
        memo: &mut ClipMemo,
    ) -> Option<u16> {
        let mut unresolved: SmallVec<[understory_box_tree::NodeId; 16]> = SmallVec::new();
        let mut current = id;
        // The depth the topmost unresolved node has, if its ancestors' clips all pass.
        let mut depth = loop {
            if let Some(&(_, answer)) = memo.iter().find(|(node, _)| *node == current) {
                if unresolved.is_empty() {
                    return answer;
                }
                break answer.map(|parent_depth| parent_depth + 1);
            }
            unresolved.push(current);
            match self.tree.parent_of(current) {
                Some(parent) => current = parent,
                None => break (current == root).then_some(0),
            }
        };
        let mut answer = None;
        for node in unresolved.into_iter().rev() {
            answer = depth.filter(|_| self.point_in_own_clip(node, point));
            memo.push((node, answer));
            depth = answer.map(|d| d + 1);
        }
        answer
    }

    fn point_in_own_clip(&self, id: understory_box_tree::NodeId, point: Point) -> bool {
        match self.tree.local_clip(id).flatten() {
            Some(clip) => self
                .tree
                .world_transform(id)
                .is_some_and(|world| clip.contains(world.inverse() * point)),
            None => true,
        }
    }

    /// The node's position in paint order: from the root down, each ancestor's z-index and
    /// child index, ending with the node's own. Comparing two keys compares z-index at the branch
    /// below the lowest common ancestor, then child order, then puts the ancestor first.
    ///
    /// `child_indices`, when given, keeps the child index of every child of a parent with many
    /// children, filled once per hit test, so a wide stack of siblings is not scanned once per
    /// hit.
    fn paint_key(
        &self,
        id: understory_box_tree::NodeId,
        mut child_indices: Option<&mut FxHashMap<understory_box_tree::NodeId, u32>>,
    ) -> PaintKey {
        let mut key = PaintKey::new();
        let mut node = id;
        while let Some(parent) = self.tree.parent_of(node) {
            let siblings = self.tree.children_of(parent);
            let index = match child_indices.as_deref_mut() {
                Some(child_indices) if siblings.len() > SCANNED_SIBLINGS => {
                    if !child_indices.contains_key(&node) {
                        child_indices.extend(siblings.iter().zip(0..).map(|(&c, i)| (c, i)));
                    }
                    child_indices.get(&node).map(|&i| i as usize)
                }
                _ => siblings.iter().position(|&child| child == node),
            }
            .expect("a node is among its parent's children");
            // z-index with its sign bit flipped sorts as unsigned, then the child index.
            let z = (self.tree.z_index(node).unwrap_or(0) as u32 ^ 0x8000_0000) as u64;
            key.push(z << 32 | index as u64);
            node = parent;
        }
        key.reverse();
        key
    }

    pub fn remove(&mut self, id: understory_box_tree::NodeId) {
        if !self.tree.is_alive(id) {
            return;
        }
        let mut pending = vec![id];
        while let Some(node) = pending.pop() {
            pending.extend(self.tree.children_of(node).iter().copied());
            self.metadata.remove(&node);
        }
        self.tree.remove(id);
    }
}

impl Default for BoxTree {
    fn default() -> Self {
        Self::with_backend(understory_index::backends::GridF64::new(100.))
    }
}

impl Deref for BoxTree {
    type Target = RawBoxTree;

    fn deref(&self) -> &Self::Target {
        &self.tree
    }
}

impl DerefMut for BoxTree {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.tree
    }
}

static FOCUS_NAV_META_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

type PaintKey = SmallVec<[u64; 16]>;

/// Above this many hits and this many children, a hit test indexes a parent's children once
/// instead of scanning them for each hit.
const SCANNED_SIBLINGS: usize = 16;

/// [`BoxTree::clips_pass`] answers for one hit test; a few dozen entries, searched in place.
type ClipMemo = SmallVec<[(understory_box_tree::NodeId, Option<u16>); 32]>;

pub(crate) fn bump_focus_nav_meta_revision() {
    FOCUS_NAV_META_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn focus_nav_meta_revision() -> u64 {
    FOCUS_NAV_META_REVISION.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use peniko::kurbo::{Affine, Rect, RoundedRect};
    use understory_box_tree::{LocalNode, NodeFlags, NodeId, QueryFilter};

    use super::*;

    /// One node of a generated tree; `parent` indexes an earlier node, `None` is a root.
    #[derive(Clone, Debug, PartialEq)]
    struct NodeSpec {
        parent: Option<usize>,
        bounds: Rect,
        transform: Affine,
        clip: Option<RoundedRect>,
        z_index: i32,
        flags: NodeFlags,
    }

    fn build(nodes: &[NodeSpec]) -> (BoxTree, Vec<NodeId>) {
        let mut tree = BoxTree::default();
        let mut ids: Vec<NodeId> = Vec::with_capacity(nodes.len());
        for node in nodes {
            let id = tree.push_child(
                node.parent.map(|parent| ids[parent]),
                LocalNode {
                    local_bounds: node.bounds,
                    local_transform: node.transform,
                    local_clip: node.clip,
                    z_index: node.z_index,
                    flags: node.flags,
                },
            );
            ids.push(id);
        }
        tree.commit();
        (tree, ids)
    }

    /// xorshift64*, so a seed names the same tree on every platform.
    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
        }

        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        /// A multiple of 0.5 in `lo..hi`, so edges and points coincide often.
        fn coord(&mut self, lo: f64, hi: f64) -> f64 {
            lo + self.below(((hi - lo) * 2.0) as u64) as f64 * 0.5
        }

        fn chance(&mut self, percent: u64) -> bool {
            self.below(100) < percent
        }
    }

    fn generate_tree(rng: &mut Rng) -> Vec<NodeSpec> {
        let count = 2 + rng.below(30) as usize;
        let mut nodes = vec![NodeSpec {
            parent: None,
            bounds: Rect::new(0.0, 0.0, 400.0, 400.0),
            transform: Affine::IDENTITY,
            clip: None,
            z_index: 0,
            flags: NodeFlags::VISIBLE | NodeFlags::PICKABLE,
        }];
        while nodes.len() < count {
            let parent = rng.below(nodes.len() as u64) as usize;
            let x0 = rng.coord(-20.0, 300.0);
            let y0 = rng.coord(-20.0, 300.0);
            let bounds = Rect::new(
                x0,
                y0,
                x0 + rng.coord(1.0, 200.0),
                y0 + rng.coord(1.0, 200.0),
            );
            let transform = match rng.below(6) {
                0 => Affine::translate((rng.coord(-50.0, 50.0), rng.coord(-50.0, 50.0))),
                1 => Affine::scale(0.5 + rng.below(4) as f64 * 0.5),
                2 => Affine::rotate_about(
                    rng.below(8) as f64 * std::f64::consts::FRAC_PI_8,
                    bounds.center(),
                ),
                _ => Affine::IDENTITY,
            };
            let clip = match rng.below(5) {
                0 => Some(RoundedRect::from_rect(
                    bounds.inset(-rng.coord(0.0, 20.0)),
                    0.0,
                )),
                1 => Some(RoundedRect::from_rect(
                    bounds.inset(-rng.coord(0.0, 10.0)),
                    rng.coord(0.0, 30.0),
                )),
                _ => None,
            };
            let z_index = [0, 0, 0, 1, -1, 2][rng.below(6) as usize];
            let mut flags = NodeFlags::empty();
            if rng.chance(90) {
                flags |= NodeFlags::VISIBLE;
            }
            if rng.chance(85) {
                flags |= NodeFlags::PICKABLE;
            }
            nodes.push(NodeSpec {
                parent: Some(parent),
                bounds,
                transform,
                clip,
                z_index,
                flags,
            });
        }
        nodes
    }

    /// Points in and around the window, half of them at node centres so most hit something.
    fn generate_points(rng: &mut Rng, tree: &BoxTree, ids: &[NodeId]) -> Vec<Point> {
        (0..24)
            .map(|i| {
                if i % 2 == 0 {
                    Point::new(rng.coord(-30.0, 430.0), rng.coord(-30.0, 430.0))
                } else {
                    let id = ids[rng.below(ids.len() as u64) as usize];
                    tree.world_bounds(id).map_or(Point::ZERO, |b| b.center())
                }
            })
            .collect()
    }

    fn filters() -> [(&'static str, QueryFilter); 2] {
        [
            (
                "visible and pickable",
                QueryFilter::new().visible().pickable(),
            ),
            ("visible", QueryFilter::new().visible()),
        ]
    }

    fn indices(ids: &[NodeId], stack: &[NodeId]) -> Vec<usize> {
        stack
            .iter()
            .map(|id| {
                ids.iter()
                    .position(|n| n == id)
                    .expect("a node of the tree")
            })
            .collect()
    }

    fn plain(parent: Option<usize>, bounds: Rect) -> NodeSpec {
        NodeSpec {
            parent,
            bounds,
            transform: Affine::IDENTITY,
            clip: None,
            z_index: 0,
            flags: NodeFlags::VISIBLE | NodeFlags::PICKABLE,
        }
    }

    /// Two roots over the same area, as when a view is not yet attached to the window's root;
    /// the second root's node has the higher z-index.
    fn two_roots() -> Vec<NodeSpec> {
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        vec![
            plain(None, area),
            plain(Some(0), Rect::new(10.0, 10.0, 60.0, 60.0)),
            plain(None, area),
            NodeSpec {
                z_index: 5,
                ..plain(Some(2), Rect::new(20.0, 20.0, 80.0, 80.0))
            },
        ]
    }

    #[test]
    fn a_wide_stack_of_siblings_is_in_z_then_child_order() {
        let mut nodes = vec![plain(None, Rect::new(0.0, 0.0, 100.0, 100.0))];
        for i in 0..40 {
            nodes.push(NodeSpec {
                z_index: [0, -3, 2, 0, i32::MIN, i32::MAX, -1][i % 7],
                ..plain(Some(0), Rect::new(0.0, 0.0, 50.0, 50.0))
            });
        }
        let (tree, ids) = build(&nodes);
        let mut expected: Vec<usize> = (1..nodes.len()).collect();
        expected.sort_by_key(|&i| (nodes[i].z_index, i));
        expected.insert(0, 0);
        let (_, filter) = filters()[0];
        let point = Point::new(10.0, 10.0);
        assert_eq!(
            indices(&ids, &tree.hit_test_visual_stack(ids[0], point, filter)),
            expected
        );
        assert_eq!(
            indices(&ids, &tree.tree.hit_test_visual_stack(point, filter)),
            expected,
            "the fork's order"
        );
    }

    #[test]
    fn nested_wide_stacks_match_the_fork() {
        let mut nodes = vec![plain(None, Rect::new(0.0, 0.0, 100.0, 100.0))];
        for i in 0..20 {
            nodes.push(NodeSpec {
                z_index: [1, 0, -2][i % 3],
                ..plain(Some(0), Rect::new(0.0, 0.0, 50.0, 50.0))
            });
        }
        for i in 0..20 {
            nodes.push(NodeSpec {
                z_index: [0, 3, -1, 0][i % 4],
                ..plain(Some(5), Rect::new(0.0, 0.0, 30.0, 30.0))
            });
        }
        let (tree, ids) = build(&nodes);
        let (_, filter) = filters()[0];
        let point = Point::new(10.0, 10.0);
        let ours = indices(&ids, &tree.hit_test_visual_stack(ids[0], point, filter));
        assert_eq!(ours.len(), nodes.len());
        assert_eq!(
            ours,
            indices(&ids, &tree.tree.hit_test_visual_stack(point, filter))
        );
    }

    #[test]
    fn only_the_tested_roots_nodes_are_in_the_stack() {
        let nodes = two_roots();
        let (tree, ids) = build(&nodes);
        let point = Point::new(30.0, 30.0);
        for (name, filter) in filters() {
            assert_eq!(
                indices(&ids, &tree.hit_test_visual_stack(ids[0], point, filter)),
                vec![0, 1],
                "first root, filter {name}"
            );
            assert_eq!(
                indices(&ids, &tree.hit_test_visual_stack(ids[2], point, filter)),
                vec![2, 3],
                "second root, filter {name}"
            );
        }
        assert_eq!(
            tree.hit_test_visual_stack(ids[1], point, QueryFilter::new()),
            vec![],
            "a node that is not a root has no tree of its own"
        );
    }

    const RECORDED: &str = include_str!("box_tree_hit_stacks.txt");
    const RECORDED_PATH: &str = "src/box_tree_hit_stacks.txt";

    fn write_node(out: &mut String, node: &NodeSpec) {
        use std::fmt::Write;
        let parent = node.parent.map_or("-".to_owned(), |p| p.to_string());
        let b = node.bounds;
        let [a, bb, c, d, e, f] = node.transform.as_coeffs();
        write!(
            out,
            "n {parent} {:?} {:?} {:?} {:?} {a:?} {bb:?} {c:?} {d:?} {e:?} {f:?}",
            b.x0, b.y0, b.x1, b.y1
        )
        .unwrap();
        match node.clip {
            None => out.push_str(" -"),
            Some(clip) => {
                let r = clip.rect();
                let radii = clip.radii();
                write!(
                    out,
                    " {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                    r.x0,
                    r.y0,
                    r.x1,
                    r.y1,
                    radii.top_left,
                    radii.top_right,
                    radii.bottom_right,
                    radii.bottom_left
                )
                .unwrap();
            }
        }
        writeln!(out, " {} {}", node.z_index, node.flags.bits()).unwrap();
    }

    fn parse_node(words: &[&str]) -> NodeSpec {
        let num = |i: usize| -> f64 { words[i].parse().expect("a number") };
        let parent = (words[0] != "-").then(|| words[0].parse().expect("a node index"));
        let bounds = Rect::new(num(1), num(2), num(3), num(4));
        let transform = Affine::new([num(5), num(6), num(7), num(8), num(9), num(10)]);
        let (clip, rest) = if words[11] == "-" {
            (None, 12)
        } else {
            let rect = Rect::new(num(11), num(12), num(13), num(14));
            let radii = (num(15), num(16), num(17), num(18));
            (Some(RoundedRect::from_rect(rect, radii)), 19)
        };
        NodeSpec {
            parent,
            bounds,
            transform,
            clip,
            z_index: words[rest].parse().expect("a z-index"),
            flags: NodeFlags::from_bits(words[rest + 1].parse().expect("flag bits"))
                .expect("known flags"),
        }
    }

    /// The cases the recording holds: generated single-root trees and the two-roots tree.
    fn recorded_inputs() -> Vec<(String, Vec<NodeSpec>, usize, Vec<Point>)> {
        let mut cases: Vec<_> = (0..32)
            .map(|seed| {
                let mut rng = Rng::new(seed);
                let nodes = generate_tree(&mut rng);
                let (tree, ids) = build(&nodes);
                let mut points = generate_points(&mut rng, &tree, &ids);
                points.truncate(12);
                (format!("seed {seed}"), nodes, 0, points)
            })
            .collect();
        let point = Point::new(30.0, 30.0);
        cases.push(("two roots, first".to_owned(), two_roots(), 0, vec![point]));
        cases.push(("two roots, second".to_owned(), two_roots(), 2, vec![point]));
        cases
    }

    #[test]
    #[ignore = "rewrites the recorded hit stacks; run after a deliberate change to the order rule"]
    fn record_hit_stacks() {
        use std::fmt::Write;
        let mut out = String::new();
        for (name, nodes, root, points) in recorded_inputs() {
            let (tree, ids) = build(&nodes);
            writeln!(out, "case {root} {name}").unwrap();
            for node in &nodes {
                write_node(&mut out, node);
            }
            for point in points {
                for (key, (_, filter)) in ["vp", "v"].into_iter().zip(filters()) {
                    let stack =
                        indices(&ids, &tree.hit_test_visual_stack(ids[root], point, filter));
                    let stack: Vec<String> = stack.iter().map(usize::to_string).collect();
                    writeln!(
                        out,
                        "p {:?} {:?} {key} {}",
                        point.x,
                        point.y,
                        stack.join(",")
                    )
                    .unwrap();
                }
            }
        }
        std::fs::write(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(RECORDED_PATH),
            out,
        )
        .unwrap();
    }

    #[test]
    fn the_visual_stack_matches_the_recorded_stacks() {
        let mut checked = 0;
        let mut case: Option<(String, Vec<NodeSpec>, usize)> = None;
        let mut built: Option<(BoxTree, Vec<NodeId>)> = None;
        for line in RECORDED.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words[0] {
                "case" => {
                    let root = words[1].parse().expect("a root index");
                    case = Some((words[2..].join(" "), Vec::new(), root));
                    built = None;
                }
                "n" => case
                    .as_mut()
                    .expect("a case")
                    .1
                    .push(parse_node(&words[1..])),
                "p" => {
                    let (name, nodes, root) = case.as_ref().expect("a case");
                    let (tree, ids) = built.get_or_insert_with(|| build(nodes));
                    let point =
                        Point::new(words[1].parse().expect("x"), words[2].parse().expect("y"));
                    let filter = match words[3] {
                        "vp" => QueryFilter::new().visible().pickable(),
                        "v" => QueryFilter::new().visible(),
                        other => panic!("unknown filter {other}"),
                    };
                    let expected: Vec<usize> = words
                        .get(4)
                        .filter(|w| !w.is_empty())
                        .map(|w| w.split(',').map(|i| i.parse().expect("an index")).collect())
                        .unwrap_or_default();
                    assert_eq!(
                        indices(ids, &tree.hit_test_visual_stack(ids[*root], point, filter)),
                        expected,
                        "{name}, point {point:?}, filter {}",
                        words[3]
                    );
                    checked += 1;
                }
                other => panic!("unknown line kind {other:?}"),
            }
        }
        let expected_count: usize = recorded_inputs().iter().map(|c| c.3.len() * 2).sum();
        assert_eq!(checked, expected_count, "every recorded query was checked");
    }

    #[test]
    fn the_visual_stack_matches_the_fork_on_generated_trees() {
        let mut compared = 0;
        let mut hits = 0;
        for seed in 0..600 {
            let mut rng = Rng::new(seed);
            let nodes = generate_tree(&mut rng);
            let (tree, ids) = build(&nodes);
            for point in generate_points(&mut rng, &tree, &ids) {
                for (name, filter) in filters() {
                    let ours = tree.hit_test_visual_stack(ids[0], point, filter);
                    let fork = tree.tree.hit_test_visual_stack(point, filter);
                    assert_eq!(
                        indices(&ids, &ours),
                        indices(&ids, &fork),
                        "seed {seed}, point {point:?}, filter {name}\nnodes {nodes:#?}"
                    );
                    compared += 1;
                    hits += usize::from(ours.len() > 1);
                }
            }
        }
        assert!(
            hits * 4 > compared,
            "only {hits} of {compared} queries hit more than one node"
        );
    }
}
