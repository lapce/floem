//! A view outside floem declares a prop extractor and reads it in its style pass.

use std::cell::Cell;
use std::rc::Rc;

use floem::context::StyleCx;
use floem::prelude::*;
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
