//! A decorator returns its receiver's intermediate, so the receiver's own methods chain after it.

#![allow(deprecated)]

use std::cell::Cell;
use std::rc::Rc;

use floem::prelude::*;
use floem::views::{DynamicView, Empty, Label, NavigationStack, RichText, RichTextExt, Stack};
use floem::{HasViewId, IntoView};
use floem_test::prelude::*;
use serial_test::serial;

fn sized(s: floem::style::Style) -> floem::style::Style {
    s.size(60.0, 40.0)
}

#[test]
#[serial]
fn a_navigation_stacks_key_and_view_chain_after_a_decorator() {
    let root = TestRoot::new();
    let (keyed, built) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let stack = NavigationStack::new(vec![7i32])
        .style(sized)
        .key({
            let keyed = keyed.clone();
            move |v: &i32| {
                keyed.set(keyed.get() + 1);
                *v
            }
        })
        .view({
            let built = built.clone();
            move |v: i32| {
                built.set(built.get() + 1);
                Label::new(v)
            }
        });
    let id = stack.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, stack, 200.0, 200.0);
    harness.rebuild();
    let size = harness.layout_rect_in_parent(id).size();
    assert_eq!((size.width, size.height), (60.0, 40.0), "the style");
    assert!(keyed.get() > 0, "the custom key");
    assert_eq!(built.get(), 1, "the custom view");
}

/// The size of the stack `build` makes, built under a test root.
fn decorated_stack_size<B: IntoView + HasViewId>(build: impl FnOnce() -> B) -> (f64, f64) {
    let root = TestRoot::new();
    let builder = build();
    let id = builder.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, builder, 200.0, 200.0);
    harness.rebuild();
    let size = harness.layout_rect_in_parent(id).size();
    (size.width, size.height)
}

#[test]
#[serial]
fn each_navigation_stack_builder_shape_builds_its_stack_on_the_decorated_id() {
    assert_eq!(
        decorated_stack_size(|| NavigationStack::new(vec![7i32]).style(sized)),
        (60.0, 40.0),
        "auto key, auto view"
    );
    assert_eq!(
        decorated_stack_size(|| NavigationStack::new(vec![7i32])
            .key(|v: &i32| *v)
            .style(sized)),
        (60.0, 40.0),
        "custom key, auto view"
    );
    assert_eq!(
        decorated_stack_size(|| NavigationStack::new(vec![7i32])
            .view(|v: i32| Label::new(v))
            .style(sized)),
        (60.0, 40.0),
        "auto key, custom view"
    );
    assert_eq!(
        decorated_stack_size(|| NavigationStack::new(vec![7i32])
            .key(|v: &i32| *v)
            .view(|v: i32| Label::new(v))
            .style(sized)),
        (60.0, 40.0),
        "custom key, custom view"
    );
}

/// A value outside floem that is not a view and is its own intermediate.
struct Card {
    id: ViewId,
    title: String,
}

impl Card {
    fn new() -> Self {
        Card {
            id: ViewId::new(),
            title: String::new(),
        }
    }

    fn title(mut self, title: &str) -> Self {
        self.title = title.to_string();
        self
    }
}

impl HasViewId for Card {
    fn view_id(&self) -> ViewId {
        self.id
    }
}

/// What a [`Card`] becomes, on the card's id.
struct CardView(Card);

impl View for CardView {
    fn id(&self) -> ViewId {
        self.0.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        self.0.title.clone().into()
    }
}

impl IntoView for Card {
    type V = CardView;
    type Intermediate = Self;

    fn into_intermediate(self) -> Self::Intermediate {
        self
    }

    fn into_view(self) -> Self::V {
        CardView(self)
    }
}

#[test]
#[serial]
fn a_type_that_is_its_own_intermediate_chains_its_methods_after_a_decorator() {
    let root = TestRoot::new();
    let card = Card::new().style(sized).title("hello");
    let id = card.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, card, 200.0, 200.0);
    harness.rebuild();
    let size = harness.layout_rect_in_parent(id).size();
    assert_eq!((size.width, size.height), (60.0, 40.0), "the style");
    let name = View::debug_name(&**harness.view(id).borrow()).to_string();
    assert!(name.contains("hello"), "the title: {name}");
}

#[test]
#[serial]
fn two_decorators_return_the_intermediate_named_here() {
    let _root = TestRoot::new();
    let _: Label = "text".style(sized).style(sized);
    let _: Label = String::from("text").style(sized).style(sized);
    let _: Label = 1i32.style(sized).style(sized);
    let _: Label = 1usize.style(sized).style(sized);
    let _: DynamicView = RwSignal::new(1i32).style(sized).style(sized);
    let _: RichText = "rich".red().style(sized).style(sized);
    let _: Empty = Empty::new().style(sized).style(sized);
    let _: floem::views::NavigationStackBuilder<i32> =
        NavigationStack::new(vec![1i32]).style(sized).style(sized);
    let _: Stack = Stack::new().style(sized).style(sized);
}
