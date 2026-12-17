//! `patch` on types that hold themselves, directly or through each other, through `Vec`s, and
//! on a struct with an `Option<Box<Self>>` field.

use std::{cell::Cell, rc::Rc};

use floem_reactive::{Effect, SignalTrack};
use floem_store::Store;

#[derive(Store, Clone, Debug, PartialEq)]
struct Tree {
    label: String,
    children: Vec<Tree>,
}

#[derive(Store, Clone, Debug, PartialEq)]
struct Row {
    #[store(key, rename = key)]
    id: u32,
    v: u32,
    rows: Vec<Row>,
}

#[derive(Store, Clone, Debug, PartialEq)]
struct Outer {
    name: String,
    inners: Vec<Inner>,
}

#[derive(Store, Clone, Debug, PartialEq)]
struct Inner {
    n: u32,
    outers: Vec<Outer>,
}

#[derive(Store, Clone, Debug, PartialEq)]
struct Chain {
    v: u32,
    next: Option<Box<Chain>>,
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

fn tree(label: &str, children: Vec<Tree>) -> Tree {
    Tree {
        label: label.into(),
        children,
    }
}

#[test]
fn a_tree_patches_a_leaf_three_levels_down() {
    let deep = |label: &str| {
        tree(
            "root",
            vec![tree(
                "a",
                vec![tree(
                    "b",
                    vec![tree(label, vec![]), tree("sibling", vec![])],
                )],
            )],
        )
    };
    let s = Store::new(deep("leaf"));
    let b = s.children().at(0).children().at(0);
    let readers = [
        reruns(move || b.children().at(0).label().track()),
        reruns(move || b.children().at(1).label().track()),
        reruns(move || b.label().track()),
        reruns(move || s.label().track()),
    ];
    s.patch(deep("changed"));
    assert_eq!(counts(&readers), [1, 0, 0, 0]);
}

#[test]
fn a_keyed_row_of_rows_patches_a_leaf_three_levels_down() {
    let row = |id, v, rows| Row { id, v, rows };
    let rows = |leaf| {
        vec![row(
            1,
            0,
            vec![row(2, 0, vec![row(3, leaf, vec![]), row(4, 0, vec![])])],
        )]
    };
    let s = Store::new(rows(0));
    let two = s.by_key(1).rows().by_key(2);
    let readers = [
        reruns(move || two.rows().by_key(3).v().track()),
        reruns(move || two.rows().by_key(4).v().track()),
        reruns(move || two.v().track()),
        reruns(move || {
            two.rows().keys();
        }),
    ];
    s.patch(rows(7));
    assert_eq!(counts(&readers), [1, 0, 0, 0]);
}

#[test]
fn mutually_recursive_structs_patch_a_leaf_three_levels_down() {
    let outer = |leaf| Outer {
        name: "top".into(),
        inners: vec![Inner {
            n: 0,
            outers: vec![Outer {
                name: "middle".into(),
                inners: vec![Inner {
                    n: leaf,
                    outers: vec![],
                }],
            }],
        }],
    };
    let s = Store::new(outer(1));
    let middle = s.inners().at(0).outers().at(0);
    let readers = [
        reruns(move || middle.inners().at(0).n().track()),
        reruns(move || middle.name().track()),
        reruns(move || s.inners().at(0).n().track()),
    ];
    s.patch(outer(2));
    assert_eq!(counts(&readers), [1, 0, 0]);
}

#[test]
fn an_option_box_self_field_patches_whole() {
    let chain = |v, next| Chain {
        v,
        next: Some(Box::new(Chain {
            v: next,
            next: None,
        })),
    };
    let s = Store::new(chain(1, 2));
    let readers = [
        reruns(move || s.next().track()),
        reruns(move || s.v().track()),
    ];
    s.patch(chain(1, 2));
    assert_eq!(counts(&readers), [0, 0], "an equal value writes nothing");
    s.patch(chain(1, 3));
    assert_eq!(
        counts(&readers),
        [1, 0],
        "a changed inner value writes the field"
    );
}
