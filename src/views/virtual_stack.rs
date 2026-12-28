use crate::style::PropExtractorExt;
use std::{
    cell::{Cell, RefCell},
    hash::{DefaultHasher, Hash, Hasher},
    marker::PhantomData,
    ops::{Range, RangeInclusive},
    rc::Rc,
};

use floem_reactive::{
    Effect, ReadSignal, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
};
use peniko::kurbo::Rect;
use smallvec::SmallVec;
use taffy::{Dimension, FlexDirection, tree::NodeId};
use understory_virtual_list::{
    ExtentModel, FixedExtentModel, IndexStrip, PrefixSumExtentModel, compute_materialized_strip,
};

use crate::{
    event::listener::{EventListenerTrait, UpdatePhaseBoxTreeCommit},
    prop_extractor,
    style::{FlexDirectionProp, FontSizeCx, Length, Style, recalc::StyleReason},
    view::{FinalizeFn, IntoView, LayoutNodeCx, View, ViewId},
};

use super::{Diff, DiffOpAdd, FxIndexSet, HashRun, apply_diff, diff};

type VirtViewFn<T> = Box<dyn Fn(T) -> (Box<dyn View>, Scope)>;

prop_extractor! {
    VirtualExtractor {
        pub direction: FlexDirectionProp,
    }
}

enum VirtualItemSize<T> {
    Fixed(Rc<dyn Fn() -> f64>),
    Fn(Rc<dyn Fn(&T) -> f64>),
    /// The size of a mounted item, taken for every item.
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

/// Where each item is along the stack, from the start of the first. An item's extent in the
/// model is its size and the gap after it, so offsets count the gaps; the last item's gap is
/// taken off the content length, and an item ends where its size ends.
struct Places {
    gap: f64,
    kind: PlacesKind,
}

enum PlacesKind {
    Fixed(FixedExtentModel<f64>),
    PerItem(PrefixSumExtentModel<f64>),
}

impl Places {
    fn new() -> Self {
        Places {
            gap: 0.0,
            kind: PlacesKind::Fixed(FixedExtentModel::new(0, 0.0)),
        }
    }

    fn gap(&self) -> f64 {
        self.gap
    }

    fn len(&self) -> usize {
        match &self.kind {
            PlacesKind::Fixed(model) => model.len(),
            PlacesKind::PerItem(model) => model.len(),
        }
    }

    /// Makes every one of `len` items `size` long, with `gap` between them.
    fn fix(&mut self, len: usize, size: f64, gap: f64) {
        self.gap = gap;
        match &mut self.kind {
            PlacesKind::Fixed(model) => {
                model.set_len(len);
                model.set_extent(size + gap);
            }
            PlacesKind::PerItem(_) => {
                self.kind = PlacesKind::Fixed(FixedExtentModel::new(len, size + gap))
            }
        }
    }

    /// Makes the items as long as `sizes` says, with `gap` between them.
    fn per_item(&mut self, sizes: PrefixSumExtentModel<f64>, gap: f64) {
        self.gap = gap;
        self.kind = PlacesKind::PerItem(sizes);
    }

    /// Where item `index` starts, and how long it is.
    fn place(&mut self, index: usize) -> (f64, f64) {
        let (start, extent) = match &mut self.kind {
            PlacesKind::Fixed(model) => (model.offset_of(index), model.extent_of(index)),
            PlacesKind::PerItem(model) => (model.offset_of(index), model.extent_of(index)),
        };
        (start, extent - self.gap)
    }

    /// The items that show in `viewport`, which starts at `scroll`. When none does it is the one
    /// nearest: a stack without items has no size across, and taffy counts nothing without an
    /// area in what a scroll view scrolls over.
    fn showing(&mut self, scroll: f64, viewport: f64) -> IndexStrip<f64> {
        let mut strip = match &mut self.kind {
            PlacesKind::Fixed(model) => {
                compute_materialized_strip(model, scroll, viewport, 0.0, 0.0)
            }
            PlacesKind::PerItem(model) => {
                compute_materialized_strip(model, scroll, viewport, 0.0, 0.0)
            }
        };
        if self.len() > 0 {
            strip.content_extent -= self.gap;
        }
        // An extent runs to the next item, over the gap after it: an item that only its gap
        // reaches into the viewport does not show.
        while self.gap > 0.0 && strip.start < strip.end {
            let (start, size) = self.place(strip.start);
            if start + size > scroll {
                break;
            }
            strip.start += 1;
        }
        while self.gap > 0.0 && strip.end > strip.start {
            let (start, _) = self.place(strip.end - 1);
            if start < scroll + viewport {
                break;
            }
            strip.end -= 1;
        }
        if strip.start == strip.end
            && let Some(nearest) = self.len().checked_sub(1).map(|last| last.min(strip.start))
            && let Some((start, end)) = self.of(nearest)
        {
            (strip.start, strip.end) = (nearest, nearest + 1);
            strip.before_extent = start;
            strip.after_extent = strip.content_extent - end;
        } else {
            strip.before_extent = if strip.start < self.len() {
                self.place(strip.start).0
            } else {
                strip.content_extent
            };
            strip.after_extent = if strip.end > 0 {
                let (start, size) = self.place(strip.end - 1);
                strip.content_extent - (start + size)
            } else {
                strip.content_extent
            };
        }
        strip
    }

