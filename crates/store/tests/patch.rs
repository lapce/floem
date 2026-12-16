//! `patch`: which readers a patch reruns, what it keeps, and how each field of a derived struct
//! is compared.

use std::{cell::Cell, rc::Rc};

use floem_reactive::{Effect, SignalGet, SignalTrack, SignalUpdate, SignalWith};
use floem_store::Store;

#[derive(Store, Clone, Debug, PartialEq)]
struct Todo {
    #[store(key, rename = key)]
    id: u32,
    title: String,
    done: bool,
}

#[derive(Store, Clone, Debug, PartialEq)]
struct Point {
    x: u32,
    y: u32,
}

#[derive(Store, Clone, Debug, PartialEq)]
struct App {
    name: String,
    count: u32,
    point: Point,
    opt: Option<Point>,
    list: Vec<u32>,
    todos: Vec<Todo>,
}

fn todo(id: u32) -> Todo {
    Todo {
        id,
        title: format!("todo {id}"),
        done: false,
    }
}

fn app() -> App {
    App {
        name: "app".into(),
        count: 0,
        point: Point { x: 1, y: 2 },
        opt: Some(Point { x: 3, y: 4 }),
        list: vec![10, 20, 30],
        todos: vec![todo(1), todo(2), todo(3)],
    }
}

/// An effect running `f`, and how many times it has rerun.
fn reruns(f: impl Fn() + 'static) -> Rc<Cell<i32>> {
    let n = Rc::new(Cell::new(-1));
    let m = n.clone();
    Effect::new(move |_| {
        f();
        m.set(m.get() + 1);
    });
    n
}

fn counts<const N: usize>(readers: &[Rc<Cell<i32>>; N]) -> [i32; N] {
    readers.each_ref().map(|r| r.get())
}

#[test]
fn a_patch_reruns_the_readers_of_the_paths_that_changed_and_whole_readers_above() {
    let s = Store::new(app());
    let readers = [
        reruns(move || s.track()),
        reruns(move || s.name().track()),
        reruns(move || s.count().track()),
        reruns(move || s.point().track()),
        reruns(move || s.point().x().track()),
        reruns(move || s.point().y().track()),
        reruns(move || s.opt().track()),
        reruns(move || s.list().track()),
        reruns(move || s.todos().track()),
    ];
    let mut new = app();
    new.count = 5;
    new.point.x = 9;
    s.patch(new.clone());
    assert_eq!(
        counts(&readers),
        [1, 0, 1, 1, 1, 0, 0, 0, 0],
        "root, name, count, point, point.x, point.y, opt, list, todos"
    );
    assert_eq!(s.get_untracked(), new);
}

#[test]
fn a_reader_of_several_changed_paths_reruns_once() {
    let s = Store::new(app());
    let both = reruns(move || {
        s.count().track();
        s.point().x().track();
        s.list().at(1).track();
    });
    let mut new = app();
    new.count = 5;
    new.point.x = 9;
    new.list[1] = 21;
    s.patch(new);
    assert_eq!(both.get(), 1);
}

#[test]
fn patching_an_equal_value_reruns_nobody() {
    let s = Store::new(app());
    let readers = [
        reruns(move || s.track()),
        reruns(move || s.point().x().track()),
        reruns(move || {
            s.list().len();
        }),
        reruns(move || s.list().at(0).track()),
        reruns(move || {
            s.todos().keys();
        }),
        reruns(move || s.todos().by_key(2).title().track()),
        reruns(move || {
            s.opt().is_some();
        }),
        reruns(move || s.opt().inner().track()),
    ];
    s.patch(app());
    s.point().x().patch(1);
    s.opt().patch(Some(Point { x: 3, y: 4 }));
    s.todos().by_key(2).patch(todo(2));
    assert_eq!(counts(&readers), [0; 8]);
}

