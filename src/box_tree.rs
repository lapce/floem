use std::cell::RefCell;
use std::ops::{Deref, DerefMut};

use peniko::kurbo::{Affine, Point, Rect, RoundedRect, RoundedRectRadii, Shape};

use rustc_hash::{FxHashMap, FxHashSet};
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
    world_positions: FxHashMap<understory_box_tree::NodeId, WorldPosition>,
    /// Each node's clip in world space from itself and its ancestors, filled by
    /// [`BoxTree::clipped_local_clip`] and emptied by [`BoxTree::commit`].
    world_clips: RefCell<FxHashMap<understory_box_tree::NodeId, Option<Rect>>>,
    /// Damage from commits that reads made, reported by the next [`BoxTree::commit`].
    kept_damage: Vec<Rect>,
    /// Set while the window has a semantics update stream.
    semantics: Option<SemanticsMarks>,
}

/// What may have changed in a window's semantics nodes since its update stream last read them.
#[derive(Debug, Default, Clone)]
pub(crate) struct SemanticsMarks {
    pub(crate) rebuild: FxHashSet<ViewId>,
    /// Views whose generic fill (bounds, transform, style flags, listeners) may have changed.
    pub(crate) fill: FxHashSet<ViewId>,
    /// Views whose list of visible children may have changed.
    pub(crate) children: FxHashSet<ViewId>,
    /// Views shown or hidden: their parents' lists of visible children may have changed.
    pub(crate) visibility: FxHashSet<ViewId>,
}

impl SemanticsMarks {
    pub(crate) fn insert(&mut self, view: ViewId, mark: SemanticsMark) {
        let set = match mark {
            SemanticsMark::Rebuild => &mut self.rebuild,
            SemanticsMark::Fill => &mut self.fill,
            SemanticsMark::Children => &mut self.children,
            SemanticsMark::Visibility => &mut self.visibility,
        };
        set.insert(view);
    }

    /// Drops `view`'s marks.
    pub(crate) fn forget(&mut self, view: ViewId) {
        self.rebuild.remove(&view);
        self.fill.remove(&view);
        self.children.remove(&view);
        self.visibility.remove(&view);
    }

    /// Each mark, by view and kind.
    pub(crate) fn into_entries(self) -> impl Iterator<Item = (ViewId, SemanticsMark)> {
        let kinds = [
            (self.rebuild, SemanticsMark::Rebuild),
            (self.fill, SemanticsMark::Fill),
            (self.children, SemanticsMark::Children),
            (self.visibility, SemanticsMark::Visibility),
        ];
        kinds
            .into_iter()
            .flat_map(|(views, kind)| views.into_iter().map(move |view| (view, kind)))
    }