    /// Where item `index` starts and ends.
    fn of(&mut self, index: usize) -> Option<(f64, f64)> {
        if index >= self.len() {
            return None;
        }
        let (start, size) = self.place(index);
        Some((start, start + size))
    }
}

/// The items of a [`VirtualStack`].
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
///
/// It takes every item to be as long as the first one it lays out, and when all the mounted ones
/// change, as for a larger font, as long as the first of those is then. Items of other sizes need
/// [`item_size_fn`](Self::item_size_fn). Give sizes that change over time, as with a transition,
/// by [`item_size_fixed`](Self::item_size_fixed) or `item_size_fn` too. A `gap` between the items
/// counts as it does in a plain [`Stack`](super::Stack).
///
/// # A list to select from
///
/// The selection is a signal of the app. The rows show it, the keys and a click move it, and
/// [`scroll_to_item`](Self::scroll_to_item) keeps its row in view.
///
/// ```
#[doc = include_str!("select_list_example.rs")]
/// ```
pub struct VirtualStack<T>
where
    T: 'static,
{
    id: ViewId,
    style: VirtualExtractor,
    direction: RwSignal<FlexDirection>,
    places: Rc<RefCell<Places>>,
    item_size: RwSignal<VirtualItemSize<T>>,
    children: Vec<Option<(ViewId, Scope)>>,
    /// The mounted items with their sizes along the stack at the last layout, when those are
    /// what sizes the stack.
    laid_out: Vec<(NodeId, f64)>,
    /// Whether the size in use was last taken because all the mounted items had changed.
    all_changed: bool,
    view_fn: VirtViewFn<T>,
    before_size: f64,
    after_size: f64,
    content_size: Rc<RefCell<ContentSize>>,
    space_nodes: Option<(NodeId, NodeId)>,
    scroll_offset: RwSignal<f64>,
    viewport_size: RwSignal<f64>,
    /// The gap between the items along the stack, as the style gives it, with em and lh
    /// already resolved. A percentage stays one: what it is of depends on the items.
    gap: RwSignal<Length>,
    /// That gap in points, as the last update worked it out.
    gap_size: f64,
    /// The stack's own length along itself, when the layout gives it one, less its padding
    /// and border: what a percentage gap is of then.
    definite: RwSignal<Option<f64>>,
    /// That length as the measure function last saw it, before padding and border.
    known_main: Rc<Cell<Option<f64>>>,
    /// Padding and border along the stack.
    inset_main: f64,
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
        let gap = RwSignal::new(Length::Pt(0.0));
        let definite = RwSignal::new(None);
        let known_main = Rc::new(Cell::new(None));
        let known_for_measure = known_main.clone();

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
                            known_for_measure.set(match data.direction {
                                FlexDirection::Column | FlexDirection::ColumnReverse => {
                                    known_dimensions.height.map(f64::from)
                                }
                                FlexDirection::Row | FlexDirection::RowReverse => {
                                    known_dimensions.width.map(f64::from)
                                }
                            });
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

        let places = Rc::new(RefCell::new(Places::new()));
        let each_fn = Rc::new(each_fn);

        // What the gap comes to, for items `sum` long in all. A percentage is of the stack's
        // own length when the layout gives it one, and otherwise of the items, as in a plain
        // stack, whose length taffy works out before it resolves the gap.
        let gap_for = move |sum: f64| match gap.get() {
            Length::Pct(pct) => pct / 100.0 * definite.get().unwrap_or(sum),
            length => length.resolve(0.0, &FontSizeCx::new(0.0, 0.0)),
        };
        // Goes over every item, and keeps how many they were said to be.
        let sized_for = Rc::new(Cell::new(0));
        let size_items = {
            let (sized_for, places) = (sized_for.clone(), places.clone());
            move |items: &I, size_fn: &dyn Fn(&T) -> f64| {
                let total_len = items.total_len();
                let items: Vec<T> = items.slice(0..total_len).collect();
                let sizes: Vec<f64> = items.iter().map(size_fn).collect();
                let gap = gap_for(sizes.iter().sum());
                let mut model = PrefixSumExtentModel::new();
                model.rebuild(sizes, &|size: &f64| size + gap);
                places.borrow_mut().per_item(model, gap);
                sized_for.set(total_len);
                gap
            }
        };
        let sized = RwSignal::new(());
        // Apart from the effect below, which runs for each step of a scroll.
        Effect::new({
            let (each_fn, size_items) = (each_fn.clone(), size_items.clone());
            move |_| {
                let VirtualItemSize::Fn(size_fn) = item_size.get() else {
                    return;
                };
                size_items(&each_fn(), &*size_fn);
                sized.set(());
            }
        });

        let picked_from = places.clone();
        Effect::new(move |prev: Option<([f64; 4], HashRun<FxIndexSet<K>>)>| {
            let items_vector = each_fn();
            let total_len = items_vector.total_len();
            let scroll = scroll_offset.get();
            let viewport = viewport_size.get();

            let size = item_size.get();
            let gap = match &size {
                VirtualItemSize::Fixed(size_fn) => {
                    let size = size_fn();
                    let gap = gap_for(size * total_len as f64);
                    picked_from.borrow_mut().fix(total_len, size, gap);
                    gap
                }
                VirtualItemSize::Assume(assumed) => {
                    let size = assumed.unwrap_or(10.0);
                    let gap = gap_for(size * total_len as f64);
                    picked_from.borrow_mut().fix(total_len, size, gap);
                    gap
                }
                VirtualItemSize::Fn(size_fn) => {
                    sized.track();
                    // Items can come and go without a signal that tells of it.
                    if sized_for.get() != total_len {
                        Effect::untrack(|| size_items(&items_vector, &**size_fn))
                    } else {
                        // The other effect has sized them with this gap.
                        picked_from.borrow().gap()
                    }
                }
            };
            let strip = picked_from.borrow_mut().showing(scroll, viewport);
            let content_sz = strip.content_extent;
            let (before_size, after_size) = (strip.before_extent, strip.after_extent);
            let picked = match size {
                VirtualItemSize::Assume(None) => 0..total_len.min(1),
                _ => strip.start..strip.end,
            };
            let items: Vec<T> = items_vector.slice(picked).collect();

            let hashed_items = items.iter().map(&key_fn).collect::<FxIndexSet<_>>();
            let (prev_sizes, diff) = if let Some((prev_sizes, HashRun(prev_hash))) = prev {
                let mut diff = diff(&prev_hash, &hashed_items);
                let mut items = items
                    .into_iter()
                    .map(Some)
                    .collect::<SmallVec<[Option<_>; 128]>>();
                for added in &mut diff.added {
                    added.view = Some(items[added.at].take().unwrap());
                }
                (prev_sizes, diff)
            } else {
                let mut diff = Diff::default();
                for (i, item) in items.into_iter().enumerate() {
                    diff.added.push(DiffOpAdd {
                        at: i,
                        view: Some(item),
                    });
                }
                ([0.0; 4], diff)
            };

            let sizes = [before_size, after_size, content_sz, gap];
            if !diff.is_empty() || prev_sizes != sizes {
                id.update_state(VirtualStackState {
                    diff,
                    before_size,
                    after_size,
                    content_size: content_sz,
                    gap,
                });
            }
            (sizes, HashRun(hashed_items))
        });

        let view_fn = Box::new(Scope::current().enter_child(move |e| view_fn(e).into_any()));

        VirtualStack {
            id,
            style: Default::default(),
            direction,
            item_size,
            places,
            children: Vec::new(),
            laid_out: Vec::new(),
            all_changed: false,
            view_fn,
            before_size: 0.0,
            after_size: 0.0,
            content_size,
            space_nodes: None,
            scroll_offset,
            viewport_size,
            gap,
            gap_size: 0.0,
            definite,
            known_main,
            inset_main: 0.0,
        }
    }
}

impl<T> VirtualStack<T> {
    /// Every item is as long as `size` says, which runs again when a signal it reads changes.
    pub fn item_size_fixed(self, size: impl Fn() -> f64 + 'static) -> Self {
        self.item_size.set(VirtualItemSize::Fixed(Rc::new(size)));
        self
    }

    /// Each item is as long as `size` says for it. The sizes are read again when the items or a
    /// signal `size` reads change.
    pub fn item_size_fn(self, size: impl Fn(&T) -> f64 + 'static) -> Self {
        self.item_size.set(VirtualItemSize::Fn(Rc::new(size)));
        self
    }

    /// Every item is as long as the first one that is laid out. A stack does this by itself.
    pub fn first_layout(self) -> Self {
        self.item_size.set(VirtualItemSize::Assume(None));
        self
    }

