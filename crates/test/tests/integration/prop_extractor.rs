//! A view outside floem declares a prop extractor and reads it in its style pass.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use floem::context::StyleCx;
use floem::prelude::*;
use floem::style::{PropExtractorExt, Transition};
use floem::{ViewId, prop, prop_extractor};
use floem_test::prelude::*;

prop!(pub Tint: f64 {} = 0.0);

prop_extractor! {
    TintStyle {
        tint: Tint,
    }
}

struct TintView {
    id: ViewId,
    style: TintStyle,
    seen: Rc<Cell<f64>>,
}

impl View for TintView {
    fn id(&self) -> ViewId {
        self.id
    }

    fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
        self.style.read(cx);
        self.seen.set(self.style.tint());
    }
}

#[test]
fn extractor_declared_outside_floem_reads_the_view_style() {
    let root = TestRoot::new();
    let tint = RwSignal::new(1.0);
    let seen = Rc::new(Cell::new(f64::NAN));
    let view = TintView {
        id: ViewId::new(),
        style: TintStyle::default(),
        seen: seen.clone(),
    }
    .style(move |s| s.size(10.0, 10.0).set(Tint, tint.get()));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();
    assert_eq!(seen.get(), 1.0, "first style pass");

    tint.set(2.5);
    harness.rebuild();
    assert_eq!(seen.get(), 2.5, "style pass after the style changed");
}

#[derive(Clone, Copy, Debug)]
enum ReadWith {
    Read,
    ReadFor,
    ReadStyle,
    ReadStyleFor,
}

/// Reads its extractor with one of [`PropExtractorExt`]'s methods on each style pass and
/// records the changed flag each read returns.
struct ReadingView {
    id: ViewId,
    with: ReadWith,
    style: TintStyle,
    changed: Rc<RefCell<Vec<bool>>>,
}

impl View for ReadingView {
    fn id(&self) -> ViewId {
        self.id
    }

    fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
        let target = self.id.get_element_id();
        let changed = match self.with {
            ReadWith::Read => self.style.read(cx),
            ReadWith::ReadFor => self.style.read_for(cx, target),
            ReadWith::ReadStyle => {
                let style = cx.direct_style().clone();
                self.style.read_style(cx, &style)
            }
            ReadWith::ReadStyleFor => {
                let style = cx.direct_style().clone();
                self.style.read_style_for(cx, &style, target)
            }
        };
        self.changed.borrow_mut().push(changed);
    }
}

/// A view styled with `Tint` from `tint` and a width from `width`, with a transition on
/// `Tint` when `transition` is set.
fn reading_view(
    with: ReadWith,
    tint: RwSignal<f64>,
    width: RwSignal<f64>,
    transition: bool,
) -> (impl IntoView, Rc<RefCell<Vec<bool>>>) {
    let changed = Rc::new(RefCell::new(Vec::new()));
    let view = ReadingView {
        id: ViewId::new(),
        with,
        style: TintStyle::default(),
        changed: changed.clone(),
    }
    .style(move |s| {
        s.size(width.get(), 10.0)
            .set(Tint, tint.get())
            .apply_if(transition, |s| {
                s.transition(Tint, Transition::linear(Duration::from_millis(200)))
            })
    });
    (view, changed)
}

#[test]
fn each_read_returns_whether_a_value_changed() {
    for with in [
        ReadWith::Read,
        ReadWith::ReadFor,
        ReadWith::ReadStyle,
        ReadWith::ReadStyleFor,
    ] {
        let root = TestRoot::new();
        let tint = RwSignal::new(1.0);
        let width = RwSignal::new(10.0);
        let (view, changed) = reading_view(with, tint, width, false);
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        assert_eq!(
            changed.borrow_mut().drain(..).next(),
            Some(true),
            "{with:?}: the first read takes the tint from its default"
        );

        width.set(20.0);
        harness.rebuild();
        let reads = changed.borrow_mut().drain(..).collect::<Vec<_>>();
        assert!(
            !reads.is_empty() && reads.iter().all(|changed| !changed),
            "{with:?}: a restyle that leaves the tint alone reports no change, got {reads:?}"
        );

        tint.set(2.0);
        harness.rebuild();
        let reads = changed.borrow_mut().drain(..).collect::<Vec<_>>();
        assert_eq!(
            reads.first(),
            Some(&true),
            "{with:?}: a restyle that changes the tint reports it, got {reads:?}"
        );
    }
}

#[test]
fn each_read_requests_the_transition_it_starts() {
    for with in [
        ReadWith::Read,
        ReadWith::ReadFor,
        ReadWith::ReadStyle,
        ReadWith::ReadStyleFor,
    ] {
        let root = TestRoot::new();
        let tint = RwSignal::new(1.0);
        let width = RwSignal::new(10.0);
        let (view, _changed) = reading_view(with, tint, width, true);
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.rebuild();
        assert!(
            !harness.has_scheduled_updates(),
            "{with:?}: no update is scheduled before the tint changes"
        );

        tint.set(2.0);
        harness.rebuild();
        assert!(
            harness.has_scheduled_updates(),
            "{with:?}: the transition the read started schedules the next frame"
        );
    }
}
