//! Store handles pass to floem's views that take a signal bound on `Copy`.

use std::marker::PhantomData;

use app_store::{RcStore, Store};
use floem::prelude::*;
use floem::views::Checkbox;
use floem_test::prelude::*;
use serial_test::serial;

struct Settings {
    on: bool,
}

/// Whether the type of what it was made from is `Copy`, read at a concrete type.
struct CopyProbe<T>(PhantomData<T>);

trait NotCopy {
    fn is_copy(&self) -> bool {
        false
    }
}

impl<T> NotCopy for CopyProbe<T> {}

impl<T: Copy> CopyProbe<T> {
    fn is_copy(&self) -> bool {
        true
    }
}

fn probe<T>(_: &T) -> CopyProbe<T> {
    CopyProbe(PhantomData)
}

fn click_middle(harness: &mut HeadlessHarness, id: ViewId) {
    let middle = harness.layout_rect_in_parent(id).center();
    harness.click(middle.x, middle.y);
}

#[test]
#[serial]
fn a_store_handle_and_an_rc_store_field_drive_a_checkbox() {
    let root = TestRoot::new();
    let store = Store::new(Settings { on: false });
    let on = store.subfield(0, |s: &Settings| &s.on, |s| &mut s.on);
    let rc = RcStore::new(Settings { on: false });
    let rc_on = rc.subfield(0, |s: &Settings| &s.on, |s| &mut s.on);
    assert!(probe(&on).is_copy(), "a Store chain is Copy");
    assert!(!probe(&rc_on).is_copy(), "an RcStore chain is not");
    let rc_field = rc_on.to_field();
    assert!(probe(&rc_field).is_copy(), "its field is");

    let first = Checkbox::new_rw(on).into_any();
    let second = Checkbox::new_rw(rc_field).into_any();
    let (first_id, second_id) = (first.id(), second.id());
    let view = Stack::new()
        .children((first, second))
        .style(|s| s.items_start().size(300.0, 300.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);

    click_middle(&mut harness, first_id);
    click_middle(&mut harness, second_id);
    assert!(on.get_untracked(), "the store's field was toggled");
    assert!(rc_on.get_untracked(), "the rc store's field was toggled");
}