    /// Takes the size of the first mounted item for all of them: at the first layout, and when
    /// every mounted item has changed size since the last one, as for a larger font. An item that
    /// changes alone, or one of another size that a scroll mounts, is no reason to.
    ///
    /// Sizes that change over time mount items on the way, which come in at their last size. So
    /// after such a change the size is taken too when an item changes and all are then alike.
    fn measure(&mut self) {
        let assumed = self.item_size.with_untracked(|size| match size {
            VirtualItemSize::Assume(assumed) => Some(*assumed),
            _ => None,
        });
        let Some(assumed) = assumed else {
            return;
        };
        let is_row = matches!(
            self.direction.get_untracked(),
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let laid_out = {
            let taffy = self.id.taffy();
            let taffy = taffy.borrow();
            let mut nodes = taffy.children(self.id.taffy_node()).unwrap_or_default();
            if let Some((before, after)) = self.space_nodes {
                nodes.retain(|node| *node != before && *node != after);
            }
            let along = |node: NodeId| {
                let size = taffy.layout(node).map(|layout| layout.size);
                size.map_or(0.0, |size| if is_row { size.width } else { size.height })
            };
            let sizes = nodes.into_iter().map(|node| (node, f64::from(along(node))));
            sizes.collect()
        };
        let before = std::mem::replace(&mut self.laid_out, laid_out);
        let Some(&(_, first)) = self.laid_out.first() else {
            return;
        };
        let (mut stayed, mut changed) = (0, 0);
        for (item, size) in &self.laid_out {
            if let Some((_, was)) = before.iter().find(|(was, _)| was == item) {
                stayed += 1;
                changed += usize::from((size - was).abs() > rounding(*size));
            }
        }
        let all_changed = stayed > 1 && changed == stayed;
        let alike = |(_, size): &(NodeId, f64)| (size - first).abs() <= rounding(first);
        let end_alike = self.all_changed
            && changed > 0
            && self.laid_out.len() > 1
            && self.laid_out.iter().all(alike);
        if first > 0.0 && (assumed.is_none() || all_changed || end_alike) {
            self.all_changed = all_changed;
            self.item_size.set(VirtualItemSize::Assume(Some(first)));
        }
    }

    /// Scrolls to the item `item` gives.
    ///
    /// `item` runs again each time a signal it reads changes. When it gives an index, the scroll
    /// view around the stack moves the least it has to for that item to show, whether the item is
    /// mounted or not. The scroll stays where it is when `item` gives `None`, or an index past
    /// the end.
    ///
    /// It finds an item by the size all of them are taken to have. Items of unequal sizes need
    /// [`item_size_fn`](Self::item_size_fn), or the item can stay out of view.
    ///
    /// The index is one of the items as the update leaves them, so an app can add an item and ask
    /// for it at once. A later change of the items or of their sizes does not scroll.
    ///
    /// ```
    /// use floem::prelude::*;
    ///
    /// let current = RwSignal::new(None);
    /// let view = Stack::vertical().children((
    ///     Button::new().children("Last").on_event_stop(listener::Click, move |_, _| current.set(Some(9_999))),
    ///     Scroll::new(VirtualStack::new(|| 0..10_000).scroll_to_item(move || current.get()))
    ///         .style(|s| s.height(200)),
    /// ));
    /// ```
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn scroll_to_item(self, item: impl Fn() -> Option<usize> + 'static) -> Self {
        let id = self.id;
        Effect::new(move |_| {
            if let Some(index) = item() {
                id.update_state_deferred(ScrollToItem(index));
            }
        });
        self
    }

    /// Runs after layout, so that the items are the ones the stack has now.
    fn show_item(&mut self, index: usize) {
        let Some((start, end)) = self.places.borrow_mut().of(index) else {
            return;
        };
        let content = self.id.local_content_rect();
        // Across the stack, a place that shows already, for the scroll to stay there. Of a stack
        // out of view nothing shows, but something of a view around it does.
        let shows = std::iter::successors(Some(self.id), ViewId::parent)
            .map(|view| view.visual_rect())
            .find(|shown| shown.area() > 0.0)
            .unwrap_or_default();
        let across = shows.center() - self.id.visual_rect_no_clip().origin();
        self.id
            .scroll_to(Some(match self.direction.get_untracked() {
                FlexDirection::Column => {
                    Rect::new(across.x, content.y0 + start, across.x, content.y0 + end)
                }
                FlexDirection::ColumnReverse => {
                    Rect::new(across.x, content.y1 - end, across.x, content.y1 - start)
                }
                FlexDirection::Row => {
                    Rect::new(content.x0 + start, across.y, content.x0 + end, across.y)
                }
                FlexDirection::RowReverse => {
                    Rect::new(content.x1 - end, across.y, content.x1 - start, across.y)
                }
            }));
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
        // The empty space is not an item, so it takes no gap of its own: each space is a
        // gap shorter, for the gap taffy puts between it and the items. A margin against
        // the items would not do: taffy leaves it out of the stack's own size, which then
        // comes out a gap too long. Where there is no space, `update` leaves the node out.
        let gap = self.gap_size;
        let before_size = (self.before_size - gap).max(0.0) as f32;
        let after_size = (self.after_size - gap).max(0.0) as f32;
        let _ = self.id.taffy().borrow_mut().set_style(
            before_node,
            taffy::style::Style {
                size: match direction {
                    FlexDirection::Column | FlexDirection::ColumnReverse => taffy::prelude::Size {
                        width: Dimension::auto(),
                        height: Dimension::length(before_size),
                    },
                    FlexDirection::Row | FlexDirection::RowReverse => taffy::prelude::Size {
                        width: Dimension::length(before_size),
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
                        height: Dimension::length(after_size),
                    },
                    FlexDirection::Row | FlexDirection::RowReverse => taffy::prelude::Size {
                        width: Dimension::length(after_size),
                        height: Dimension::auto(),
                    },
                },
                ..Default::default()
            },
        );
        (before_node, after_node)
    }
}

struct ScrollToItem(usize);

struct VirtualStackState<T> {
    diff: Diff<T>,
    before_size: f64,
    after_size: f64,
    content_size: f64,
    gap: f64,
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
#[doc(hidden)]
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
                self.before_size = state.before_size;
                self.after_size = state.after_size;
                self.gap_size = state.gap;
                self.content_size.borrow_mut().size = state.content_size;
                apply_diff(
                    self.id(),
                    cx.window_state,
                    state.diff,
                    &mut self.children,
                    &self.view_fn,
                );
                // Taffy would resolve a percentage gap against the whole content length,
                // gaps and all. Give it the gap in points instead.
                {
                    let node = self.id.taffy_node();
                    let taffy = self.id.taffy();
                    let mut taffy = taffy.borrow_mut();
                    if let Ok(style) = taffy.style(node).cloned() {
                        let mut style = style;
                        let gap = taffy::LengthPercentage::length(self.gap_size as f32);
                        match self.direction.get_untracked() {
                            FlexDirection::Column | FlexDirection::ColumnReverse => {
                                style.gap.height = gap
                            }
                            FlexDirection::Row | FlexDirection::RowReverse => style.gap.width = gap,
                        }
                        let _ = taffy.set_style(node, style);
                    }
                }
                let (before, after) = self.ensure_space_nodes();
                let taffy = self.id.taffy();
                let mut taffy = taffy.borrow_mut();
                let this_node = self.id.taffy_node();
                // No space on a side, no node there: it would still take a gap.
                if self.before_size > 0.0 || self.gap_size == 0.0 {
                    taffy.insert_child_at_index(this_node, 0, before).unwrap();
                } else if taffy.children(this_node).is_ok_and(|c| c.contains(&before)) {
                    let _ = taffy.remove_child(this_node, before);
                }
                if self.after_size > 0.0 || self.gap_size == 0.0 {
                    taffy.add_child(this_node, after).unwrap();
                } else if taffy.children(this_node).is_ok_and(|c| c.contains(&after)) {
                    let _ = taffy.remove_child(this_node, after);
                }
                self.id.request_style(StyleReason::style_pass());
                self.id.request_layout();
            }
            Err(state) => {
                if let Ok(item) = state.downcast::<ScrollToItem>() {
                    self.show_item(item.0);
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
        let direction_changed = dir != self.direction.get_untracked();
        if direction_changed {
            self.content_size.borrow_mut().direction = dir;
            self.direction.set(dir);
            let measured = self
                .item_size
                .with_untracked(|size| matches!(size, VirtualItemSize::Assume(Some(_))));
            if measured {
                self.item_size.set(VirtualItemSize::Assume(None));
            }
        }
        // The gap and the inset are read from the style itself, not through the extractor:
        // they are layout properties, and the extractor is for the direction.
        let style = cx.style();
        let builtin = style.builtin();
        let length = match dir {
            FlexDirection::Column | FlexDirection::ColumnReverse => builtin.row_gap(),
            FlexDirection::Row | FlexDirection::RowReverse => builtin.column_gap(),
        };
        let font_size = builtin.font_size();
        let line_height = match builtin.line_height() {
            crate::text::LineHeightValue::Pt(value) => f64::from(value),
            crate::text::LineHeightValue::Normal(multiplier) => font_size * f64::from(multiplier),
        };
        let resolve_cx = FontSizeCx::new(font_size, line_height);
        let length = match length {
            Length::Pct(_) => length,
            length => Length::Pt(length.resolve(0.0, &resolve_cx).max(0.0)),
        };
        if length != self.gap.get_untracked() {
            self.gap.set(length);
        }
        let (padding, border) = match dir {
            FlexDirection::Column | FlexDirection::ColumnReverse => (
                builtin.padding_top().resolve(0.0, &resolve_cx)
                    + builtin.padding_bottom().resolve(0.0, &resolve_cx),
                builtin.border_top().width + builtin.border_bottom().width,
            ),
            FlexDirection::Row | FlexDirection::RowReverse => (
                builtin.padding_left().resolve(0.0, &resolve_cx)
                    + builtin.padding_right().resolve(0.0, &resolve_cx),
                builtin.border_left().width + builtin.border_right().width,
            ),
        };
        self.inset_main = padding + border;
        if direction_changed && self.space_nodes.is_some() {
            self.ensure_space_nodes();
        }
    }

    fn event(&mut self, cx: &mut crate::context::EventCx) -> crate::event::EventPropagation {
        if UpdatePhaseBoxTreeCommit::extract(&cx.event).is_some() {
            // Read scroll offset and viewport size from parent scroll view.
            let dir = self.direction.get_untracked();

            let shown = self.id.visual_rect();
            let origin = self.id.visual_rect_no_clip().origin().to_vec2();
            let content = self.id.local_content_rect() + origin;
            let (shown, content) = match dir {
                FlexDirection::Row | FlexDirection::RowReverse => {
                    ((shown.x0, shown.x1), (content.x0, content.x1))
                }
                FlexDirection::Column | FlexDirection::ColumnReverse => {
                    ((shown.y0, shown.y1), (content.y0, content.y1))
                }
            };
            let from = shown.0.max(content.0);
            let to = shown.1.min(content.1);
            let new_viewport = (to - from).max(0.0);
            // From where the first item starts.
            let new_scroll = match dir {
                FlexDirection::Row | FlexDirection::Column => from - content.0,
                FlexDirection::RowReverse | FlexDirection::ColumnReverse => content.1 - to,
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

            let definite = self.known_main.get().map(|main| main - self.inset_main);
            if definite != self.definite.get_untracked() {
                self.definite.set(definite);
            }
            self.measure();
        }
        crate::event::EventPropagation::Continue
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
    use std::{cell::Cell, collections::BTreeMap};

    use peniko::kurbo::{Point, Size};

    use super::*;
    use crate::{
        AnyView, ParentView,
        event::{ScrollDelta, ScrollPhase, ScrollSource, listener},
        headless::{HeadlessHarness, TestRoot},
        platform::Duration,
        style::{FontSize, Transition},
        view::HasViewId,
        views::{Decorators, Empty, Label, Scroll, Stack},
    };

    const WINDOW: f64 = 600.0;

    /// The direction a list's style sets.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Set {
        Nothing,
        Column,
        Row,
        ColumnReverse,
        RowReverse,
    }

    impl Set {
        fn style(self, s: Style) -> Style {
            match self {
                Set::Nothing => s,
                Set::Column => s.flex_col(),
                Set::Row => s.flex_row(),
                Set::ColumnReverse => s.set(FlexDirectionProp, FlexDirection::ColumnReverse),
                Set::RowReverse => s.set(FlexDirectionProp, FlexDirection::RowReverse),
            }
        }

        fn is_reversed(self) -> bool {
            matches!(self, Set::ColumnReverse | Set::RowReverse)
        }

        fn is_row(self) -> bool {
            matches!(self, Set::Row | Set::RowReverse)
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
            let place = |view: ViewId| (rows[&view], view.visual_rect_no_clip().origin());
            self.id.children().into_iter().map(place).collect()
        }

        fn size(&self) -> Size {
            self.id.visual_rect_no_clip().size()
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
            let view = VirtualStack::new(|| 0..3usize).style(|s| s.size(50.0, 50.0));
            made.set(Some(view.id()));
            Stack::vertical()
                .children((
                    Empty::new().style(|s| s.size(50.0, 551.0).flex_shrink(0.0)),
                    view,
                ))
                .style(|s| s.height(WINDOW))
                .into_any()
        });
        let rows = list.get().unwrap().children();
        let rects: Vec<_> = rows.iter().map(|row| row.visual_rect_no_clip()).collect();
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
                            Empty::new().style(move |s| s.size(50.0, taken).flex_shrink(0.0)),
                            VirtualStack::with_view(move || 0..rows, row)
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
                            let beside =
                                Empty::new().style(move |s| s.size(taken, taken).flex_shrink(0.0));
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
            Set::Nothing => Set::Column,
            set => set,
        }
    }

