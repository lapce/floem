use std::{
    hash::{BuildHasherDefault, Hash},
    marker::PhantomData,
};

use floem_reactive::{Effect, Scope};
use rustc_hash::{FxHashMap, FxHasher};
use smallvec::SmallVec;

use crate::{
    context::UpdateCx,
    view::ViewId,
    view::{IntoView, View},
    window::state::WindowState,
};

pub(crate) type FxIndexSet<T> = indexmap::IndexSet<T, BuildHasherDefault<FxHasher>>;

/// Keys for `items` in order, numbering repeated keys by occurrence so the set has one entry per
/// item and every index in [`diff`] matches `items`.
pub(crate) fn unique_keys<T, K: Eq + Hash>(
    items: &[T],
    key_fn: impl Fn(&T) -> K,
) -> FxIndexSet<(K, usize)> {
    let mut keys = FxIndexSet::with_capacity_and_hasher(items.len(), Default::default());
    let mut duplicate_counts: FxHashMap<K, usize> = FxHashMap::default();
    for item in items {
        let key = key_fn(item);
        if let Some(next) = duplicate_counts.get_mut(&key) {
            let occurrence = *next;
            *next += 1;
            keys.insert((key, occurrence));
        } else if !keys.insert((key, 0)) {
            duplicate_counts.insert(key_fn(item), 2);
            let mut occurrence = 1;
            while !keys.insert((key_fn(item), occurrence)) {
                occurrence += 1;
            }
        }
    }
    keys
}

type ViewFn<T> = Box<dyn Fn(T) -> (Box<dyn View>, Scope)>;

