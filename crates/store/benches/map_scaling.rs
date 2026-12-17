//! Map operations at 10 entries and at 10,000, with and without by-key readers, for counting
//! instructions under callgrind:
//!
//! ```text
//! valgrind --tool=callgrind --toggle-collect='map_scaling::one::measured' <bench binary> hash insert 10000 all
//! ```
//!
//! The arguments are the map (`hash` or `btree`), the operation (`insert` of a new key, `remove`
//! or by-key `read`), the number of entries, and which keys are read by key, each through a
//! plain read of a field and a `try_` read of an absent `Option` under it: `none`, `all`, or
//! `touched`, the keys the loop reaches. Without arguments, runs every operation on each map and
//! prints the time per operation.

use std::{
    collections::{BTreeMap, HashMap},
    hint::black_box,
    time::Instant,
};

use floem_reactive::{Effect, SignalGet, SignalTrack};
use floem_store::Store;

#[derive(Store, Clone)]
struct Entry {
    x: u32,
    note: Option<u32>,
}

#[derive(Store)]
struct App {
    hash: HashMap<u32, Entry>,
    tree: BTreeMap<u32, Entry>,
}

const OPS: u32 = 1_000;

#[derive(Clone, Copy, Debug)]
enum Op {
    /// An insert at a new key.
    Insert,
    /// A remove of a present key.
    Remove,
    /// A by-key read of a field.
    Read,
}

#[derive(Clone, Copy, Debug)]
enum Readers {
    None,
    All,
    /// The keys the loop reaches.
    Touched,
}

fn entry(k: u32) -> Entry {
    Entry { x: k, note: None }
}

/// The `i`th key the loop reaches: distinct for `i` below `OPS`, spread over the map.
fn key(i: u32, len: u32) -> u32 {
    (i.wrapping_mul(7_919)) % len
}

macro_rules! run {
    ($s:expr, $field:ident, $op:expr, $len:expr, $readers:expr) => {{
        let (s, op, len, readers): (Store<App>, Op, u32, Readers) = ($s, $op, $len, $readers);
        let read = |k: u32| {
            let e = s.$field().by_key(k);
            Effect::new(move |_| {
                e.x().track();
                e.note().inner().try_track();
            });
        };
        match readers {
            Readers::None => {}
            Readers::All => (0..len).for_each(read),
            Readers::Touched => (0..OPS.min(len)).for_each(|i| read(key(i, len))),
        }
        #[inline(never)]
        fn measured(s: Store<App>, op: Op, len: u32) {
            for i in 0..OPS {
                match op {
                    Op::Insert => s.$field().insert(len + i, entry(len + i)),
                    Op::Remove => {
                        black_box(s.$field().remove(&key(i, len)));
                    }
                    Op::Read => {
                        black_box(s.$field().by_key(key(i, len)).x().get_untracked());
                    }
                }
            }
        }
        let start = Instant::now();
        measured(s, op, len);
        start.elapsed() / OPS
    }};
}

fn store(map: &str, len: u32) -> Store<App> {
    let entries = (0..len).map(|k| (k, entry(k)));
    match map {
        "hash" => Store::new(App {
            hash: entries.collect(),
            tree: BTreeMap::new(),
        }),
        _ => Store::new(App {
            hash: HashMap::new(),
            tree: entries.collect(),
        }),
    }
}

fn one(map: &str, op: Op, len: u32, readers: Readers) {
    let s = store(map, len);
    let per_op = match map {
        "hash" => run!(s, hash, op, len, readers),
        "btree" => run!(s, tree, op, len, readers),
        other => panic!("a map is `hash` or `btree`, not {other:?}"),
    };
    println!("{map} {op:?} in {len} with {readers:?} readers: {per_op:?} per op");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [map, op, len, readers] => {
            let op = match op.as_str() {
                "insert" => Op::Insert,
                "remove" => Op::Remove,
                "read" => Op::Read,
                other => panic!("an op is `insert`, `remove` or `read`, not {other:?}"),
            };
            let readers = match readers.as_str() {
                "none" => Readers::None,
                "all" => Readers::All,
                "touched" => Readers::Touched,
                other => panic!("readers are `none`, `all` or `touched`, not {other:?}"),
            };
            one(map, op, len.parse().expect("a length"), readers);
        }
        // `cargo bench` passes `--bench`.
        _ => {
            for map in ["hash", "btree"] {
                one(map, Op::Insert, 10_000, Readers::None);
                one(map, Op::Insert, 10_000, Readers::All);
                one(map, Op::Remove, 10_000, Readers::Touched);
                one(map, Op::Remove, 10_000, Readers::All);
                one(map, Op::Read, 10, Readers::None);
                one(map, Op::Read, 10_000, Readers::None);
            }
        }
    }
}