    const VIEWPORT: Size = Size::new(100.0, 90.0);

    fn in_a_scroll(view: impl IntoView + 'static) -> AnyView {
        Scroll::new(view)
            .style(|s| s.size(VIEWPORT.width, VIEWPORT.height))
            .into_any()
    }

    fn scroll(harness: &mut HeadlessHarness, set: Set, by: f64) {
        let (x, y) = if set.is_row() { (by, 0.0) } else { (0.0, by) };
        harness.scroll(5.0, 5.0, x, y);
        harness.settle().unwrap();
    }

    const SETS: [Set; 5] = [
        Set::Nothing,
        Set::Column,
        Set::Row,
        Set::ColumnReverse,
        Set::RowReverse,
    ];

    /// How long row `index` is along its stack: 10, 20, 30, 10, .. where the stack is told of
    /// each.
    fn length_of(sizing: Sizing, index: usize) -> f64 {
        match sizing {
            Sizing::PerItem => [10.0, 20.0, 30.0][index % 3],
            Sizing::Measured | Sizing::Fixed => 20.0,
        }
    }

    /// `rows` rows in a scroll view of [`VIEWPORT`], in a virtual stack or a plain one.
    struct Scrolled {
        harness: HeadlessHarness,
        id: ViewId,
        /// Every row's view that was made.
        rows: Rc<RefCell<BTreeMap<ViewId, usize>>>,
        set: Set,
        /// A row and another length for it.
        changed: RwSignal<Option<(usize, f64)>>,
    }

    impl Scrolled {
        fn new(is_virtual: bool, rows: usize, set: Set, sizing: Sizing, padding: f64) -> Self {
            Self::with_gap(is_virtual, rows, set, sizing, padding, 0.0)
        }

        fn with_gap(
            is_virtual: bool,
            rows: usize,
            set: Set,
            sizing: Sizing,
            padding: f64,
            gap: f64,
        ) -> Self {
            Self::with_gap_length(is_virtual, rows, set, sizing, padding, Length::Pt(gap))
        }

        fn with_gap_length(
            is_virtual: bool,
            rows: usize,
            set: Set,
            sizing: Sizing,
            padding: f64,
            gap: Length,
        ) -> Self {
            let made: Rc<RefCell<BTreeMap<ViewId, usize>>> = Default::default();
            let views = made.clone();
            let changed = RwSignal::new(None);
            let length_of = move |index| match changed.get() {
                Some((row, length)) if row == index => length,
                _ => length_of(sizing, index),
            };
            let row = move |index| {
                let view = Empty::new().style(move |s| {
                    let (s, length) = (s.flex_shrink(0.0), length_of(index));
                    if set.is_row() {
                        s.size(length, 30.0)
                    } else {
                        s.size(30.0, length)
                    }
                });
                views.borrow_mut().insert(view.id(), index);
                view
            };
            let stack_id = Rc::new(Cell::new(None));
            let kept = stack_id.clone();
            let (harness, _) = open("a scrolled stack", 10_000, move || {
                let stack = if is_virtual {
                    let stack = VirtualStack::with_view(move || 0..rows, row);
                    let stack = match sizing {
                        Sizing::Measured => stack,
                        Sizing::Fixed => stack.item_size_fixed(|| 20.0),
                        Sizing::PerItem => stack.item_size_fn(move |index| length_of(*index)),
                    };
                    kept.set(Some(stack.id()));
                    stack.into_any()
                } else {
                    let rows: Vec<_> = (0..rows).map(row).collect();
                    let stack = Stack::new().children(rows);
                    kept.set(Some(stack.id()));
                    stack.into_any()
                };
                let set = if is_virtual { set } else { set_other(set) };
                in_a_scroll(stack.style(move |s| {
                    // As long as the view it is in, also with too few rows for it.
                    let s = set.style(s).padding(padding).flex_shrink(0.0);
                    let s = if gap == Length::Pt(0.0) {
                        s
                    } else {
                        s.gap(gap)
                    };
                    if set.is_row() {
                        s.min_width_full()
                    } else {
                        s.min_height_full()
                    }
                }))
            });
            Scrolled {
                harness,
                id: stack_id.get().unwrap(),
                rows: made,
                set,
                changed,
            }
        }

        fn scroll(&mut self, by: f64) {
            scroll(&mut self.harness, self.set, by);
        }

        fn change(&mut self, row: Option<(usize, f64)>) {
            self.changed.set(row);
            self.harness.settle().unwrap();
        }

        /// The rows with a part in view and where they are.
        fn shown(&self) -> BTreeMap<usize, Point> {
            let rows = self.rows.borrow();
            let shown =
                |(view, _): &(&ViewId, &usize)| view.is_valid() && view.visual_rect().area() > 0.0;
            rows.iter()
                .filter(shown)
                .map(|(view, index)| (*index, view.visual_rect_no_clip().origin()))
                .collect()
        }

        fn size(&self) -> Size {
            self.id.visual_rect_no_clip().size()
        }

        fn mounted(&self) -> usize {
            self.rows
                .borrow()
                .keys()
                .filter(|view| view.is_valid())
                .count()
        }
    }

    #[test]
    fn a_scrolled_list_shows_the_rows_that_a_plain_stack_shows_and_mounts_no_more() {
        for (set, sizing) in SETS
            .into_iter()
            .flat_map(|set| SIZINGS.map(|sizing| (set, sizing)))
        {
            for (rows, padding) in [(40, 0.0), (40, 23.0), (2, 0.0), (2, 9.0), (0, 0.0)] {
                let case = format!("{rows} rows, {set:?}, {sizing:?}, a padding of {padding}");
                let mut plain = Scrolled::new(false, rows, set, sizing, padding);
                let mut list = Scrolled::new(true, rows, set, sizing, padding);
                // From the start by steps, to the middle, the end, and back to the start.
                let steps = [0.0].into_iter().chain([-7.0; 12]);
                for by in steps.chain([-300.0, -2.0, -5000.0, 11.0, 5000.0]) {
                    plain.scroll(by);
                    list.scroll(by);
                    let shown = list.shown();
                    assert_eq!(shown, plain.shown(), "{case}, scrolled by {by}");
                    assert_eq!(list.mounted(), shown.len(), "{case}, scrolled by {by}");
                    assert_eq!(shown.is_empty(), rows == 0, "{case}, scrolled by {by}");
                }
            }
        }
    }

    #[test]
    fn a_scrolled_list_with_a_gap_shows_the_rows_that_a_plain_stack_shows() {
        for (set, sizing) in SETS
            .into_iter()
            .flat_map(|set| SIZINGS.map(|sizing| (set, sizing)))
        {
            for (rows, padding, gap) in [
                (40, 0.0, 10.0),
                (40, 23.0, 7.0),
                (2, 0.0, 10.0),
                (1, 0.0, 10.0),
                (0, 0.0, 10.0),
            ] {
                let case = format!(
                    "{rows} rows, {set:?}, {sizing:?}, a padding of {padding}, a gap of {gap}"
                );
                let mut plain = Scrolled::with_gap(false, rows, set, sizing, padding, gap);
                let mut list = Scrolled::with_gap(true, rows, set, sizing, padding, gap);
                let steps = [0.0].into_iter().chain([-7.0; 12]);
                for by in steps.chain([-300.0, -2.0, -5000.0, 11.0, 5000.0]) {
                    plain.scroll(by);
                    list.scroll(by);
                    let shown = list.shown();
                    assert_eq!(shown, plain.shown(), "{case}, scrolled by {by}");
                    assert_eq!(list.mounted(), shown.len(), "{case}, scrolled by {by}");
                    assert_eq!(list.size(), plain.size(), "{case}, scrolled by {by}");
                }
            }
        }
    }

