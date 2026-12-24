//! A view outside floem that sizes itself with a measure function on its own layout node.

use floem::ParentView;
use std::{cell::RefCell, rc::Rc};

use floem::headless::{HeadlessHarness, TestRoot};
use floem::taffy;
use floem::view::{
    BaselineFn, FinalizeFn, LayoutNodeCx, LayoutTree, MeasureFn, MeasureFnCx, View, ViewId,
};
use floem::views::{Decorators, Empty, Stack};
use floem::{HasViewId, IntoView};

/// What the measured view's functions saw.
#[derive(Default)]
struct Seen {
    parent_width: Option<Option<f32>>,
    /// The leaf input's known width and the available width of each layout pass measure.
    layout_pass_widths: Vec<(Option<f32>, taffy::AvailableSpace)>,
    finalized: Option<taffy::Size<f32>>,
}

/// A leaf whose content covers the area of `content` and wraps to fit a narrower definite
/// available width, with its baseline `baseline` below its content top.
struct Measured {
    id: ViewId,
}

impl Measured {
    fn new(content: taffy::Size<f32>, baseline: f32, seen: Rc<RefCell<Seen>>) -> Self {
        let id = ViewId::new();
        let measure_seen = seen.clone();
        let measure: Box<MeasureFn> = Box::new(
            move |_known,
                  available: taffy::Size<taffy::AvailableSpace>,
                  node,
                  _style: &taffy::Style,
                  cx: &mut MeasureFnCx| {
                cx.needs_finalization(node);
                let mut seen = measure_seen.borrow_mut();
                let input = cx.leaf_input();
                seen.parent_width = input.map(|input| input.parent_size.width);
                if let Some(input) = input
                    && input.run_mode == taffy::RunMode::PerformLayout
                {
                    seen.layout_pass_widths
                        .push((input.known_dimensions.width, available.width));
                }
                let width = match available.width {
                    taffy::AvailableSpace::Definite(width) => width.min(content.width),
                    _ => content.width,
                };
                taffy::Size {
                    width,
                    height: content.width * content.height / width,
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

/// Lays the view `build` makes out alone at the top left of a 300 by 300 window and returns
/// its size.
fn laid_out_size<V: View + 'static>(build: impl FnOnce() -> V) -> (f64, f64) {
    let root = TestRoot::new();
    let view = build();
    let id = view.id();
    let view = Stack::new()
        .children((view,))
        .style(|s| s.items_start().size(300.0, 300.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();
    let rect = harness.layout_rect_in_parent(id);
    (rect.width(), rect.height())
}

#[test]
fn a_measured_view_is_as_big_as_its_measure_at_an_auto_size() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let view = || Measured::new(CONTENT, 15.0, seen);
    assert_eq!(
        laid_out_size(view),
        (80.0, 20.0),
        "an auto-sized measured view takes its measured 80 by 20"
    );
}

#[test]
fn a_style_width_is_given_to_the_measure_which_picks_the_height() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let view = || Measured::new(CONTENT, 15.0, seen.clone()).style(|s| s.width(50.0));
    assert_eq!(
        laid_out_size(view),
        (50.0, 32.0),
        "80 by 20 of content wrapped to the styled width of 50 is 32 high"
    );
    let widths = seen.borrow().layout_pass_widths.clone();
    assert!(
        !widths.is_empty()
            && widths
                .iter()
                .all(|w| *w == (Some(50.0), taffy::AvailableSpace::Definite(50.0))),
        "the layout pass measure knows the styled width of 50, saw {widths:?}"
    );
}

#[test]
fn the_measure_reads_its_width_constraint_from_the_leaf_input() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let root = TestRoot::new();
    let view = Measured::new(CONTENT, 15.0, seen.clone());
    let view = Stack::new()
        .children((view,))
        .style(|s| s.items_start().width(150.0).height(300.0));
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
    let view = || Measured::new(CONTENT, 15.0, seen.clone()).style(|s| s.padding(5.0));
    let size = laid_out_size(view);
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
    let view = Stack::horizontal()
        .children([measured.into_any(), block.into_any()])
        .style(|s| s.items_baseline());
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();
    let ys = (
        harness.layout_rect_in_parent(measured_id).y0,
        harness.layout_rect_in_parent(block_id).y0,
    );
    assert_eq!(
        ys,
        (15.0, 0.0),
        "a view with its baseline 15 down sits 15 below a 30 high box whose baseline is its bottom"
    );
}
