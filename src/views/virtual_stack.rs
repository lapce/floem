use crate::style::PropExtractorExt;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    marker::PhantomData,
    ops::{Range, RangeInclusive},
    rc::Rc,
};

use floem_reactive::{Effect, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith};
use peniko::kurbo::Rect;
use smallvec::SmallVec;
use taffy::{Dimension, FlexDirection, tree::NodeId};
use understory_virtual_list::{
    ExtentModel, FixedExtentModel, PrefixSumExtentModel, compute_materialized_strip,
};

use crate::{
    event::listener::{EventListenerTrait, UpdatePhaseBoxTreeCommit},
    prop_extractor,
    style::{FlexDirectionProp, Style, recalc::StyleReason},
    view::{FinalizeFn, IntoView, LayoutNodeCx, View, ViewId},
};

use super::{Diff, DiffOpAdd, FxIndexSet, HashRun, apply_diff, diff};

pub type VirtViewFn<T> = Box<dyn Fn(T) -> (Box<dyn View>, Scope)>;

prop_extractor! {
    pub VirtualExtractor {
        pub direction: FlexDirectionProp,
    }
}

enum VirtualItemSize<T> {
    Fixed(Rc<dyn Fn() -> f64>),
    Fn(Rc<dyn Fn(&T) -> f64>),
    /// Measures the first rendered item and uses that size for all items.
    Assume(Option<f64>),
}

impl<T> Clone for VirtualItemSize<T> {
    fn clone(&self) -> Self {
        match self {
            VirtualItemSize::Fixed(rc) => VirtualItemSize::Fixed(rc.clone()),
            VirtualItemSize::Fn(rc) => VirtualItemSize::Fn(rc.clone()),
            VirtualItemSize::Assume(x) => VirtualItemSize::Assume(*x),
        }
    }
}

/// Cached extent model — persisted across effect runs to avoid rebuilding.
enum CachedExtentModel {
    Fixed(FixedExtentModel<f64>),
    PrefixSum(PrefixSumExtentModel<f64>),
}

/// A trait that can be implemented on a type so that the type can be used in a [`VirtualStack`] or [`VirtualList`](super::VirtualList).
pub trait VirtualVector<T> {
    fn total_len(&self) -> usize;

