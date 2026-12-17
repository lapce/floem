//! `HashMap` and `BTreeMap` fields: their handles, the readers each operation reruns, the values
//! removed keys keep, and patch by key.

use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

use floem_reactive::{Effect, Scope, SignalGet, SignalTrack, SignalUpdate};
use floem_store::Store;

#[derive(Store, Clone, Debug, PartialEq)]
struct Entry {
    title: String,
    done: bool,
}

#[derive(Store, Clone, Debug, PartialEq)]
struct App {
    hash: HashMap<u32, Entry>,
    tree: BTreeMap<u32, Entry>,
    count: u32,
}

fn entry(k: u32) -> Entry {
    Entry {
        title: format!("entry {k}"),
        done: false,
    }
}

fn app() -> App {
    App {
        hash: (1..=3).map(|k| (k, entry(k))).collect(),
        tree: (1..=3).map(|k| (k, entry(k))).collect(),
        count: 0,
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

macro_rules! map_tests {
    ($name:ident, $field:ident) => {
        mod $name {
            use super::*;

            /// Readers of: key 1's title, key 2's title, key 4's title by `try_`, the keys, the
            /// length, whether key 4 is present, the whole map, and the sibling `count`.
            fn readers(s: Store<App>) -> [Rc<Cell<i32>>; 8] {
                let m = s.$field();
                [
                    reruns(move || m.by_key(1).title().track()),
                    reruns(move || m.by_key(2).title().track()),
                    reruns(move || m.by_key(4).title().try_track()),
                    reruns(move || {
                        m.keys();
                    }),
                    reruns(move || {
                        m.len();
                    }),
                    reruns(move || {
                        m.contains_key(&4);
                    }),
                    reruns(move || m.track()),
                    reruns(move || s.count().track()),
                ]
            }

            #[test]
            fn items_are_reached_by_key() {
                let s = Store::new(app());
                let m = s.$field();
                assert_eq!(m.by_key(2).title().get(), "entry 2");
                assert_eq!(m.by_key(4).try_get(), None);
                assert_eq!(m.len(), 3);
                assert!(!m.is_empty());
                assert!(m.contains_key(&3));
                let mut keys = m.keys();
                keys.sort();
                assert_eq!(keys, vec![1, 2, 3]);
                let mut titles: Vec<String> = m.iter().map(|e| e.title().get()).collect();
                titles.sort();
                assert_eq!(titles, ["entry 1", "entry 2", "entry 3"]);
            }

            #[test]
            fn inserting_a_new_key_reruns_its_readers_and_membership_only() {
                let s = Store::new(app());
                let r = readers(s);
                s.$field().insert(4, entry(4));
                assert_eq!(counts(&r), [0, 0, 1, 1, 1, 1, 1, 0]);
                assert_eq!(s.$field().by_key(4).title().get_untracked(), "entry 4");
            }

            #[test]
            fn inserting_at_a_present_key_writes_that_item() {
                let s = Store::new(app());
                let r = readers(s);
                s.$field().insert(
                    1,
                    Entry {
                        title: "one".into(),
                        done: true,
                    },
                );
                assert_eq!(counts(&r), [1, 0, 0, 0, 0, 0, 1, 0]);
                assert_eq!(s.$field().by_key(1).title().get_untracked(), "one");
            }

            #[test]
            fn a_write_under_a_key_reruns_that_keys_readers() {
                let s = Store::new(app());
                let r = readers(s);
                s.$field().by_key(2).title().set("two".into());
                assert_eq!(counts(&r), [0, 1, 0, 0, 0, 0, 1, 0]);
            }

            #[test]
            fn removing_a_key_keeps_its_value_for_plain_readers() {
                let s = Store::new(app());
                let r = readers(s);
                let tried = {
                    let m = s.$field();
                    reruns(move || m.by_key(2).title().try_track())
                };
                assert!(s.$field().remove(&2));
                assert_eq!(counts(&r), [0, 0, 0, 1, 1, 1, 1, 0]);
                assert_eq!(tried.get(), 1, "the removed key's try_ reader");
                assert!(!s.$field().remove(&2), "a second remove");
                assert_eq!(s.$field().by_key(2).title().get_untracked(), "entry 2");
                assert_eq!(s.$field().by_key(2).try_get_untracked(), None);
            }

            #[test]
            fn retain_and_clear_remove_keys_as_remove_does() {
                let s = Store::new(app());
                let r = readers(s);
                s.$field().retain(|k, _| *k != 2);
                assert_eq!(counts(&r), [0, 0, 0, 1, 1, 1, 1, 0]);
                assert_eq!(s.$field().by_key(2).title().get_untracked(), "entry 2");
                s.$field().clear();
                assert_eq!(counts(&r), [0, 0, 0, 2, 2, 2, 2, 0]);
                assert_eq!(s.$field().by_key(1).title().get_untracked(), "entry 1");
                assert!(s.$field().is_empty());
            }

            #[test]
            fn a_kept_value_goes_when_its_last_reader_does() {
                let s = Store::new(app());
                let m = s.$field();
                let scope = Scope::new();
                scope.enter(|| Effect::new(move |_| m.by_key(2).title().track()));
                assert!(m.remove(&2));
                assert_eq!(m.by_key(2).title().get_untracked(), "entry 2");
                scope.dispose();
                let read = catch_unwind(AssertUnwindSafe(|| m.by_key(2).title().get_untracked()));
                assert!(read.is_err(), "read {read:?} after its last reader went");
            }

            #[test]
            fn a_patch_reruns_the_keys_it_changed_added_and_removed() {
                let s = Store::new(app());
                let r = readers(s);
                let three = {
                    let m = s.$field();
                    reruns(move || m.by_key(3).title().try_track())
                };
                s.$field().patch(app().$field);
                assert_eq!(counts(&r), [0, 0, 0, 0, 0, 0, 0, 0], "an equal map");

                let mut changed = app().$field;
                changed.get_mut(&2).unwrap().title = "two".into();
                s.$field().patch(changed.clone());
                assert_eq!(counts(&r), [0, 1, 0, 0, 0, 0, 1, 0], "a changed value");

                changed.remove(&3);
                changed.insert(4, entry(4));
                s.$field().patch(changed);
                assert_eq!(counts(&r), [0, 1, 1, 1, 1, 1, 2, 0], "an add and a remove");
                assert_eq!(three.get(), 1, "the removed key's try_ reader");
                assert_eq!(s.$field().by_key(3).title().get_untracked(), "entry 3");
            }
        }
    };
}

map_tests!(hash_map, hash);
map_tests!(btree_map, tree);

#[test]
fn a_btree_map_iterates_in_key_order() {
    let s = Store::new(app());
    s.tree().insert(0, entry(0));
    let titles: Vec<String> = s.tree().iter().map(|e| e.title().get()).collect();
    assert_eq!(titles, ["entry 0", "entry 1", "entry 2", "entry 3"]);
    assert_eq!(s.tree().keys(), vec![0, 1, 2, 3]);
}

#[derive(Store, Clone, Debug, PartialEq)]
struct Group {
    #[store(key, rename = key)]
    id: u32,
    map: HashMap<u32, Entry>,
}

#[derive(Store, Clone, Debug, PartialEq)]
struct Groups {
    groups: Vec<Group>,
}

fn groups() -> Store<Groups> {
    Store::new(Groups {
        groups: vec![Group {
            id: 1,
            map: (1..=2).map(|k| (k, entry(k))).collect(),
        }],
    })
}

#[test]
fn a_map_under_a_keyed_item_is_written_through_either_alias() {
    let s = groups().groups();
    let readers = [
        reruns(move || s.at(0).map().by_key(1).title().track()),
        reruns(move || s.by_key(1).map().by_key(1).title().track()),
        reruns(move || {
            s.at(0).map().keys();
        }),
        reruns(move || s.at(0).map().by_key(3).title().try_track()),
        reruns(move || s.by_key(1).map().by_key(3).title().try_track()),
    ];
    s.by_key(1).map().by_key(1).title().set("by key".into());
    assert_eq!(counts(&readers), [1, 1, 0, 0, 0], "a write by key");
    s.at(0).map().by_key(1).title().set("by index".into());
    assert_eq!(counts(&readers), [2, 2, 0, 0, 0], "a write by index");
    s.by_key(1).map().insert(3, entry(3));
    assert_eq!(counts(&readers), [2, 2, 1, 1, 1], "an insert by key");
    assert!(s.at(0).map().remove(&3));
    assert_eq!(counts(&readers), [2, 2, 2, 2, 2], "a remove by index");
}

#[test]
fn a_write_by_key_to_an_unread_map_entry_finds_it() {
    let s = groups().groups();
    s.by_key(1).map().by_key(2).title().set("two".into());
    assert_eq!(s.at(0).map().by_key(2).title().get_untracked(), "two");
    s.by_key(1).map().insert(5, entry(5));
    assert!(s.at(0).map().contains_key(&5));
}
