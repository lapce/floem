//! What a view written outside floem has: where it is, its size from its content, and the time.

use std::{cell::RefCell, rc::Rc, time::Duration};

use floem::{
    Instant,
    context::StyleCx,
    headless::{HeadlessHarness, TestRoot},
    kurbo::{Affine, Point, Rect, Size, Vec2},
    prelude::*,
    prop_extractor,
    style::{FontSize, Style},
    taffy::{self, Display, FlexDirection},
    view::{AvailableSpace, LayoutNodeCx, MeasureCx, MeasureFn, ViewId},
};

const LONG: f64 = 130.0;
const LINE: f64 = 10.0;

/// The size of a line [`LONG`] long, broken to fit `width`.
fn wrapped(width: f64) -> Size {
    let width = width.clamp(1.0, LONG);
    Size::new(width, (LONG / width).ceil() * LINE)
}

/// How a view gives its size.
#[derive(Clone, Copy, Debug, PartialEq)]
enum By {
    Measure,
    Closure,
}

struct Text {
    id: ViewId,
    by: By,
}

impl Text {
    fn new(by: By) -> Self {
        let id = ViewId::new();
        if by == By::Closure {
            let measure: Box<MeasureFn> = Box::new(|known, available, _, style, cx| {
                use taffy::ResolveOrZero;
                let across = cx.leaf_input().unwrap().parent_size.width;
                let inset = style.padding.resolve_or_zero(across, |_, _| 0.0)
                    + style.border.resolve_or_zero(across, |_, _| 0.0);
                let width = match (known.width, available.width) {
                    (Some(width), _) => f64::from(width - inset.horizontal_axis_sum()),
                    (None, taffy::AvailableSpace::Definite(width)) => f64::from(width),
                    (None, taffy::AvailableSpace::MinContent) => LINE,
                    (None, taffy::AvailableSpace::MaxContent) => LONG,
                };
                let size = wrapped(width);
                taffy::Size {
                    width: size.width as f32,
                    height: size.height as f32,
                }
            });
            let node = id.taffy_node();
            let cx = LayoutNodeCx::Custom {
                measure,
                finalize: None,
                baseline: None,
            };
            let _ = id.taffy().borrow_mut().set_node_context(node, Some(cx));
        }
        Self { id, by }
    }
}

impl View for Text {
    fn id(&self) -> ViewId {
        self.id
    }

    fn measure(&mut self, cx: &mut MeasureCx) -> Option<Size> {
        assert_eq!(self.by, By::Measure, "a view with a closure is not asked");
        let width = match (cx.width(), cx.available_width()) {
            (Some(width), _) | (None, AvailableSpace::Definite(width)) => width,
            (None, AvailableSpace::MinContent) => LINE,
            (None, AvailableSpace::MaxContent) => LONG,
        };
        Some(wrapped(width))
    }
}

fn open(root: TestRoot, view: impl IntoView) -> HeadlessHarness {
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
    harness.settle().unwrap();
    harness
}

type Restyle = fn(Style) -> Style;

const PARENTS: [(&str, Restyle); 5] = [
    ("a row", |s| s.width(300.0).height(200.0)),
    ("a row that does not stretch", |s| {
        s.width(300.0).height(200.0).items_start()
    }),
    ("a column", |s| {
        s.width(300.0)
            .height(200.0)
            .flex_direction(FlexDirection::Column)
    }),
    ("a narrow column with no height", |s| {
        s.width(90.0).flex_direction(FlexDirection::Column)
    }),
    ("a grid", |s| {
        s.width(300.0).height(200.0).display(Display::Grid)
    }),
];