    #[test]
    fn a_scrolled_list_with_a_percentage_or_em_gap_is_as_a_plain_stack() {
        for gap in [Length::Pct(2.5), Length::Em(0.5), Length::Lh(0.5)] {
            // Not the reversed directions: there a plain stack's percentage gap overflows
            // its own size backwards, out of the scroll view's reach.
            for (set, sizing) in SETS
                .into_iter()
                .filter(|set| !set.is_reversed())
                .flat_map(|set| SIZINGS.map(|sizing| (set, sizing)))
            {
                let case = format!("{set:?}, {sizing:?}, a gap of {gap:?}");
                let mut plain = Scrolled::with_gap_length(false, 40, set, sizing, 0.0, gap);
                let mut list = Scrolled::with_gap_length(true, 40, set, sizing, 0.0, gap);
                for by in [0.0, -7.0, -300.0, -5000.0, 5000.0] {
                    plain.scroll(by);
                    list.scroll(by);
                    let shown = list.shown();
                    let plain_shown = plain.shown();
                    assert_eq!(
                        shown.keys().collect::<Vec<_>>(),
                        plain_shown.keys().collect::<Vec<_>>(),
                        "{case}, scrolled by {by}"
                    );
                    for (index, place) in &shown {
                        let plain_place = plain_shown[index];
                        assert!(
                            (place.x - plain_place.x).abs() < 0.01
                                && (place.y - plain_place.y).abs() < 0.01,
                            "{case}, scrolled by {by}: {shown:?} against {plain_shown:?}"
                        );
                    }
                    assert_eq!(list.mounted(), shown.len(), "{case}, scrolled by {by}");
                }
            }
        }
    }

    #[test]
    fn a_row_told_to_change_its_size_is_as_in_a_plain_stack() {
        for set in SETS {
            for (row, length) in [(0, 70.0), (17, 70.0), (19, 5.0), (39, 1.0), (39, 400.0)] {
                let case = format!("{set:?}, row {row} {length} long");
                let mut plain = Scrolled::new(false, 40, set, Sizing::PerItem, 0.0);
                let mut list = Scrolled::new(true, 40, set, Sizing::PerItem, 0.0);
                let mut each = |act: &dyn Fn(&mut Scrolled), what: &str| {
                    act(&mut plain);
                    let made: Vec<_> = list.rows.borrow().keys().copied().collect();
                    let before = list.shown();
                    act(&mut list);
                    let shown = list.shown();
                    assert_eq!(shown, plain.shown(), "{case}: {what}");
                    assert_eq!(list.mounted(), shown.len(), "{case}: {what}");
                    let mut rows = list.rows.borrow().clone();
                    rows.retain(|view, _| !made.contains(view));
                    // A reversed list is laid out at its new length before its scroll view and it
                    // find the rows that then show.
                    let to_spare = match set {
                        Set::ColumnReverse | Set::RowReverse => before.len(),
                        _ => 0,
                    };
                    let unshown = rows.values().filter(|row| !shown.contains_key(row)).count();
                    assert!(unshown <= to_spare, "{case}: {what}, {rows:?} made");
                    assert!(rows.len() <= before.len() + shown.len(), "{case}: {what}");
                };
                each(&|stack| stack.scroll(-350.0), "scrolled to the middle");
                each(&|stack| stack.change(Some((row, length))), "changed");
                each(&|stack| stack.scroll(-5000.0), "scrolled to the end");
                each(&|stack| stack.change(None), "changed back at the end");
                each(&|stack| stack.scroll(5000.0), "scrolled to the start");
                each(
                    &|stack| stack.change(Some((row, length))),
                    "changed at the start",
                );
            }
        }
    }

    /// Its size across comes from its rows, and the scroll view around it needs it.
    #[test]
    fn a_list_scrolled_out_of_view_keeps_its_size_across() {
        for (set, nearest) in [(Set::Column, [0, 9]), (Set::ColumnReverse, [9, 0])] {
            for sizing in SIZINGS {
                let made = Rc::new(RefCell::new(None));
                let kept = made.clone();
                let (mut harness, _) = open("a list between two views", 100, move || {
                    let row = Size::new(200.0, 20.0);
                    let (view, list) = list(10, row, sizing, 0.0, move || set);
                    *kept.borrow_mut() = Some(list);
                    let space = || Empty::new().style(|s| s.size(20.0, 500.0).flex_shrink(0.0));
                    in_a_scroll(Stack::vertical().children((space(), view, space())))
                });
                let list = made.take().unwrap();
                for (by, nearest) in [(0.0, nearest[0]), (-900.0, nearest[1])] {
                    scroll(&mut harness, Set::Column, by);
                    let case = format!("{sizing:?}, {set:?}, scrolled {by}");
                    assert_eq!(list.size(), Size::new(200.0, 200.0), "{case}");
                    let mounted: Vec<_> = list.mounted().into_keys().collect();
                    assert_eq!(mounted, [nearest], "{case}");
                }
            }
        }
    }

    /// Rows of unequal sizes, so that taking the size again would show.
    #[test]
    fn a_list_hidden_and_shown_again_keeps_the_size_in_use() {
        for scrolled in [0.0, 330.0] {
            let hidden = RwSignal::new(false);
            let made = Rc::new(Cell::new(None));
            let kept = made.clone();
            let (mut harness, _) = open("a list that is hidden", 100, move || {
                let row = |index: usize| {
                    let height = [20.0, 35.0, 15.0][index % 3];
                    Empty::new().style(move |s| s.size(50.0, height).flex_shrink(0.0))
                };
                let list = VirtualStack::with_view(|| 0..40usize, row);
                kept.set(Some(list.id()));
                Stack::new()
                    .children(in_a_scroll(list))
                    .style(move |s| s.apply_if(hidden.get(), |s| s.hide()))
                    .into_any()
            });
            scroll(&mut harness, Set::Column, -scrolled);
            let list = made.get().unwrap();
            let height = || list.local_rect().height();
            let before = height();
            hidden.set(true);
            harness.settle().unwrap();
            hidden.set(false);
            harness.settle().unwrap();
            assert_eq!(height(), before, "scrolled {scrolled}");
        }
    }

    #[test]
    fn rows_that_change_size_and_not_count_are_laid_out_anew() {
        for of_the_items in [false, true] {
            let sizes = RwSignal::new(vec![20.0; 10]);
            let made = Rc::new(Cell::new(None));
            let kept = made.clone();
            let (mut harness, _) = open("a list", 100, move || {
                let view = move |index: usize| {
                    Empty::new().style(move |s| s.height(sizes.get()[index]).flex_shrink(0.0))
                };
                let list = if of_the_items {
                    VirtualStack::full(
                        move || {
                            sizes
                                .get()
                                .into_iter()
                                .enumerate()
                                .collect::<imbl::Vector<_>>()
                        },
                        |(index, _)| *index,
                        move |(index, _)| view(index),
                    )
                    .item_size_fn(|(_, size)| *size)
                    .into_any()
                } else {
                    VirtualStack::with_view(|| 0..10usize, view)
                        .item_size_fn(move |index| sizes.with(|sizes| sizes[*index]))
                        .into_any()
                };
                kept.set(Some(list.view_id()));
                in_a_scroll(list)
            });
            let list = made.get().unwrap();
            let length = |harness: &mut HeadlessHarness| {
                harness.settle().unwrap();
                list.local_rect().height()
            };
            assert_eq!(length(&mut harness), 200.0);
            for _ in 0..2 {
                sizes.set(vec![50.0; 10]);
                assert_eq!(length(&mut harness), 500.0, "of the items: {of_the_items}");
                scroll(&mut harness, Set::Column, -30.0);
                sizes.set(vec![30.0; 10]);
                assert_eq!(length(&mut harness), 300.0, "of the items: {of_the_items}");
            }
        }
    }

    /// 40 rows of `size` in a scroll view of 100, by the default sizing, and where they are.
    fn rows_of(size: impl Fn(usize) -> f64 + Clone + 'static) -> (HeadlessHarness, List) {
        let made = Rc::new(RefCell::new(None));
        let kept = made.clone();
        let (harness, _) = open("rows of the default size", 1000, move || {
            let rows = Rc::new(RefCell::new(BTreeMap::new()));
            let views = rows.clone();
            let list = VirtualStack::with_view(
                || 0..40usize,
                move |index| {
                    let size = size.clone();
                    let view =
                        Empty::new().style(move |s| s.size(50.0, size(index)).flex_shrink(0.0));
                    views.borrow_mut().insert(view.id(), index);
                    view
                },
            );
            let id = list.id();
            *kept.borrow_mut() = Some(List { id, rows });
            Scroll::new(list).style(|s| s.size(100.0, 100.0)).into_any()
        });
        (harness, made.take().unwrap())
    }

    #[test]
    fn rows_that_all_change_size_give_the_stack_the_new_one() {
        for scrolled in [0.0, 300.0] {
            let font = RwSignal::new(20.0);
            let (mut harness, list) = rows_of(move |_| font.get());
            scroll(&mut harness, Set::Column, -scrolled);
            assert_eq!(list.size().height, 800.0);
            for size in [30.0, 45.0, 12.0] {
                font.set(size);
                harness.settle().unwrap();
                assert_eq!(list.size().height, 40.0 * size, "rows of {size}");
                scroll(&mut harness, Set::Column, -5000.0);
                let last = list.mounted()[&39];
                assert_eq!(last.y, 100.0 - size, "the last row of {size}");
                scroll(&mut harness, Set::Column, 5000.0 - scrolled);
            }
        }
    }