#[test]
fn an_option_patches_each_case() {
    let s = Store::new(app());
    let o = s.opt();
    let readers = [
        reruns(move || {
            o.is_some();
        }),
        reruns(move || o.inner().x().track()),
        reruns(move || o.inner().y().track()),
        reruns(move || o.inner().x().try_track()),
    ];

    o.patch(Some(Point { x: 3, y: 5 }));
    assert_eq!(counts(&readers), [0, 0, 1, 0], "Some to Some, y changed");

    o.patch(Some(Point { x: 7, y: 5 }));
    assert_eq!(counts(&readers), [0, 1, 1, 1], "Some to Some, x changed");

    o.patch(None);
    assert_eq!(
        counts(&readers),
        [1, 1, 1, 2],
        "Some to None reruns membership and try_ readers"
    );
    assert_eq!(
        o.inner().x().get_untracked(),
        7,
        "the removed value is kept"
    );
    assert_eq!(o.inner().x().try_get_untracked(), None);

    o.patch(None);
    assert_eq!(counts(&readers), [1, 1, 1, 2], "None to None");

    o.patch(Some(Point { x: 8, y: 5 }));
    assert_eq!(
        counts(&readers),
        [2, 2, 2, 3],
        "None to Some reruns plain and try_ readers"
    );
    assert_eq!(o.get_untracked(), Some(Point { x: 8, y: 5 }));
}

#[test]
fn a_keyed_vec_patches_items_by_key() {
    let s = Store::new(app());
    let todos = s.todos();
    let readers = [
        reruns(move || todos.by_key(1).title().track()),
        reruns(move || todos.by_key(3).title().track()),
        reruns(move || todos.by_key(3).done().track()),
        reruns(move || todos.by_key(2).title().track()),
        reruns(move || todos.by_key(2).title().try_track()),
        reruns(move || todos.by_key(4).title().try_track()),
        reruns(move || {
            todos.keys();
        }),
    ];

    let mut changed = app().todos;
    changed[2].title = "three".into();
    todos.patch(changed);
    assert_eq!(
        counts(&readers),
        [0, 1, 0, 0, 0, 0, 0],
        "a changed item reruns its changed path only"
    );

    todos.patch(vec![
        Todo {
            title: "three".into(),
            ..todo(3)
        },
        todo(2),
        todo(1),
    ]);
    assert_eq!(
        counts(&readers),
        [0, 1, 0, 0, 0, 0, 1],
        "a reorder reruns membership readers only"
    );

    todos.patch(vec![
        Todo {
            title: "3".into(),
            ..todo(3)
        },
        todo(1),
        todo(4),
    ]);
    assert_eq!(
        counts(&readers),
        [0, 2, 0, 0, 1, 1, 2],
        "a change, a move, an add and a remove at once"
    );
    assert_eq!(todos.keys(), vec![3, 1, 4]);
    assert_eq!(todos.by_key(3).title().get_untracked(), "3");
    assert_eq!(
        todos.by_key(2).title().get_untracked(),
        "todo 2",
        "the removed item is kept by its key"
    );
    assert_eq!(todos.by_key(2).try_get_untracked(), None);
}

#[test]
fn a_patch_of_an_items_field_reruns_its_readers_by_index_and_by_key() {
    let s = Store::new(app());
    let todos = s.todos();
    let readers = [
        reruns(move || todos.at(0).title().track()),
        reruns(move || todos.at(1).title().track()),
        reruns(move || todos.at(2).title().track()),
        reruns(move || todos.by_key(1).title().track()),
        reruns(move || todos.by_key(2).title().track()),
        reruns(move || todos.by_key(3).title().track()),
    ];
    let mut changed = app().todos;
    changed[1].title = "two".into();
    todos.patch(changed);
    assert_eq!(
        counts(&readers),
        [0, 1, 0, 0, 1, 0],
        "a patch of the Vec: the title of item 2, at index 1, by both handles"
    );
    todos.by_key(2).patch(Todo {
        title: "deux".into(),
        ..todo(2)
    });
    assert_eq!(
        counts(&readers),
        [0, 2, 0, 0, 2, 0],
        "a patch by key: the same readers"
    );
    todos.at(1).patch(Todo {
        title: "zwei".into(),
        ..todo(2)
    });
    assert_eq!(
        counts(&readers),
        [0, 3, 0, 0, 3, 0],
        "a patch by index: the same readers"
    );
}