const STYLES: [(&str, Restyle); 11] = [
    ("free", |s| s),
    ("a width", |s| s.width(60.0)),
    ("a height", |s| s.height(70.0)),
    ("both", |s| s.width(60.0).height(70.0)),
    ("a share of the width", |s| s.width(50.pct())),
    ("a maximum", |s| s.max_width(50.0)),
    ("a minimum", |s| s.min_width(170.0).min_height(55.0)),
    ("a width over its maximum", |s| {
        s.width(90.0).max_width(40.0)
    }),
    ("not stretched", |s| {
        s.align_self(taffy::AlignSelf::FLEX_START)
    }),
    ("growing", |s| s.flex_grow(1.0_f32)),
    ("wide in proportion", |s| {
        s.width(60.0).aspect_ratio(2.0_f32)
    }),
];

const INSETS: [(&str, Restyle); 3] = [
    ("nothing around", |s| s),
    ("a padding", |s| s.padding_horiz(7.0).padding_vert(3.0)),
    ("a padding and a border", |s| {
        s.padding(4.0).border(2.0).padding_left(5.pct())
    }),
];

#[test]
fn a_view_that_measures_is_laid_out_as_one_with_a_closure() {
    for (parent, in_parent) in PARENTS {
        for (style, styled) in STYLES {
            for (inset, inset_by) in INSETS {
                let rect = |by| {
                    let root = TestRoot::new();
                    let text = Text::new(by);
                    let id = text.id;
                    let view = text.style(move |s| inset_by(styled(s)));
                    let _harness = open(root, Stack::new().children(view).style(in_parent));
                    id.layout_rect_in_parent()
                };
                assert_eq!(
                    rect(By::Measure),
                    rect(By::Closure),
                    "{style} with {inset} in {parent}"
                );
            }
        }
    }
}

#[test]
fn a_view_that_measures_has_the_size_of_its_content_and_what_is_around_it() {
    let size = |styled: Restyle| {
        let root = TestRoot::new();
        let text = Text::new(By::Measure);
        let id = text.id;
        let parent = Stack::new()
            .children(text.style(styled))
            .style(|s| s.width(300.0).items_start());
        let _harness = open(root, parent);
        let size = id.size().unwrap();
        (size.width, size.height)
    };
    assert_eq!(size(|s| s), (130.0, 10.0));
    assert_eq!(size(|s| s.padding(4.0).border(1.0)), (140.0, 20.0));
    // 50 less 10 leaves 40 for 130: four lines.
    assert_eq!(size(|s| s.width(50.0).padding(5.0)), (50.0, 50.0));
    assert_eq!(size(|s| s.max_width(65.0)), (65.0, 20.0));
    assert_eq!(size(|s| s.width(26.0).height(9.0)), (26.0, 9.0));
}

/// What [`Asked`] was asked, and gives for an answer.
type Answers = Rc<RefCell<Vec<(Option<f64>, Option<f64>, AvailableSpace, AvailableSpace)>>>;

struct Asked {
    id: ViewId,
    asked: Answers,
    answer: Option<Size>,
}

impl View for Asked {
    fn id(&self) -> ViewId {
        self.id
    }

    fn measure(&mut self, cx: &mut MeasureCx) -> Option<Size> {
        self.asked.borrow_mut().push((
            cx.width(),
            cx.height(),
            cx.available_width(),
            cx.available_height(),
        ));
        self.answer
    }
}

impl ParentView for Asked {}

fn asked(answer: Option<Size>) -> (Asked, ViewId, Answers) {
    let (id, asked) = (ViewId::new(), Answers::default());
    let view = Asked {
        id,
        asked: asked.clone(),
        answer,
    };
    (view, id, asked)
}

#[test]
fn a_width_that_is_settled_is_known_in_every_pass_less_what_is_around_the_content() {
    let styles: [Restyle; 3] = [
        |s| s.width(100.0),
        |s| s.width(300.0).max_width(100.0),
        |s| s.width(10.0).min_width(100.0),
    ];
    for styled in styles {
        let root = TestRoot::new();
        let (view, _, asked) = asked(Some(Size::new(20.0, 20.0)));
        let view = view.style(move |s| styled(s).padding(10.0).border(5.0));
        let parent = Stack::vertical().children(view);
        let _harness = open(root, parent.style(|s| s.size(300.0, 300.0).items_start()));
        assert!(!asked.borrow().is_empty());
        for (width, _, available, _) in asked.borrow().iter() {
            assert_eq!(*width, Some(70.0));
            assert_eq!(*available, AvailableSpace::Definite(70.0));
        }
    }
}