    #[test]
    fn a_row_that_changes_size_alone_moves_only_what_is_after_it() {
        for scrolled in [0.0, 310.0] {
            let open_row = RwSignal::new(None);
            let (mut harness, list) = rows_of(move |index| {
                if open_row.get() == Some(index) {
                    45.0
                } else {
                    20.0
                }
            });
            scroll(&mut harness, Set::Column, -scrolled);
            let before = list.mounted();
            let first = *before.keys().next().unwrap();
            for row in [first + 1, first + 3, first] {
                open_row.set(Some(row));
                harness.settle().unwrap();
                assert_eq!(list.size().height, 825.0, "row {row} of {first}..");
                for (index, at) in list.mounted() {
                    let by = if index > row { 25.0 } else { 0.0 };
                    if let Some(was) = before.get(&index) {
                        assert_eq!(at.y, was.y + by, "row {index} with {row} open");
                    }
                }
                open_row.set(None);
                harness.settle().unwrap();
                assert_eq!(list.mounted(), before, "row {row} shut again");
            }
        }
    }

    #[test]
    fn a_scroll_over_unequal_rows_keeps_the_size_in_use() {
        let (mut harness, list) = rows_of(|index| [20.0, 35.0, 15.0][index % 3]);
        for step in 0..60 {
            scroll(&mut harness, Set::Column, -13.0);
            let mounted = list.mounted();
            let rows: f64 = mounted.keys().map(|row| [20.0, 35.0, 15.0][row % 3]).sum();
            // The rows that are not mounted count as the first one's 20.
            let expected = rows + 20.0 * (40 - mounted.len()) as f64;
            assert_eq!(list.size().height, expected, "step {step}");
        }
    }

    /// One row alone in view tells nothing of the others.
    #[test]
    fn a_row_that_is_alone_in_view_keeps_the_size_in_use() {
        let size = RwSignal::new(150.0);
        let (mut harness, list) = rows_of(move |_| size.get());
        assert_eq!(list.mounted().len(), 1);
        size.set(180.0);
        harness.settle().unwrap();
        assert_eq!(list.size().height, 39.0 * 150.0 + 180.0);
    }

    #[test]
    fn rows_that_change_size_as_one_comes_in_before_them_give_the_new_one() {
        let (size, first) = (RwSignal::new(20.0), RwSignal::new(1usize));
        let made = Rc::new(Cell::new(None));
        let kept = made.clone();
        let (mut harness, _) = open("rows and one more", 100, move || {
            let row =
                move |_| Empty::new().style(move |s| s.size(50.0, size.get()).flex_shrink(0.0));
            let list = VirtualStack::with_view(move || first.get()..40, row);
            kept.set(Some(list.id()));
            in_a_scroll(list)
        });
        Effect::batch(|| {
            first.set(0);
            size.set(30.0);
        });
        harness.settle().unwrap();
        let height = made.get().unwrap().local_rect().height();
        assert_eq!(height, 40.0 * 30.0);
    }

    #[test]
    fn items_can_go_in_the_step_that_scrolls() {
        let items = RwSignal::new(Vec::<usize>::new());
        let count = RwSignal::new(40);
        Effect::new(move |_| items.set((0..count.get()).collect()));
        let made = Rc::new(Cell::new(None));
        let kept = made.clone();
        let (mut harness, _) = open("items that go", 100, move || {
            let row = |_| Empty::new().style(|s| s.size(50.0, 20.0).flex_shrink(0.0));
            let list = VirtualStack::with_view(move || items, row).item_size_fn(|_| 20.0);
            kept.set(Some((list.id(), list.scroll_offset)));
            in_a_scroll(list)
        });
        scroll(&mut harness, Set::Column, -5000.0);
        let (list, offset) = made.get().unwrap();
        // The effect that picks the items runs in the same round as the one that writes them, so
        // before the one that sizes them.
        Effect::batch(|| {
            offset.set(offset.get_untracked() - 1.0);
            count.set(2);
        });
        harness.settle().unwrap();
        assert_eq!(list.local_rect().height(), 40.0);
        assert_eq!(list.children().len(), 2);
    }

    /// Files that each count as many as their lines and come whole, whatever range is asked for.
    #[derive(Clone)]
    struct Files(RwSignal<Vec<usize>>);

    impl VirtualVector<(usize, usize)> for Files {
        fn total_len(&self) -> usize {
            self.0.with(|files| files.iter().sum())
        }

        fn slice(&self, _: Range<usize>) -> impl Iterator<Item = (usize, usize)> {
            self.0.get().into_iter().enumerate()
        }
    }

    #[test]
    fn items_that_are_fewer_than_their_count_says_are_laid_out() {
        let files = RwSignal::new(vec![3, 1, 2]);
        let made = Rc::new(Cell::new(None));
        let kept = made.clone();
        let (mut harness, _) = open("files", 100, move || {
            let row = move |(index, _)| {
                let lines = move || files.with(|files| files.get(index).copied().unwrap_or(0));
                Empty::new().style(move |s| s.size(50.0, 20.0 * lines() as f64).flex_shrink(0.0))
            };
            let list = VirtualStack::full(move || Files(files), |(index, _)| *index, row)
                .item_size_fn(|(_, lines)| 20.0 * *lines as f64);
            kept.set(Some(list.id()));
            in_a_scroll(list)
        });
        let list = made.get().unwrap();
        for (lines, shown) in [(vec![3, 1, 2], 3), (vec![1, 1, 2], 3), (vec![1, 1], 2)] {
            let count = lines.iter().sum::<usize>();
            files.set(lines);
            harness.settle().unwrap();
            assert_eq!(list.children().len(), shown);
            assert_eq!(list.local_rect().height(), 20.0 * count as f64);
        }
    }

    #[test]
    fn a_scroll_over_items_fewer_than_their_count_sizes_none_again() {
        let files = RwSignal::new(vec![3; 40]);
        let reads = Rc::new(Cell::new(0));
        let read = reads.clone();
        let (mut harness, _) = open("files", 100, move || {
            let row = |_| Empty::new().style(|s| s.size(50.0, 60.0).flex_shrink(0.0));
            let list = VirtualStack::full(move || Files(files), |(index, _)| *index, row)
                .item_size_fn(move |(_, lines)| {
                    read.set(read.get() + 1);
                    20.0 * *lines as f64
                });
            in_a_scroll(list)
        });
        harness.settle().unwrap();
        assert_eq!(reads.take(), 40);
        for _ in 0..5 {
            scroll(&mut harness, Set::Column, -70.0);
        }
        assert_eq!(reads.take(), 0);
    }

    #[test]
    fn items_whose_number_changes_without_a_signal_show_after_the_next_scroll() {
        for sizing in SIZINGS {
            let count = Rc::new(Cell::new(40));
            let items = count.clone();
            let made = Rc::new(Cell::new(None));
            let kept = made.clone();
            let (mut harness, _) = open("items of a cell", 100, move || {
                let row = |_| Empty::new().style(|s| s.size(50.0, 20.0).flex_shrink(0.0));
                let list = VirtualStack::with_view(move || 0..items.get(), row);
                let list = match sizing {
                    Sizing::Measured => list,
                    Sizing::Fixed => list.item_size_fixed(|| 20.0),
                    Sizing::PerItem => list.item_size_fn(|_| 20.0),
                };
                kept.set(Some(list.id()));
                in_a_scroll(list)
            });
            let list = made.get().unwrap();
            for to in [50, 30] {
                count.set(to);
                scroll(&mut harness, Set::Column, -100.0);
                assert_eq!(list.local_rect().height(), 20.0 * to as f64);
                let rows = list.children();
                let shown = rows.iter().map(|row| row.visual_rect().height());
                assert_eq!(shown.sum::<f64>(), VIEWPORT.height, "{sizing:?}, {to}");
            }
        }
    }

    /// Rows of a font size that has a transition, larger and then smaller, end as rows that opened
    /// at it.
    #[test]
    fn rows_that_change_size_over_time_end_at_the_size_they_have() {
        for (from, to) in [(16.0, 32.0), (32.0, 16.0)] {
            for start in [0.0, 200.0] {
                let font = RwSignal::new(from);
                let made = Rc::new(Cell::new(None));
                let kept = made.clone();
                let (mut harness, _) = open("rows over time", 10_000, move || {
                    let row = move |index: usize| {
                        Label::new(index).style(move |s| {
                            let over = Transition::linear(std::time::Duration::from_millis(200));
                            s.font_size(font.get())
                                .flex_shrink(0.0)
                                .transition(FontSize, over)
                        })
                    };
                    let list = VirtualStack::with_view(|| 0..1000usize, row);
                    kept.set(Some(list.id()));
                    in_a_scroll(list)
                });
                scroll(&mut harness, Set::Column, -start);
                let list = made.get().unwrap();
                for size in [to, from, to] {
                    font.set(size);
                    for _ in 0..30 {
                        harness.settle().unwrap();
                        harness.advance_clock(std::time::Duration::from_millis(16));
                    }
                    harness.settle().unwrap();
                    let rows = list.children();
                    let row = rows[0].local_rect().height();
                    let case = format!("{from} to {to}, now {size}, scrolled {start}");
                    let long = list.local_rect().height();
                    assert!((long - 1000.0 * row).abs() < 0.5, "{case}: {long} of {row}");
                    let shown = rows.iter().map(|row| row.visual_rect().height());
                    let shown = shown.sum::<f64>();
                    assert!(
                        (shown - VIEWPORT.height).abs() < 0.5,
                        "{case}: {shown} show"
                    );
                }
            }
        }
    }