#[test]
fn indices_past_a_keyed_vecs_new_end_keep_the_items_a_patch_removed_in_order() {
    let s = Store::new(vec![todo(1), todo(2), todo(3), todo(4)]);
    Effect::new(move |_| {
        s.at(2).track();
        s.at(3).track();
    });
    s.patch(vec![todo(4), todo(1)]);
    assert_eq!(s.at(2).get_untracked(), todo(2));
    assert_eq!(s.at(3).get_untracked(), todo(3));
}

#[test]
fn a_vec_by_index_patches_the_common_length_then_the_tail() {
    let s = Store::new(app());
    let list = s.list();
    let readers = [
        reruns(move || list.at(0).track()),
        reruns(move || list.at(1).track()),
        reruns(move || list.at(2).track()),
        reruns(move || list.at(2).try_track()),
        reruns(move || list.at(3).try_track()),
        reruns(move || {
            list.len();
        }),
    ];

    list.patch(vec![10, 25, 30]);
    assert_eq!(counts(&readers), [0, 1, 0, 0, 0, 0], "same length");

    list.patch(vec![10, 25]);
    assert_eq!(
        counts(&readers),
        [0, 1, 0, 1, 0, 1],
        "shorter: the dropped index reruns its try_ reader"
    );
    assert_eq!(list.at(2).get_untracked(), 30, "the dropped index keeps it");

    list.patch(vec![11, 25, 30, 40]);
    assert_eq!(counts(&readers), [1, 1, 1, 2, 1, 2], "longer");
    assert_eq!(list.get_untracked(), vec![11, 25, 30, 40]);
}

#[test]
fn a_patch_of_an_absent_path_does_nothing() {
    let s = Store::new(app());
    s.opt().set(None);
    let root = reruns(move || s.track());
    s.opt().inner().patch(Point { x: 0, y: 0 });
    assert_eq!(root.get(), 0);
    assert_eq!(s.opt().get_untracked(), None);
}

/// A type with `PartialEq` that does not derive `Store`.
#[derive(Clone, Debug, PartialEq)]
struct Color(u8, u8, u8);

/// A type with no `PartialEq`.
#[derive(Clone, Debug)]
struct Opaque(u32);

#[derive(Store, Clone, Debug)]
struct Theme {
    color: Color,
    opaque: Opaque,
    scale: f64,
}

#[test]
fn a_field_without_structure_is_compared_whole_and_one_without_partial_eq_is_always_written() {
    let theme = || Theme {
        color: Color(1, 2, 3),
        opaque: Opaque(4),
        scale: 1.0,
    };
    let s = Store::new(theme());
    let readers = [
        reruns(move || s.color().track()),
        reruns(move || s.opaque().track()),
        reruns(move || s.scale().track()),
    ];
    s.patch(theme());
    assert_eq!(counts(&readers), [0, 1, 0], "an equal value");
    s.patch(Theme {
        color: Color(1, 2, 4),
        ..theme()
    });
    assert_eq!(counts(&readers), [1, 2, 0], "a changed color");
    assert_eq!(s.color().get_untracked(), Color(1, 2, 4));
    assert_eq!(s.opaque().with_untracked(|o| o.0), 4);
}

#[test]
fn a_float_holding_nan_is_always_written() {
    let s = Store::new(f64::NAN);
    let reader = reruns(move || s.track());
    s.patch(f64::NAN);
    assert_eq!(reader.get(), 1);
}
