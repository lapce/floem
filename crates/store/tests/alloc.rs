//! Reaching a path allocates nothing. Its own binary, for the counting allocator.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
    rc::Rc,
};

use floem_reactive::{Scope, SignalGet, SignalWith};
use floem_store::{RcStore, Store};

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: forwards every call to `System` unchanged; counting touches only a const-initialised
// thread local, which does not allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: the caller's contract for `alloc` is passed on as is.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System.alloc` with `layout`, as the caller guarantees.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: the caller's contract for `realloc` is passed on as is.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn allocations(f: impl FnOnce()) -> usize {
    let before = ALLOCATIONS.with(Cell::get);
    f();
    ALLOCATIONS.with(Cell::get) - before
}

struct Row {
    tags: Vec<Option<u32>>,
}

struct App {
    rows: Vec<Row>,
    title: String,
}

fn app() -> App {
    App {
        rows: vec![Row {
            tags: vec![Some(1)],
        }],
        title: "app".into(),
    }
}

#[test]
fn reaching_a_path_allocates_nothing() {
    let store = Store::new(app());
    let rc = RcStore::new(app());
    let scope = Scope::new();
    let field = scope.enter(|| {
        store
            .subfield(0, |a: &App| &a.rows, |a| &mut a.rows)
            .at(0)
            .to_field()
    });

    let from_store = allocations(|| {
        let rows = store.subfield(0, |a: &App| &a.rows, |a| &mut a.rows);
        let tag = rows
            .at(0)
            .subfield(0, |r: &Row| &r.tags, |r| &mut r.tags)
            .at(0)
            .inner();
        black_box((tag, store.subfield(1, |a: &App| &a.title, |a| &mut a.title)));
    });
    let from_rc = allocations(|| {
        let tag = rc
            .subfield(0, |a: &App| &a.rows, |a| &mut a.rows)
            .at(0)
            .subfield(0, |r: &Row| &r.tags, |r| &mut r.tags)
            .at(0)
            .inner();
        black_box(tag);
    });
    let from_field = allocations(|| {
        let tag = field
            .subfield(0, |r: &Row| &r.tags, |r| &mut r.tags)
            .at(0)
            .inner();
        black_box(tag);
    });
    assert_eq!((from_store, from_rc, from_field), (0, 0, 0));
    assert_eq!(
        allocations(|| drop(black_box(Rc::new(())))),
        1,
        "the counter counts"
    );
}

#[test]
fn untracked_reads_of_absent_paths_allocate_nothing() {
    let store = Store::new(app());
    let tags = store
        .subfield(0, |a: &App| &a.rows, |a| &mut a.rows)
        .at(0)
        .subfield(0, |r: &Row| &r.tags, |r| &mut r.tags);
    let rows = store.subfield(0, |a: &App| &a.rows, |a| &mut a.rows);
    let reads = allocations(|| {
        for i in 1..50 {
            black_box(tags.at(i).try_get_untracked());
            black_box(tags.at(i).inner().try_with_untracked(|v| v.copied()));
            black_box(rows.at(i).try_with_untracked(|r| r.is_some()));
        }
    });
    assert_eq!(reads, 0);
}
