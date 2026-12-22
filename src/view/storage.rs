use std::{cell::RefCell, rc::Rc};

use rustc_hash::{FxHashMap, FxHashSet};
use slotmap::{SecondaryMap, SlotMap};
use smallvec::SmallVec;

use super::{AnyView, state::ViewState};
use crate::window::clock::Clock;
use crate::{BoxTree, ElementId, IntoView, view::ViewId};

thread_local! {
    pub(crate) static VIEW_STORAGE: RefCell<ViewStorage> = Default::default();
}

/// The available_space is the size of the "containing block" (roughly, the parent node) (closely related to the parent_size, but sometimes the available_space is set to MinContent or MaxContent as part of a multi-pass layout algorithm even if the size of parent is actually known. It's best to think of available_space as a constraint that asks: "If you had this much space, then what size would you be?".
///
/// The known_dimensions are the size of the node itself. And indeed, if the known_dimension in a particular axis is set then you can generally (always I think) ignore the available_space in that axis. The purpose of known_dimensions is to allow the algorithm to ask "If your size in this dimension is exactly X, then what would you size in the other dimension be".
///
/// TL;DR: known_dimensions takes precedence over available_space.
///
/// P.S. known_dimensions is a hard constraint. If known_dimensions is set in an axis, then the output size in that axis will be ignored entirely and only the output size in the other axis used.
///
/// P.P.S. It may well be possible to combine them into a single enum at somepoint. In which case known_dimensions: Some(_) would become something like an AvailableSpace::Exact(_) variant.
///
/// taken from <https://github.com/DioxusLabs/taffy/discussions/716#discussioncomment-10846100>
///
/// A view installs one on its own layout node, with [`ViewId::taffy`] and [`ViewId::taffy_node`],
/// as [`LayoutNodeCx::Custom`]. Taffy calls it only for a node without children.
pub type MeasureFn = dyn FnMut(
    taffy::Size<Option<f32>>,
    taffy::Size<taffy::AvailableSpace>,
    taffy::NodeId,
    &taffy::Style,
    &mut MeasureCx,
) -> taffy::Size<f32>;

/// The layout tree [`ViewId::taffy`] returns: a taffy tree whose node context is a
/// [`LayoutNodeCx`].
pub type LayoutTree = taffy::TaffyTree<LayoutNodeCx>;

/// Passed to a [`MeasureFn`] during a measure.
#[derive(Default, Clone, Debug)]
pub struct MeasureCx {
    pub(crate) needs_finalization: FxHashSet<taffy::NodeId>,
    /// What taffy asked of the leaf being measured. The measure itself is not told the leaf's
    /// known size during a layout pass.
    pub(crate) leaf_input: Option<taffy::LayoutInput>,
}
impl MeasureCx {
    /// Asks for the node's [`FinalizeFn`] to be called once its final layout is known.
    pub fn needs_finalization(&mut self, node_id: taffy::NodeId) {
        self.needs_finalization.insert(node_id);
    }

    /// What taffy asked of the leaf being measured: its parent's size, the sizes it already
    /// knows and the run mode. A measure is not given the leaf's known size during a layout
    /// pass, so this is where it reads its width constraint.
    pub fn leaf_input(&self) -> Option<taffy::LayoutInput> {
        self.leaf_input
    }
}

/// Called with a node's final layout, after a [`MeasureFn`] asked for it with
/// [`MeasureCx::needs_finalization`].
pub type FinalizeFn = dyn Fn(taffy::NodeId, &taffy::Layout);

/// A leaf's first baseline, measured down from the top of its content box, given its style and
/// the size of its content box.
pub type BaselineFn = dyn Fn(&taffy::Style, taffy::Size<f32>) -> f32;