#[derive(educe::Educe)]
#[educe(Debug)]
#[derive(Default)]
pub(crate) struct HashRun<T>(#[educe(Debug(ignore))] pub(crate) T);

pub struct DynStack<T>
where
    T: 'static,
{
    id: ViewId,
    children: Vec<Option<(ViewId, Scope)>>,
    view_fn: ViewFn<T>,
    phantom: PhantomData<T>,
}

/// A stack whose items can be reactively updated.
///
/// This is useful when you have a list of views that change over time.
///
/// [`ParentView::keyed_children`](crate::ParentView::keyed_children) takes a function that returns an iterator of items.
/// If the function contains a signal, such as an `RwSignal<Vec<u32>>`, when that signal is updated the views will also update.
/// It internally keeps track of changes to the items and ensures that, if an item hash did not change, the associated view is not reloaded.
///
/// It tracks the uniqueness of items by letting you provide a `key function`.
/// This key function gives you a reference to an item from the list and lets you return a value that can be hashed.
/// That value is what tells it how the item is unique from the others.
/// Often times, the item in the list, such as u32 in this case, already implements hash and you can simply return the same value.
///
/// ## Example
/// ```
/// # use floem::ParentView;
/// use floem::reactive::*;
/// use floem::views::*;
///
/// let items = RwSignal::new(vec![1,2,3,4]);
///
/// Stack::new().keyed_children(
///    move || items.get(),
///    move |item| *item,
///    move |item| Label::new(move || item),
/// );
/// ```
/// This will only work if all of the items in the list are unique.
/// If all of the items are not unique, you can choose some other value to hash. It is common to use an [`AtomicU32`](std::sync::atomic::AtomicU32) to accomplish this.
///
/// ## Example
/// ```
/// # use floem::ParentView;
///
/// use std::sync::atomic::{AtomicU32, Ordering};
/// use floem::reactive::*;
/// use floem::views::*;
///
/// let items = RwSignal::new(vec![1,1,2,2,3,3,4,4]);
/// let unique_atomic = AtomicU32::new(0);
///
/// Stack::new().keyed_children(
///    move || items.get(),
///    move |_item| unique_atomic.fetch_add(1, Ordering::Relaxed),
///    move |item| Label::new(move || item),
/// );
/// ```
///
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Stack::new().keyed_children(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn dyn_stack<IF, I, T, KF, K, VF, V>(each_fn: IF, key_fn: KF, view_fn: VF) -> DynStack<T>
where
    IF: Fn() -> I + 'static,
    I: IntoIterator<Item = T>,
    KF: Fn(&T) -> K + 'static,
    K: Eq + Hash + 'static,
    VF: Fn(T) -> V + 'static,
    V: IntoView + 'static,
    T: 'static,
{
    let id = ViewId::new();
    Effect::new(move |prev_hash_run| {
        let items = each_fn();
        let items = items.into_iter().collect::<Vec<_>>();
        let hashed_items = unique_keys(&items, &key_fn);
        let diff = if let Some(HashRun(prev_hash_run)) = prev_hash_run {
            let mut cmds = diff(&prev_hash_run, &hashed_items);
            let mut items = items
                .into_iter()
                .map(|i| Some(i))
                .collect::<Vec<Option<_>>>();
            for added in &mut cmds.added {
                added.view = Some(items[added.at].take().unwrap());
            }
            cmds
        } else {
            let mut diff = Diff::default();
            for (i, item) in items.into_iter().enumerate() {
                diff.added.push(DiffOpAdd {
                    at: i,
                    view: Some(item),
                });
            }
            diff
        };
        id.update_state(diff);
        HashRun(hashed_items)
    });
    let view_fn = Box::new(Scope::current().enter_child(move |e| view_fn(e).into_any()));
    DynStack {
        id,
        children: Vec::new(),
        view_fn,
        phantom: PhantomData,
    }
}

impl<T> View for DynStack<T> {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "DynStack".into()
    }

    fn update(&mut self, cx: &mut UpdateCx, state: Box<dyn std::any::Any>) {
        if let Ok(diff) = state.downcast() {
            apply_diff(
                self.id(),
                cx.window_state,
                *diff,
                &mut self.children,
                &self.view_fn,
            );
            self.id.request_layout();
            self.id.request_box_tree_commit();
            self.id.request_paint();
        }
    }
}

#[derive(Debug)]
#[doc(hidden)]
pub struct Diff<V> {
    pub(crate) removed: SmallVec<[DiffOpRemove; 8]>,
    pub(crate) moved: SmallVec<[DiffOpMove; 8]>,
    pub(crate) added: Vec<DiffOpAdd<V>>,
    pub(crate) clear: bool,
}

impl<V> Default for Diff<V> {
    fn default() -> Self {
        Self {
            removed: Default::default(),
            moved: Default::default(),
            added: Default::default(),
            clear: false,
        }
    }
}

impl<V> Diff<V> {
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.moved.is_empty() && self.added.is_empty() && !self.clear
    }
}

#[derive(Debug)]
pub(crate) struct DiffOpMove {
    pub(crate) from: usize,
    pub(crate) to: usize,
}

#[derive(Debug)]
pub(crate) struct DiffOpAdd<V> {
    pub(crate) at: usize,
    pub(crate) view: Option<V>,
}

#[derive(Debug)]
pub(crate) struct DiffOpRemove {
    pub(crate) at: usize,
}

