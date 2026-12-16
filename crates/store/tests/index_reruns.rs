//! Rule 7: a membership change on a `Vec` reruns its membership readers and the readers of the
//! indices whose value it changed, by operation, on a `Vec` by index and through `at` on a keyed
//! `Vec`.

use std::{cell::Cell, rc::Rc};

use floem_reactive::{Effect, SignalGet, SignalTrack, SignalUpdate};
use floem_store::{Handle, Path, Source, Store};

#[derive(Store, Clone, Debug, PartialEq)]
struct Row {
    #[store(key, rename = key)]
    id: u32,
    v: u32,
}

/// An operation on a store holding a `Vec` of `T`.
type Op<T> = Box<dyn FnOnce(Store<Vec<T>>)>;

/// A case: its name, the operation, the `Vec` it starts from, and the indices it changes.
type Case<T, F> = (&'static str, Op<T>, F, Vec<usize>);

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

/// Runs `op` on `v` with a `try_` reader on each of the indices 0 to 6 and a `len` reader, and
/// returns the indices whose reader reran and whether the `len` reader did.
fn reran<S, P, U>(v: Handle<S, P>, op: impl FnOnce()) -> (Vec<usize>, bool)
where
    S: Source,
    P: Path<Root = S::Root, Value = Vec<U>>,
    U: 'static,
{
    let readers: Vec<_> = (0..7)
        .map(|i| {
            let v = v.clone();
            reruns(move || v.at(i).try_track())
        })
        .collect();
    let len = {
        let v = v.clone();
        reruns(move || {
            v.len();
        })
    };
    op();
    let indices = (0..7).filter(|&i| readers[i].get() > 0).collect();
    (indices, len.get() > 0)
}

fn by_index(op: impl FnOnce(Store<Vec<u32>>), from: Vec<u32>) -> (Vec<usize>, bool) {
    let s = Store::new(from);
    reran(s, move || op(s))
}

#[test]
fn each_operation_reruns_the_indices_it_changed() {
    let five = || vec![1, 2, 3, 4, 5];
    let cases: [Case<u32, Vec<u32>>; 12] = [
        ("push", Box::new(|s| s.push(6)), five(), vec![5]),
        ("pop", Box::new(|s| assert!(s.pop())), five(), vec![4]),
        (
            "truncate",
            Box::new(|s| s.truncate(2)),
            five(),
            vec![2, 3, 4],
        ),
        (
            "insert",
            Box::new(|s| s.insert(1, 9)),
            five(),
            vec![1, 2, 3, 4, 5],
        ),
        (
            "remove",
            Box::new(|s| s.remove(1)),
            five(),
            vec![1, 2, 3, 4],
        ),
        ("swap", Box::new(|s| s.swap(1, 3)), five(), vec![1, 3]),
        (
            "sort_by",
            Box::new(|s| s.sort_by(|a, b| a.cmp(b))),
            vec![1, 3, 2, 4, 5],
            vec![1, 2],
        ),
        (
            "retain",
            Box::new(|s| s.retain(|x| x % 2 == 0)),
            vec![2, 4, 5, 6, 8],
            vec![2, 3, 4],
        ),
        (
            "clear",
            Box::new(|s| s.clear()),
            five(),
            vec![0, 1, 2, 3, 4],
        ),
        (
            "set",
            Box::new(|s| s.set(vec![5, 4, 3, 2, 1])),
            five(),
            vec![0, 1, 2, 3, 4],
        ),
        (
            "update",
            Box::new(|s| s.update(|v| v[0] = 7)),
            five(),
            vec![0, 1, 2, 3, 4],
        ),
        (
            "patch",
            Box::new(|s| s.patch(vec![1, 9, 3])),
            five(),
            vec![1, 3, 4],
        ),
    ];
    for (name, op, from, expected) in cases {
        let (indices, len) = by_index(op, from);
        assert_eq!(indices, expected, "{name}: the index readers that reran");
        assert!(len, "{name}: the len reader reran");
    }
}

fn row(id: u32) -> Row {
    Row { id, v: id }
}

fn keyed(op: impl FnOnce(Store<Vec<Row>>), from: &[u32]) -> (Vec<usize>, bool) {
    let s = Store::new(from.iter().copied().map(row).collect::<Vec<_>>());
    reran(s, move || op(s))
}

#[test]
fn index_handles_on_a_keyed_vec_rerun_the_indices_it_changed() {
    let five = [1, 2, 3, 4, 5];
    let cases: [Case<Row, [u32; 5]>; 13] = [
        ("push", Box::new(|s| s.push(row(6))), five, vec![5]),
        ("pop", Box::new(|s| assert!(s.pop())), five, vec![4]),
        (
            "insert",
            Box::new(|s| s.insert(1, row(9))),
            five,
            vec![1, 2, 3, 4, 5],
        ),
        (
            "remove",
            Box::new(|s| {
                s.remove(1);
            }),
            five,
            vec![1, 2, 3, 4],
        ),
        (
            "remove_by_key",
            Box::new(|s| assert!(s.remove_by_key(&2))),
            five,
            vec![1, 2, 3, 4],
        ),
        ("swap", Box::new(|s| s.swap(1, 3)), five, vec![1, 3]),
        (
            "sort_by",
            Box::new(|s| s.sort_by(|a, b| a.id.cmp(&b.id))),
            [1, 3, 2, 4, 5],
            vec![1, 2],
        ),
        (
            "retain",
            Box::new(|s| s.retain(|r| r.id != 3)),
            five,
            vec![2, 3, 4],
        ),
        ("truncate", Box::new(|s| s.truncate(3)), five, vec![3, 4]),
        ("clear", Box::new(|s| s.clear()), five, vec![0, 1, 2, 3, 4]),
        (
            "set",
            Box::new(|s| s.set([5, 4, 3, 2, 1].map(row).to_vec())),
            five,
            vec![0, 1, 2, 3, 4],
        ),
        (
            "update",
            Box::new(|s| s.update(|v| v[0].v = 7)),
            five,
            vec![0, 1, 2, 3, 4],
        ),
        (
            "patch",
            Box::new(|s| s.patch(vec![row(1), row(3), row(2), row(4)])),
            five,
            vec![1, 2, 4],
        ),
    ];
    for (name, op, from, expected) in cases {
        let (indices, len) = keyed(op, &from);
        assert_eq!(indices, expected, "{name}: the index readers that reran");
        assert!(len, "{name}: the len reader reran");
    }
}

#[test]
fn a_push_onto_ten_thousand_read_indices_reruns_one_of_them() {
    let s = Store::new((0..10_000u32).collect::<Vec<_>>());
    let readers: Vec<_> = (0..10_001)
        .map(|i| reruns(move || s.at(i).try_track()))
        .collect();
    let len = reruns(move || {
        s.len();
    });
    s.push(10_000);
    let reran: Vec<usize> = (0..readers.len())
        .filter(|&i| readers[i].get() > 0)
        .collect();
    assert_eq!(reran, vec![10_000]);
    assert_eq!(len.get(), 1);
}

#[test]
fn a_retain_whose_predicate_panics_keeps_the_elements_it_did_not_reach() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let mut expected = vec![1u32, 2, 3, 4];
    let retain = |x: &u32| if *x == 3 { panic!("at 3") } else { *x != 2 };
    let _ = catch_unwind(AssertUnwindSafe(|| expected.retain(retain)));
    for read in [false, true] {
        let s = Store::new(vec![1u32, 2, 3, 4]);
        if read {
            reruns(move || s.at(3).try_track());
        }
        let panicked = catch_unwind(AssertUnwindSafe(|| s.retain(retain))).is_err();
        assert!(panicked, "the predicate panics");
        assert_eq!(
            s.get_untracked(),
            expected,
            "as `Vec::retain` leaves it, with an index read: {read}"
        );
    }
}
