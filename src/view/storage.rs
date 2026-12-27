use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use rustc_hash::{FxHashMap, FxHashSet};
use slotmap::{SecondaryMap, SlotMap};
use smallvec::SmallVec;
use taffy::MaybeResolve;

use super::{AnyView, state::ViewState};
use crate::platform::Instant;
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
/// The known sizes are those of the node's whole box, with its padding and border. The available
/// ones, and the size it gives back, are those of the content's box.
///
/// A view installs one on its own layout node, with [`ViewId::taffy`] and [`ViewId::taffy_node`],
/// as [`LayoutNodeCx::Custom`]. Taffy calls it only for a node without children. A view that only
/// needs a size from its content overrides [`View::measure`](super::View::measure) in its place.
pub type MeasureFn = dyn FnMut(
    taffy::Size<Option<f32>>,
    taffy::Size<taffy::AvailableSpace>,
    taffy::NodeId,
    &taffy::Style,
    &mut MeasureFnCx,
) -> taffy::Size<f32>;

/// The room layout has for a view along one axis. See [`MeasureCx`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AvailableSpace {
    /// This much, in pixels.
    Definite(f64),
    /// Layout asks for the smallest size the content can take, as a text broken at every word.
    MinContent,
    /// Layout asks for the size the content takes with all the room it wants, as a text in one
    /// line. It is also what a view is given where there is no limit, as in a scroll view.
    MaxContent,
}

/// What layout has settled when it asks a view for its size in
/// [`View::measure`](super::View::measure).
///
/// Every size is one of the content's box: the padding and the border of the view are off
/// already, and its minimum and maximum size are applied.
#[derive(Debug, Clone, Copy)]
pub struct MeasureCx {
    known: (Option<f64>, Option<f64>),
    available: (AvailableSpace, AvailableSpace),
}

impl MeasureCx {
    /// The width the content will have, when layout knows it: text wraps to it. The width
    /// [`View::measure`](super::View::measure) gives is then not used.
    pub fn width(&self) -> Option<f64> {
        self.known.0
    }

    /// The height the content will have, when layout knows it. The height
    /// [`View::measure`](super::View::measure) gives is then not used.
    pub fn height(&self) -> Option<f64> {
        self.known.1
    }

    /// The room for the content's width. It is the width itself when that is known.
    pub fn available_width(&self) -> AvailableSpace {
        self.available.0
    }

    /// The room for the content's height. It is the height itself when that is known.
    pub fn available_height(&self) -> AvailableSpace {
        self.available.1
    }

    /// `available` is what taffy gives a leaf's measure: the size of the content where that is
    /// settled, which `input` and `style` tell.
    pub(crate) fn new(
        input: &taffy::LayoutInput,
        style: &taffy::Style,
        available: taffy::Size<taffy::AvailableSpace>,
    ) -> Self {
        let mut settled = input.known_dimensions;
        if input.sizing_mode == taffy::SizingMode::InherentSize {
            let styled = style
                .size
                .maybe_resolve(input.parent_size, |_, _| 0.0)
                .maybe_apply_aspect_ratio(style.aspect_ratio);
            settled = settled.or(styled);
        }
        let space = |space| match space {
            taffy::AvailableSpace::Definite(size) => {
                AvailableSpace::Definite(f64::from(size).max(0.0))
            }
            taffy::AvailableSpace::MinContent => AvailableSpace::MinContent,
            taffy::AvailableSpace::MaxContent => AvailableSpace::MaxContent,
        };
        let available = (space(available.width), space(available.height));
        let known = |settled: Option<f32>, available| match available {
            AvailableSpace::Definite(size) if settled.is_some() => Some(size),
            _ => None,
        };
        Self {
            known: (
                known(settled.width, available.0),
                known(settled.height, available.1),
            ),
            available,
        }
    }
}

/// The layout tree [`ViewId::taffy`] returns: a taffy tree whose node context is a
/// [`LayoutNodeCx`].
pub type LayoutTree = taffy::TaffyTree<LayoutNodeCx>;

/// Passed to a [`MeasureFn`] during a measure.
#[derive(Default, Clone, Debug)]
pub struct MeasureFnCx {
    pub(crate) needs_finalization: FxHashSet<taffy::NodeId>,
    /// What taffy asked of the leaf being measured. The measure itself is not told the leaf's
    /// known size during a layout pass.
    pub(crate) leaf_input: Option<taffy::LayoutInput>,
    pub(crate) stays_in_box: bool,
}
impl MeasureFnCx {
    /// Asks for the node's [`FinalizeFn`] to be called once its final layout is known.
    pub fn needs_finalization(&mut self, node_id: taffy::NodeId) {
        self.needs_finalization.insert(node_id);
    }

    /// Says that the leaf being measured draws into its box, whatever size it measures. A scroll
    /// view then scrolls over the box, not over the measured size.
    pub(crate) fn stays_in_box(&mut self) {
        self.stays_in_box = true;
    }

    /// What taffy asked of the leaf being measured: its parent's size, the sizes it already
    /// knows and the run mode. A measure is not given the leaf's known size during a layout
    /// pass, so this is where it reads its width constraint.
    pub fn leaf_input(&self) -> Option<taffy::LayoutInput> {
        self.leaf_input
    }
}

/// Called with a node's final layout, after a [`MeasureFn`] asked for it with
/// [`MeasureFnCx::needs_finalization`].
pub type FinalizeFn = dyn Fn(taffy::NodeId, &taffy::Layout);

/// A leaf's first baseline, measured down from the top of its content box, given its style and
/// the size of its content box.
pub type BaselineFn = dyn Fn(&taffy::Style, taffy::Size<f32>) -> f32;

