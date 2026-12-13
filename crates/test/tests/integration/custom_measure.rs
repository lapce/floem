//! A view outside floem that sizes itself with a measure function on its own layout node.

use std::{cell::RefCell, rc::Rc};

use floem::headless::{HeadlessHarness, TestRoot};
use floem::taffy;
use floem::view::{
    BaselineFn, FinalizeFn, LayoutNodeCx, LayoutTree, MeasureCx, MeasureFn, View, ViewId,
};
use floem::views::{Decorators, Empty, Stack};
use floem::{HasViewId, IntoView};

/// What the measured view's functions saw.
#[derive(Default)]
struct Seen {
    parent_width: Option<Option<f32>>,
    finalized: Option<taffy::Size<f32>>,
}

/// A leaf whose content is `content` big and whose baseline is `baseline` below its content top.
struct Measured {
    id: ViewId,
}

impl Measured {
    fn new(content: taffy::Size<f32>, baseline: f32, seen: Rc<RefCell<Seen>>) -> Self {
        let id = ViewId::new();
        let measure_seen = seen.clone();
        let measure: Box<MeasureFn> = Box::new(
            move |known: taffy::Size<Option<f32>>,
                  _available,
                  node,
                  _style: &taffy::Style,
                  cx: &mut MeasureCx| {
                cx.needs_finalization(node);
                measure_seen.borrow_mut().parent_width =
                    cx.leaf_input().map(|input| input.parent_size.width);
                taffy::Size {
                    width: known.width.unwrap_or(content.width),
                    height: known.height.unwrap_or(content.height),
                }
            },
        );
        let finalize: Box<FinalizeFn> = Box::new(move |_node, layout: &taffy::Layout| {
            seen.borrow_mut().finalized = Some(layout.size);
        });
        let baseline: Box<BaselineFn> = Box::new(move |_style, _content| baseline);
        let node = id.taffy_node();
        let taffy: Rc<RefCell<LayoutTree>> = id.taffy();
        taffy
            .borrow_mut()
            .set_node_context(
                node,
                Some(LayoutNodeCx::Custom {
                    measure,
                    finalize: Some(finalize),
                    baseline: Some(baseline),
                }),
            )
            .unwrap();
        Self { id }
    }
}

impl View for Measured {
    fn id(&self) -> ViewId {
        self.id
    }
}

const CONTENT: taffy::Size<f32> = taffy::Size {
    width: 80.0,
    height: 20.0,
};

/// Lays `view` out alone at the top left of a 300 by 300 window and returns its size.
fn laid_out_size(view: impl IntoView + 'static, id: ViewId) -> (f64, f64) {
    let root = TestRoot::new();
    let view = Stack::new((view,)).style(|s| s.items_start().size(300.0, 300.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();
    let rect = harness.get_layout_rect(id);
    (rect.width(), rect.height())
}

#[test]
fn a_measured_view_is_as_big_as_its_measure_at_an_auto_size() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let view = Measured::new(CONTENT, 15.0, seen);
    let id = view.view_id();
    assert_eq!(
        laid_out_size(view, id),
        (80.0, 20.0),
        "an auto-sized measured view takes its measured 80 by 20"
    );
}

#[test]
fn a_measured_view_takes_a_fixed_size_over_its_measure() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let view = Measured::new(CONTENT, 15.0, seen).style(|s| s.size(50.0, 40.0));
    let id = view.view_id();
    assert_eq!(
        laid_out_size(view, id),
        (50.0, 40.0),
        "a measured view styled 50 by 40 is 50 by 40"
    );
}

#[test]
fn the_measure_reads_its_width_constraint_from_the_leaf_input() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let root = TestRoot::new();
    let view = Measured::new(CONTENT, 15.0, seen.clone());
    let view = Stack::new((view,)).style(|s| s.items_start().width(150.0).height(300.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();
    assert_eq!(
        seen.borrow().parent_width,
        Some(Some(150.0)),
        "the measure inside a 150 wide parent reads that width from its leaf input"
    );
}

#[test]
fn asking_for_finalization_calls_finalize_with_the_final_layout() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let view = Measured::new(CONTENT, 15.0, seen.clone()).style(|s| s.padding(5.0));
    let id = view.view_id();
    let size = laid_out_size(view, id);
    assert_eq!(size, (90.0, 30.0), "80 by 20 content with 5 of padding");
    assert_eq!(
        seen.borrow().finalized,
        Some(taffy::Size {
            width: 90.0,
            height: 30.0
        }),
        "finalize sees the 90 by 30 layout"
    );
}

#[test]
fn the_baseline_function_puts_the_view_on_a_baseline_row_s_line() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let root = TestRoot::new();
    let measured = Measured::new(CONTENT, 15.0, seen);
    let measured_id = measured.view_id();
    let block = Empty::new().style(|s| s.size(30.0, 30.0));
    let block_id = block.view_id();
    let view = Stack::horizontal_from_iter([measured.into_any(), block.into_any()])
        .style(|s| s.items_baseline());
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();
    let ys = (
        harness.get_layout_rect(measured_id).y0,
        harness.get_layout_rect(block_id).y0,
    );
    assert_eq!(
        ys,
        (15.0, 0.0),
        "a view with its baseline 15 down sits 15 below a 30 high box whose baseline is its bottom"
    );
}