#[test]
fn a_view_with_no_content_is_laid_out_as_one_with_content_of_no_size() {
    for (parent, in_parent) in PARENTS {
        for (style, styled) in STYLES {
            for (inset, inset_by) in INSETS {
                let rect = |answer| {
                    let root = TestRoot::new();
                    let (view, id, _) = asked(answer);
                    let view = view.style(move |s| inset_by(styled(s)));
                    let _harness = open(root, Stack::new().children(view).style(in_parent));
                    id.layout_rect_in_parent()
                };
                assert_eq!(
                    rect(None),
                    rect(Some(Size::ZERO)),
                    "{style} with {inset} in {parent}"
                );
            }
        }
    }
}

#[test]
fn a_view_with_children_is_not_asked() {
    let root = TestRoot::new();
    let (view, id, asked) = asked(Some(Size::new(90.0, 90.0)));
    let child = Empty::new().style(|s| s.size(30.0, 20.0));
    let view = view.children(child);
    let _harness = open(root, Stack::new().children(view).style(|s| s.items_start()));
    assert_eq!(id.size(), Some(Size::new(30.0, 20.0)));
    assert!(asked.borrow().is_empty());
}

#[test]
fn a_view_behind_a_pointer_still_measures() {
    type Wrap = fn(Asked) -> Box<dyn View>;
    let wraps: [(&str, Wrap); 3] = [
        ("into_any", |view| view.into_any()),
        ("into_any twice", |view| view.into_any().into_any()),
        ("a style between two", |view| {
            view.into_any().style(|s| s.margin(5.0)).into_any()
        }),
    ];
    for (name, wrap) in wraps {
        let root = TestRoot::new();
        let (view, id, _) = asked(Some(Size::new(30.0, 20.0)));
        let parent = Stack::new().children(wrap(view));
        let _harness = open(root, parent.style(|s| s.items_start()));
        assert_eq!(id.size(), Some(Size::new(30.0, 20.0)), "{name}");
    }
}

prop_extractor! { TextStyle { font_size: FontSize } }

/// As wide as ten and as high as one of its font size.
struct TenWide {
    id: ViewId,
    style: TextStyle,
}

impl View for TenWide {
    fn id(&self) -> ViewId {
        self.id
    }

    fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
        if self.style.read(cx) {
            let _ = self.id.mark_view_layout_dirty();
            self.id.request_layout();
        }
    }

    fn measure(&mut self, _cx: &mut MeasureCx) -> Option<Size> {
        let font_size = self.style.font_size();
        Some(Size::new(10.0 * font_size, font_size))
    }
}

#[test]
fn a_view_measures_with_the_font_size_its_style_pass_took() {
    let root = TestRoot::new();
    let font_size = RwSignal::new(12.0);
    let id = ViewId::new();
    let view = TenWide {
        id,
        style: Default::default(),
    }
    .style(move |s| s.font_size(font_size.get()));
    let parent = Stack::new().children(view).style(|s| s.items_start());
    let mut harness = open(root, parent);
    assert_eq!(id.size(), Some(Size::new(120.0, 12.0)));
    font_size.set(20.0);
    harness.settle().unwrap();
    assert_eq!(id.size(), Some(Size::new(200.0, 20.0)));
}