    pub(crate) fn extend(&mut self, other: SemanticsMarks) {
        self.rebuild.extend(other.rebuild);
        self.fill.extend(other.fill);
        self.children.extend(other.children);
        self.visibility.extend(other.visibility);
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum SemanticsMark {
    Rebuild,
    Fill,
    Children,
    Visibility,
}

/// A node placed at a world position, and the local transform its owner set.
#[derive(Debug, Clone, Copy)]
struct WorldPosition {
    point: Point,
    authored: Affine,
}

impl BoxTree {
    pub fn with_backend(backend: understory_index::backends::GridF64) -> Self {
        Self {
            tree: RawBoxTree::with_backend(backend),
            metadata: FxHashMap::default(),
            world_positions: FxHashMap::default(),
            world_clips: RefCell::default(),
            kept_damage: Vec::new(),
            semantics: None,
        }
    }

    /// Starts or stops recording [`SemanticsMarks`]. Stopping drops what was recorded; starting
    /// while recording keeps it.
    pub(crate) fn track_semantics(&mut self, track: bool) {
        if !track {
            self.semantics = None;
        } else if self.semantics.is_none() {
            self.semantics = Some(SemanticsMarks::default());
        }
    }

    /// The marks recorded since the last call.
    pub(crate) fn take_semantics_marks(&mut self) -> SemanticsMarks {
        self.semantics
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Records `mark` for `view` while semantics are tracked.
    pub(crate) fn mark_semantics(&mut self, view: ViewId, mark: SemanticsMark) {
        if let Some(marks) = &mut self.semantics {
            marks.insert(view, mark);
        }
    }

    fn mark_element(&mut self, id: understory_box_tree::NodeId, mark: SemanticsMark) {
        if self.semantics.is_none() {
            return;
        }
        if let Some(meta) = self.metadata.get(&id)
            && meta.element_id.is_view()
        {
            let view = meta.element_id.owning_id();
            self.mark_semantics(view, mark);
        }
    }

    /// Sets the node's local bounds.
    pub fn set_local_bounds(&mut self, id: understory_box_tree::NodeId, bounds: Rect) {
        if self.tree.local_bounds(id).is_some_and(|old| old != bounds) {
            self.tree.set_local_bounds(id, bounds);
            self.mark_element(id, SemanticsMark::Fill);
        }
    }

    /// Sets the node's local clip.
    pub fn set_local_clip(&mut self, id: understory_box_tree::NodeId, clip: Option<RoundedRect>) {
        if self.tree.local_clip(id).is_some_and(|old| old != clip) {
            self.tree.set_local_clip(id, clip);
            self.mark_element(id, SemanticsMark::Fill);
        }
    }

    /// Sets the node's flags.
    pub fn set_flags(
        &mut self,
        id: understory_box_tree::NodeId,
        flags: understory_box_tree::NodeFlags,
    ) {
        let Some(old) = self.tree.flags(id) else {
            return;
        };
        if old == flags {
            return;
        }
        self.tree.set_flags(id, flags);
        if (old ^ flags).contains(understory_box_tree::NodeFlags::VISIBLE) {
            self.mark_element(id, SemanticsMark::Visibility);
        }
    }

    /// The node's local transform as the tree composes it: for a node placed at a world
    /// position, the one that puts it there as of the last commit.
    pub(crate) fn placed_local_transform(&self, id: understory_box_tree::NodeId) -> Option<Affine> {
        self.tree.local_transform(id)
    }

    /// Commits pending changes, keeping the damage for the next [`BoxTree::commit`].
    pub(crate) fn commit_before_read(&mut self) {
        self.commit_for_read();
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

    #[cfg(test)]
    pub(crate) fn child_nodes(
        &self,
        id: understory_box_tree::NodeId,
    ) -> Vec<understory_box_tree::NodeId> {
        self.tree.children_of(id).to_vec()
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

    /// Places the node so its local origin is at `point` in world space, or clears that with
    /// `None`. Returns whether anything changed.
    ///
    /// The point is resolved against the parent's world transform now and again at each
    /// [`BoxTree::commit`], so the node stays there when its ancestors move. It keeps its
    /// authored rotation and scale, its descendants move with it, and
    /// [`BoxTree::local_transform`] keeps answering the authored transform.
    pub fn set_world_position(
        &mut self,
        id: understory_box_tree::NodeId,
        point: Option<Point>,
    ) -> bool {
        let Some(current) = self.tree.local_transform(id) else {
            return false;
        };
        let changed = match (point, self.world_positions.get_mut(&id)) {
            (Some(point), Some(placed)) => {
                let changed = placed.point != point;
                placed.point = point;
                changed
            }
            (Some(point), None) => {
                self.world_positions.insert(
                    id,
                    WorldPosition {
                        point,
                        authored: current,
                    },
                );
                true
            }
            (None, Some(_)) => {
                let placed = self.world_positions.remove(&id).expect("checked above");
                self.tree.set_local_transform(id, placed.authored);
                return true;
            }
            (None, None) => false,
        };
        self.pin(id);
        changed
    }

    /// Sets the node's authored local transform. Returns whether it changed.
    ///
    /// A node placed at a world position keeps that position with the new rotation and scale.
    pub fn set_local_transform(&mut self, id: understory_box_tree::NodeId, tf: Affine) -> bool {
        if !self.tree.is_alive(id) {
            return false;
        }
        let Some(placed) = self.world_positions.get_mut(&id) else {
            let changed = set_tree_local_transform(&mut self.tree, id, tf);
            if changed {
                self.mark_element(id, SemanticsMark::Fill);
            }
            return changed;
        };
        let changed = placed.authored != tf;
        placed.authored = tf;
        self.pin(id);
        changed
    }

    /// The node's authored local transform, whatever world position it is placed at.
    pub fn local_transform(&self, id: understory_box_tree::NodeId) -> Option<Affine> {
        let current = self.tree.local_transform(id)?;
        Some(
            self.world_positions
                .get(&id)
                .map_or(current, |p| p.authored),
        )
    }

    /// Commits pending changes and returns the world-space damage, including the damage of
    /// commits that reads made since the last call.
    ///
    /// Each node placed at a world position first gets the local transform that puts it there
    /// under its ancestors' current transforms, so one commit places it. The world clips cached
    /// since the last commit are dropped.
    pub fn commit(&mut self) -> understory_box_tree::Damage {
        let mut damage = self.commit_tree();
        if !self.kept_damage.is_empty() {
            let mut dirty_rects = std::mem::take(&mut self.kept_damage);
            dirty_rects.append(&mut damage.dirty_rects);
            damage.dirty_rects = dirty_rects;
        }
        damage
    }

    /// Whether the tree has changes to commit, or damage from a read's commit that the next
    /// [`BoxTree::commit`] has yet to report.
    pub fn needs_commit(&self) -> bool {
        self.tree.needs_commit() || !self.kept_damage.is_empty()
    }

    /// Commits pending changes before a world-space read, keeping the damage for the next
    /// [`BoxTree::commit`].
    fn commit_for_read(&mut self) {
        if self.tree.needs_commit() {
            let damage = self.commit_tree();
            self.kept_damage.extend(damage.dirty_rects);
        }
    }

    /// The node's world transform, committing pending changes first.
    pub fn world_transform(&mut self, id: understory_box_tree::NodeId) -> Option<Affine> {
        self.commit_for_read();
        self.tree.world_transform(id)
    }

    /// The node's world-space bounds, committing pending changes first.
    pub fn world_bounds(&mut self, id: understory_box_tree::NodeId) -> Option<Rect> {
        self.commit_for_read();
        self.tree.world_bounds(id)
    }

    /// The node's world-space hit bounds, committing pending changes first.
    pub fn world_hit_bounds(&mut self, id: understory_box_tree::NodeId) -> Option<Rect> {
        self.commit_for_read();
        self.tree.world_hit_bounds(id)
    }

    /// The topmost node under `point`, committing pending changes first.
    pub fn hit_test_point(
        &mut self,
        point: Point,
        filter: understory_box_tree::QueryFilter,
    ) -> Option<understory_box_tree::Hit> {
        self.commit_for_read();
        self.tree.hit_test_point(point, filter)
    }

    /// The nodes whose world bounds meet `rect`, committing pending changes first.
    pub fn intersect_rect(
        &mut self,
        rect: Rect,
        filter: understory_box_tree::QueryFilter,
    ) -> impl Iterator<Item = understory_box_tree::NodeId> + '_ {
        self.commit_for_read();
        self.tree.intersect_rect(rect, filter)
    }

    /// The nodes whose world bounds contain `point`, committing pending changes first.
    pub fn containing_point(
        &mut self,
        point: Point,
        filter: understory_box_tree::QueryFilter,
    ) -> impl Iterator<Item = understory_box_tree::NodeId> + '_ {
        self.commit_for_read();
        self.tree.containing_point(point, filter)
    }

    fn commit_tree(&mut self) -> understory_box_tree::Damage {
        self.world_clips.get_mut().clear();
        self.world_positions.retain(|&id, _| self.tree.is_alive(id));
        let placed: SmallVec<[understory_box_tree::NodeId; 8]> =
            self.world_positions.keys().copied().collect();
        // A pass can resolve a node before a placed ancestor moves; the chain settles within
        // one pass per placed node.
        for _ in 0..=placed.len() {
            let mut moved = false;
            for &id in &placed {
                moved |= self.pin(id);
            }
            if !moved {
                break;
            }
        }
        self.tree.commit()
    }

    /// Writes the local transform that puts a placed node at its world point under its
    /// ancestors' current local transforms. Returns whether it moved.
    fn pin(&mut self, id: understory_box_tree::NodeId) -> bool {
        let Some(placed) = self.world_positions.get(&id).copied() else {
            return false;
        };
        let mut ancestors: SmallVec<[Affine; 16]> = SmallVec::new();
        let mut current = self.tree.parent_of(id);
        while let Some(node) = current {
            ancestors.push(self.tree.local_transform(node).unwrap_or(Affine::IDENTITY));
            current = self.tree.parent_of(node);
        }
        // Composed root first, as the tree composes world transforms at commit.
        let parent_world = ancestors
            .iter()
            .rev()
            .fold(Affine::IDENTITY, |world, &local| world * local);
        let local_origin = parent_world.inverse() * placed.point;
        let moved = set_tree_local_transform(
            &mut self.tree,
            id,
            placed.authored.with_translation(local_origin.to_vec2()),
        );
        if moved {
            self.mark_element(id, SemanticsMark::Fill);
        }
        moved
    }

    /// The node's local clip, intersected with its ancestors' clips, in its local space.
    ///
    /// `None` unless the node has a local clip of its own, or when the intersection is empty
    /// or the id is stale. The ancestors' clips are intersected as world-space boxes and
    /// projected back as a box, so under rotation or shear this is a box approximation.
    /// A rounded corner is kept only where the ancestors' box leaves that corner intact.
    ///
    /// Commits pending changes first.
    pub fn clipped_local_clip(&mut self, id: understory_box_tree::NodeId) -> Option<RoundedRect> {
        self.commit_for_read();
        let local = self.tree.local_clip(id)??;
        let Some(ancestors_clip) = self.tree.parent_of(id).and_then(|p| self.world_clip(p)) else {
            return Some(local);
        };
        let to_local = self.tree.world_transform(id)?.inverse();
        intersect_keeping_intact_corners(local, transform_rect_bbox(to_local, ancestors_clip))
    }

    /// The world-space box of every clip on the path from the root to `id`, intersected.
    fn world_clip(&self, id: understory_box_tree::NodeId) -> Option<Rect> {
        let mut cache = self.world_clips.borrow_mut();
        let mut unresolved: SmallVec<[understory_box_tree::NodeId; 16]> = SmallVec::new();
        let mut clip = None;
        let mut current = Some(id);
        while let Some(node) = current {
            if let Some(&cached) = cache.get(&node) {
                clip = cached;
                break;
            }
            unresolved.push(node);
            current = self.tree.parent_of(node);
        }
        for node in unresolved.into_iter().rev() {
            if let Some(own) = self.tree.local_clip(node).flatten()
                && let Some(world) = self.tree.world_transform(node)
            {
                let own = transform_rect_bbox(world, own.rect());
                clip = Some(clip.map_or(own, |outer: Rect| outer.intersect(own)));
            }
            cache.insert(node, clip);
        }
        clip
    }

    /// Every node of `root`'s tree under `point` that passes `filter`, bottom to top: the last
    /// is the topmost.
    ///
    /// A node is hit when `point` is inside its local bounds, its own clip and every ancestor's
    /// clip. The order is the paint order: z-index at the branch below the lowest common
    /// ancestor, then child order, then the deeper node.
    ///
    /// Commits pending changes first.
    pub fn hit_test_visual_stack(
        &mut self,
        root: understory_box_tree::NodeId,
        point: Point,
        filter: understory_box_tree::QueryFilter,
    ) -> Vec<understory_box_tree::NodeId> {
        self.commit_for_read();
        let mut ancestors = ClipMemo::new();
        let hits: Vec<understory_box_tree::NodeId> = self
            .tree
            .containing_point(point, filter)
            .filter_map(|id| self.precise_hit(root, id, point, &mut ancestors))
            .map(|(id, _)| id)
            .collect();
        self.in_paint_order(hits)
    }

    /// [`BoxTree::hit_test_visual_stack`], with `placed` and its descendants hit where they
    /// would be without `placed`'s world position, and never where it puts them.
    ///
    /// Commits pending changes first.
    pub(crate) fn hit_test_visual_stack_unplaced(
        &mut self,
        root: understory_box_tree::NodeId,
        point: Point,
        filter: understory_box_tree::QueryFilter,
        placed: understory_box_tree::NodeId,
    ) -> Vec<understory_box_tree::NodeId> {
        self.commit_for_read();
        let Some(to_placed) = self.unplaced_to_placed(placed) else {
            return self.hit_test_visual_stack(root, point, filter);
        };
        let mut ancestors = ClipMemo::new();
        let mut hits: Vec<understory_box_tree::NodeId> = self
            .tree
            .containing_point(point, filter)
            .filter(|&id| !self.is_within(id, placed))
            .filter_map(|id| self.precise_hit(root, id, point, &mut ancestors))
            .map(|(id, _)| id)
            .collect();
        let above_placed_pass = match self.tree.parent_of(placed) {
            Some(parent) => self
                .clips_pass(root, parent, point, &mut ancestors)
                .is_some(),
            None => placed == root,
        };
        if above_placed_pass {
            // The spatial index holds bounds cut by the clips above `placed` at the moved place,
            // so the subtree is walked rather than queried.
            let moved_point = to_placed * point;
            let mut pending = vec![placed];
            while let Some(id) = pending.pop() {
                pending.extend_from_slice(self.tree.children_of(id));
                if self
                    .tree
                    .flags(id)
                    .is_some_and(|flags| filter.matches(flags))
                    && self.hit_up_to(id, placed, moved_point)
                {
                    hits.push(id);
                }
            }
        }
        self.in_paint_order(hits)
    }

    /// The transform from where a placed node and its descendants would be without the
    /// placement to where it puts them, or `None` when the node is not placed.
    fn unplaced_to_placed(&self, placed: understory_box_tree::NodeId) -> Option<Affine> {
        let authored = self.world_positions.get(&placed)?.authored;
        let parent_world = match self.tree.parent_of(placed) {
            Some(parent) => self.tree.world_transform(parent)?,
            None => Affine::IDENTITY,
        };
        Some(self.tree.world_transform(placed)? * (parent_world * authored).inverse())
    }

    fn is_within(
        &self,
        id: understory_box_tree::NodeId,
        ancestor: understory_box_tree::NodeId,
    ) -> bool {
        let mut node = Some(id);
        while let Some(current) = node {
            if current == ancestor {
                return true;
            }
            node = self.tree.parent_of(current);
        }
        false
    }

    /// Whether `point` is inside `id`'s bounds and clip and the clips of its ancestors up to
    /// and including `top`.
    fn hit_up_to(
        &self,
        id: understory_box_tree::NodeId,
        top: understory_box_tree::NodeId,
        point: Point,
    ) -> bool {
        let Some(world) = self.tree.world_transform(id) else {
            return false;
        };
        let local_point = world.inverse() * point;
        if !self
            .tree
            .local_bounds(id)
            .is_some_and(|bounds| bounds.contains(local_point))
        {
            return false;
        }
        let mut node = id;
        loop {
            if !self.point_in_own_clip(node, point) {
                return false;
            }
            if node == top {
                return true;
            }
            match self.tree.parent_of(node) {
                Some(parent) => node = parent,
                None => return false,
            }
        }
    }

    fn in_paint_order(
        &self,
        hits: Vec<understory_box_tree::NodeId>,
    ) -> Vec<understory_box_tree::NodeId> {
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
            if let Some(meta) = self.metadata.remove(&node)
                && meta.element_id.is_view()
                && let Some(marks) = &mut self.semantics
            {
                marks.forget(meta.element_id.owning_id());
            }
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

/// Sets a node's local transform in the tree and returns whether it changed.
fn set_tree_local_transform(
    tree: &mut RawBoxTree,
    id: understory_box_tree::NodeId,
    tf: Affine,
) -> bool {
    let changed = tree
        .local_transform(id)
        .is_some_and(|current| current != tf);
    tree.set_local_transform(id, tf);
    changed
}

/// The axis-aligned box of `rect` transformed by `affine`.
fn transform_rect_bbox(affine: Affine, rect: Rect) -> Rect {
    let [a, b, c, d, e, f] = affine.as_coeffs();
    let min_x = (a * rect.x0).min(a * rect.x1) + (c * rect.y0).min(c * rect.y1);
    let max_x = (a * rect.x0).max(a * rect.x1) + (c * rect.y0).max(c * rect.y1);
    let min_y = (b * rect.x0).min(b * rect.x1) + (d * rect.y0).min(d * rect.y1);
    let max_y = (b * rect.x0).max(b * rect.x1) + (d * rect.y0).max(d * rect.y1);
    Rect::new(min_x + e, min_y + f, max_x + e, max_y + f)
}

/// `rounded` cut to `clip`, keeping a corner's radius only where `clip` leaves the corner.
fn intersect_keeping_intact_corners(rounded: RoundedRect, clip: Rect) -> Option<RoundedRect> {
    let base = rounded.rect();
    let cut = base.intersect(clip);
    if cut.width() <= 0.0 || cut.height() <= 0.0 {
        return None;
    }
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-9;
    let (left, right) = (same(cut.x0, base.x0), same(cut.x1, base.x1));
    let (top, bottom) = (same(cut.y0, base.y0), same(cut.y1, base.y1));
    let keep = |intact: bool, radius: f64| if intact { radius } else { 0.0 };
    let radii = rounded.radii();
    Some(RoundedRect::from_rect(
        cut,
        RoundedRectRadii::new(
            keep(left && top, radii.top_left),
            keep(right && top, radii.top_right),
            keep(right && bottom, radii.bottom_right),
            keep(left && bottom, radii.bottom_left),
        ),
    ))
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
    use crate::view::ParentView;
    use crate::views::Stack;
    use understory_box_tree::{LocalNode, NodeFlags, NodeId, QueryFilter};

    use super::*;

    #[test]
    fn forget_drops_only_that_views_marks() {
        let kept = ViewId::new();
        let removed = ViewId::new();
        let mut marks = SemanticsMarks::default();
        for view in [kept, removed] {
            for mark in [
                SemanticsMark::Rebuild,
                SemanticsMark::Fill,
                SemanticsMark::Children,
                SemanticsMark::Visibility,
            ] {
                marks.insert(view, mark);
            }
        }

        marks.forget(removed);
        let only_kept = FxHashSet::from_iter([kept]);
        assert_eq!(marks.rebuild, only_kept, "rebuild");
        assert_eq!(marks.fill, only_kept, "fill");
        assert_eq!(marks.children, only_kept, "children");
        assert_eq!(marks.visibility, only_kept, "visibility");
    }

    #[test]
    fn tracking_again_keeps_the_marks_recorded() {
        let view = ViewId::new();
        let mut tree = BoxTree::default();
        tree.track_semantics(true);
        tree.mark_semantics(view, SemanticsMark::Rebuild);
        tree.track_semantics(true);
        assert!(tree.take_semantics_marks().rebuild.contains(&view));
        tree.track_semantics(false);
        tree.mark_semantics(view, SemanticsMark::Rebuild);
        assert!(tree.take_semantics_marks().rebuild.is_empty());
    }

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
            let id = tree.insert(
                node.parent.map(|parent| ids[parent]),
                LocalNode {
                    local_bounds: node.bounds,
                    local_transform: node.transform,
                    local_clip: node.clip,
                    z_index: node.z_index,
                    flags: node.flags,
                    ..LocalNode::default()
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
    fn generate_points(rng: &mut Rng, tree: &mut BoxTree, ids: &[NodeId]) -> Vec<Point> {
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
        let (mut tree, ids) = build(&nodes);
        let mut expected: Vec<usize> = (1..nodes.len()).collect();
        expected.sort_by_key(|&i| (nodes[i].z_index, i));
        expected.insert(0, 0);
        let (_, filter) = filters()[0];
        let point = Point::new(10.0, 10.0);
        assert_eq!(
            indices(&ids, &tree.hit_test_visual_stack(ids[0], point, filter)),
            expected
        );
    }

    #[test]
    fn nested_wide_stacks_are_in_paint_order() {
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
        // Every node covers the point, so the stack is the whole tree in paint order: a node,
        // then its children's subtrees by z-index, ties in child order.
        fn paint_order(nodes: &[NodeSpec], node: usize, out: &mut Vec<usize>) {
            out.push(node);
            let mut children: Vec<usize> = (0..nodes.len())
                .filter(|&i| nodes[i].parent == Some(node))
                .collect();
            children.sort_by_key(|&i| nodes[i].z_index);
            for child in children {
                paint_order(nodes, child, out);
            }
        }
        let mut expected = Vec::new();
        paint_order(&nodes, 0, &mut expected);
        let (mut tree, ids) = build(&nodes);
        let (_, filter) = filters()[0];
        let point = Point::new(10.0, 10.0);
        assert_eq!(
            indices(&ids, &tree.hit_test_visual_stack(ids[0], point, filter)),
            expected
        );
    }

    #[test]
    fn only_the_tested_roots_nodes_are_in_the_stack() {
        let nodes = two_roots();
        let (mut tree, ids) = build(&nodes);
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

    const RECORDED: &str = include_str!("box_tree_cases.txt");
    const RECORDED_PATH: &str = "src/box_tree_cases.txt";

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

    /// The cases the recording holds: generated single-root trees, the two-roots tree and the
    /// one-axis clips.
    fn recorded_inputs() -> Vec<(String, Vec<NodeSpec>, usize, Vec<Point>)> {
        let mut cases: Vec<_> = (0..32)
            .map(|seed| {
                let mut rng = Rng::new(seed);
                let nodes = generate_tree(&mut rng);
                let (mut tree, ids) = build(&nodes);
                let mut points = generate_points(&mut rng, &mut tree, &ids);
                points.truncate(12);
                (format!("seed {seed}"), nodes, 0, points)
            })
            .collect();
        let point = Point::new(30.0, 30.0);
        cases.push(("two roots, first".to_owned(), two_roots(), 0, vec![point]));
        cases.push(("two roots, second".to_owned(), two_roots(), 2, vec![point]));
        cases.extend(
            one_axis_cases()
                .into_iter()
                .map(|(name, nodes)| (name, nodes, 0, Vec::new())),
        );
        cases
    }

    fn write_frame(out: &mut String, frame: &[Change]) {
        use std::fmt::Write;
        let changes: Vec<String> = frame
            .iter()
            .map(|change| match *change {
                Change::Place(i, p) => format!("P {i} {:?} {:?}", p.x, p.y),
                Change::Clear(i) => format!("C {i}"),
                Change::Transform(i, tf) => {
                    let [a, b, c, d, e, f] = tf.as_coeffs();
                    format!("T {i} {a:?} {b:?} {c:?} {d:?} {e:?} {f:?}")
                }
            })
            .collect();
        writeln!(out, "f {}", changes.join(" ; ")).unwrap();
    }

    fn parse_frame(text: &str) -> Vec<Change> {
        text.split(" ; ")
            .filter(|c| !c.is_empty())
            .map(|change| {
                let w: Vec<&str> = change.split(' ').collect();
                let num = |i: usize| -> f64 { w[i].parse().expect("a number") };
                let node = w[1].parse().expect("a node index");
                match w[0] {
                    "P" => Change::Place(node, Point::new(num(2), num(3))),
                    "C" => Change::Clear(node),
                    "T" => Change::Transform(
                        node,
                        Affine::new([num(2), num(3), num(4), num(5), num(6), num(7)]),
                    ),
                    other => panic!("unknown change {other}"),
                }
            })
            .collect()
    }

    /// A node's committed world transform and bounds and its authored local transform.
    fn world_state(tree: &BoxTree, id: NodeId) -> [f64; 16] {
        let world = tree
            .tree
            .world_transform(id)
            .expect("a live node")
            .as_coeffs();
        let b = tree.tree.world_bounds(id).expect("a live node");
        let local = tree.local_transform(id).expect("a live node").as_coeffs();
        let mut out = [0.0; 16];
        out[..6].copy_from_slice(&world);
        out[6..10].copy_from_slice(&[b.x0, b.y0, b.x1, b.y1]);
        out[10..].copy_from_slice(&local);
        out
    }

    fn recorded_frame_inputs() -> Vec<(u64, Vec<NodeSpec>, Vec<Vec<Change>>)> {
        (0..8)
            .map(|seed| {
                let mut rng = Rng::new(1000 + seed);
                let nodes = generate_tree(&mut rng);
                let frames = (0..3)
                    .map(|_| generate_frame(&mut rng, nodes.len()))
                    .collect();
                (seed, nodes, frames)
            })
            .collect()
    }

    #[test]
    #[ignore = "rewrites the recorded cases; run after a deliberate change to the hit order or clipping"]
    fn record_cases() {
        use std::fmt::Write;
        let mut out = String::new();
        for (name, nodes, root, points) in recorded_inputs() {
            let (mut tree, ids) = build(&nodes);
            writeln!(out, "case {root} {name}").unwrap();
            for node in &nodes {
                write_node(&mut out, node);
            }
            for (i, &id) in ids.iter().enumerate() {
                match tree.clipped_local_clip(id) {
                    None => writeln!(out, "c {i} -").unwrap(),
                    Some(clip) => {
                        let values: Vec<String> =
                            clip_values(clip).iter().map(|v| format!("{v:?}")).collect();
                        writeln!(out, "c {i} {}", values.join(" ")).unwrap();
                    }
                }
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
        for (seed, nodes, frames) in recorded_frame_inputs() {
            let (mut tree, ids) = build(&nodes);
            writeln!(out, "case 0 frames {seed}").unwrap();
            for node in &nodes {
                write_node(&mut out, node);
            }
            for frame in frames {
                write_frame(&mut out, &frame);
                let reported: Vec<&str> = frame
                    .iter()
                    .map(|&c| if change(&mut tree, &ids, c) { "1" } else { "0" })
                    .collect();
                tree.commit();
                writeln!(out, "r {}", reported.join(" ")).unwrap();
                for (i, &id) in ids.iter().enumerate() {
                    let values: Vec<String> = world_state(&tree, id)
                        .iter()
                        .map(|v| format!("{v:?}"))
                        .collect();
                    writeln!(out, "w {i} {}", values.join(" ")).unwrap();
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
    fn the_box_tree_matches_the_recorded_cases() {
        let mut checked = 0;
        let mut clips_checked = 0;
        let mut frames_applied = 0;
        let mut reports_checked = 0;
        let mut reported: Vec<bool> = Vec::new();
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
                "c" => {
                    let (name, nodes, _) = case.as_ref().expect("a case");
                    let (tree, ids) = built.get_or_insert_with(|| build(nodes));
                    let node: usize = words[1].parse().expect("a node index");
                    let expected = (words[2] != "-").then(|| {
                        let v = |i: usize| -> f64 { words[2 + i].parse().expect("a number") };
                        RoundedRect::from_rect(
                            Rect::new(v(0), v(1), v(2), v(3)),
                            RoundedRectRadii::new(v(4), v(5), v(6), v(7)),
                        )
                    });
                    let ours = tree.clipped_local_clip(ids[node]);
                    assert!(
                        clips_match(ours, expected),
                        "{name}, node {node}: clipped clip {ours:?}, recorded {expected:?}"
                    );
                    clips_checked += 1;
                }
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
                "f" => {
                    let (_, nodes, _) = case.as_ref().expect("a case");
                    let (tree, ids) = built.get_or_insert_with(|| build(nodes));
                    reported = parse_frame(&line[2..])
                        .into_iter()
                        .map(|c| change(tree, ids, c))
                        .collect();
                    tree.commit();
                    frames_applied += 1;
                }
                "r" => {
                    let (name, _, _) = case.as_ref().expect("a case");
                    let expected: Vec<bool> = words[1..].iter().map(|w| *w == "1").collect();
                    assert_eq!(
                        reported, expected,
                        "{name}, frame {frames_applied}: what each change reported"
                    );
                    reports_checked += 1;
                }
                "w" => {
                    let (name, _, _) = case.as_ref().expect("a case");
                    let (tree, ids) = built.as_ref().expect("a frame before its results");
                    let node: usize = words[1].parse().expect("a node index");
                    let expected: Vec<f64> = words[2..]
                        .iter()
                        .map(|w| w.parse().expect("a number"))
                        .collect();
                    let ours = world_state(tree, ids[node]);
                    assert!(
                        ours.iter()
                            .zip(&expected)
                            .all(|(a, b)| (a - b).abs() <= 1e-9),
                        "{name}, frame {frames_applied}, node {node}: {ours:?}, recorded {expected:?}"
                    );
                }
                other => panic!("unknown line kind {other:?}"),
            }
        }
        let inputs = recorded_inputs();
        let expected_count: usize = inputs.iter().map(|c| c.3.len() * 2).sum();
        assert_eq!(checked, expected_count, "every recorded query was checked");
        let expected_clips: usize = inputs.iter().map(|c| c.1.len()).sum();
        assert_eq!(
            clips_checked, expected_clips,
            "every recorded clip was checked"
        );
        let expected_frames: usize = recorded_frame_inputs().iter().map(|c| c.2.len()).sum();
        assert_eq!(
            frames_applied, expected_frames,
            "every recorded frame was applied"
        );
        assert_eq!(
            reports_checked, expected_frames,
            "every frame's change reports were checked"
        );
    }

    fn clip_values(clip: RoundedRect) -> [f64; 8] {
        let (r, radii) = (clip.rect(), clip.radii());
        [
            r.x0,
            r.y0,
            r.x1,
            r.y1,
            radii.top_left,
            radii.top_right,
            radii.bottom_right,
            radii.bottom_left,
        ]
    }

    fn clips_match(a: Option<RoundedRect>, b: Option<RoundedRect>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => clip_values(a)
                .iter()
                .zip(clip_values(b))
                .all(|(x, y)| *x == y || (x - y).abs() <= 1e-9),
            _ => false,
        }
    }

    fn clipped(parent: NodeSpec, child: NodeSpec) -> Option<RoundedRect> {
        let (mut tree, ids) = build(&[
            parent,
            NodeSpec {
                parent: Some(0),
                ..child
            },
        ]);
        tree.clipped_local_clip(ids[1])
    }

    fn clipping(bounds: Rect, clip: RoundedRect) -> NodeSpec {
        NodeSpec {
            clip: Some(clip),
            ..plain(None, bounds)
        }
    }

    const AREA: Rect = Rect::new(0.0, 0.0, 200.0, 200.0);

    #[test]
    fn no_own_clip_means_no_clipped_clip_even_under_a_clipping_parent() {
        let parent = clipping(
            AREA,
            RoundedRect::from_rect(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0),
        );
        assert_eq!(clipped(parent, plain(None, AREA)), None);
    }

    #[test]
    fn only_corners_the_ancestors_leave_intact_keep_their_radius() {
        let parent = clipping(
            AREA,
            RoundedRect::from_rect(Rect::new(25.0, 0.0, 100.0, 100.0), 0.0),
        );
        let child = clipping(
            AREA,
            RoundedRect::from_rect(
                Rect::new(0.0, 0.0, 100.0, 100.0),
                RoundedRectRadii::new(10.0, 20.0, 30.0, 40.0),
            ),
        );
        let clip = clipped(parent, child).expect("a clip");
        assert_eq!(clip.rect(), Rect::new(25.0, 0.0, 100.0, 100.0));
        assert_eq!(clip.radii(), RoundedRectRadii::new(0.0, 20.0, 30.0, 0.0));
    }

    #[test]
    fn a_nearly_aligned_ancestor_edge_keeps_the_corners() {
        let parent = clipping(
            AREA,
            RoundedRect::from_rect(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0),
        );
        let child = NodeSpec {
            transform: Affine::translate((5e-10, 0.0)),
            ..clipping(
                AREA,
                RoundedRect::from_rect(
                    Rect::new(0.0, 0.0, 100.0, 100.0),
                    RoundedRectRadii::new(10.0, 20.0, 30.0, 40.0),
                ),
            )
        };
        let clip = clipped(parent, child).expect("a clip");
        assert_eq!(clip.rect(), Rect::new(0.0, 0.0, 99.999_999_999_5, 100.0));
        assert_eq!(clip.radii(), RoundedRectRadii::new(10.0, 20.0, 30.0, 40.0));
    }

    #[test]
    fn a_rotated_ancestor_clips_by_its_box() {
        let parent = NodeSpec {
            transform: Affine::rotate(45_f64.to_radians()),
            ..clipping(
                AREA,
                RoundedRect::from_rect(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0),
            )
        };
        let square = Rect::new(100.0, 100.0, 150.0, 150.0);
        let clip = clipped(
            parent,
            clipping(square, RoundedRect::from_rect(square, 0.0)),
        );
        assert_eq!(clip.expect("a clip").rect(), square);
    }

    /// Two-node trees whose clips are unbounded on one axis, under several child transforms.
    fn one_axis_cases() -> Vec<(String, Vec<NodeSpec>)> {
        fn x_only(r: Rect) -> Rect {
            Rect::new(r.x0, f64::NEG_INFINITY, r.x1, f64::INFINITY)
        }
        fn y_only(r: Rect) -> Rect {
            Rect::new(f64::NEG_INFINITY, r.y0, f64::INFINITY, r.y1)
        }
        let mut cases = Vec::new();
        for (axes, parent_axis, child_axis) in [
            (
                "x x",
                x_only as fn(Rect) -> Rect,
                x_only as fn(Rect) -> Rect,
            ),
            ("x y", x_only, y_only),
            ("y x", y_only, x_only),
        ] {
            for (name, transform) in [
                ("identity", Affine::IDENTITY),
                ("translated", Affine::translate((7.0, 3.0))),
                ("scaled", Affine::scale(1.5)),
                ("rotated", Affine::rotate(0.3)),
            ] {
                let parent = clipping(
                    AREA,
                    RoundedRect::from_rect(parent_axis(Rect::new(20.0, 20.0, 120.0, 120.0)), 0.0),
                );
                let child = NodeSpec {
                    parent: Some(0),
                    transform,
                    ..clipping(
                        AREA,
                        RoundedRect::from_rect(child_axis(Rect::new(0.0, 0.0, 100.0, 100.0)), 4.0),
                    )
                };
                cases.push((format!("one axis {axes} {name}"), vec![parent, child]));
            }
        }
        cases
    }

    #[test]
    fn a_committed_move_reaches_the_hit_stack() {
        let (mut tree, ids) = build(&[
            plain(None, Rect::new(0.0, 0.0, 400.0, 400.0)),
            plain(Some(0), Rect::new(0.0, 0.0, 20.0, 20.0)),
        ]);
        let (_, filter) = filters()[0];
        let at = |tree: &mut BoxTree, x: f64| {
            indices(
                &ids,
                &tree.hit_test_visual_stack(ids[0], Point::new(x, 10.0), filter),
            )
        };
        assert_eq!(at(&mut tree, 10.0), vec![0, 1]);
        assert_eq!(at(&mut tree, 110.0), vec![0]);
        tree.set_local_transform(ids[1], Affine::translate((100.0, 0.0)));
        tree.commit();
        assert_eq!(at(&mut tree, 10.0), vec![0], "the moved node left");
        assert_eq!(at(&mut tree, 110.0), vec![0, 1], "the moved node arrived");
    }

    #[test]
    fn a_committed_change_reaches_the_clipped_clip() {
        let (mut tree, ids) = build(&[
            clipping(
                AREA,
                RoundedRect::from_rect(Rect::new(0.0, 0.0, 150.0, 150.0), 0.0),
            ),
            NodeSpec {
                parent: Some(0),
                ..clipping(
                    AREA,
                    RoundedRect::from_rect(Rect::new(0.0, 0.0, 100.0, 100.0), 4.0),
                )
            },
        ]);
        let only_top_left = |rect: Rect| {
            Some(RoundedRect::from_rect(
                rect,
                RoundedRectRadii::new(4.0, 0.0, 0.0, 0.0),
            ))
        };
        let before = tree.clipped_local_clip(ids[1]);
        assert_eq!(
            before,
            Some(RoundedRect::from_rect(
                Rect::new(0.0, 0.0, 100.0, 100.0),
                4.0
            )),
            "the parent's clip leaves the child's whole"
        );
        tree.set_local_clip(
            ids[0],
            Some(RoundedRect::from_rect(Rect::new(0.0, 0.0, 50.0, 60.0), 0.0)),
        );
        tree.commit();
        let after = tree.clipped_local_clip(ids[1]);
        assert_ne!(after, before, "the parent's new clip cuts the child's");
        assert_eq!(
            after,
            only_top_left(Rect::new(0.0, 0.0, 50.0, 60.0)),
            "cut to the parent's clip, keeping the one corner it leaves intact"
        );

        tree.set_local_transform(ids[0], Affine::translate((20.0, 30.0)));
        tree.commit();
        let moved = tree.clipped_local_clip(ids[1]);
        assert_eq!(
            moved, after,
            "moving the parent moves its clip with the child, so the cut stays"
        );
        tree.set_local_transform(ids[1], Affine::translate((25.0, 0.0)));
        tree.commit();
        let shifted = tree.clipped_local_clip(ids[1]);
        assert_ne!(
            shifted, moved,
            "moving the child under the clip changes its cut"
        );
        assert_eq!(
            shifted,
            only_top_left(Rect::new(0.0, 0.0, 25.0, 60.0)),
            "the parent's clip seen from the moved child"
        );
    }

    #[test]
    fn a_stale_id_has_no_clipped_clip() {
        let (mut tree, ids) = build(&[NodeSpec {
            clip: Some(RoundedRect::from_rect(Rect::new(0.0, 0.0, 10.0, 10.0), 2.0)),
            ..plain(None, Rect::new(0.0, 0.0, 10.0, 10.0))
        }]);
        tree.remove(ids[0]);
        assert_eq!(tree.clipped_local_clip(ids[0]), None);
    }

    /// One change in a frame: place a node at a world point, clear that, or set its transform.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Change {
        Place(usize, Point),
        Clear(usize),
        Transform(usize, Affine),
    }

    fn generate_transform(rng: &mut Rng) -> Affine {
        match rng.below(4) {
            0 => Affine::translate((rng.coord(-50.0, 50.0), rng.coord(-50.0, 50.0))),
            1 => Affine::scale(0.5 + rng.below(4) as f64 * 0.5),
            2 => Affine::rotate(rng.below(8) as f64 * std::f64::consts::FRAC_PI_8)
                .then_translate((rng.coord(-20.0, 20.0), rng.coord(-20.0, 20.0)).into()),
            _ => Affine::IDENTITY,
        }
    }

    fn generate_frame(rng: &mut Rng, count: usize) -> Vec<Change> {
        (0..1 + rng.below(4))
            .map(|_| {
                let node = rng.below(count as u64) as usize;
                match rng.below(5) {
                    0 | 1 => Change::Place(
                        node,
                        Point::new(rng.coord(-50.0, 450.0), rng.coord(-50.0, 450.0)),
                    ),
                    2 => Change::Clear(node),
                    _ => Change::Transform(node, generate_transform(rng)),
                }
            })
            .collect()
    }

    /// Applies one change through floem's wrapper; returns whether it reported a change.
    fn change(tree: &mut BoxTree, ids: &[NodeId], change: Change) -> bool {
        match change {
            Change::Place(i, point) => tree.set_world_position(ids[i], Some(point)),
            Change::Clear(i) => tree.set_world_position(ids[i], None),
            Change::Transform(i, tf) => tree.set_local_transform(ids[i], tf),
        }
    }

    /// Applies a frame through floem's wrapper.
    fn apply(tree: &mut BoxTree, ids: &[NodeId], frame: &[Change]) -> Vec<Rect> {
        for &c in frame {
            change(tree, ids, c);
        }
        tree.commit().dirty_rects
    }

    #[test]
    fn a_read_before_the_commit_sees_the_new_geometry_and_keeps_its_damage() {
        let (mut tree, ids) = build(&[
            plain(None, Rect::new(0.0, 0.0, 400.0, 400.0)),
            plain(Some(0), Rect::new(0.0, 0.0, 20.0, 20.0)),
        ]);
        let old = tree.world_bounds(ids[1]).expect("a live node");
        tree.set_local_transform(ids[1], Affine::translate((100.0, 50.0)));
        assert_eq!(
            tree.world_transform(ids[1]),
            Some(Affine::translate((100.0, 50.0))),
            "a read between the mutation and the commit sees the mutation"
        );
        let new = tree.world_bounds(ids[1]).expect("a live node");
        assert_eq!(new, Rect::new(100.0, 50.0, 120.0, 70.0));
        assert!(
            tree.needs_commit(),
            "the read's commit leaves damage for the next commit"
        );
        let damage = tree.commit().dirty_rects;
        for moved in [old, new] {
            assert!(
                damage.iter().any(|d| d.union(moved) == *d),
                "the commit after the read reports {moved:?}: {damage:?}"
            );
        }
        assert!(!tree.needs_commit());
        assert_eq!(
            tree.commit().dirty_rects,
            vec![],
            "kept damage is reported once"
        );
    }

    /// A child moved from the origin to (100, 50) under a large root, not yet committed.
    fn moved_child() -> (BoxTree, Vec<NodeId>) {
        let (mut tree, ids) = build(&[
            plain(None, Rect::new(0.0, 0.0, 400.0, 400.0)),
            plain(Some(0), Rect::new(0.0, 0.0, 20.0, 20.0)),
        ]);
        tree.set_local_transform(ids[1], Affine::translate((100.0, 50.0)));
        (tree, ids)
    }

    #[test]
    fn world_hit_bounds_before_the_commit_are_the_new_bounds() {
        let (mut tree, ids) = moved_child();
        assert_eq!(
            tree.world_hit_bounds(ids[1]),
            Some(Rect::new(100.0, 50.0, 120.0, 70.0))
        );
        assert!(tree.needs_commit(), "the read keeps its damage");
    }

    #[test]
    fn hit_test_point_before_the_commit_finds_the_moved_node() {
        let (mut tree, ids) = moved_child();
        let (_, filter) = filters()[0];
        assert_eq!(
            tree.hit_test_point(Point::new(110.0, 60.0), filter)
                .map(|hit| hit.node),
            Some(ids[1]),
            "hit at its new place"
        );
        assert_eq!(
            tree.hit_test_point(Point::new(10.0, 10.0), filter)
                .map(|hit| hit.node),
            Some(ids[0]),
            "not at its old place"
        );
        assert!(tree.needs_commit(), "the read keeps its damage");
    }

    #[test]
    fn intersect_rect_before_the_commit_meets_the_moved_node() {
        let (mut tree, ids) = moved_child();
        let (_, filter) = filters()[0];
        let mut meets = |rect: Rect| tree.intersect_rect(rect, filter).any(|id| id == ids[1]);
        assert!(
            meets(Rect::new(105.0, 55.0, 110.0, 60.0)),
            "at its new place"
        );
        assert!(
            !meets(Rect::new(5.0, 5.0, 10.0, 10.0)),
            "not at its old place"
        );
        assert!(tree.needs_commit(), "the read keeps its damage");
    }

    #[test]
    fn an_unplaced_hit_test_hits_as_the_tree_without_the_placement_does() {
        let mut placement_mattered = 0;
        for seed in 0..200 {
            let mut rng = Rng::new(7000 + seed);
            let nodes = generate_tree(&mut rng);
            let node = rng.below(nodes.len() as u64) as usize;
            let place = Point::new(rng.coord(-50.0, 450.0), rng.coord(-50.0, 450.0));
            let (mut unplaced, ids) = build(&nodes);
            let (mut placed, placed_ids) = build(&nodes);
            placed.set_world_position(placed_ids[node], Some(place));
            placed.commit();
            let mut points = generate_points(&mut rng, &mut unplaced, &ids);
            points.extend(generate_points(&mut rng, &mut placed, &placed_ids));
            for point in points {
                for (name, filter) in filters() {
                    let expected =
                        indices(&ids, &unplaced.hit_test_visual_stack(ids[0], point, filter));
                    let as_placed = indices(
                        &placed_ids,
                        &placed.hit_test_visual_stack(placed_ids[0], point, filter),
                    );
                    placement_mattered += usize::from(as_placed != expected);
                    assert_eq!(
                        indices(
                            &placed_ids,
                            &placed.hit_test_visual_stack_unplaced(
                                placed_ids[0],
                                point,
                                filter,
                                placed_ids[node],
                            ),
                        ),
                        expected,
                        "seed {seed}, node {node} placed at {place:?}, point {point:?}, {name}"
                    );
                }
            }
        }
        assert!(placement_mattered > 0, "some placement moved a hit");
    }

    #[test]
    fn an_unplaced_hit_test_of_a_node_that_is_not_placed_is_the_plain_hit_test() {
        let (mut tree, ids) = moved_child();
        let (_, filter) = filters()[0];
        for point in [Point::new(110.0, 60.0), Point::new(10.0, 10.0)] {
            assert_eq!(
                tree.hit_test_visual_stack_unplaced(ids[0], point, filter, ids[1]),
                tree.hit_test_visual_stack(ids[0], point, filter),
                "at {point:?}"
            );
        }
    }

    #[test]
    fn containing_point_before_the_commit_finds_the_moved_node() {
        let (mut tree, ids) = moved_child();
        let (_, filter) = filters()[0];
        let mut contains =
            |point: Point| tree.containing_point(point, filter).any(|id| id == ids[1]);
        assert!(contains(Point::new(110.0, 60.0)), "at its new place");
        assert!(!contains(Point::new(10.0, 10.0)), "not at its old place");
        assert!(tree.needs_commit(), "the read keeps its damage");
    }

    #[test]
    fn a_read_before_the_commit_sees_a_placed_node_where_it_was_placed() {
        let (mut tree, ids) = build(&[
            plain(None, Rect::new(0.0, 0.0, 400.0, 400.0)),
            plain(Some(0), Rect::new(0.0, 0.0, 100.0, 100.0)),
            plain(Some(1), Rect::new(0.0, 0.0, 10.0, 10.0)),
        ]);
        tree.set_world_position(ids[2], Some(Point::new(30.0, 40.0)));
        tree.commit();
        tree.set_local_transform(ids[1], Affine::translate((70.0, 5.0)));
        assert_eq!(
            tree.world_transform(ids[2]).map(|w| w * Point::ORIGIN),
            Some(Point::new(30.0, 40.0)),
            "the placed node stays put when its parent moves"
        );
        assert_eq!(
            tree.world_transform(ids[1]),
            Some(Affine::translate((70.0, 5.0)))
        );
    }

    #[test]
    fn hit_stacks_and_clipped_clips_answer_from_pending_changes() {
        let (mut tree, ids) = build(&[
            clipping(
                AREA,
                RoundedRect::from_rect(Rect::new(0.0, 0.0, 150.0, 150.0), 0.0),
            ),
            NodeSpec {
                parent: Some(0),
                ..clipping(
                    Rect::new(0.0, 0.0, 100.0, 100.0),
                    RoundedRect::from_rect(Rect::new(0.0, 0.0, 100.0, 100.0), 4.0),
                )
            },
        ]);
        let (_, filter) = filters()[0];
        assert_eq!(
            indices(
                &ids,
                &tree.hit_test_visual_stack(ids[0], Point::new(120.0, 10.0), filter)
            ),
            vec![0]
        );
        tree.set_local_transform(ids[1], Affine::translate((60.0, 0.0)));
        assert_eq!(
            indices(
                &ids,
                &tree.hit_test_visual_stack(ids[0], Point::new(120.0, 10.0), filter)
            ),
            vec![0, 1],
            "the moved child is hit before any commit"
        );
        tree.set_local_clip(
            ids[0],
            Some(RoundedRect::from_rect(
                Rect::new(0.0, 0.0, 120.0, 150.0),
                0.0,
            )),
        );
        assert_eq!(
            tree.clipped_local_clip(ids[1]),
            Some(RoundedRect::from_rect(
                Rect::new(0.0, 0.0, 60.0, 100.0),
                RoundedRectRadii::new(4.0, 0.0, 0.0, 4.0),
            )),
            "the parent's new clip, seen from the moved child, before any commit"
        );
    }

    #[test]
    fn damage_kept_by_a_read_reaches_the_next_frame() {
        use crate::headless::{HeadlessHarness, TestRoot};
        use crate::views::{Decorators, Empty};
        use crate::{HasViewId, IntoView};

        let root = TestRoot::new();
        let child = Empty::new().style(|s| s.size(20.0, 20.0));
        let child_id = child.view_id();
        let view = Stack::new()
            .children(child)
            .style(|s| s.size(100.0, 100.0))
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.rebuild();
        harness.pointer_move(10.0, 10.0);
        let child_element = child_id.get_element_id();
        assert_eq!(harness.element_id_at(10.0, 10.0), Some(child_element));

        let box_tree = child_id.box_tree();
        box_tree
            .borrow_mut()
            .set_local_transform(child_element.0, Affine::translate((60.0, 0.0)));
        let moved = box_tree.borrow_mut().world_transform(child_element.0);
        assert_eq!(moved, Some(Affine::translate((60.0, 0.0))));
        assert!(
            box_tree.borrow().needs_commit(),
            "damage from the read's commit waits for the frame"
        );

        harness.process_update_no_paint();
        assert!(!box_tree.borrow().needs_commit());
        assert_ne!(
            harness.element_id_at(10.0, 10.0),
            Some(child_element),
            "the frame delivered the damage under the pointer, so the cached hit is gone"
        );
    }

    #[test]
    fn a_world_position_set_outside_a_frame_applies_on_the_next_frame() {
        use crate::headless::{HeadlessHarness, TestRoot};
        use crate::views::{Decorators, Empty};
        use crate::{HasViewId, IntoView};

        let root = TestRoot::new();
        let child = Empty::new().style(|s| s.size(20.0, 20.0));
        let child_id = child.view_id();
        let view = Stack::new()
            .children(child)
            .style(|s| s.padding(10.0).size(100.0, 100.0))
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.rebuild();
        assert_eq!(child_id.get_visual_origin(), Point::new(10.0, 10.0));

        let node = child_id.get_element_id().0;
        let box_tree = child_id.box_tree();
        let placed = box_tree
            .borrow_mut()
            .set_world_position(node, Some(Point::new(50.0, 60.0)));
        assert!(placed, "placing a node reports a change");
        assert!(
            box_tree.borrow().needs_commit(),
            "a placement that moves the node leaves the tree needing a commit"
        );

        harness.rebuild();
        assert_eq!(
            child_id.get_visual_origin(),
            Point::new(50.0, 60.0),
            "the next frame applies the placement"
        );
    }

    #[test]
    fn changes_to_a_live_node_report_whether_they_changed_it() {
        let (mut tree, ids) = build(&[
            plain(None, Rect::new(0.0, 0.0, 100.0, 100.0)),
            plain(Some(0), Rect::new(0.0, 0.0, 10.0, 10.0)),
        ]);
        let (a, b) = (Point::new(30.0, 40.0), Point::new(50.0, 60.0));
        let steps = [
            (Change::Transform(1, Affine::IDENTITY), false),
            (Change::Transform(1, Affine::scale(2.0)), true),
            (Change::Transform(1, Affine::scale(2.0)), false),
            (Change::Clear(1), false),
            (Change::Place(1, a), true),
            (Change::Place(1, a), false),
            (Change::Place(1, b), true),
            (Change::Transform(1, Affine::scale(2.0)), false),
            (Change::Transform(1, Affine::rotate(0.5)), true),
            (Change::Clear(1), true),
            (Change::Clear(1), false),
        ];
        for (step, (c, expected)) in steps.into_iter().enumerate() {
            assert_eq!(
                change(&mut tree, &ids, c),
                expected,
                "step {step}: {c:?} reports a change"
            );
            tree.commit();
        }
    }

    #[test]
    fn changes_to_a_removed_node_report_no_change() {
        let nodes = [
            plain(None, Rect::new(0.0, 0.0, 100.0, 100.0)),
            plain(Some(0), Rect::new(0.0, 0.0, 10.0, 10.0)),
        ];
        for later in [
            Change::Place(1, Point::new(5.0, 5.0)),
            Change::Transform(1, Affine::scale(2.0)),
            Change::Clear(1),
        ] {
            let (mut tree, ids) = build(&nodes);
            change(&mut tree, &ids, Change::Place(1, Point::new(30.0, 40.0)));
            tree.remove(ids[1]);
            assert!(
                !change(&mut tree, &ids, later),
                "{later:?} on a removed node reports a change"
            );
        }
    }

    #[test]
    fn a_placed_node_keeps_its_point_through_a_relayout() {
        let relayouts = [
            ("translated", Affine::translate((13.0, -21.0))),
            (
                "rotated",
                Affine::rotate(0.7).then_translate((5.0, 9.0).into()),
            ),
            ("scaled", Affine::scale(1.75)),
            (
                "scaled and rotated",
                Affine::scale_non_uniform(0.5, 2.0)
                    .then_rotate(-1.1)
                    .then_translate((-30.0, 4.0).into()),
            ),
        ];
        for seed in 0..100 {
            let mut rng = Rng::new(5000 + seed);
            let nodes = generate_tree(&mut rng);
            let node = 1 + rng.below(nodes.len() as u64 - 1) as usize;
            let point = Point::new(rng.coord(-50.0, 450.0), rng.coord(-50.0, 450.0));
            let (mut tree, ids) = build(&nodes);
            apply(&mut tree, &ids, &[Change::Place(node, point)]);
            for (name, tf) in relayouts {
                apply(&mut tree, &ids, &[Change::Transform(node, tf)]);
                let at = format!("seed {seed}, node {node} {name}");
                assert_eq!(tree.local_transform(ids[node]), Some(tf), "{at}: authored");
                let world = tree.world_transform(ids[node]).expect("a live node");
                let parent = tree
                    .world_transform(ids[nodes[node].parent.expect("not the root")])
                    .expect("a live parent");
                let origin = world * Point::ORIGIN;
                assert!(
                    (origin - point).hypot() <= 1e-9,
                    "{at}: origin {origin:?}, placed at {point:?}"
                );
                let expected = (parent * tf).as_coeffs();
                assert!(
                    world.as_coeffs()[..4]
                        .iter()
                        .zip(&expected[..4])
                        .all(|(a, b)| (a - b).abs() <= 1e-9),
                    "{at}: world {world:?} keeps the authored rotation and scale under {parent:?}"
                );
            }
        }
    }
}
