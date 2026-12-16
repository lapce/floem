//! Keyed `Vec` operations at 10 items and at 10,000, with and without 10,000 by-key readers,
//! for counting instructions under callgrind:
//!
//! ```text
//! valgrind --tool=callgrind --toggle-collect='keyed_scaling::measured' <bench binary> read 10000 0
//! ```
//!
//! The arguments are the operation (`read`, `write`, `write-first`, `unrelated`, `push`,
//! `push-read`, `write-key-read-index` or `write-index-read-key`), the number of items, and the
//! readers: a number of items read by key, each through a plain read of a field and a `try_`
//! read of an absent `Option` under it, or for the last two operations, `written` to read only
//! the items the loop writes. The last two read through the other handle from the one they
//! write through. Without arguments, runs every operation at each size and prints the time per
//! operation.

use std::{hint::black_box, time::Instant};

use floem_reactive::{Effect, SignalGet, SignalTrack, SignalUpdate};
use floem_store::Store;

#[derive(Store, Clone)]
struct Item {
    #[store(key, rename = key)]
    id: u32,
    x: u32,
    note: Option<u32>,
}

#[derive(Store)]
struct App {
    items: Vec<Item>,
    other: u32,
}

const OPS: u32 = 1_000;

#[derive(Clone, Copy, Debug)]
enum Op {
    /// A by-key read of a field.
    Read,
    /// A by-key write to a field.
    Write,
    /// A by-key write to a field of a store nothing has read by key: one write before the loop
    /// has made the key index, which every first use by key makes once.
    WriteFirst,
    /// A write to a field beside the `Vec`.
    Unrelated,
    /// A push of an item with a new key.
    Push,
    /// A push, then a by-key read of the item pushed.
    PushRead,
    /// A by-key write to a field, with the readers reading by index.
    WriteKeyReadIndex,
    /// A by-index write to a field, with the readers reading by key.
    WriteIndexReadKey,
}

/// The items read before the loop.
#[derive(Clone, Copy, Debug)]
enum Readers {
    /// The first this many.
    First(u32),
    /// The items the loop writes.
    Written,
}

fn item(id: u32) -> Item {
    Item {
        id,
        x: id,
        note: None,
    }
}

/// A store of `len` items, `readers` of them read, by index for `WriteKeyReadIndex` and by key
/// otherwise, and each key the loop reaches read and written once so that its paths exist; for
/// `WriteFirst`, one write by key instead.
fn store(op: Op, len: u32, readers: Readers) -> Store<App> {
    let s = Store::new(App {
        items: (0..len).map(item).collect(),
        other: 0,
    });
    let read: Vec<u32> = match readers {
        Readers::First(n) => (0..n.min(len)).collect(),
        Readers::Written => {
            let mut keys: Vec<u32> = (0..OPS).map(|i| key(i, len)).collect();
            keys.sort_unstable();
            keys.dedup();
            keys
        }
    };
    for id in read {
        if matches!(op, Op::WriteKeyReadIndex) {
            let it = s.items().at(id as usize);
            Effect::new(move |_| {
                it.x().track();
                it.note().inner().try_track();
            });
        } else {
            let it = s.items().by_key(id);
            Effect::new(move |_| {
                it.x().track();
                it.note().inner().try_track();
            });
        }
    }
    if matches!(op, Op::WriteFirst) {
        s.items().by_key(key(0, len)).x().set(0);
    } else {
        for i in 0..OPS {
            let x = s.items().by_key(key(i, len)).x();
            x.set(x.get_untracked() + 1);
        }
    }
    s.other().set(1);
    s
}

/// The `i`th key the loop reaches, spread over the `Vec`.
fn key(i: u32, len: u32) -> u32 {
    (i.wrapping_mul(7_919)) % len
}

#[inline(never)]
fn measured(s: Store<App>, op: Op, len: u32) {
    for i in 0..OPS {
        match op {
            Op::Read => {
                black_box(s.items().by_key(key(i, len)).x().get_untracked());
            }
            Op::Write | Op::WriteFirst | Op::WriteKeyReadIndex => {
                s.items().by_key(key(i, len)).x().set(i)
            }
            Op::WriteIndexReadKey => s.items().at(key(i, len) as usize).x().set(i),
            Op::Unrelated => s.other().set(i),
            Op::Push => s.items().push(item(len + i)),
            Op::PushRead => {
                s.items().push(item(len + i));
                black_box(s.items().by_key(len + i).x().get_untracked());
            }
        }
    }
}

fn parse_op(op: &str) -> Op {
    match op {
        "read" => Op::Read,
        "write" => Op::Write,
        "write-first" => Op::WriteFirst,
        "unrelated" => Op::Unrelated,
        "push" => Op::Push,
        "push-read" => Op::PushRead,
        "write-key-read-index" => Op::WriteKeyReadIndex,
        "write-index-read-key" => Op::WriteIndexReadKey,
        other => {
            panic!(
                "an op is `read`, `write`, `write-first`, `unrelated`, `push`, `push-read`, \
                 `write-key-read-index` or `write-index-read-key`, not {other:?}"
            )
        }
    }
}

fn parse_readers(readers: &str) -> Readers {
    match readers {
        "written" => Readers::Written,
        n => Readers::First(n.parse().expect("a reader count or `written`")),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let runs: Vec<(Op, u32, Readers)> = match args.as_slice() {
        [op, len, readers] => vec![(
            parse_op(op),
            len.parse().expect("a length"),
            parse_readers(readers),
        )],
        // `cargo bench` passes `--bench`.
        _ => {
            let mut runs = Vec::new();
            let none = Readers::First(0);
            for op in [Op::Read, Op::Write, Op::WriteFirst, Op::PushRead] {
                runs.extend([(op, 10, none), (op, 10_000, none)]);
            }
            for op in [Op::Unrelated, Op::Push] {
                runs.extend([(op, 10_000, none), (op, 10_000, Readers::First(10_000))]);
            }
            for op in [Op::WriteKeyReadIndex, Op::WriteIndexReadKey] {
                runs.extend([
                    (op, 10_000, Readers::Written),
                    (op, 10_000, Readers::First(10_000)),
                ]);
            }
            runs
        }
    };
    for (op, len, readers) in runs {
        let s = store(op, len, readers);
        let start = Instant::now();
        measured(s, op, len);
        let per_op = start.elapsed() / OPS;
        println!("{op:?} in {len} with {readers:?} readers: {per_op:?} per op");
    }
}