/// Calculates the operations need to get from `a` to `b`.
pub(crate) fn diff<K: Eq + Hash, V>(from: &FxIndexSet<K>, to: &FxIndexSet<K>) -> Diff<V> {
    if from.is_empty() && to.is_empty() {
        return Diff::default();
    } else if to.is_empty() {
        return Diff {
            clear: true,
            ..Default::default()
        };
    }

    // Get removed items
    let mut removed = from.difference(to);

    let removed_cmds = removed
        .clone()
        .map(|k| from.get_full(k).unwrap().0)
        .map(|idx| DiffOpRemove { at: idx });

    // Get added items
    let mut added = to.difference(from);

    let added_cmds = added
        .clone()
        .map(|k| to.get_full(k).unwrap().0)
        .map(|idx| DiffOpAdd {
            at: idx,
            view: None,
        });

    // Get moved items
    let mut normalized_idx = 0;
    let mut move_cmds = SmallVec::<[_; 8]>::with_capacity(to.len());
    let mut added_idx = added.next().map(|k| to.get_full(k).unwrap().0);
    let mut removed_idx = removed.next().map(|k| from.get_full(k).unwrap().0);

    for (idx, k) in to.iter().enumerate() {
        if let Some(added_idx) = added_idx.as_mut().filter(|r_i| **r_i == idx)
            && let Some(next_added) = added.next().map(|k| to.get_full(k).unwrap().0)
        {
            *added_idx = next_added;

            normalized_idx = usize::wrapping_sub(normalized_idx, 1);
        }

        if let Some(removed_idx) = removed_idx.as_mut().filter(|r_i| **r_i == idx) {
            normalized_idx = normalized_idx.wrapping_add(1);

            if let Some(next_removed) = removed.next().map(|k| from.get_full(k).unwrap().0) {
                *removed_idx = next_removed;
            }
        }

        if let Some((from_idx, _)) = from.get_full(k)
            && (from_idx != normalized_idx || from_idx != idx)
        {
            move_cmds.push(DiffOpMove {
                from: from_idx,
                to: idx,
            });
        }

        normalized_idx = normalized_idx.wrapping_add(1);
    }

    let mut diffs = Diff {
        removed: removed_cmds.collect(),
        moved: move_cmds,
        added: added_cmds.collect(),
        clear: false,
    };

    if !from.is_empty()
        && !to.is_empty()
        && diffs.removed.len() == from.len()
        && diffs.moved.is_empty()
    {
        diffs.clear = true;
    }

    diffs
}

fn remove_index(
    window_state: &mut WindowState,
    children: &mut [Option<(ViewId, Scope)>],
    index: usize,
) -> Option<()> {
    let (view_id, scope) = std::mem::take(&mut children[index])?;
    window_state.remove_view(view_id);
    scope.dispose();
    Some(())
}

pub(crate) fn apply_diff<T, VF>(
    view_id: ViewId,
    window_state: &mut WindowState,
    mut diff: Diff<T>,
    children: &mut Vec<Option<(ViewId, Scope)>>,
    view_fn: &VF,
) where
    VF: Fn(T) -> (Box<dyn View>, Scope),
{
    // Resize children if needed
    if diff.added.len().checked_sub(diff.removed.len()).is_some() {
        let target_size =
            children.len() + (diff.added.len() as isize - diff.removed.len() as isize) as usize;

        children.resize_with(target_size, || None);
    }

    // We need to hold a list of items which will be moved, and
    // we can only perform the move after all commands have run, otherwise,
    // we risk overwriting one of the values
    let mut items_to_move = Vec::with_capacity(diff.moved.len());

    // The order of cmds needs to be:
    // 1. Clear
    // 2. Removed
    // 3. Moved
    // 4. Add
    if diff.clear {
        // The rows' layout nodes are the stack's only layout children (set_children_ids below).
        let node = view_id.state().borrow().layout_id;
        let _ = view_id.taffy().borrow_mut().remove_children_range(node, ..);
        for i in 0..children.len() {
            remove_index(window_state, children, i);
        }
        diff.removed.clear();
    }

    for DiffOpRemove { at } in diff.removed {
        remove_index(window_state, children, at);
    }

    for DiffOpMove { from, to } in diff.moved {
        let item = children[from].take().unwrap();
        items_to_move.push((to, item));
    }

    for DiffOpAdd { at, view } in diff.added {
        let new_child = view.map(view_fn);
        children[at] = new_child.map(|(view, scope)| {
            let id = view.id();
            id.set_view(view);
            id.set_parent(view_id);
            (id, scope)
        });
    }

    for (to, each_item) in items_to_move {
        children[to] = Some(each_item);
    }

    // Now, remove the holes that might have been left from removing
    // items
    children.retain(|c| c.is_some());

    let children_ids: Vec<ViewId> = children
        .iter()
        .filter_map(|c| Some(c.as_ref()?.0))
        .collect();
    view_id.set_children_ids(children_ids);
}