/// What a leaf layout node does when taffy sizes it.
///
/// It is for a view that lays out several boxes, needs its final size, or has a baseline. Every
/// other view that takes its size from its content overrides
/// [`View::measure`](super::View::measure), which is not called for a node that has one of these.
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
    /// The last time each window on the system's clock was told.
    pub(crate) told: SecondaryMap<ViewId, Cell<Instant>>,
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
            told: Default::default(),
            leaving: Default::default(),
            taffy_to_view: FxHashMap::default(),
        }
    }

    /// Puts in the view of `id`, which is then given what it was told before.
    pub(crate) fn put_in(&mut self, id: ViewId, view: AnyView) {
        self.views.insert(id, Rc::new(RefCell::new(view)));
        crate::message::view_put_in(id);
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

    /// The child views of a window's `root` that have a style parent in the window, each behind that
    /// view.
    pub(crate) fn children_with_style_parent(
        &self,
        root: ElementId,
    ) -> SmallVec<[(ElementId, ElementId); 4]> {
        let root = root.owning_id();
        let children = self.children.get(root).into_iter().flatten();
        children
            .filter_map(|&child| {
                let owner = self.states.get(child)?.borrow().style_cx_parent?;
                let is_below = owner != root && self.root.get(owner) == Some(&root);
                is_below.then_some((self.view_element(owner)?, self.view_element(child)?))
            })
            .collect()
    }

    /// Appends what is directly below `element`: the parts that its view makes itself, in box
    /// order, then its child views in the order they stand in, wherever their boxes are.
    pub(crate) fn ordered_children(
        &self,
        box_tree: &BoxTree,
        element: ElementId,
        out: &mut SmallVec<[ElementId; 16]>,
    ) {
        let parts = box_tree
            .children_of(element.0)
            .iter()
            .filter_map(|&node| box_tree.element_id_of(node))
            .filter(|child| !child.is_view() && child.owning_id() == element.owning_id());
        out.extend(parts);
        if element.is_view()
            && let Some(children) = self.children.get(element.owning_id())
        {
            out.extend(
                children
                    .iter()
                    .filter_map(|&child| self.view_element(child)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use taffy::{AvailableSpace as Room, SizingMode, prelude::*};

    use super::{AvailableSpace, MeasureCx};

    fn told(
        (mode, known): (SizingMode, taffy::Size<Option<f32>>),
        style: taffy::Style,
        available: (Room, Room),
    ) -> MeasureCx {
        let input = taffy::LayoutInput {
            run_mode: taffy::RunMode::ComputeSize,
            sizing_mode: mode,
            axis: taffy::RequestedAxis::Both,
            known_dimensions: known,
            known_dimensions_are_definite: known.map(|side| side.is_some()),
            parent_size: taffy::Size {
                width: Some(200.0),
                height: None,
            },
            available_space: taffy::Size::MAX_CONTENT,
            vertical_margins_are_collapsible: taffy::Line::FALSE,
        };
        let (width, height) = available;
        MeasureCx::new(&input, &style, taffy::Size { width, height })
    }

    fn sized(width: Dimension, height: Dimension) -> taffy::Style {
        taffy::Style {
            size: taffy::Size { width, height },
            ..Default::default()
        }
    }

    const FREE: (SizingMode, taffy::Size<Option<f32>>) =
        (SizingMode::InherentSize, taffy::Size::NONE);

    #[test]
    fn room_that_is_not_the_views_size_is_no_known_size() {
        let free = sized(auto(), auto());
        let cx = told(FREE, free, (Room::Definite(90.0), Room::MaxContent));
        assert_eq!((cx.width(), cx.height()), (None, None));
        assert_eq!(cx.available_width(), AvailableSpace::Definite(90.0));
        assert_eq!(cx.available_height(), AvailableSpace::MaxContent);

        let free = sized(auto(), auto());
        let cx = told(FREE, free, (Room::MinContent, Room::Definite(-4.0)));
        assert_eq!(cx.available_width(), AvailableSpace::MinContent);
        assert_eq!(cx.available_height(), AvailableSpace::Definite(0.0));
    }

    #[test]
    fn a_size_from_the_parent_or_the_style_is_known_along_its_own_axis() {
        let room = (Room::Definite(80.0), Room::Definite(30.0));
        let known = |width, height| (SizingMode::ContentSize, taffy::Size { width, height });
        let free = || sized(auto(), auto());
        let sides = |cx: MeasureCx| (cx.width(), cx.height());

        let cx = told(known(Some(90.0), None), free(), room);
        assert_eq!(sides(cx), (Some(80.0), None));
        let cx = told(known(None, Some(40.0)), free(), room);
        assert_eq!(sides(cx), (None, Some(30.0)));

        let cx = told(FREE, sized(length(90.0), auto()), room);
        assert_eq!(sides(cx), (Some(80.0), None));
        let cx = told(FREE, sized(auto(), length(40.0)), room);
        assert_eq!(sides(cx), (None, Some(30.0)));
        // Half of a parent whose width is settled and whose height is not.
        let cx = told(FREE, sized(percent(0.5), percent(0.5)), room);
        assert_eq!(sides(cx), (Some(80.0), None));

        let square = taffy::Style {
            aspect_ratio: Some(1.0),
            ..sized(length(90.0), auto())
        };
        assert_eq!(sides(told(FREE, square, room)), (Some(80.0), Some(30.0)));
    }

    #[test]
    fn a_size_from_the_style_is_not_known_where_layout_leaves_it_out() {
        let room = (Room::Definite(80.0), Room::Definite(30.0));
        let content = (SizingMode::ContentSize, taffy::Size::NONE);
        let cx = told(content, sized(length(90.0), length(40.0)), room);
        assert_eq!((cx.width(), cx.height()), (None, None));
    }
}