    fn is_empty(&self) -> bool {
        self.total_len() == 0
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = T>;

    fn enumerate(self) -> Enumerate<Self, T>
    where
        Self: Sized,
    {
        Enumerate {
            inner: self,
            phantom: PhantomData,
        }
    }
}

/// Shared layout data for the taffy measure function.
#[derive(Clone)]
struct ContentSize {
    size: f64,
    direction: FlexDirection,
}

/// A virtual stack that is like a [`Stack`](super::Stack) with [`keyed_children`](crate::ParentView::keyed_children) but also lazily loads items for performance. See [`VirtualStack::full`].
///
/// It is a column unless its style says otherwise: `flex_row()` makes it a row, which mounts the
/// items that show across its width.
pub struct VirtualStack<T>
where
    T: 'static,
{
    id: ViewId,
    style: VirtualExtractor,
    pub(crate) direction: RwSignal<FlexDirection>,
    item_size: RwSignal<VirtualItemSize<T>>,
    children: Vec<Option<(ViewId, Scope)>>,
    /// Index of the first visible child in the full dataset.
    first_child_idx: usize,
    selected_idx: HashSet<usize>,
    view_fn: VirtViewFn<T>,
    before_size: f64,
    after_size: f64,
    content_size: Rc<RefCell<ContentSize>>,
    space_nodes: Option<(NodeId, NodeId)>,
    scroll_offset: RwSignal<f64>,
    viewport_size: RwSignal<f64>,
}

impl<T: Clone> VirtualStack<T> {
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<DF, I>(data_fn: DF) -> VirtualStack<T>
    where
        DF: Fn() -> I + 'static,
        I: VirtualVector<T>,
        T: Hash + Eq + IntoView + 'static,
    {
        Self::full(
            data_fn,
            |item| {
                let mut hasher = DefaultHasher::new();
                item.hash(&mut hasher);
                hasher.finish()
            },
            |item| item.into_view(),
        )
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn with_view<DF, I, V>(data_fn: DF, view_fn: impl Fn(T) -> V + 'static) -> VirtualStack<T>
    where
        DF: Fn() -> I + 'static,
        I: VirtualVector<T>,
        T: Hash + Eq + 'static,
        V: IntoView,
    {
        Self::full(
            data_fn,
            |item| {
                let mut hasher = DefaultHasher::new();
                item.hash(&mut hasher);
                hasher.finish()
            },
            move |item| view_fn(item).into_view(),
        )
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn with_key<DF, I, K>(data_fn: DF, key_fn: impl Fn(&T) -> K + 'static) -> VirtualStack<T>
    where
        DF: Fn() -> I + 'static,
        I: VirtualVector<T>,
        T: IntoView + 'static,
        K: Hash + Eq + 'static,
    {
        Self::full(data_fn, key_fn, |item| item.into_view())
    }
}

impl<T> VirtualStack<T> {
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn full<IF, I, KF, K, VF, V>(each_fn: IF, key_fn: KF, view_fn: VF) -> VirtualStack<T>
    where
        IF: Fn() -> I + 'static,
        I: VirtualVector<T>,
        KF: Fn(&T) -> K + 'static,
        K: Eq + Hash + 'static,
        VF: Fn(T) -> V + 'static,
        V: IntoView + 'static,
        T: 'static,
    {
        let id = ViewId::new();
        id.register_listener(UpdatePhaseBoxTreeCommit::listener_key());

        let item_size: RwSignal<VirtualItemSize<T>> = RwSignal::new(VirtualItemSize::Assume(None));
        let direction = RwSignal::new(FlexDirection::Column);
        let scroll_offset = RwSignal::new(0.0_f64);
        let viewport_size = RwSignal::new(0.0_f64);

        let content_size = Rc::new(RefCell::new(ContentSize {
            size: 0.0,
            direction: FlexDirection::Column,
        }));
        let content_size_for_measure = content_size.clone();

        // Set the taffy measure function so the node reports full content size
        // before children are attached (initial frame).
        let taffy_node = id.taffy_node();
        id.taffy()
            .borrow_mut()
            .set_node_context(
                taffy_node,
                Some(LayoutNodeCx::Custom {
                    measure: Box::new(
                        move |known_dimensions, _available_space, _node_id, _style, _cx| {
                            let data = content_size_for_measure.borrow();
                            let main = data.size as f32;
                            match data.direction {
                                FlexDirection::Column | FlexDirection::ColumnReverse => {
                                    taffy::Size {
                                        width: known_dimensions.width.unwrap_or(0.0),
                                        height: known_dimensions.height.unwrap_or(main),
                                    }
                                }
                                FlexDirection::Row | FlexDirection::RowReverse => taffy::Size {
                                    width: known_dimensions.width.unwrap_or(main),
                                    height: known_dimensions.height.unwrap_or(0.0),
                                },
                            }
                        },
                    ),
                    finalize: None::<Box<FinalizeFn>>,
                    baseline: None,
                }),
            )
            .unwrap();

        let cached_model: Rc<RefCell<Option<CachedExtentModel>>> = Rc::new(RefCell::new(None));
        let sized_along = Cell::new(FlexDirection::Column);

        Effect::new(move |prev: Option<(f64, f64, HashRun<FxIndexSet<K>>)>| {
            let items_vector = each_fn();
            let total_len = items_vector.total_len();
            let scroll = scroll_offset.get();
            let viewport = viewport_size.get();
            // Item sizes are along the direction, so a model of the old one does not hold.
            if sized_along.replace(direction.get()) != direction.get_untracked() {
                cached_model.take();
            }

            let mut items = Vec::new();
            let mut before_size = 0.0_f64;
            let mut after_size = 0.0_f64;
            let mut content_sz = 0.0_f64;
            let mut start = 0usize;

            let mut cached = cached_model.borrow_mut();

            item_size.with(|s| match s {
                VirtualItemSize::Fixed(size_fn) => {
                    let extent = size_fn();
                    // Reuse or rebuild Fixed model.
                    let model = match cached.as_mut() {
                        Some(CachedExtentModel::Fixed(m)) => {
                            m.set_len(total_len);
                            m.set_extent(extent);
                            m
                        }
                        _ => {
                            *cached = Some(CachedExtentModel::Fixed(FixedExtentModel::new(
                                total_len, extent,
                            )));
                            match cached.as_mut().unwrap() {
                                CachedExtentModel::Fixed(m) => m,
                                _ => unreachable!(),
                            }
                        }
                    };
                    let strip = compute_materialized_strip(model, scroll, viewport, 0.0, 0.0);
                    start = strip.start;
                    before_size = strip.before_extent;
                    after_size = strip.after_extent;
                    content_sz = strip.content_extent;
                    for item in items_vector.slice(strip.start..strip.end) {
                        items.push(item);
                    }
                }
                VirtualItemSize::Fn(size_fn) => {
                    // Reuse or rebuild PrefixSum model, only rebuilding when len changes.
                    let model = match cached.as_mut() {
                        Some(CachedExtentModel::PrefixSum(m)) if m.len() == total_len => m,
                        _ => {
                            let mut m = PrefixSumExtentModel::<f64>::new();
                            let all: Vec<T> = items_vector.slice(0..total_len).collect();
                            m.rebuild(all, &|item: &T| size_fn(item));
                            *cached = Some(CachedExtentModel::PrefixSum(m));
                            match cached.as_mut().unwrap() {
                                CachedExtentModel::PrefixSum(m) => m,
                                _ => unreachable!(),
                            }
                        }
                    };
                    let strip = compute_materialized_strip(model, scroll, viewport, 0.0, 0.0);
                    start = strip.start;
                    before_size = strip.before_extent;
                    after_size = strip.after_extent;
                    content_sz = strip.content_extent;
                    for item in items_vector.slice(strip.start..strip.end) {
                        items.push(item);
                    }
                }
                VirtualItemSize::Assume(assumed) => {
                    let extent = assumed.unwrap_or(10.0);
                    let model = match cached.as_mut() {
                        Some(CachedExtentModel::Fixed(m)) => {
                            m.set_len(total_len);
                            m.set_extent(extent);
                            m
                        }
                        _ => {
                            *cached = Some(CachedExtentModel::Fixed(FixedExtentModel::new(
                                total_len, extent,
                            )));
                            match cached.as_mut().unwrap() {
                                CachedExtentModel::Fixed(m) => m,
                                _ => unreachable!(),
                            }
                        }
                    };
                    let strip = compute_materialized_strip(model, scroll, viewport, 0.0, 0.0);
                    start = strip.start;
                    before_size = strip.before_extent;
                    after_size = strip.after_extent;
                    content_sz = strip.content_extent;
                    if assumed.is_none() {
                        if total_len > 0
                            && let Some(item) = items_vector.slice(0..1).next()
                        {
                            items.push(item);
                        }
                    } else {
                        for item in items_vector.slice(strip.start..strip.end) {
                            items.push(item);
                        }
                    }
                }
            });

            let hashed_items = items.iter().map(&key_fn).collect::<FxIndexSet<_>>();
            let (prev_before, prev_content, diff) =
                if let Some((prev_before, prev_content, HashRun(prev_hash))) = prev {
                    let mut diff = diff(&prev_hash, &hashed_items);
                    let mut items = items
                        .into_iter()
                        .map(Some)
                        .collect::<SmallVec<[Option<_>; 128]>>();
                    for added in &mut diff.added {
                        added.view = Some(items[added.at].take().unwrap());
                    }
                    (prev_before, prev_content, diff)
                } else {
                    let mut diff = Diff::default();
                    for (i, item) in items.into_iter().enumerate() {
                        diff.added.push(DiffOpAdd {
                            at: i,
                            view: Some(item),
                        });
                    }
                    (0.0, 0.0, diff)
                };

            if !diff.is_empty() || prev_before != before_size || prev_content != content_sz {
                id.update_state(VirtualStackState {
                    diff,
                    first_idx: start,
                    before_size,
                    after_size,
                    content_size: content_sz,
                });
            }
            (before_size, content_sz, HashRun(hashed_items))
        });

        let view_fn = Box::new(Scope::current().enter_child(move |e| view_fn(e).into_any()));

        VirtualStack {
            id,
            style: Default::default(),
            direction,
            item_size,
            children: Vec::new(),
            selected_idx: HashSet::with_capacity(1),
            first_child_idx: 0,
            view_fn,
            before_size: 0.0,
            after_size: 0.0,
            content_size,
            space_nodes: None,
            scroll_offset,
            viewport_size,
        }
    }
}

impl<T> VirtualStack<T> {
    pub fn item_size_fixed(self, size: impl Fn() -> f64 + 'static) -> Self {
        self.item_size.set(VirtualItemSize::Fixed(Rc::new(size)));
        self
    }

    pub fn item_size_fn(self, size: impl Fn(&T) -> f64 + 'static) -> Self {
        self.item_size.set(VirtualItemSize::Fn(Rc::new(size)));
        self
    }

    pub fn first_layout(self) -> Self {
        self.item_size.set(VirtualItemSize::Assume(None));
        self
    }

    fn ensure_space_nodes(&mut self) -> (NodeId, NodeId) {
        if self.space_nodes.is_none() {
            let before = self
                .id
                .taffy()
                .borrow_mut()
                .new_leaf(taffy::Style::DEFAULT)
                .unwrap();
            let after = self
                .id
                .taffy()
                .borrow_mut()
                .new_leaf(taffy::Style::DEFAULT)
                .unwrap();
            self.space_nodes = Some((before, after));
        }
        let (before_node, after_node) = self.space_nodes.unwrap();
        let direction = self.content_size.borrow().direction;
        let _ = self.id.taffy().borrow_mut().set_style(
            before_node,
            taffy::style::Style {
                size: match direction {
                    FlexDirection::Column | FlexDirection::ColumnReverse => taffy::prelude::Size {
                        width: Dimension::auto(),
                        height: Dimension::length(self.before_size as f32),
                    },
                    FlexDirection::Row | FlexDirection::RowReverse => taffy::prelude::Size {
                        width: Dimension::length(self.before_size as f32),
                        height: Dimension::auto(),
                    },
                },
                ..Default::default()
            },
        );
        let _ = self.id.taffy().borrow_mut().set_style(
            after_node,
            taffy::style::Style {
                size: match direction {
                    FlexDirection::Column | FlexDirection::ColumnReverse => taffy::prelude::Size {
                        width: Dimension::auto(),
                        height: Dimension::length(self.after_size as f32),
                    },
                    FlexDirection::Row | FlexDirection::RowReverse => taffy::prelude::Size {
                        width: Dimension::length(self.after_size as f32),
                        height: Dimension::auto(),
                    },
                },
                ..Default::default()
            },
        );
        (before_node, after_node)
    }
}

pub(crate) struct VirtualStackState<T> {
    diff: Diff<T>,
    first_idx: usize,
    before_size: f64,
    after_size: f64,
    content_size: f64,
}

/// A View that lazily loads items as they appear in a scroll view.
///
/// ## Example
/// ```
/// use floem::prelude::*;
///
/// let _list = Scroll::new(VirtualStack::new(move || 1..=1000000).style(|s| {
///     s.flex_col().class(LabelClass, |s| {
///         s.padding_vert(2.5).width_full().justify_center()
///     })
/// }))
/// .style(|s| s.size(200., 500.).border(1.0));
/// ```
#[deprecated(since = "0.3.0", note = "use `VirtualStack::full(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn virtual_stack<T, IF, I, KF, K, VF, V>(
    each_fn: IF,
    key_fn: KF,
    view_fn: VF,
) -> VirtualStack<T>
where
    T: 'static,
    IF: Fn() -> I + 'static,
    I: VirtualVector<T>,
    KF: Fn(&T) -> K + 'static,
    K: Eq + Hash + 'static,
    VF: Fn(T) -> V + 'static,
    V: IntoView + 'static,
{
    VirtualStack::full(each_fn, key_fn, view_fn)
}

/// How far apart the layout's rounding alone can put two places along a list of `length`: taffy
/// lays out in `f32`.
fn rounding(length: f64) -> f64 {
    (length * f64::from(f32::EPSILON)).max(0.01)
}

impl<T> View for VirtualStack<T> {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "VirtualStack".into()
    }

    fn view_style(&self) -> Option<Style> {
        Some(Style::new().flex_col())
    }

    fn update(&mut self, cx: &mut crate::context::UpdateCx, state: Box<dyn std::any::Any>) {
        match state.downcast::<VirtualStackState<T>>() {
            Ok(state) => {
                if self.before_size == state.before_size
                    && self.content_size.borrow().size == state.content_size
                    && state.diff.is_empty()
                {
                    return;
                }
                self.before_size = state.before_size;
                self.after_size = state.after_size;
                self.content_size.borrow_mut().size = state.content_size;
                self.first_child_idx = state.first_idx;
                apply_diff(
                    self.id(),
                    cx.window_state,
                    state.diff,
                    &mut self.children,
                    &self.view_fn,
                );
                let (before, after) = self.ensure_space_nodes();
                let taffy = self.id.taffy();
                let mut taffy = taffy.borrow_mut();
                let this_node = self.id.taffy_node();
                taffy.insert_child_at_index(this_node, 0, before).unwrap();
                taffy.add_child(this_node, after).unwrap();
                self.id.request_style(StyleReason::style_pass());
                self.id.request_layout();
            }
            Err(state) => {
                // check if we got a selection change
                if let Ok(idx) = state.downcast::<usize>() {
                    self.id.request_style(StyleReason::style_pass());
                    self.scroll_to_idx(*idx);
                    self.selected_idx.clear();
                    self.selected_idx.insert(*idx);
                }
            }
        }
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        if self.style.read(cx) {
            cx.window_state.request_paint(self.id);
        }
        // Compared with the direction in use: `read` reports no change for a style that starts
        // at the prop's default, a row.
        let dir = self.style.direction();
        if dir != self.direction.get_untracked() {
            self.content_size.borrow_mut().direction = dir;
            self.direction.set(dir);
            let measured = self
                .item_size
                .with_untracked(|size| matches!(size, VirtualItemSize::Assume(Some(_))));
            if measured {
                self.item_size.set(VirtualItemSize::Assume(None));
            }
            if self.space_nodes.is_some() {
                self.ensure_space_nodes();
            }
        }
        for (child_id_index, child) in self.id.children().into_iter().enumerate() {
            if self
                .selected_idx
                .contains(&(child_id_index + self.first_child_idx))
            {
                child.parent_set_selected();
            } else {
                child.parent_clear_selected();
            }
        }
    }

    fn event(&mut self, cx: &mut crate::context::EventCx) -> crate::event::EventPropagation {
        if UpdatePhaseBoxTreeCommit::extract(&cx.event).is_some() {
            // Read scroll offset and viewport size from parent scroll view.
            let dir = self.direction.get_untracked();

            let visual_rect = self.id.get_visual_rect(); // clipped, world space
            let layout_rect = self.id.get_visual_rect_no_clip(); // unclipped, world space

            let (new_scroll, new_viewport) = match dir {
                FlexDirection::Row | FlexDirection::RowReverse => (
                    (visual_rect.x0 - layout_rect.x0).max(0.0),
                    visual_rect.width(),
                ),
                FlexDirection::Column | FlexDirection::ColumnReverse => (
                    (visual_rect.y0 - layout_rect.y0).max(0.0),
                    visual_rect.height(),
                ),
            };

            // Against what the mounted rows were last picked for, so that small steps add up.
            let scroll = self.scroll_offset.get_untracked();
            let viewport = self.viewport_size.get_untracked();
            let rounding = rounding(self.content_size.borrow().size);
            let start_moved = (new_scroll - scroll).abs() > rounding;
            let end_moved = (new_scroll + new_viewport - scroll - viewport).abs() > rounding;
            if start_moved || end_moved {
                if new_scroll != scroll {
                    self.scroll_offset.set(new_scroll);
                }
                if new_viewport != viewport {
                    self.viewport_size.set(new_viewport);
                }
            }

            // For Assume(None): measure the first rendered child.
            let is_unassumed = self
                .item_size
                .with_untracked(|s| matches!(s, VirtualItemSize::Assume(None)));
            if is_unassumed && let Some(Some((first_child, _))) = self.children.first() {
                let dir = self.direction.get_untracked();
                let rect = first_child.get_layout_rect_local();
                let size = match dir {
                    FlexDirection::Row | FlexDirection::RowReverse => rect.width(),
                    FlexDirection::Column | FlexDirection::ColumnReverse => rect.height(),
                };
                if size > 0.0 {
                    self.item_size.set(VirtualItemSize::Assume(Some(size)));
                }
            }
        }
        crate::event::EventPropagation::Continue
    }
}

impl<T> VirtualStack<T> {
    pub fn scroll_to_idx(&self, index: usize) {
        let (offset, size) = self.calculate_offset(index);
        let rect = match self.direction.get_untracked() {
            FlexDirection::Column | FlexDirection::ColumnReverse => {
                Rect::from_origin_size((0.0, offset), (0.0, size))
            }
            FlexDirection::Row | FlexDirection::RowReverse => {
                Rect::from_origin_size((offset, 0.0), (size, 0.0))
            }
        };
        self.id.scroll_to(Some(rect));
    }

    fn calculate_offset(&self, index: usize) -> (f64, f64) {
        self.item_size.with(|size| match size {
            VirtualItemSize::Fixed(size_fn) => {
                let s = size_fn();
                (s * index as f64, s)
            }
            VirtualItemSize::Fn(_) => (0.0, 0.0),
            VirtualItemSize::Assume(Some(s)) => (s * index as f64, *s),
            VirtualItemSize::Assume(None) => (0.0, 0.0),
        })
    }
}

// --- VirtualVector impls ---

impl<T: Clone> VirtualVector<T> for imbl::Vector<T> {
    fn total_len(&self) -> usize {
        self.len()
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = T> {
        imbl::Vector::slice(&mut self.clone(), range).into_iter()
    }
}

impl<T> VirtualVector<T> for Range<T>
where
    T: Copy + std::ops::Sub<Output = T> + std::ops::Add<Output = T> + PartialOrd + From<usize>,
    usize: From<T>,
    Range<T>: Iterator<Item = T>,
{
    fn total_len(&self) -> usize {
        (self.end - self.start).into()
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = T> {
        let start = self.start + T::from(range.start);
        let end = self.start + T::from(range.end);
        start..end
    }
}

impl<T> VirtualVector<T> for RangeInclusive<T>
where
    T: Copy + std::ops::Sub<Output = T> + std::ops::Add<Output = T> + PartialOrd + From<usize>,
    usize: From<T>,
    Range<T>: Iterator<Item = T>,
{
    fn total_len(&self) -> usize {
        let diff = *self.end() - *self.start();
        Into::<usize>::into(diff) + 1
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = T> {
        let start = *self.start() + T::from(range.start);
        let end = *self.start() + T::from(range.end);
        start..end
    }
}

impl<T> VirtualVector<T> for RwSignal<Vec<T>>
where
    T: Clone + 'static,
{
    fn total_len(&self) -> usize {
        self.with(|v| v.len())
    }

    #[allow(clippy::unnecessary_to_owned)]
    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = T> {
        self.with(|v| v[range].to_vec().into_iter())
    }
}

impl<T> VirtualVector<T> for ReadSignal<Vec<T>>
where
    T: Clone + 'static,
{
    fn total_len(&self) -> usize {
        self.with(|v| v.len())
    }

    #[allow(clippy::unnecessary_to_owned)]
    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = T> {
        self.with(|v| v[range].to_vec().into_iter())
    }
}

pub struct Enumerate<V: VirtualVector<T>, T> {
    inner: V,
    phantom: PhantomData<T>,
}

impl<V: VirtualVector<T>, T> VirtualVector<(usize, T)> for Enumerate<V, T> {
    fn total_len(&self) -> usize {
        self.inner.total_len()
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = (usize, T)> {
        let start = range.start;
        self.inner
            .slice(range)
            .enumerate()
            .map(move |(i, e)| (i + start, e))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use peniko::kurbo::{Point, Size};
    use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

    use super::*;
    use crate::{
        AnyView, ParentView,
        event::listener,
        headless::{HeadlessHarness, TestRoot},
        views::{Decorators, Empty, Label, Scroll, Stack, VirtualList},
    };

    const WINDOW: f64 = 600.0;

    /// The direction a list's style sets.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Set {
        Nothing,
        Column,
        Row,
    }

    impl Set {
        fn style(self, s: Style) -> Style {
            match self {
                Set::Nothing => s,
                Set::Column => s.flex_col(),
                Set::Row => s.flex_row(),
            }
        }
    }

    /// How a list learns the size of its rows.
    #[derive(Clone, Copy, Debug)]
    enum Sizing {
        Measured,
        Fixed,
        PerItem,
    }

    const SIZINGS: [Sizing; 3] = [Sizing::Measured, Sizing::Fixed, Sizing::PerItem];

    /// A list and the row each of its views shows.
    #[derive(Clone)]
    struct List {
        id: ViewId,
        rows: Rc<RefCell<BTreeMap<ViewId, usize>>>,
    }

    impl List {
        /// The mounted rows and where they are.
        fn mounted(&self) -> BTreeMap<usize, Point> {
            let rows = self.rows.borrow();
            let place = |view: ViewId| (rows[&view], view.get_visual_rect_no_clip().origin());
            self.id.children().into_iter().map(place).collect()
        }

        fn size(&self) -> Size {
            self.id.get_visual_rect_no_clip().size()
        }
    }

    /// `set` is read in the list's style, so a list can change its direction. `shrink`
    /// is its rows' flex shrink.
    fn list(
        rows: usize,
        row: Size,
        sizing: Sizing,
        shrink: f32,
        set: impl Fn() -> Set + 'static,
    ) -> (VirtualStack<usize>, List) {
        let views: Rc<RefCell<BTreeMap<ViewId, usize>>> = Default::default();
        let made = views.clone();
        let stack = VirtualStack::with_view(
            move || 0..rows,
            move |index| {
                let view =
                    Empty::new().style(move |s| s.size(row.width, row.height).flex_shrink(shrink));
                made.borrow_mut().insert(view.id(), index);
                view
            },
        );
        let direction = stack.direction;
        let along = move || match direction.get() {
            FlexDirection::Row | FlexDirection::RowReverse => row.width,
            FlexDirection::Column | FlexDirection::ColumnReverse => row.height,
        };
        let stack = match sizing {
            Sizing::Measured => stack,
            Sizing::Fixed => stack.item_size_fixed(along),
            Sizing::PerItem => stack.item_size_fn(move |_| along()),
        };
        let stack = stack.style(move |s| set().style(s));
        let list = List {
            id: stack.id(),
            rows: views,
        };
        (stack, list)
    }

    /// Opens `view` in a window that panics when it lays out more than `limit` times, so a view
    /// that never settles fails and does not hang.
    fn open(
        case: &str,
        limit: usize,
        view: impl FnOnce() -> AnyView,
    ) -> (HeadlessHarness, Rc<Cell<usize>>) {
        let (case, layouts) = (case.to_string(), Rc::new(Cell::new(0)));
        let count = layouts.clone();
        let root = TestRoot::new();
        let view = Stack::new()
            .children(view())
            .style(|s| s.size(WINDOW, WINDOW))
            .on_event_cont(listener::UpdatePhaseLayout, move |_, _| {
                count.set(count.get() + 1);
                assert!(
                    count.get() <= limit,
                    "{case}: laid out more than {limit} times"
                );
            });
        let mut harness = HeadlessHarness::new_with_size(root, view, WINDOW, WINDOW);
        harness.settle().unwrap();
        (harness, layouts)
    }

    #[test]
    fn a_squeezed_list_without_a_direction_settles_with_its_rows_in_a_column() {
        let list = Rc::new(Cell::new(None));
        let made = list.clone();
        let _harness = open("a squeezed list", 100, move || {
            let view = VirtualList::new(|| 0..3usize).style(|s| s.size(50.0, 50.0));
            made.set(Some(view.id()));
            Stack::vertical()
                .children((
                    Empty::new().style(|s| s.size(50.0, 551.0).flex_shrink(0.0_f32)),
                    view,
                ))
                .style(|s| s.height(WINDOW))
                .into_any()
        });
        let rows = list.get().unwrap().children();
        let rects: Vec<_> = rows
            .iter()
            .map(|row| row.get_visual_rect_no_clip())
            .collect();
        assert!(rects.len() > 1, "{rects:?}");
        for pair in rects.windows(2) {
            assert_eq!(pair[0].x0, pair[1].x0, "{rects:?}");
            assert!(pair[0].y1 <= pair[1].y0, "{rects:?}");
        }
    }

    #[test]
    fn a_list_with_no_room_settles() {
        for rows in [1, 10, 1_000_000] {
            for taken in [555.0, 580.0, 599.0, 599.99999, 600.0, 600.00001] {
                let case = format!("{rows} rows, {taken} taken");
                open(&case, 100, move || {
                    let row = |index| {
                        Stack::new()
                            .children(Label::new(index))
                            .style(|s| s.size(20.0, 20.0))
                    };
                    Stack::vertical()
                        .children((
                            Empty::new().style(move |s| s.size(50.0, taken).flex_shrink(0.0_f32)),
                            VirtualList::with_view(move || 0..rows, row)
                                .style(|s| s.flex_col().min_size(0.0, 0.0)),
                        ))
                        .style(|s| s.height(WINDOW))
                        .into_any()
                });
            }
        }
    }

    /// What decides the room a list has.
    #[derive(Clone, Copy, Debug)]
    enum Room {
        Scrolled,
        Sized,
        Squeezed,
    }

    #[test]
    fn a_list_settles_whatever_its_direction_room_and_rows() {
        let hair = 1e-5;
        let edges = |size: f64| {
            (0..4).flat_map(move |rows| [-hair, 0.0, hair].map(|by| f64::from(rows) * size + by))
        };
        let mut most = 0;
        for set in [Set::Nothing, Set::Column, Set::Row] {
            for (sizing, room) in SIZINGS
                .into_iter()
                .flat_map(|s| [Room::Scrolled, Room::Sized, Room::Squeezed].map(|r| (s, r)))
            {
                for (rows, row) in [0, 1, 10]
                    .into_iter()
                    .flat_map(|n| [Size::new(17.0, 16.8), Size::new(20.0, 20.0)].map(|r| (n, r)))
                {
                    let along = if set == Set::Row {
                        row.width
                    } else {
                        row.height
                    };
                    for left in edges(along).chain([7.0, 49.0, 111.0]) {
                        let case = format!(
                            "{set:?}, {sizing:?}, {room:?}, {rows} rows of {row}, {left} left"
                        );
                        let (_harness, layouts) = open(&case, 30, move || {
                            let shrink = f32::from(matches!(room, Room::Squeezed));
                            let (view, _) = list(rows, row, sizing, shrink, move || set);
                            let view = match room {
                                Room::Scrolled => Scroll::new(view).into_any(),
                                Room::Sized => view.style(|s| s.size(50.0, 50.0)).into_any(),
                                Room::Squeezed => view.style(|s| s.min_size(0.0, 0.0)).into_any(),
                            };
                            let taken = WINDOW - left;
                            let beside = Empty::new()
                                .style(move |s| s.size(taken, taken).flex_shrink(0.0_f32));
                            Stack::new()
                                .children((beside, view))
                                .style(move |s| set_other(set).style(s).size_full())
                                .into_any()
                        });
                        most = most.max(layouts.get());
                    }
                }
            }
        }
        assert!(most <= 10, "{most} layouts");
    }

    /// The direction of the stack that squeezes a list along the list's own direction.
    fn set_other(set: Set) -> Set {
        match set {
            Set::Nothing | Set::Column => Set::Column,
            Set::Row => Set::Row,
        }
    }

    const VIEWPORT: Size = Size::new(100.0, 90.0);

    /// The rows of a plain stack that show in a scroll view scrolled by `by`, and where they are.
    fn plain(rows: usize, row: Size, set: Set, by: f64) -> BTreeMap<usize, Point> {
        let ids = Rc::new(RefCell::new(Vec::new()));
        let made = ids.clone();
        let (mut harness, _) = open("a list", 100, move || {
            let children: Vec<_> = (0..rows)
                .map(|_| {
                    let view = Empty::new()
                        .style(move |s| s.size(row.width, row.height).flex_shrink(0.0_f32));
                    made.borrow_mut().push(view.id());
                    view
                })
                .collect();
            in_a_scroll(
                Stack::new()
                    .children(children)
                    .style(move |s| set_other(set).style(s)),
            )
        });
        scroll(&mut harness, set, by);
        ids.take()
            .into_iter()
            .enumerate()
            .map(|(index, id)| (index, id.get_visual_rect_no_clip()))
            .filter(|(_, rect)| {
                let shown = rect.intersect(VIEWPORT.to_rect());
                shown.width() > 0.0 && shown.height() > 0.0
            })
            .map(|(index, rect)| (index, rect.origin()))
            .collect()
    }

    fn in_a_scroll(view: impl IntoView + 'static) -> AnyView {
        Scroll::new(view)
            .style(|s| s.size(VIEWPORT.width, VIEWPORT.height))
            .into_any()
    }

    fn scroll(harness: &mut HeadlessHarness, set: Set, by: f64) {
        let (x, y) = match set {
            Set::Row => (by, 0.0),
            Set::Nothing | Set::Column => (0.0, by),
        };
        harness.scroll(5.0, 5.0, x, y);
        harness.settle().unwrap();
    }

    #[test]
    fn a_scrolled_list_mounts_the_rows_that_show_where_a_plain_stack_has_them() {
        let row = Size::new(31.0, 17.0);
        for set in [Set::Nothing, Set::Column, Set::Row] {
            for sizing in SIZINGS {
                let made = Rc::new(RefCell::new(None));
                let kept = made.clone();
                let (mut harness, _) = open("a list", 100, move || {
                    let (view, list) = list(40, row, sizing, 0.0, move || set);
                    *kept.borrow_mut() = Some(list);
                    in_a_scroll(view)
                });
                let list = made.take().unwrap();
                assert_eq!(
                    list.mounted(),
                    plain(40, row, set, 0.0),
                    "{set:?} {sizing:?} at the start"
                );
                scroll(&mut harness, set, -200.0);
                let after = plain(40, row, set, -200.0);
                assert!(!after.contains_key(&0), "scrolled: {after:?}");
                assert_eq!(list.mounted(), after, "{set:?} {sizing:?} scrolled");
            }
        }
    }

    #[test]
    fn a_million_rows_settle_and_show_wherever_they_are_scrolled() {
        let (rows, row) = (1_000_000, Size::new(31.0, 20.0));
        let length = rows as f64 * row.height;
        for sizing in SIZINGS {
            let made = Rc::new(RefCell::new(None));
            let kept = made.clone();
            let (mut harness, _) = open("a million rows", 100, move || {
                let (view, list) = list(rows, row, sizing, 0.0, || Set::Column);
                *kept.borrow_mut() = Some(list);
                in_a_scroll(view)
            });
            let list = made.take().unwrap();
            let steps = [("end", -length), ("middle", length / 2.0)]
                .into_iter()
                .chain([("a small step", -3.0); 20]);
            for (step, by) in steps {
                scroll(&mut harness, Set::Column, by);
                let top = -list.id.get_visual_rect_no_clip().y0;
                // f32 has steps of 2 px at this length.
                let within = 2.5;
                let first = ((top + within) / row.height) as usize;
                let last = ((top + VIEWPORT.height - within) / row.height) as usize;
                let mounted = list.mounted();
                for index in first..=last.min(rows - 1) {
                    assert!(
                        mounted.contains_key(&index),
                        "{sizing:?}, {step}, {top} from the top: {index} in {:?}",
                        mounted.keys()
                    );
                }
                if step == "end" {
                    assert!(
                        mounted.contains_key(&(rows - 1)),
                        "{sizing:?}: the last row"
                    );
                }
            }
        }
    }

    #[test]
    fn scroll_steps_too_small_to_act_on_add_up_to_the_next_row() {
        let row = Size::new(31.0, 18.0);
        let made = Rc::new(RefCell::new(None));
        let kept = made.clone();
        let (mut harness, _) = open("small steps", 10_000, move || {
            let (view, list) = list(40, row, Sizing::Fixed, 0.0, || Set::Column);
            *kept.borrow_mut() = Some(list);
            in_a_scroll(view)
        });
        let list = made.take().unwrap();
        let step = 0.004;
        assert!(step < rounding(40.0 * row.height));
        assert!(!list.mounted().contains_key(&5), "row 5 starts at the edge");
        for _ in 0..10 {
            scroll(&mut harness, Set::Column, -step);
        }
        assert!(
            list.mounted().contains_key(&5),
            "row 5 shows after ten steps"
        );
    }

    #[test]
    fn a_list_scrolled_past_its_end_and_back_mounts_the_rows_that_show() {
        let made = Rc::new(RefCell::new(None));
        let kept = made.clone();
        let (mut harness, _) = open("a list and a view after it", 100, move || {
            let row = Size::new(31.0, 20.0);
            let (view, list) = list(4, row, Sizing::Fixed, 0.0, || Set::Column);
            *kept.borrow_mut() = Some(list);
            let after = Empty::new().style(|s| s.size(31.0, 300.0).flex_shrink(0.0_f32));
            in_a_scroll(Stack::vertical().children((view, after)))
        });
        let list = made.take().unwrap();
        let mut shown = |by| {
            scroll(&mut harness, Set::Column, by);
            list.mounted().into_keys().collect::<Vec<_>>()
        };
        assert_eq!(shown(0.0), [0, 1, 2, 3]);
        assert_eq!(shown(-50.0), [2, 3]);
        assert_eq!(shown(30.0), [1, 2, 3]);
    }

    #[test]
    fn the_arrow_keys_along_a_list_move_its_selection_into_view() {
        let down = (NamedKey::ArrowDown, Code::ArrowDown);
        let right = (NamedKey::ArrowRight, Code::ArrowRight);
        for (set, along, across) in [
            (Set::Nothing, down, right),
            (Set::Column, down, right),
            (Set::Row, right, down),
        ] {
            let made = Rc::new(RefCell::new(None));
            let kept = made.clone();
            let (mut harness, _) = open("a list", 1000, move || {
                let list = VirtualList::with_view(
                    || 0..40usize,
                    |_| Empty::new().style(|s| s.size(31.0, 17.0).flex_shrink(0.0_f32)),
                );
                let selection = list.selection();
                let list = list.style(move |s| set.style(s).keyboard_navigable());
                *kept.borrow_mut() = Some((list.id(), selection));
                in_a_scroll(list)
            });
            let (id, selection) = made.take().unwrap();
            id.request_focus();
            harness.settle().unwrap();
            let mut press = |(key, code)| {
                harness.key_press(Key::Named(key), code, Modifiers::empty());
                harness.settle().unwrap();
            };
            press(across);
            assert_eq!(selection.get_untracked(), None, "{set:?}, across");
            for _ in 0..20 {
                press(along);
            }
            assert_eq!(selection.get_untracked(), Some(19), "{set:?}, along");
            let origin = id.get_visual_rect_no_clip().origin();
            let (x, y) = match set {
                Set::Row => (19.0 * 31.0, 5.0),
                Set::Nothing | Set::Column => (5.0, 19.0 * 17.0),
            };
            let selected = Point::new(origin.x + x + 1.0, origin.y + y + 1.0);
            assert!(
                VIEWPORT.to_rect().contains(selected),
                "{set:?}, row 19 shows: {selected}"
            );
        }
    }

    #[test]
    fn a_list_that_changes_direction_is_as_one_that_opened_with_it() {
        // With square rows the change leaves the mounted rows and the spacers' sizes the same.
        for row in [Size::new(31.0, 17.0), Size::new(20.0, 20.0)] {
            for sizing in SIZINGS {
                for (from, to) in [
                    (Set::Nothing, Set::Row),
                    (Set::Column, Set::Row),
                    (Set::Row, Set::Column),
                    (Set::Row, Set::Nothing),
                ] {
                    let shown = |first: Set, then: Set| {
                        let set = RwSignal::new(first);
                        let made = Rc::new(RefCell::new(None));
                        let kept = made.clone();
                        let (mut harness, _) = open("a list", 100, move || {
                            let (view, list) = list(40, row, sizing, 0.0, move || set.get());
                            *kept.borrow_mut() = Some(list);
                            Scroll::new(view).style(|s| s.size(90.0, 90.0)).into_any()
                        });
                        set.set(then);
                        harness.settle().unwrap();
                        let list = made.take().unwrap();
                        (list.size(), list.mounted())
                    };
                    assert_eq!(
                        shown(from, to),
                        shown(to, to),
                        "{from:?} to {to:?}, {sizing:?}, rows of {row}"
                    );
                }
            }
        }
    }
}