/// A box of 100 by 60 with 5 of padding and 2 of border, twice as large, at 20 and 20 in a page
/// with 10 of padding, which is scrolled by 15 in a view at 40 and 0.
#[test]
fn a_view_knows_where_it_is_by_name() {
    let root = TestRoot::new();
    let (id, page) = (ViewRef::new(), ViewRef::new());
    let scroll = ViewRef::new();
    let view = Empty::new().view_ref(id).style(|s| {
        s.size(100.0, 60.0)
            .margin(20.0)
            .padding(5.0)
            .border(2.0)
            .scale(200.pct())
            .flex_shrink(0.0_f32)
    });
    let page_view = Stack::vertical().children(view).view_ref(page);
    let page_view = page_view.style(|s| s.size(300.0, 600.0).padding(10.0).flex_shrink(0.0_f32));
    let scroll_view = Scroll::new(page_view)
        .view_ref(scroll)
        .style(|s| s.size(300.0, 100.0).margin_left(40.0));
    let mut harness = open(root, Stack::new().children(scroll_view));
    harness.scroll_down(100.0, 50.0, 15.0);
    harness.settle().unwrap();
    let id = id.get_untracked().unwrap();
    let rect = Rect::new;

    assert_eq!(id.local_rect(), rect(0.0, 0.0, 100.0, 60.0));
    assert_eq!(id.local_content_rect(), rect(7.0, 7.0, 93.0, 53.0));
    assert_eq!(id.layout_rect_in_parent(), rect(30.0, 30.0, 130.0, 90.0));
    assert_eq!(id.content_rect_in_parent(), rect(37.0, 37.0, 123.0, 83.0));
    assert_eq!(id.size(), Some(Size::new(100.0, 60.0)));
    let layout = id.layout().unwrap();
    assert_eq!((layout.location.x, layout.location.y), (30.0, 30.0));

    // Its middle is at 40 + 80 and 60 - 15 in the window.
    assert_eq!(id.visual_rect_no_clip(), rect(20.0, -15.0, 220.0, 105.0));
    assert_eq!(id.visual_rect(), rect(40.0, 0.0, 220.0, 100.0));
    assert_eq!(id.visual_origin(), Point::new(40.0, 0.0));
    assert_eq!(
        id.visual_transform(),
        Affine::translate((20.0, -15.0)) * Affine::scale(2.0)
    );
    let scroll = scroll.get_untracked().unwrap();
    assert_eq!(scroll.child_translation(), Vec2::new(0.0, 15.0));
    assert_eq!(id.element_id().owning_id(), id);

    assert_eq!(
        harness.layout_rect_in_parent(id),
        id.layout_rect_in_parent()
    );
    assert_eq!(
        harness.content_rect_in_parent(id),
        id.content_rect_in_parent()
    );
    assert_eq!(harness.size(id), id.size());
}

#[test]
#[allow(deprecated)]
fn the_old_getters_give_what_the_new_ones_do() {
    let root = TestRoot::new();
    let id = ViewRef::new();
    let view = Empty::new().view_ref(id);
    let _harness = open(
        root,
        Stack::new().children(view.style(|s| {
            s.size(100.0, 60.0)
                .margin(20.0)
                .padding(5.0)
                .border(2.0)
                .font_size(33.0)
        })),
    );
    let id = id.get_untracked().unwrap();
    assert_eq!(id.get_size(), id.size());
    assert_eq!(id.get_layout(), id.layout());
    assert_eq!(id.get_content_rect(), Rect::new(7.0, 7.0, 93.0, 53.0));
    assert_eq!(id.get_combined_style().get(FontSize), 33.0);
    assert_eq!(id.combined_style().get(FontSize), 33.0);
}

#[test]
fn a_view_reads_the_time_that_a_test_moves() {
    let root = TestRoot::new();
    let view = Empty::new();
    let id = view.view_id();
    let start: Instant = id.now();
    let mut harness = open(root, view);
    std::thread::sleep(Duration::from_millis(5));
    harness.settle().unwrap();
    assert_eq!(id.now(), start, "the clock stands");
    harness.advance_clock(Duration::from_millis(700));
    assert_eq!(id.now() - start, Duration::from_millis(700));
}