/// What a leaf layout node does when taffy sizes it.
///
/// A view outside floem sizes itself from its content the way floem's own leaf views do:
///
/// ```
/// use floem::taffy;
/// use floem::view::{LayoutNodeCx, MeasureFn, View, ViewId};
///
/// struct Measured {
///     id: ViewId,
/// }
///
/// impl Measured {
///     fn new() -> Self {
///         let id = ViewId::new();
///         let measure: Box<MeasureFn> = Box::new(|known, _available, _node, _style, _cx| {
///             taffy::Size {
///                 width: known.width.unwrap_or(80.0),
///                 height: known.height.unwrap_or(20.0),
///             }
///         });
///         // `taffy_node` borrows the tree, so read it before borrowing the tree mutably.
///         let node = id.taffy_node();
///         id.taffy()
///             .borrow_mut()
///             .set_node_context(
///                 node,
///                 Some(LayoutNodeCx::Custom {
///                     measure,
///                     finalize: None,
///                     baseline: None,
///                 }),
///             )
///             .unwrap();
///         Self { id }
///     }
/// }
///
/// impl View for Measured {
///     fn id(&self) -> ViewId {
///         self.id
///     }
/// }
///
/// let _view = Measured::new();
/// ```
#[non_exhaustive]
pub enum LayoutNodeCx {
    Custom {
        measure: Box<MeasureFn>,
        finalize: Option<Box<FinalizeFn>>,
        /// Without one, a leaf's baseline is the bottom of its border box.
        baseline: Option<Box<BaselineFn>>,
    },
}
impl std::fmt::Debug for LayoutNodeCx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Custom { .. } => f
                .debug_struct("Custom")
                .field("measure", &"<measure fn>")
                .field("finalize", &"<finalize fn>")
                .field("baseline", &"<baseline fn>")
                .finish(),
        }
    }
}

pub(crate) struct ViewStorage {
    /// a map from the root view id to a taffy tree
    pub(crate) taffy: Rc<RefCell<taffy::TaffyTree<LayoutNodeCx>>>,
    /// a map from the root view id to a box tree
    pub(crate) box_tree: FxHashMap<ViewId, Rc<RefCell<crate::BoxTree>>>,
    pub(crate) view_ids: SlotMap<ViewId, ()>,
    pub(crate) views: SecondaryMap<ViewId, Rc<RefCell<AnyView>>>,
    pub(crate) children: SecondaryMap<ViewId, Vec<ViewId>>,
    // the parent of a View
    pub(crate) parent: SecondaryMap<ViewId, Option<ViewId>>,
    /// Cache the root [`ViewId`] for a view
    pub(crate) root: SecondaryMap<ViewId, ViewId>,
    pub(crate) states: SecondaryMap<ViewId, Rc<RefCell<ViewState>>>,
    /// The layout node and element every removed view answers with.
    stale_nodes: (taffy::NodeId, ElementId),
    pub(crate) stale_view: Rc<RefCell<AnyView>>,
    /// Views registered as overlays - maps overlay ViewId to its window root ViewId
    pub(crate) overlays: SecondaryMap<ViewId, ViewId>,
    /// Each window's clock, by its root, when it is not the system clock.
    pub(crate) clocks: SecondaryMap<ViewId, Clock>,
    /// The views whose cleanup has run, and whose scope may be gone, that are still there until
    /// the message that removes them is handled.
    pub(crate) leaving: FxHashSet<ViewId>,
    pub(crate) taffy_to_view: FxHashMap<taffy::NodeId, ViewId>,
}

impl Default for ViewStorage {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewStorage {
    /// Whether the view is in [`Self::leaving`].
    pub(crate) fn is_leaving(&self, id: ViewId) -> bool {
        !self.leaving.is_empty() && self.leaving.contains(&id)
    }

    pub fn new() -> Self {
        // a taffy tree that is used for the stale view state. this will just be dropped
        let mut taffy = taffy::TaffyTree::<LayoutNodeCx>::new();
        taffy.disable_rounding();
        let mut view_ids = SlotMap::<ViewId, ()>::default();
        let stale_id = view_ids.insert(());
        let mut root = SecondaryMap::new();
        root.insert(stale_id, stale_id);

        // a box tree that is used for the stale view state. this will just be dropped
        let mut box_tree = BoxTree::with_backend(understory_index::backends::GridF64::new(100.));
        // let mut box_tree = BoxTree::new();

        let state_view_state = ViewState::new(stale_id, &mut taffy, &mut box_tree);

        Self {
            taffy: Rc::new(RefCell::new(taffy)),
            box_tree: FxHashMap::default(),
            view_ids,
            views: Default::default(),
            children: Default::default(),
            parent: Default::default(),
            root,
            states: Default::default(),
            stale_nodes: (state_view_state.layout_id, state_view_state.element_id),
            stale_view: Rc::new(RefCell::new(
                crate::views::Empty {
                    id: ViewId::default(),
                }
                .into_any(),
            )),
            overlays: Default::default(),
            clocks: Default::default(),
            leaving: Default::default(),
            taffy_to_view: FxHashMap::default(),
        }
    }

