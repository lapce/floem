//! What a write that removes many items costs, with a reader on each.

use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    hash::Hash,
    panic::{AssertUnwindSafe, catch_unwind},
};

use floem_reactive::{Effect, SignalGet, SignalTrack};
use floem_store::Store;

thread_local! {
    static COMPARISONS: Cell<usize> = const { Cell::new(0) };
}

/// A key that counts how often two of its kind are compared.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialOrd, Ord)]
struct Key(usize);

#[allow(clippy::derived_hash_with_manual_eq)]
impl PartialEq for Key {
    fn eq(&self, other: &Key) -> bool {
        COMPARISONS.with(|n| n.set(n.get() + 1));
        self.0 == other.0
    }
}

#[derive(Store, Clone, PartialEq)]
struct Item {
    #[store(key, rename = key)]
    id: Key,
    text: String,
}

fn item(n: usize) -> Item {
    Item {
        id: Key(n),
        text: format!("item {n}"),
    }
}

const ITEMS: usize = 1000;

/// Runs `write` on `store`, checks that each of `texts` keeps its value, and that the write
/// compared no more keys than a few for each item.
fn removes<T: 'static>(what: &str, store: Store<T>, write: impl FnOnce(Store<T>)) {
    COMPARISONS.with(|n| n.set(0));
    write(store);
    let compared = COMPARISONS.with(Cell::get);
    assert!(
        compared <= 10 * ITEMS,
        "{what} compared keys {compared} times for {ITEMS} items"
    );
}

#[test]
fn removing_all_items_of_a_vec_compares_each_key_a_few_times() {
    type Write = fn(Store<Vec<Item>>);
    let writes: [(&str, Write); 4] = [
        ("clear", |s| s.clear()),
        ("truncate", |s| s.truncate(0)),
        ("retain", |s| s.retain(|_| false)),
        ("patch", |s| {
            s.patch(Vec::new());
        }),
    ];
    for (what, write) in writes {
        let store = Store::new((0..ITEMS).map(item).collect::<Vec<_>>());
        for n in 0..ITEMS {
            Effect::new(move |_| store.by_key(Key(n)).text().track());
        }
        removes(what, store, write);
        for n in 0..ITEMS {
            let kept = store.by_key(Key(n)).text().get_untracked();
            assert_eq!(kept, format!("item {n}"), "{what}");
        }
    }
}

macro_rules! map {
    ($test:ident, $map:ident) => {
        #[test]
        fn $test() {
            type Write = fn(Store<$map<Key, String>>);
            let writes: [(&str, Write); 3] = [
                ("clear", |s| s.clear()),
                ("retain", |s| s.retain(|_, _| false)),
                ("patch", |s| {
                    s.patch($map::new());
                }),
            ];
            for (what, write) in writes {
                let entries = (0..ITEMS).map(|n| (Key(n), format!("item {n}")));
                let store = Store::new(entries.collect::<$map<_, _>>());
                for n in 0..ITEMS {
                    Effect::new(move |_| store.by_key(Key(n)).track());
                }
                removes(what, store, write);
                for n in 0..ITEMS {
                    let kept = store.by_key(Key(n)).get_untracked();
                    assert_eq!(kept, format!("item {n}"), "{what}");
                }
            }
        }
    };
}

map!(
    removing_all_entries_of_a_hash_map_compares_each_key_a_few_times,
    HashMap
);
map!(
    removing_all_entries_of_a_btree_map_compares_each_key_a_few_times,
    BTreeMap
);

#[derive(Store, Clone, Debug, PartialEq)]
struct Tree {
    name: String,
    under: Vec<Tree>,
}

fn tree(name: &str, under: Vec<Tree>) -> Tree {
    Tree {
        name: name.into(),
        under,
    }
}

/// Rule 3: a path that goes because another element moved into its index keeps nothing.
#[test]
fn a_path_inside_an_element_that_moved_keeps_nothing_of_the_removed_one() {
    let store = Store::new(vec![
        tree("a", vec![tree("a0", vec![]), tree("a1", vec![])]),
        tree("b", vec![]),
    ]);
    let name = store.at(0).under().at(1).name();
    Effect::new(move |_| name.track());
    store.remove(0);
    let read = catch_unwind(AssertUnwindSafe(|| name.get_untracked()));
    assert!(read.is_err(), "reads {:?}", read.unwrap());
}