#[cfg(test)]
#[allow(deprecated)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::Rc;

    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
    use peniko::Brush;
    use peniko::color::palette;

    use super::dyn_stack;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::style::{Background, FontSize, NthChild, Style, TextColor};
    use crate::view::{AnyView, ParentView, View, ViewId};
    use crate::views::{Decorators, Empty, Stack, Tab, VirtualStack};
    use crate::{HasViewId, IntoView, style_class};

    style_class!(Item);

    #[derive(Clone)]
    struct Large(usize, #[expect(dead_code)] [u8; 4096]);

    /// The main thread of a program on Windows has a stack of 1 MB.
    #[test]
    fn a_list_of_large_items_needs_no_large_stack() {
        type List = fn(RwSignal<Vec<Large>>) -> AnyView;
        let lists: [(&str, List); 4] = [
            ("dyn_stack", |items| {
                dyn_stack(move || items.get(), |it| it.0, |_| Empty::new()).into_any()
            }),
            ("keyed_children", |items| {
                Stack::new()
                    .keyed_children(move || items.get(), |it| it.0, |_| Empty::new())
                    .into_any()
            }),
            ("Tab", |items| {
                Tab::new(|| Some(0), move || items.get(), |it| it.0, |_| Empty::new()).into_any()
            }),
            ("VirtualStack", |items| {
                VirtualStack::full(move || items, |it| it.0, |_| Empty::new())
                    .item_size_fixed(|| 10.0)
                    .into_any()
            }),
        ];
        for (name, list) in lists {
            let run = move || {
                let root = TestRoot::new();
                let large = |numbers: std::ops::Range<usize>| {
                    numbers.map(|n| Large(n, [0; 4096])).collect::<Vec<_>>()
                };
                let items = RwSignal::new(large(0..3));
                let list = list(items);
                let id = list.view_id();
                let view = Stack::new().children(list).style(|s| s.size(100, 100));
                let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
                harness.rebuild();
                items.set(large(2..12));
                harness.rebuild();
                assert!(!id.children().is_empty(), "{name}");
            };
            let thread = std::thread::Builder::new().stack_size(1 << 20);
            thread.spawn(run).unwrap().join().unwrap();
        }
    }

    /// The structural rules under test: first child red, last child blue text, even children
    /// at 20px.
    fn structural(s: Style) -> Style {
        s.first_child(|s| s.background(palette::css::RED))
            .last_child(|s| s.color(palette::css::BLUE))
            .nth_child(NthChild::even(), |s| s.font_size(20.0))
    }

    fn base(s: Style) -> Style {
        s.background(palette::css::GRAY).font_size(14.0)
    }

    /// A keyed list of the given items; `class_rule` puts the structural rules on the list's
    /// class rule instead of each item.
    fn list(
        items: RwSignal<Vec<u32>>,
        class_rule: bool,
        selected: bool,
    ) -> (HeadlessHarness, Rc<RefCell<HashMap<u32, ViewId>>>) {
        let root = TestRoot::new();
        let ids = Rc::new(RefCell::new(HashMap::new()));
        let record = ids.clone();
        let view = dyn_stack(
            move || items.get(),
            |item| *item,
            move |item| {
                let child = Empty::new().class(Item).style(move |s| {
                    let s = s.size(10.0, 10.0).set_selected(selected);
                    match (class_rule, selected) {
                        (true, _) => s,
                        (false, false) => structural(base(s)),
                        (false, true) => base(s).selected(structural),
                    }
                });
                record.borrow_mut().insert(item, child.view_id());
                child
            },
        )
        .style(move |s| {
            if class_rule {
                s.class(Item, |s| structural(base(s)))
            } else {
                s
            }
        })
        .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        (harness, ids)
    }

    fn assert_positions(
        harness: &HeadlessHarness,
        ids: &HashMap<u32, ViewId>,
        items: &[u32],
        step: &str,
    ) {
        for (i, item) in items.iter().enumerate() {
            let style = harness.computed_style(ids[item]);
            let first = i == 0;
            let last = i + 1 == items.len();
            let even = (i + 1) % 2 == 0;
            let background = if first {
                palette::css::RED
            } else {
                palette::css::GRAY
            };
            assert!(
                matches!(style.get(Background), Some(Brush::Solid(c)) if c == background),
                "{step}: item {item} at {i} has background {:?}",
                style.get(Background)
            );
            assert_eq!(
                style.get(TextColor) == Some(palette::css::BLUE),
                last,
                "{step}: item {item} at {i}, text colour {:?}",
                style.get(TextColor)
            );
            assert_eq!(
                style.get(FontSize),
                if even { 20.0 } else { 14.0 },
                "{step}: item {item} at {i}, font size"
            );
        }
    }

    fn run_steps(class_rule: bool, selected: bool) {
        let items = RwSignal::new(vec![1, 2, 3, 4]);
        let (mut harness, ids) = list(items, class_rule, selected);
        assert_positions(&harness, &ids.borrow(), &[1, 2, 3, 4], "built");
        for (step, next) in [
            ("insert at front", vec![0, 1, 2, 3, 4]),
            ("remove", vec![0, 1, 3, 4]),
            ("move last to first", vec![4, 0, 1, 3]),
            ("swap ends", vec![3, 0, 1, 4]),
            ("append", vec![3, 0, 1, 4, 5]),
            ("remove first", vec![0, 1, 4, 5]),
        ] {
            items.set(next.clone());
            harness.process_update_no_paint();
            assert_positions(&harness, &ids.borrow(), &next, step);
        }
    }

    #[test]
    fn structural_rules_follow_list_changes() {
        run_steps(false, false);
    }

    #[test]
    fn structural_rules_from_a_class_rule_follow_list_changes() {
        run_steps(true, false);
    }

    #[test]
    fn structural_rules_under_an_active_selector_follow_list_changes() {
        run_steps(false, true);
    }

    /// Replaces a list's row twice before the next update, so that the second row goes before
    /// its children are attached, and compares the children built with those cleaned up.
    fn replace_a_row_twice(row: impl Fn(Rc<dyn Fn() -> Empty>) -> Stack + 'static) {
        let root = TestRoot::new();
        let items = RwSignal::new(vec![1]);
        let (built, cleaned) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
        let (b, c) = (built.clone(), cleaned.clone());
        let view = dyn_stack(
            move || items.get(),
            |item| *item,
            move |item| {
                let (b, c) = (b.clone(), c.clone());
                row(Rc::new(move || {
                    let c = c.clone();
                    let child = Empty::new().on_cleanup(move || c.borrow_mut().push(item));
                    b.borrow_mut().push((item, child.view_id()));
                    child
                }))
            },
        )
        .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        items.set(vec![2]);
        items.set(vec![3]);
        harness.rebuild();
        let (left, there): (Vec<_>, Vec<_>) =
            built.borrow().iter().partition(|(item, _)| *item != 3);
        let left_items: Vec<_> = left.iter().map(|(item, _)| *item).collect();
        assert_eq!(*cleaned.borrow(), left_items);
        assert!(
            left.iter().all(|(_, id)| !id.is_valid()),
            "views stay stored"
        );
        assert!(there.len() == 1 && there[0].1.is_valid());
        let leaving = crate::view::VIEW_STORAGE.with_borrow(|s| s.leaving.len());
        assert_eq!(leaving, 0, "removed views are still leaving");
    }

    #[test]
    fn a_row_replaced_before_its_children_are_attached_is_cleaned_up() {
        replace_a_row_twice(|child| Stack::new().children(child()));
        replace_a_row_twice(|child| Stack::new().children(Stack::new().children(child())));
    }

    #[test]
    fn a_row_replaced_before_its_reactive_children_are_built_leaves_none() {
        replace_a_row_twice(|child| Stack::new().children(move || child()));
        replace_a_row_twice(|child| Stack::new().children_from(|| (), move |_| [child()]));
        replace_a_row_twice(|child| {
            Stack::new().keyed_children(|| [0], |key| *key, move |_| child())
        });
    }

    /// A view that counts its style passes.
    struct Counted {
        id: ViewId,
        styled: Rc<Cell<u32>>,
    }

    impl View for Counted {
        fn id(&self) -> ViewId {
            self.id
        }

        fn style_pass(&mut self, _cx: &mut crate::style::StyleCx<'_>) {
            self.styled.set(self.styled.get() + 1);
        }
    }

    #[test]
    fn a_list_change_restyles_no_child_without_structural_rules() {
        let items = RwSignal::new(vec![1, 2, 3]);
        let counts: Rc<RefCell<HashMap<u32, Rc<Cell<u32>>>>> = Rc::default();
        let record = counts.clone();
        let root = TestRoot::new();
        let view = dyn_stack(
            move || items.get(),
            |item| *item,
            move |item| {
                let styled = Rc::new(Cell::new(0));
                record.borrow_mut().insert(item, styled.clone());
                Counted {
                    id: ViewId::new(),
                    styled,
                }
                .style(|s| s.size(10.0, 10.0).background(palette::css::GRAY))
            },
        );
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        for c in counts.borrow().values() {
            c.set(0);
        }
        items.set(vec![0, 3, 1, 2]);
        harness.process_update_no_paint();
        for item in [1, 2, 3] {
            assert_eq!(
                counts.borrow()[&item].get(),
                0,
                "existing item {item} was restyled"
            );
        }
        assert!(counts.borrow()[&0].get() >= 1, "the new item was styled");
    }

    /// A column of 10px items whose `:first-child` rule sits under hover.
    fn hover_list(
        items: RwSignal<Vec<u32>>,
    ) -> (HeadlessHarness, Rc<RefCell<HashMap<u32, ViewId>>>) {
        let root = TestRoot::new();
        let ids = Rc::new(RefCell::new(HashMap::new()));
        let record = ids.clone();
        let view = dyn_stack(
            move || items.get(),
            |item| *item,
            move |item| {
                let child = Empty::new().style(|s| {
                    base(s)
                        .size(10.0, 10.0)
                        .hover(|s| s.first_child(|s| s.background(palette::css::RED)))
                });
                record.borrow_mut().insert(item, child.view_id());
                child
            },
        )
        .style(|s| s.flex_col());
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        (harness, ids)
    }

    fn is_red(harness: &HeadlessHarness, id: ViewId) -> bool {
        matches!(
            harness.computed_style(id).get(Background),
            Some(Brush::Solid(c)) if c == palette::css::RED
        )
    }

    #[test]
    fn a_hover_first_child_rule_applies_when_hovered_after_a_move_to_first() {
        let items = RwSignal::new(vec![1, 2, 3]);
        let (mut harness, ids) = hover_list(items);
        let item = ids.borrow()[&3];
        items.set(vec![3, 1, 2]);
        harness.process_update_no_paint();
        harness.pointer_move(5.0, 5.0);
        harness.process_update_no_paint();
        assert!(
            harness.is_hovered(item),
            "the pointer is over the moved item"
        );
        assert!(is_red(&harness, item), "hovered at first, without the rule");
    }

    #[test]
    fn a_hover_first_child_rule_is_gone_when_hovered_after_a_move_off_first() {
        let items = RwSignal::new(vec![1, 2, 3]);
        let (mut harness, ids) = hover_list(items);
        let item = ids.borrow()[&1];
        harness.pointer_move(5.0, 5.0);
        harness.process_update_no_paint();
        assert!(is_red(&harness, item), "hovered while first");
        items.set(vec![2, 1, 3]);
        harness.process_update_no_paint();
        harness.pointer_move(300.0, 300.0);
        harness.process_update_no_paint();
        harness.pointer_move(5.0, 15.0);
        harness.process_update_no_paint();
        assert!(
            harness.is_hovered(item),
            "the pointer is over the moved item"
        );
        assert!(!is_red(&harness, item), "hovered at second, with the rule");
    }

    /// A column of 10-high rows, one per item, with each item's view recorded.
    fn column(
        items: RwSignal<Vec<u32>>,
    ) -> (HeadlessHarness, ViewId, Rc<RefCell<HashMap<u32, ViewId>>>) {
        let root = TestRoot::new();
        let ids = Rc::new(RefCell::new(HashMap::new()));
        let record = ids.clone();
        let view = dyn_stack(
            move || items.get(),
            |item| *item,
            move |item| {
                let row = Empty::new().style(|s| s.width_full().height(10.0));
                record.borrow_mut().insert(item, row.view_id());
                row
            },
        )
        .style(|s| s.flex_col().width_full())
        .into_view();
        let stack = view.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        (harness, stack, ids)
    }

    fn rects(ids: &HashMap<u32, ViewId>, items: &[u32]) -> Vec<peniko::kurbo::Rect> {
        items.iter().map(|item| ids[item].visual_rect()).collect()
    }

    #[test]
    fn clearing_a_list_takes_no_row_out_of_the_stack_one_by_one() {
        for (what, next) in [("emptied", vec![]), ("replaced", (100..120).collect())] {
            let items = RwSignal::new((0..20).collect::<Vec<u32>>());
            let (mut harness, _, _) = column(items);
            let before = crate::window::state::layout_nodes_taken_from_a_parent();
            items.set(next);
            harness.process_update_no_paint();
            assert_eq!(
                crate::window::state::layout_nodes_taken_from_a_parent() - before,
                0,
                "{what}: rows whose layout node was taken out of the stack's child list one by one"
            );
        }
    }

    #[test]
    fn a_cleared_list_leaves_none_of_its_rows_behind_and_lays_out_restored_rows_as_before() {
        let all: Vec<u32> = (0..20).collect();
        let items = RwSignal::new(all.clone());
        let (mut harness, stack, ids) = column(items);
        let built = rects(&ids.borrow(), &all);
        let rows: Vec<ViewId> = all.iter().map(|item| ids.borrow()[item]).collect();
        let row_elements: Vec<_> = rows.iter().map(|row| row.element_id()).collect();
        let taffy = stack.taffy();
        let nodes_built = taffy.borrow().total_node_count();

        items.set(vec![]);
        harness.process_update_no_paint();
        let stack_node = stack.state().borrow().layout_id;
        assert_eq!(
            taffy.borrow().children(stack_node).map(|c| c.len()).ok(),
            Some(0),
            "the stack's layout children after clearing"
        );
        assert_eq!(
            taffy.borrow().total_node_count(),
            nodes_built - rows.len(),
            "each cleared row's layout node is gone from the layout tree"
        );
        let box_tree = stack.box_tree();
        for element in &row_elements {
            assert!(
                box_tree.borrow().element_meta(element.0).is_none(),
                "a cleared row's box-tree node remains"
            );
        }

        ids.borrow_mut().clear();
        items.set(all.clone());
        harness.process_update_no_paint();
        assert_eq!(
            rects(&ids.borrow(), &all),
            built,
            "rows restored after a clear are laid out as when built"
        );
        assert_eq!(taffy.borrow().total_node_count(), nodes_built);
    }

    #[test]
    fn replacing_every_row_leaves_only_the_new_rows_in_order() {
        let items = RwSignal::new((0..20).collect::<Vec<u32>>());
        let (mut harness, stack, ids) = column(items);
        let old_elements: Vec<_> = (0..20)
            .map(|item| ids.borrow()[&item].element_id())
            .collect();
        let taffy = stack.taffy();
        let nodes_built = taffy.borrow().total_node_count();

        let new: Vec<u32> = (100..120).collect();
        items.set(new.clone());
        harness.process_update_no_paint();
        let new_rows: Vec<ViewId> = new.iter().map(|item| ids.borrow()[item]).collect();
        let stack_node = stack.state().borrow().layout_id;
        let new_nodes: Vec<_> = new_rows
            .iter()
            .map(|row| row.state().borrow().layout_id)
            .collect();
        assert_eq!(
            taffy.borrow().children(stack_node).ok(),
            Some(new_nodes),
            "the stack's layout children are the new rows, in order"
        );
        let box_tree = stack.box_tree();
        let new_elements: Vec<_> = new_rows.iter().map(|row| row.element_id().0).collect();
        assert_eq!(
            box_tree.borrow().child_nodes(stack.element_id().0),
            new_elements,
            "the stack's box children are the new rows, in order"
        );
        for element in &old_elements {
            assert!(
                box_tree.borrow().element_meta(element.0).is_none(),
                "a replaced row's box-tree node remains"
            );
        }
        assert_eq!(
            taffy.borrow().total_node_count(),
            nodes_built,
            "the replaced rows' layout nodes are gone and the new rows' are in"
        );
    }

    #[test]
    fn removals_that_keep_rows_and_reorders_lay_the_rest_out_as_before() {
        let items = RwSignal::new((0..6).collect::<Vec<u32>>());
        let (mut harness, _, ids) = column(items);
        let row =
            |i: usize| peniko::kurbo::Rect::new(0.0, 10.0 * i as f64, 400.0, 10.0 * (i + 1) as f64);
        for (step, next, removed) in [
            ("remove two", vec![0, 2, 3, 5], 2),
            ("reorder", vec![5, 3, 2, 0], 0),
            ("remove all but one", vec![3], 3),
        ] {
            let before = crate::window::state::layout_nodes_taken_from_a_parent();
            items.set(next.clone());
            harness.process_update_no_paint();
            let expected: Vec<_> = (0..next.len()).map(row).collect();
            assert_eq!(rects(&ids.borrow(), &next), expected, "{step}");
            assert_eq!(
                crate::window::state::layout_nodes_taken_from_a_parent() - before,
                removed,
                "{step}: each removed row is still taken out of the stack on its own"
            );
        }
    }

    #[test]
    fn repeated_keys_in_keyed_children_dyn_stack_and_tab_update_without_dropping_rows() {
        type List =
            fn(RwSignal<Vec<&'static str>>, Rc<RefCell<HashMap<ViewId, &'static str>>>) -> AnyView;
        let lists: [(&str, List); 3] = [
            ("keyed_children", |items, labels| {
                Stack::new()
                    .keyed_children(
                        move || items.get(),
                        |line| *line,
                        move |line| {
                            let row = Empty::new().style(|s| s.size(10.0, 10.0));
                            labels.borrow_mut().insert(row.id(), line);
                            row
                        },
                    )
                    .into_any()
            }),
            ("dyn_stack", |items, labels| {
                dyn_stack(
                    move || items.get(),
                    |line| *line,
                    move |line| {
                        let row = Empty::new().style(|s| s.size(10.0, 10.0));
                        labels.borrow_mut().insert(row.id(), line);
                        row
                    },
                )
                .into_any()
            }),
            ("Tab", |items, labels| {
                Tab::new(
                    || Some(0),
                    move || items.get(),
                    |line| *line,
                    move |line| {
                        let row = Empty::new().style(|s| s.size(10.0, 10.0));
                        labels.borrow_mut().insert(row.id(), line);
                        row
                    },
                )
                .into_any()
            }),
        ];

        for (name, build) in lists {
            let root = TestRoot::new();
            let items = RwSignal::new(vec!["a", "a", "b", "c", "d"]);
            let labels: Rc<RefCell<HashMap<ViewId, &'static str>>> = Rc::default();
            let list = build(items, labels.clone());
            let id = list.view_id();
            let mut harness = HeadlessHarness::new_with_size(root, list, 100.0, 100.0);
            harness.rebuild();

            let current = || {
                let map = labels.borrow();
                id.children()
                    .into_iter()
                    .map(|child| map[&child])
                    .collect::<Vec<_>>()
            };
            assert_eq!(current(), vec!["a", "a", "b", "c", "d"], "{name} initial");

            for next in [
                vec!["a", "a", "b", "c", "d", "e"],
                vec!["a", "b", "c"],
                vec!["a", "a", "a"],
                vec!["d", "a", "d", "a"],
                vec![],
                vec!["a", "a"],
            ] {
                items.set(next.clone());
                harness.rebuild();
                assert_eq!(current(), next, "{name} updated to {next:?}");
            }
        }
    }
}