    /// The root of the views built on a thread that has had no window.
    pub(crate) fn root_without_window(&self) -> ViewId {
        self.stale_nodes.1.owning_id()
    }

    /// The box tree of the window `view_id` is in. Each call for a removed view gets an empty one
    /// of its own.
    pub(crate) fn box_tree(&mut self, view_id: ViewId) -> Rc<RefCell<BoxTree>> {
        let empty = || {
            Rc::new(RefCell::new(BoxTree::with_backend(
                understory_index::backends::GridF64::new(100.),
            )))
        };
        match self.root.get(view_id) {
            Some(root) => self.box_tree.entry(*root).or_insert_with(empty).clone(),
            None => empty(),
        }
    }

    pub(crate) fn state(&mut self, id: ViewId) -> Rc<RefCell<ViewState>> {
        if !self.view_ids.contains_key(id) {
            // if view_ids doesn't have this view id, that means it's been cleaned up,
            // so we shouldn't create a new ViewState for this Id. Each call gets its own, so
            // that nothing written for one removed view is read for another.
            let (layout_id, element_id) = self.stale_nodes;
            Rc::new(RefCell::new(ViewState::with_nodes(layout_id, element_id)))
        } else {
            let root = self
                .root
                .get(id)
                .expect("all view ids are created with a root");
            self.states
                .entry(id)
                .unwrap()
                .or_insert_with(|| {
                    let taffy = self.taffy.clone();
                    let box_tree = self.box_tree.entry(*root).or_insert_with(|| {
                        Rc::new(RefCell::new(BoxTree::with_backend(
                            understory_index::backends::GridF64::new(100.),
                        )))
                    });
                    let state = Rc::new(RefCell::new(ViewState::new(
                        id,
                        &mut taffy.borrow_mut(),
                        &mut box_tree.borrow_mut(),
                    )));
                    // Add to reverse mapping
                    self.taffy_to_view.insert(state.borrow().layout_id, id);
                    state
                })
                .clone()
        }
    }

    fn view_element(&self, view: ViewId) -> Option<ElementId> {
        Some(self.states.get(view)?.borrow().element_id)
    }

    /// The element that events and focus step up to from `element`.
    ///
    /// A view's sub-elements step along the box tree. A view steps to its parent view, and
    /// overlay content to its window's root, wherever its box sits.
    pub(crate) fn logical_parent(
        &self,
        box_tree: &BoxTree,
        element: ElementId,
    ) -> Option<ElementId> {
        if !element.is_view() {
            return box_tree
                .parent_of(element.0)
                .and_then(|parent| box_tree.element_id_of(parent));
        }
        self.view_element(self.logical_parent_view(element.owning_id())?)
    }

    /// The view that events step up to from `view`: its parent view, or for overlay content its
    /// window's root.
    pub(crate) fn logical_parent_view(&self, view: ViewId) -> Option<ViewId> {
        match self.overlays.get(view) {
            Some(&root) => Some(root),
            None => *self.parent.get(view)?,
        }
    }

    /// Appends the elements whose [`logical_parent`](Self::logical_parent) is `element`.
    ///
    /// Those whose box sits under `element`'s come first, in box order, then the child views
    /// whose box sits elsewhere, in view order.
    pub(crate) fn logical_children(
        &self,
        box_tree: &BoxTree,
        element: ElementId,
        out: &mut SmallVec<[ElementId; 16]>,
    ) {
        let in_box = box_tree
            .children_of(element.0)
            .iter()
            .filter_map(|&node| box_tree.element_id_of(node));
        if !element.is_view() {
            out.extend(in_box);
            return;
        }
        let view = element.owning_id();
        out.extend(in_box.filter(|&child| {
            if child.is_view() {
                self.logical_parent(box_tree, child) == Some(element)
            } else {
                child.owning_id() == view
            }
        }));
        let Some(children) = self.children.get(view) else {
            return;
        };
        out.extend(
            children
                .iter()
                .filter(|&&child| !self.overlays.contains_key(child))
                .filter_map(|&child| self.view_element(child))
                .filter(|child| box_tree.parent_of(child.0) != Some(element.0)),
        );
    }
}
