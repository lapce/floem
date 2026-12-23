//! What a scroll view tells of the part of its content that shows.

use std::cell::RefCell;
use std::rc::Rc;

use floem::kurbo::{Point, Rect, Size};
use floem::prelude::*;
use floem_test::prelude::*;
use serial_test::serial;

struct Scrolled {
    harness: HeadlessHarness,
    told: Rc<RefCell<Vec<Rect>>>,
    size: RwSignal<Size>,
    to: RwSignal<Option<Point>>,
}

impl Scrolled {
    /// A scroll of 100 by 50 over content of 300 by 400, with what it tells while it is built.
    fn new() -> (Self, Vec<Rect>) {
        let told = Rc::new(RefCell::new(Vec::new()));
        let mut signals = None;
        let harness = HeadlessHarness::open(
            |_| {
                let size = RwSignal::new(Size::new(100.0, 50.0));
                let to = RwSignal::new(None);
                signals = Some((size, to));
                let told = told.clone();
                Scroll::new(Empty::new().style(|s| s.size(300.0, 400.0).flex_shrink(0.0_f32)))
                    .scroll_to(move || to.get())
                    .on_scroll(move |part| told.borrow_mut().push(part))
                    .style(move |s| s.size(size.get().width, size.get().height))
            },
            Size::new(600.0, 600.0),
        );
        let (size, to) = signals.expect("the view was made");
        let mut scrolled = Scrolled {
            harness,
            told,
            size,
            to,
        };
        scrolled.harness.rebuild();
        let first = scrolled.told.take();
        (scrolled, first)
    }

    fn told(&mut self) -> Vec<Rect> {
        self.harness.rebuild();
        self.told.take()
    }
}

#[test]
#[serial]
fn on_scroll_runs_once_for_each_change_of_the_part_that_shows() {
    let (mut s, first) = Scrolled::new();
    assert_eq!(
        first,
        [Rect::new(0.0, 0.0, 100.0, 50.0)],
        "the first layout"
    );

    s.harness.scroll_down(10.0, 10.0, 30.0);
    assert_eq!(s.told(), [Rect::new(0.0, 30.0, 100.0, 80.0)], "a scroll");
    assert_eq!(s.told(), [], "nothing new");

    s.size.set(Size::new(120.0, 60.0));
    assert_eq!(s.told(), [Rect::new(0.0, 30.0, 120.0, 90.0)], "a resize");

    s.size.set(Size::new(100.0, 80.0));
    s.to.set(Some(Point::new(20.0, 100.0)));
    assert_eq!(
        s.told(),
        [Rect::new(20.0, 100.0, 120.0, 180.0)],
        "a resize and a scroll at once"
    );

    s.to.set(Some(Point::new(200.0, 320.0)));
    assert_eq!(s.told(), [Rect::new(200.0, 320.0, 300.0, 400.0)], "the end");
    s.size.set(Size::new(150.0, 100.0));
    assert_eq!(
        s.told(),
        [Rect::new(150.0, 300.0, 300.0, 400.0)],
        "a resize at the end, which moves the content too"
    );

    s.harness.scroll_down(10.0, 10.0, 30.0);
    assert_eq!(s.told(), [], "a scroll with nowhere to go");
}

#[test]
#[serial]
fn the_part_that_shows_is_as_large_as_the_scroll_view_inside_its_padding() {
    let told = Rc::new(RefCell::new(Vec::new()));
    let mut harness = HeadlessHarness::open(
        |_| {
            let told = told.clone();
            Scroll::new(Empty::new().style(|s| s.size(300.0, 400.0).flex_shrink(0.0_f32)))
                .on_scroll(move |part| told.borrow_mut().push(part))
                .style(|s| s.size(100.0, 50.0).padding(5.0).border(1.0))
        },
        Size::new(600.0, 600.0),
    );
    harness.rebuild();
    assert_eq!(told.take(), [Rect::new(0.0, 0.0, 88.0, 38.0)]);
}