    /// Of a list with a taller first row, that is scrolled past it, two rows unfold and fold at
    /// once. The others stay where they are.
    #[test]
    fn rows_that_fold_until_all_are_alike_keep_the_size_in_use() {
        let unfolded = RwSignal::new(false);
        let made = Rc::new(Cell::new(None));
        let kept = made.clone();
        let (mut harness, _) = open("rows that fold", 100, move || {
            let row = move |index| {
                Empty::new().style(move |s| {
                    let height = match index {
                        0 => 40.0,
                        15 | 16 if unfolded.get() => 60.0,
                        _ => 20.0,
                    };
                    s.size(50.0, height).flex_shrink(0.0)
                })
            };
            let list = VirtualStack::with_view(|| 0..100usize, row);
            kept.set(Some(list.id()));
            in_a_scroll(list)
        });
        scroll(&mut harness, Set::Column, -580.0);
        let list = made.get().unwrap();
        let height = || list.local_rect().height();
        let before = height();
        for unfold in [true, false] {
            unfolded.set(unfold);
            harness.settle().unwrap();
        }
        assert_eq!(height(), before);
    }

    /// Rows of unequal sizes all change. A scroll to rows that are alike still leaves the size in
    /// use.
    #[test]
    fn a_scroll_after_a_change_of_all_rows_keeps_the_size_in_use() {
        let row_size = RwSignal::new(20.0);
        let made = Rc::new(Cell::new(None));
        let kept = made.clone();
        let (mut harness, _) = open("a taller first row", 100, move || {
            let row = move |index| {
                Empty::new().style(move |s| {
                    let height = row_size.get() * if index == 0 { 2.0 } else { 1.0 };
                    s.size(50.0, height).flex_shrink(0.0)
                })
            };
            let list = VirtualStack::with_view(|| 0..100usize, row);
            kept.set(Some(list.id()));
            in_a_scroll(list)
        });
        let list = made.get().unwrap();
        row_size.set(30.0);
        harness.settle().unwrap();
        scroll(&mut harness, Set::Column, -2100.0);
        let rows = list.children();
        let mounted = rows.len() as f64;
        assert!(mounted > 1.0);
        for row in rows {
            assert_eq!(row.local_rect().height(), 30.0);
        }
        let height = list.local_rect().height();
        assert_eq!(height, (100.0 - mounted) * 60.0 + mounted * 30.0);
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
                let top = -list.id.visual_rect_no_clip().y0;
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
        // A scroll view shows its content on whole pixels: at 1 from half a pixel on.
        for _ in 0..130 {
            scroll(&mut harness, Set::Column, -step);
        }
        assert!(list.mounted().contains_key(&5), "row 5 shows after 0.52");
    }

    #[test]
    fn each_frame_of_a_wheels_glide_has_the_rows_it_shows() {
        let row = Size::new(31.0, 18.0);
        let made = Rc::new(RefCell::new(None));
        let kept = made.clone();
        let (mut harness, _) = open("a glide", 10_000, move || {
            let (view, list) = list(10_000, row, Sizing::Fixed, 0.0, || Set::Column);
            *kept.borrow_mut() = Some(list);
            in_a_scroll(view)
        });
        let list = made.take().unwrap();
        let (delta, source) = (ScrollDelta::LineDelta(0.0, -50.0), ScrollSource::Wheel);
        let mut tops = Vec::new();
        for frame in 0..30 {
            if [0, 4, 8].contains(&frame) {
                harness.wheel(5.0, 5.0, delta, ScrollPhase::Moved, source);
            }
            harness.advance_clock(Duration::from_nanos(1_000_000_000 / 60));
            let top = -list.id.visual_rect_no_clip().y0;
            let last = ((top + VIEWPORT.height - 0.5) / row.height) as usize;
            for index in (top / row.height) as usize..=last {
                let mounted = list.mounted();
                assert!(mounted.contains_key(&index), "{top}: {index}");
            }
            tops.push(top);
        }
        tops.dedup();
        assert!(tops.len() > 10, "{tops:?}");
        assert_eq!(tops.last(), Some(&6000.0));
    }

