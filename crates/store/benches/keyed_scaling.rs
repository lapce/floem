//! A by-key read and a field write in a keyed `Vec` of 10 items and of 10,000, for counting
//! instructions under callgrind:
//!
//! ```text
//! valgrind --tool=callgrind --toggle-collect='keyed_scaling::measured' <bench binary> read 10000
//! ```
//!
//! Without arguments, runs both operations at both sizes and prints the time per operation.

use std::{hint::black_box, time::Instant};

use floem_reactive::{SignalGet, SignalUpdate};
use floem_store::Store;

#[derive(Store, Clone)]
struct Item {
    #[store(key, rename = key)]
    id: u32,
    x: u32,
}

#[derive(Store)]
struct App {
    items: Vec<Item>,
}

const OPS: u32 = 1_000;

#[derive(Clone, Copy)]
enum Op {
    Read,
    Write,
}

/// A store of `len` items, each read and written once so that the paths the measured loop
/// takes exist.
fn store(len: u32) -> Store<App> {
    let s = Store::new(App {
        items: (0..len).map(|id| Item { id, x: id }).collect(),
    });
    for i in 0..OPS {
        let item = s.items().by_key(key(i, len));
        item.x().set(item.x().get_untracked() + 1);
    }
    s
}

/// The `i`th key the loop reaches, spread over the `Vec`.
fn key(i: u32, len: u32) -> u32 {
    (i.wrapping_mul(7_919)) % len
}

#[inline(never)]
fn measured(s: Store<App>, op: Op, len: u32) {
    for i in 0..OPS {
        let x = s.items().by_key(key(i, len)).x();
        match op {
            Op::Read => {
                black_box(x.get_untracked());
            }
            Op::Write => x.set(i),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let runs: Vec<(Op, u32)> = match args.as_slice() {
        [op, len] => {
            let op = match op.as_str() {
                "read" => Op::Read,
                "write" => Op::Write,
                other => panic!("an op is `read` or `write`, not {other:?}"),
            };
            vec![(op, len.parse().expect("a length"))]
        }
        // `cargo bench` passes `--bench`.
        _ => [Op::Read, Op::Write]
            .into_iter()
            .flat_map(|op| [(op, 10), (op, 10_000)])
            .collect(),
    };
    for (op, len) in runs {
        let s = store(len);
        let start = Instant::now();
        measured(s, op, len);
        let per_op = start.elapsed() / OPS;
        let name = match op {
            Op::Read => "read",
            Op::Write => "write",
        };
        println!("{name} in {len}: {per_op:?} per op");
    }
}
