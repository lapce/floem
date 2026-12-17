//! A push and a pop on a 10,000-element `Vec`, by index and through `at` on a keyed `Vec`, with
//! and without a reader on each index, for counting instructions under callgrind:
//!
//! ```text
//! valgrind --tool=callgrind --toggle-collect='index_scaling::measured' <bench binary> push index all
//! ```
//!
//! The arguments are the operation (`push` or `pop`), the `Vec` (`index`, of numbers, or
//! `keyed`, of keyed items read through `at`), and the readers (`all`: one per index, `none`,
//! or `popped`: one on each index the pops remove). Without arguments, runs every case and
//! prints the time per operation.

use std::time::Instant;

use floem_reactive::{Effect, SignalTrack};
use floem_store::Store;

#[derive(Store, Clone)]
struct Item {
    #[store(key, rename = key)]
    id: u32,
    x: u32,
}

const LEN: u32 = 10_000;
const OPS: u32 = 1_000;

#[derive(Clone, Copy, Debug)]
enum Op {
    Push,
    Pop,
}

#[derive(Clone, Copy, Debug)]
enum Readers {
    All,
    None,
    Popped,
}

enum Bench {
    Index(Store<Vec<u32>>),
    Keyed(Store<Vec<Item>>),
}

/// The indices read, one effect each.
fn read(readers: Readers) -> std::ops::Range<u32> {
    match readers {
        Readers::All => 0..LEN,
        Readers::None => 0..0,
        Readers::Popped => LEN - OPS..LEN,
    }
}

fn bench(keyed: bool, readers: Readers) -> Bench {
    if keyed {
        let s = Store::new((0..LEN).map(|id| Item { id, x: id }).collect::<Vec<_>>());
        for i in read(readers) {
            Effect::new(move |_| s.at(i as usize).try_track());
        }
        Bench::Keyed(s)
    } else {
        let s = Store::new((0..LEN).collect::<Vec<_>>());
        for i in read(readers) {
            Effect::new(move |_| s.at(i as usize).try_track());
        }
        Bench::Index(s)
    }
}

#[inline(never)]
fn measured(b: &Bench, op: Op) {
    for i in 0..OPS {
        match (b, op) {
            (Bench::Index(s), Op::Push) => s.push(LEN + i),
            (Bench::Index(s), Op::Pop) => {
                s.pop();
            }
            (Bench::Keyed(s), Op::Push) => s.push(Item { id: LEN + i, x: i }),
            (Bench::Keyed(s), Op::Pop) => {
                s.pop();
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let runs: Vec<(Op, bool, Readers)> = match args.as_slice() {
        [op, kind, readers] => vec![(
            match op.as_str() {
                "push" => Op::Push,
                "pop" => Op::Pop,
                other => panic!("an op is `push` or `pop`, not {other:?}"),
            },
            match kind.as_str() {
                "index" => false,
                "keyed" => true,
                other => panic!("a Vec is `index` or `keyed`, not {other:?}"),
            },
            match readers.as_str() {
                "all" => Readers::All,
                "none" => Readers::None,
                "popped" => Readers::Popped,
                other => panic!("readers are `all`, `none` or `popped`, not {other:?}"),
            },
        )],
        // `cargo bench` passes `--bench`.
        _ => {
            let mut runs = Vec::new();
            for keyed in [false, true] {
                runs.extend([
                    (Op::Push, keyed, Readers::None),
                    (Op::Push, keyed, Readers::All),
                    (Op::Pop, keyed, Readers::Popped),
                    (Op::Pop, keyed, Readers::All),
                ]);
            }
            runs
        }
    };
    for (op, keyed, readers) in runs {
        let b = bench(keyed, readers);
        let start = Instant::now();
        measured(&b, op);
        let per_op = start.elapsed() / OPS;
        let kind = if keyed { "keyed" } else { "index" };
        println!("{op:?} on {kind} with {readers:?} readers: {per_op:?} per op");
    }
}