    #[test]
    fn a_list_scrolled_past_its_end_and_back_mounts_the_rows_that_show() {
        let made = Rc::new(RefCell::new(None));
        let kept = made.clone();
        let (mut harness, _) = open("a list and a view after it", 100, move || {
            let row = Size::new(31.0, 20.0);
            let (view, list) = list(4, row, Sizing::Fixed, 0.0, || Set::Column);
            *kept.borrow_mut() = Some(list);
            let after = Empty::new().style(|s| s.size(31.0, 300.0).flex_shrink(0.0));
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

    /// The room the items are asked for in.
    const ROOM: f64 = 100.0;
    const ITEMS: usize = 60;

    /// Where `index` starts, by sum.
    fn start_of(sizing: Sizing, index: usize) -> f64 {
        (0..index).map(|index| length_of(sizing, index)).sum()
    }

    fn cases() -> impl Iterator<Item = (Sizing, f64)> {
        SIZINGS
            .into_iter()
            .flat_map(|sizing| PADDINGS.map(|padding| (sizing, padding)))
    }

    struct Asked {
        harness: HeadlessHarness,
        item: RwSignal<Option<usize>>,
        count: RwSignal<usize>,
        list: List,
        set: Set,
    }

    const PADDINGS: [f64; 2] = [0.0, 7.0];

    fn asked(set: Set, sizing: Sizing, padding: f64, first: Option<usize>, count: usize) -> Asked {
        let item = RwSignal::new(first);
        let count = RwSignal::new(count);
        let made = Rc::new(RefCell::new(None));
        let kept = made.clone();
        let (harness, _) = open("a list asked for an item", 10_000, move || {
            let rows = Rc::new(RefCell::new(BTreeMap::new()));
            let views = rows.clone();
            let view = move |index| {
                let length = length_of(sizing, index);
                let view = Empty::new().style(move |s| {
                    let s = s.flex_shrink(0.0);
                    match set.is_row() {
                        true => s.size(length, 150.0),
                        false => s.size(150.0, length),
                    }
                });
                views.borrow_mut().insert(view.id(), index);
                view
            };
            let list = VirtualStack::with_view(move || 0..count.get(), view);
            let list = match sizing {
                Sizing::Measured => list,
                Sizing::Fixed => list.item_size_fixed(|| 20.0),
                Sizing::PerItem => list.item_size_fn(move |index| length_of(sizing, *index)),
            };
            let list = list
                .scroll_to_item(move || item.get())
                .style(move |s| set.style(s).padding(padding));
            let id = list.id();
            *kept.borrow_mut() = Some(List { id, rows });
            Scroll::new(list).style(|s| s.size(ROOM, ROOM)).into_any()
        });
        Asked {
            harness,
            item,
            count,
            list: made.take().unwrap(),
            set,
        }
    }

    impl Asked {
        /// How far the list is scrolled, from the end its first item is at, and across.
        fn scrolled(&mut self) -> (f64, f64) {
            self.harness.settle().unwrap();
            let list = self.list.id.visual_rect_no_clip();
            match self.set {
                Set::Nothing | Set::Column => (-list.y0, -list.x0),
                Set::ColumnReverse => (list.y1 - ROOM, -list.x0),
                Set::Row => (-list.x0, -list.y0),
                Set::RowReverse => (list.x1 - ROOM, -list.y0),
            }
        }

        fn ask(&mut self, item: Option<usize>) -> f64 {
            self.item.set(item);
            let (scrolled, _) = self.scrolled();
            self.assert_mounted();
            scrolled
        }

        /// Every item with a part in view is mounted, and few more.
        fn assert_mounted(&self) {
            let mounted: Vec<_> = self.list.mounted().into_keys().collect();
            let shown = |view: &ViewId| view.visual_rect().area() > 0.0;
            let shown = self
                .list
                .id
                .children()
                .iter()
                .filter(|view| shown(view))
                .count();
            assert!(
                mounted.len() <= shown + 2,
                "{mounted:?}, {shown} of them shown"
            );
            let length: f64 = self
                .list
                .id
                .children()
                .iter()
                .map(|view| view.visual_rect())
                .map(|rect| {
                    if self.set.is_row() {
                        rect.width()
                    } else {
                        rect.height()
                    }
                })
                .sum();
            let list = self.list.id.local_content_rect()
                + self.list.id.visual_rect_no_clip().origin().to_vec2();
            let in_view = list.intersect(Rect::new(0.0, 0.0, ROOM, ROOM));
            let in_view = if self.set.is_row() {
                in_view.width()
            } else {
                in_view.height()
            };
            assert!(
                (length - in_view).abs() < 0.01,
                "{:?}: {length} of {in_view} is of items: {mounted:?}",
                self.set
            );
        }
    }

    #[test]
    fn an_item_asked_for_shows_after_the_least_scroll() {
        for set in SETS {
            for (sizing, padding) in cases() {
                let case = format!("{set:?} {sizing:?} padding {padding}");
                let start = |index| padding + start_of(sizing, index);
                let end = |index| start(index) + length_of(sizing, index);
                let mut list = asked(set, sizing, padding, Some(0), ITEMS);
                // Across, some way in, for that to stay.
                let (x, y) = if set.is_row() {
                    (0.0, -30.0)
                } else {
                    (-30.0, 0.0)
                };
                list.harness.scroll(5.0, 5.0, x, y);
                assert_eq!(list.scrolled().1, 30.0, "{case}: across");

                // After what shows: its end is at the edge.
                let far = end(40) - ROOM;
                assert_eq!(list.ask(Some(40)), far, "{case}: after");
                // Wholly in view.
                assert_eq!(list.ask(Some(39)), far, "{case}: in view");
                // None, past the end, and the one before again.
                assert_eq!(list.ask(None), far, "{case}: none");
                assert_eq!(list.ask(Some(ITEMS)), far, "{case}: past the end");
                assert_eq!(list.ask(Some(usize::MAX)), far, "{case}: far past the end");
                // Partly in, at the end and then at the start.
                assert!(start(41) < far + ROOM + 1.0);
                let next = end(41) - ROOM;
                assert_eq!(list.ask(Some(41)), next, "{case}: partly in after");
                let partly = (0..ITEMS).rfind(|index| start(*index) < next).unwrap();
                assert_eq!(
                    list.ask(Some(partly)),
                    start(partly),
                    "{case}: partly in before"
                );
                // Before what shows, the last and the first.
                assert_eq!(list.ask(Some(10)), start(10), "{case}: before");
                assert_eq!(
                    list.ask(Some(ITEMS - 1)),
                    end(ITEMS - 1) - ROOM,
                    "{case}: last"
                );
                assert_eq!(list.ask(Some(0)), start(0), "{case}: first");
                assert_eq!(list.scrolled().1, 30.0, "{case}: across stays");
                // Wherever it is scrolled to, what shows is mounted.
                list.ask(Some(20));
                for _ in 0..20 {
                    scroll(&mut list.harness, set, -3.0);
                    list.assert_mounted();
                }
            }
        }
    }

    #[test]
    fn an_item_asked_for_before_the_first_layout_shows() {
        for set in SETS {
            for (sizing, padding) in cases() {
                let end = padding + start_of(sizing, 40) + length_of(sizing, 40);
                let mut list = asked(set, sizing, padding, Some(40), ITEMS);
                let start = padding + start_of(sizing, 40);
                let least = if set.is_reversed() { start } else { end - ROOM };
                assert_eq!(
                    list.scrolled().0,
                    least,
                    "{set:?} {sizing:?} padding {padding}"
                );
                let mut list = asked(set, sizing, padding, Some(ITEMS), ITEMS);
                let start = if set.is_reversed() {
                    2.0 * padding + start_of(sizing, ITEMS) - ROOM
                } else {
                    0.0
                };
                assert_eq!(
                    list.scrolled().0,
                    start,
                    "{set:?} {sizing:?} padding {padding}: past the end"
                );
            }
        }
    }

    #[test]
    fn an_item_that_comes_as_it_is_asked_for_shows() {
        for set in SETS {
            for (sizing, padding) in cases() {
                for (from, asks_first) in
                    [(0, true), (3, true), (45, true), (0, false), (45, false)]
                {
                    let case = format!(
                        "{set:?} {sizing:?} padding {padding} from {from}, asked first {asks_first}"
                    );
                    let mut list = asked(set, sizing, padding, None, from);
                    list.scrolled();
                    let end =
                        |index| padding + start_of(sizing, index) + length_of(sizing, index) - ROOM;
                    let (item, count) = (list.item, list.count);
                    let update = |to: usize, asked: usize| {
                        Effect::batch(|| {
                            if asks_first {
                                item.set(Some(asked));
                                count.set(to);
                            } else {
                                count.set(to);
                                item.set(Some(asked));
                            }
                        })
                    };
                    update(ITEMS, 50);
                    let least = if set.is_reversed() {
                        padding + start_of(sizing, 50)
                    } else {
                        end(50)
                    };
                    assert_eq!(list.scrolled().0, least, "{case}: more items");
                    update(20, 19);
                    // The last of the 20, and at most the padding after it shows.
                    let to = list.scrolled().0;
                    assert!((end(19)..=end(19) + padding).contains(&to), "{case}: {to}");
                }
            }
        }
    }

    /// Items that come after the one asked for has been shown, and sizes that change then, leave
    /// the scroll where it is, until the item is asked for anew.
    #[test]
    fn a_later_change_of_items_or_sizes_does_not_scroll() {
        let size = RwSignal::new(20.0);
        let first = RwSignal::new(0);
        let item = RwSignal::new(None);
        for sizing in SIZINGS {
            size.set(20.0);
            first.set(0);
            item.set(None);
            let made = Rc::new(Cell::new(None));
            let kept = made.clone();
            let (mut harness, _) = open("a list", 100, move || {
                let row =
                    move |_| Empty::new().style(move |s| s.size(50.0, size.get()).flex_shrink(0.0));
                let list = VirtualStack::with_view(move || first.get()..200usize, row);
                let list = match sizing {
                    Sizing::Measured => list,
                    Sizing::Fixed => list.item_size_fixed(move || size.get()),
                    Sizing::PerItem => list.item_size_fn(move |_| size.get()),
                };
                let list = list.scroll_to_item(move || item.get());
                kept.set(Some(list.id()));
                Scroll::new(list).style(|s| s.size(ROOM, ROOM)).into_any()
            });
            let mut top = || {
                harness.settle().unwrap();
                -made.get().unwrap().visual_rect_no_clip().y0
            };
            item.set(Some(100));
            let shown = 101.0 * 20.0 - ROOM;
            assert_eq!(top(), shown, "{sizing:?}");
            first.set(20);
            assert_eq!(top(), shown, "{sizing:?}: fewer items");
            size.set(30.0);
            assert_eq!(top(), shown, "{sizing:?}: larger items");
            item.set(Some(100));
            assert_eq!(top(), 101.0 * 30.0 - ROOM, "{sizing:?}: asked anew");
        }
    }

    /// A list 200 across, scrolled out of the view it shares with what comes after it, and 40
    /// across, in a scroll view that is not at the window's origin.
    #[test]
    fn an_item_of_a_list_out_of_view_is_scrolled_to_and_not_across() {
        let item = RwSignal::new(None);
        let made = Rc::new(Cell::new(None));
        let kept = made.clone();
        let (mut harness, _) = open("a list and a view after it", 100, move || {
            let row = |_| Empty::new().style(|s| s.size(200.0, 20.0).flex_shrink(0.0));
            let list = VirtualStack::with_view(|| 0..10usize, row)
                .item_size_fixed(|| 20.0)
                .scroll_to_item(move || item.get());
            kept.set(Some(list.id()));
            let after = Empty::new().style(|s| s.size(200.0, 500.0).flex_shrink(0.0));
            Scroll::new(Stack::vertical().children((list, after)))
                .style(|s| s.size(ROOM, ROOM).margin(150.0))
                .into_any()
        });
        harness.scroll(200.0, 200.0, -40.0, -400.0);
        harness.settle().unwrap();
        let origin = || made.get().unwrap().visual_rect_no_clip().origin();
        assert_eq!(origin(), Point::new(110.0, -250.0));
        let across = made.get().unwrap().local_rect().width();
        assert_eq!(across, 200.0, "out of view");
        item.set(Some(3));
        harness.settle().unwrap();
        assert_eq!(origin(), Point::new(110.0, 90.0));
    }

    /// The items grow as one is asked for: it is where the new sizes have it.
    #[test]
    fn an_item_asked_for_as_the_sizes_change_shows() {
        for fixed in [false, true] {
            let size = RwSignal::new(20.0);
            let item = RwSignal::new(None);
            let made = Rc::new(Cell::new(None));
            let kept = made.clone();
            let (mut harness, _) = open("a list", 100, move || {
                let list = VirtualStack::with_view(
                    || 0..ITEMS,
                    move |_| Empty::new().style(move |s| s.size(50.0, size.get()).flex_shrink(0.0)),
                );
                let list = if fixed {
                    list.item_size_fixed(move || size.get())
                } else {
                    list.item_size_fn(move |_| size.get())
                };
                let list = list.scroll_to_item(move || item.get());
                kept.set(Some(list.id()));
                Scroll::new(list).style(|s| s.size(ROOM, ROOM)).into_any()
            });
            let top = || -made.get().unwrap().visual_rect_no_clip().y0;
            for (index, length) in [(30, 35.0), (10, 15.0), (50, 40.0)] {
                item.set(Some(index));
                size.set(length);
                harness.settle().unwrap();
                let (start, end) = (index as f64 * length, (index + 1) as f64 * length);
                let expected = if index == 10 { start } else { end - ROOM };
                assert_eq!(top(), expected, "item {index}, fixed: {fixed}");
            }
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
