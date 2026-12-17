//! Seeded random writes and readers over one nested shape, checked after every flush against a
//! reference model of the store's rules: which readers rerun, what each saw, and what plain reads
//! of absent paths return. Readers are disposed at random, so the model also checks that a write
//! releases what nothing reads.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

use floem_reactive::{Effect, Scope, SignalGet, SignalUpdate};
use floem_store::{Handle, Path, Source, Store};

#[derive(Clone, Debug, PartialEq, Store)]
struct Leaf {
    x: u32,
    y: Option<u32>,
}

/// An item of the keyed `Vec`.
#[derive(Clone, Debug, PartialEq, Store)]
struct Item {
    #[store(key, rename = key)]
    id: u32,
    x: u32,
    y: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Store)]
struct Shape {
    a: u32,
    leaf: Leaf,
    opt: Option<Leaf>,
    list: Vec<Leaf>,
    items: Vec<Item>,
    map: BTreeMap<u32, Leaf>,
}

/// The paths the readers and writes use. Indices run below `MAX_LEN`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum P {
    Root,
    A,
    Leaf,
    LeafX,
    LeafY,
    LeafYIn,
    Opt,
    OptIn,
    OptInX,
    OptInY,
    OptInYIn,
    List,
    Item(usize),
    ItemX(usize),
    ItemY(usize),
    ItemYIn(usize),
    Items,
    ByKey(u32),
    ByKeyId(u32),
    ByKeyX(u32),
    ByKeyY(u32),
    ByKeyYIn(u32),
    Map,
    MapKey(u32),
    MapKeyX(u32),
    MapKeyY(u32),
    MapKeyYIn(u32),
    At(usize),
    AtId(usize),
    AtX(usize),
    AtY(usize),
    AtYIn(usize),
}

const MAX_LEN: usize = 5;
/// Keys run below `KEYS`.
const KEYS: u32 = 7;

fn all_paths() -> Vec<P> {
    let mut paths = vec![
        P::Root,
        P::A,
        P::Leaf,
        P::LeafX,
        P::LeafY,
        P::LeafYIn,
        P::Opt,
        P::OptIn,
        P::OptInX,
        P::OptInY,
        P::OptInYIn,
        P::List,
    ];
    for i in 0..MAX_LEN {
        paths.extend([P::Item(i), P::ItemX(i), P::ItemY(i), P::ItemYIn(i)]);
    }
    paths.push(P::Items);
    for k in 0..KEYS {
        paths.extend([
            P::ByKey(k),
            P::ByKeyId(k),
            P::ByKeyX(k),
            P::ByKeyY(k),
            P::ByKeyYIn(k),
        ]);
    }
    paths.push(P::Map);
    for k in 0..KEYS {
        paths.extend([P::MapKey(k), P::MapKeyX(k), P::MapKeyY(k), P::MapKeyYIn(k)]);
    }
    for i in 0..MAX_LEN {
        paths.extend([P::At(i), P::AtId(i), P::AtX(i), P::AtY(i), P::AtYIn(i)]);
    }
    paths
}

/// The same path through the other handle to the item: by index for a path by key, by key
/// for a path by index (rule 2a). `None` where the item is absent in `s`, where the index holds
/// a later duplicate of a key, or where the path is not under an item.
fn alias(p: P, s: &Shape) -> Option<P> {
    let at = |k: u32| s.items.iter().position(|it| it.id == k);
    let key = |i: usize| {
        let k = s.items.get(i)?.id;
        (at(k) == Some(i)).then_some(k)
    };
    Some(match p {
        P::ByKey(k) => P::At(at(k)?),
        P::ByKeyId(k) => P::AtId(at(k)?),
        P::ByKeyX(k) => P::AtX(at(k)?),
        P::ByKeyY(k) => P::AtY(at(k)?),
        P::ByKeyYIn(k) => P::AtYIn(at(k)?),
        P::At(i) => P::ByKey(key(i)?),
        P::AtId(i) => P::ByKeyId(key(i)?),
        P::AtX(i) => P::ByKeyX(key(i)?),
        P::AtY(i) => P::ByKeyY(key(i)?),
        P::AtYIn(i) => P::ByKeyYIn(key(i)?),
        _ => return None,
    })
}

/// The same path under the key `to`.
fn with_key(p: P, to: u32) -> P {
    match p {
        P::ByKey(_) => P::ByKey(to),
        P::ByKeyId(_) => P::ByKeyId(to),
        P::ByKeyX(_) => P::ByKeyX(to),
        P::ByKeyY(_) => P::ByKeyY(to),
        P::ByKeyYIn(_) => P::ByKeyYIn(to),
        _ => unreachable!("not a keyed path: {p:?}"),
    }
}

/// The key a path under `map` goes through.
fn map_key(p: P) -> Option<u32> {
    match p {
        P::MapKey(k) | P::MapKeyX(k) | P::MapKeyY(k) | P::MapKeyYIn(k) => Some(k),
        _ => None,
    }
}

/// The key a path under `items` goes through.
fn key_of(p: P) -> Option<u32> {
    match p {
        P::ByKey(k) | P::ByKeyId(k) | P::ByKeyX(k) | P::ByKeyY(k) | P::ByKeyYIn(k) => Some(k),
        _ => None,
    }
}

fn parent(p: P) -> Option<P> {
    Some(match p {
        P::Root => return None,
        P::A | P::Leaf | P::Opt | P::List => P::Root,
        P::LeafX | P::LeafY => P::Leaf,
        P::LeafYIn => P::LeafY,
        P::OptIn => P::Opt,
        P::OptInX | P::OptInY => P::OptIn,
        P::OptInYIn => P::OptInY,
        P::Item(_) => P::List,
        P::ItemX(i) | P::ItemY(i) => P::Item(i),
        P::ItemYIn(i) => P::ItemY(i),
        P::Items => P::Root,
        P::ByKey(_) => P::Items,
        P::ByKeyId(k) | P::ByKeyX(k) | P::ByKeyY(k) => P::ByKey(k),
        P::ByKeyYIn(k) => P::ByKeyY(k),
        P::Map => P::Root,
        P::MapKey(_) => P::Map,
        P::MapKeyX(k) | P::MapKeyY(k) => P::MapKey(k),
        P::MapKeyYIn(k) => P::MapKeyY(k),
        P::At(_) => P::Items,
        P::AtId(i) | P::AtX(i) | P::AtY(i) => P::At(i),
        P::AtYIn(i) => P::AtY(i),
    })
}

/// Whether `p` is strictly under `above`.
fn under(p: P, above: P) -> bool {
    let mut cur = parent(p);
    while let Some(c) = cur {
        if c == above {
            return true;
        }
        cur = parent(c);
    }
    false
}

/// The `Debug` text of a leaf's value at a sub-path, where present.
fn leaf_value(l: &Leaf, sub: P) -> Option<String> {
    Some(match sub {
        P::Item(_) | P::OptIn | P::Leaf | P::MapKey(_) => format!("{l:?}"),
        P::ItemX(_) | P::OptInX | P::LeafX | P::MapKeyX(_) => format!("{:?}", l.x),
        P::ItemY(_) | P::OptInY | P::LeafY | P::MapKeyY(_) => format!("{:?}", l.y),
        P::ItemYIn(_) | P::OptInYIn | P::LeafYIn | P::MapKeyYIn(_) => format!("{:?}", l.y?),
        _ => unreachable!("not a leaf path: {sub:?}"),
    })
}

/// The `Debug` text of an item's value at a sub-path, where present.
fn item_value(it: &Item, sub: P) -> Option<String> {
    Some(match sub {
        P::ByKey(_) | P::At(_) => format!("{it:?}"),
        P::ByKeyId(_) | P::AtId(_) => format!("{:?}", it.id),
        P::ByKeyX(_) | P::AtX(_) => format!("{:?}", it.x),
        P::ByKeyY(_) | P::AtY(_) => format!("{:?}", it.y),
        P::ByKeyYIn(_) | P::AtYIn(_) => format!("{:?}", it.y?),
        _ => unreachable!("not an item path: {sub:?}"),
    })
}

fn by_key(s: &Shape, k: u32) -> Option<&Item> {
    s.items.iter().find(|it| it.id == k)
}

/// The model's value at `p`, as `Debug` text, where present.
fn value(s: &Shape, p: P) -> Option<String> {
    match p {
        P::Root => Some(format!("{s:?}")),
        P::A => Some(format!("{:?}", s.a)),
        P::Leaf | P::LeafX | P::LeafY | P::LeafYIn => leaf_value(&s.leaf, p),
        P::Opt => Some(format!("{:?}", s.opt)),
        P::OptIn | P::OptInX | P::OptInY | P::OptInYIn => leaf_value(s.opt.as_ref()?, p),
        P::List => Some(format!("{:?}", s.list)),
        P::Item(i) | P::ItemX(i) | P::ItemY(i) | P::ItemYIn(i) => leaf_value(s.list.get(i)?, p),
        P::Items => Some(format!("{:?}", s.items)),
        P::ByKey(k) | P::ByKeyId(k) | P::ByKeyX(k) | P::ByKeyY(k) | P::ByKeyYIn(k) => {
            item_value(by_key(s, k)?, p)
        }
        P::Map => Some(format!("{:?}", s.map)),
        P::MapKey(k) | P::MapKeyX(k) | P::MapKeyY(k) | P::MapKeyYIn(k) => {
            leaf_value(s.map.get(&k)?, p)
        }
        P::At(i) | P::AtId(i) | P::AtX(i) | P::AtY(i) | P::AtYIn(i) => {
            item_value(s.items.get(i)?, p)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Plain,
    Try,
    Members,
}

fn members(s: &Shape, p: P) -> String {
    match p {
        P::List => format!("{}", s.list.len()),
        P::Opt => format!("{}", s.opt.is_some()),
        P::LeafY => format!("{}", s.leaf.y.is_some()),
        P::Items => format!("{:?}", s.items.iter().map(|it| it.id).collect::<Vec<_>>()),
        P::Map => format!("{:?}", s.map.keys().collect::<Vec<_>>()),
        _ => unreachable!("not a membership path: {p:?}"),
    }
}

thread_local! {
    /// Whether the run reaches fields through `#[derive(Store)]` rather than `subfield`.
    static DERIVED: Cell<bool> = const { Cell::new(false) };
}

fn derived() -> bool {
    DERIVED.with(Cell::get)
}

fn leaf_x<S: Source, Q: Path<Root = S::Root, Value = Leaf>>(
    h: &Handle<S, Q>,
) -> Handle<S, floem_store::FieldStep<Q, u32>> {
    if derived() {
        h.x()
    } else {
        h.subfield(0, |l| &l.x, |l| &mut l.x)
    }
}

fn leaf_y<S: Source, Q: Path<Root = S::Root, Value = Leaf>>(
    h: &Handle<S, Q>,
) -> Handle<S, floem_store::FieldStep<Q, Option<u32>>> {
    if derived() {
        h.y()
    } else {
        h.subfield(1, |l| &l.y, |l| &mut l.y)
    }
}

fn item_id<S: Source, Q: Path<Root = S::Root, Value = Item>>(
    h: &Handle<S, Q>,
) -> Handle<S, floem_store::FieldStep<Q, u32>> {
    if derived() {
        h.key()
    } else {
        h.subfield(0, |l| &l.id, |l| &mut l.id)
    }
}

fn item_x<S: Source, Q: Path<Root = S::Root, Value = Item>>(
    h: &Handle<S, Q>,
) -> Handle<S, floem_store::FieldStep<Q, u32>> {
    if derived() {
        h.x()
    } else {
        h.subfield(1, |l| &l.x, |l| &mut l.x)
    }
}

fn item_y<S: Source, Q: Path<Root = S::Root, Value = Item>>(
    h: &Handle<S, Q>,
) -> Handle<S, floem_store::FieldStep<Q, Option<u32>>> {
    if derived() {
        h.y()
    } else {
        h.subfield(2, |l| &l.y, |l| &mut l.y)
    }
}

macro_rules! handles {
    ($s:expr) => {{
        let s = $s;
        if derived() {
            (s, s.a(), s.leaf(), s.opt(), s.list(), s.items(), s.map())
        } else {
            let a = s.subfield(0, |v: &Shape| &v.a, |v| &mut v.a);
            let leaf = s.subfield(1, |v: &Shape| &v.leaf, |v| &mut v.leaf);
            let opt = s.subfield(2, |v: &Shape| &v.opt, |v| &mut v.opt);
            let list = s.subfield(3, |v: &Shape| &v.list, |v| &mut v.list);
            let items = s.subfield(4, |v: &Shape| &v.items, |v| &mut v.items);
            let map = s.subfield(5, |v: &Shape| &v.map, |v| &mut v.map);
            (s, a, leaf, opt, list, items, map)
        }
    }};
}

/// Reads `p` through the store, as a reader of `kind` does.
fn read(store: Store<Shape>, p: P, kind: Kind) -> String {
    let (s, a, leaf, opt, list, items, map) = handles!(store);
    macro_rules! go {
        ($h:expr) => {
            match kind {
                Kind::Plain => format!("{:?}", $h.get()),
                Kind::Try => format!("{:?}", $h.try_get()),
                Kind::Members => unreachable!(),
            }
        };
    }
    match (p, kind) {
        (P::List, Kind::Members) => format!("{}", list.len()),
        (P::Opt, Kind::Members) => format!("{}", opt.is_some()),
        (P::LeafY, Kind::Members) => format!("{}", leaf_y(&leaf).is_some()),
        (P::Items, Kind::Members) => format!("{:?}", items.keys()),
        (P::Map, Kind::Members) => format!("{:?}", map.keys()),
        (P::Root, _) => go!(s),
        (P::A, _) => go!(a),
        (P::Leaf, _) => go!(leaf),
        (P::LeafX, _) => go!(leaf_x(&leaf)),
        (P::LeafY, _) => go!(leaf_y(&leaf)),
        (P::LeafYIn, _) => go!(leaf_y(&leaf).inner()),
        (P::Opt, _) => go!(opt),
        (P::OptIn, _) => go!(opt.inner()),
        (P::OptInX, _) => go!(leaf_x(&opt.inner())),
        (P::OptInY, _) => go!(leaf_y(&opt.inner())),
        (P::OptInYIn, _) => go!(leaf_y(&opt.inner()).inner()),
        (P::List, _) => go!(list),
        (P::Item(i), _) => go!(list.at(i)),
        (P::ItemX(i), _) => go!(leaf_x(&list.at(i))),
        (P::ItemY(i), _) => go!(leaf_y(&list.at(i))),
        (P::ItemYIn(i), _) => go!(leaf_y(&list.at(i)).inner()),
        (P::Items, _) => go!(items),
        (P::ByKey(k), _) => go!(items.by_key(k)),
        (P::ByKeyId(k), _) => go!(item_id(&items.by_key(k))),
        (P::ByKeyX(k), _) => go!(item_x(&items.by_key(k))),
        (P::ByKeyY(k), _) => go!(item_y(&items.by_key(k))),
        (P::ByKeyYIn(k), _) => go!(item_y(&items.by_key(k)).inner()),
        (P::Map, _) => go!(map),
        (P::MapKey(k), _) => go!(map.by_key(k)),
        (P::MapKeyX(k), _) => go!(leaf_x(&map.by_key(k))),
        (P::MapKeyY(k), _) => go!(leaf_y(&map.by_key(k))),
        (P::MapKeyYIn(k), _) => go!(leaf_y(&map.by_key(k)).inner()),
        (P::At(i), _) => go!(items.at(i)),
        (P::AtId(i), _) => go!(item_id(&items.at(i))),
        (P::AtX(i), _) => go!(item_x(&items.at(i))),
        (P::AtY(i), _) => go!(item_y(&items.at(i))),
        (P::AtYIn(i), _) => go!(item_y(&items.at(i)).inner()),
    }
}

/// A small xorshift generator, so a seed fixes the run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn leaf(&mut self) -> Leaf {
        Leaf {
            x: self.below(100) as u32,
            y: (self.below(3) > 0).then(|| self.below(100) as u32),
        }
    }

    /// A key not among `items`, if one is left.
    fn free_key(&mut self, items: &[Item]) -> Option<u32> {
        let free: Vec<u32> = (0..KEYS)
            .filter(|k| !items.iter().any(|it| it.id == *k))
            .collect();
        (!free.is_empty()).then(|| free[self.below(free.len())])
    }

    fn item(&mut self, id: u32) -> Item {
        let l = self.leaf();
        Item { id, x: l.x, y: l.y }
    }

    fn map(&mut self) -> BTreeMap<u32, Leaf> {
        (0..self.below(MAX_LEN))
            .map(|_| (self.below(KEYS as usize) as u32, self.leaf()))
            .collect()
    }

    fn items(&mut self) -> Vec<Item> {
        let mut items = Vec::new();
        for _ in 0..self.below(MAX_LEN) {
            if let Some(k) = self.free_key(&items) {
                let it = self.item(k);
                items.push(it);
            }
        }
        items
    }
}

/// A write, as the model applies it.
#[derive(Clone, Debug)]
enum Write {
    Set(P, Shape),
    Push(Leaf),
    Pop,
    Insert(usize, Leaf),
    Remove(usize),
    Truncate(usize),
    RetainEvenX,
    Clear,
    Swap(usize, usize),
    SortByX,
    KPush(Item),
    KRemove(u32),
    KSwap(usize, usize),
    KSortByX,
    KRetainEvenX,
    /// Writes the key field of the item at the first key, re-keying it to the second.
    KRekey(u32, u32),
    /// Writes the key field of the item at the index, re-keying it to the key.
    KRekeyAt(usize, u32),
    /// Appends the elements to `list` in one write.
    Extend(Vec<Leaf>),
    /// Makes `items` these items in one write: added, removed and reordered by key.
    KMembers(Vec<Item>),
    /// Inserts at a key of `map`: a new key, or a write of the present key's item.
    MInsert(u32, Leaf),
    MRemove(u32),
    MRetainEvenX,
    MClear,
    /// Makes `map` this map in one write: keys added and removed.
    MMembers(BTreeMap<u32, Leaf>),
    /// Patches the path with its value in the shape.
    Patch(P, Box<Shape>),
}

impl Write {
    /// Whether the write is an operation on `map`.
    fn map_members(&self) -> bool {
        matches!(
            self,
            Write::MInsert(..)
                | Write::MRemove(_)
                | Write::MRetainEvenX
                | Write::MClear
                | Write::MMembers(_)
        )
    }

    /// Whether the write is a collection operation on the keyed `Vec`.
    fn keyed_members(&self) -> bool {
        matches!(
            self,
            Write::KPush(_)
                | Write::KMembers(_)
                | Write::KRemove(_)
                | Write::KSwap(..)
                | Write::KSortByX
                | Write::KRetainEvenX
        )
    }
}

/// What a collection operation removed: each dropped index with the element it keeps, or the
/// items it removed from the keyed `Vec`.
#[derive(Clone)]
enum Dropped {
    List(Vec<(usize, Leaf)>),
    Items(Vec<(usize, Item)>),
    Map(Vec<(u32, Leaf)>),
}

/// Applies `w` to the model, returning whether the write happened, and what it dropped.
fn apply_model(s: &mut Shape, w: &Write) -> (bool, Option<Dropped>) {
    let len = s.list.len();
    match w {
        Write::Set(p, new) => {
            let present = value(s, *p).is_some();
            if present {
                set_model(s, *p, new);
            }
            (present, None)
        }
        Write::Push(l) => {
            s.list.push(l.clone());
            (true, Some(Dropped::List(vec![])))
        }
        Write::Pop => {
            let dropped = s.list.pop().map(|e| vec![(len - 1, e)]).unwrap_or_default();
            (true, Some(Dropped::List(dropped)))
        }
        Write::Insert(i, l) => {
            s.list.insert(*i, l.clone());
            (true, Some(Dropped::List(vec![])))
        }
        Write::Remove(i) => {
            let e = s.list.remove(*i);
            (true, Some(Dropped::List(vec![(len - 1, e)])))
        }
        Write::Truncate(n) => {
            let from = (*n).min(len);
            let dropped = s
                .list
                .drain(from..)
                .enumerate()
                .map(|(k, e)| (from + k, e))
                .collect();
            (true, Some(Dropped::List(dropped)))
        }
        Write::RetainEvenX => {
            let (kept, removed): (Vec<_>, Vec<_>) = std::mem::take(&mut s.list)
                .into_iter()
                .partition(|l| l.x % 2 == 0);
            s.list = kept;
            let from = s.list.len();
            (
                true,
                Some(Dropped::List(
                    removed
                        .into_iter()
                        .enumerate()
                        .map(|(k, e)| (from + k, e))
                        .collect(),
                )),
            )
        }
        Write::Clear => {
            let dropped = s.list.drain(..).enumerate().collect();
            (true, Some(Dropped::List(dropped)))
        }
        Write::Swap(i, j) => {
            s.list.swap(*i, *j);
            (true, Some(Dropped::List(vec![])))
        }
        Write::SortByX => {
            s.list.sort_by_key(|l| l.x);
            (true, Some(Dropped::List(vec![])))
        }
        Write::KPush(it) => {
            s.items.push(it.clone());
            (true, Some(Dropped::Items(vec![])))
        }
        Write::KRemove(k) => {
            let at = s.items.iter().position(|it| it.id == *k);
            let removed = at.map(|at| s.items.remove(at));
            let removed = removed.map(|it| (s.items.len(), it)).into_iter().collect();
            (true, Some(Dropped::Items(removed)))
        }
        Write::KSwap(i, j) => {
            s.items.swap(*i, *j);
            (true, Some(Dropped::Items(vec![])))
        }
        Write::KSortByX => {
            s.items.sort_by_key(|it| it.x);
            (true, Some(Dropped::Items(vec![])))
        }
        Write::KRetainEvenX => {
            let (kept, removed): (Vec<_>, Vec<_>) = std::mem::take(&mut s.items)
                .into_iter()
                .partition(|it| it.x % 2 == 0);
            s.items = kept;
            let from = s.items.len();
            let removed = removed
                .into_iter()
                .enumerate()
                .map(|(k, it)| (from + k, it))
                .collect();
            (true, Some(Dropped::Items(removed)))
        }
        Write::KRekeyAt(i, to) => match s.items.get_mut(*i) {
            Some(it) => {
                it.id = *to;
                (true, None)
            }
            None => (false, None),
        },
        Write::KRekey(k, to) => match s.items.iter_mut().find(|it| it.id == *k) {
            Some(it) => {
                it.id = *to;
                (true, None)
            }
            None => (false, None),
        },
        Write::Extend(tail) => {
            s.list.extend(tail.iter().cloned());
            (true, Some(Dropped::List(vec![])))
        }
        Write::KMembers(new) => {
            let from = new.len();
            let removed = std::mem::replace(&mut s.items, new.clone())
                .into_iter()
                .filter(|it| !new.iter().any(|n| n.id == it.id))
                .enumerate()
                .map(|(k, it)| (from + k, it))
                .collect();
            (true, Some(Dropped::Items(removed)))
        }
        Write::MInsert(k, l) => match s.map.insert(*k, l.clone()) {
            Some(_) => (true, None),
            None => (true, Some(Dropped::Map(vec![]))),
        },
        Write::MRemove(k) => {
            let removed = s.map.remove(k).map(|l| (*k, l)).into_iter().collect();
            (true, Some(Dropped::Map(removed)))
        }
        Write::MRetainEvenX => {
            let removed = s.map.extract_if(.., |_, l| l.x % 2 != 0).collect();
            (true, Some(Dropped::Map(removed)))
        }
        Write::MClear => {
            let removed = std::mem::take(&mut s.map).into_iter().collect();
            (true, Some(Dropped::Map(removed)))
        }
        Write::MMembers(new) => {
            let removed = std::mem::replace(&mut s.map, new.clone())
                .into_iter()
                .filter(|(k, _)| !new.contains_key(k))
                .collect();
            (true, Some(Dropped::Map(removed)))
        }
        Write::Patch(..) => unreachable!("expanded by patch_writes"),
    }
}

/// A shape that `Write::Set(p, ..)` takes to write `t`'s value at `p`.
fn carry(t: &Shape, p: P) -> Shape {
    let mut c = t.clone();
    let opt = || t.opt.clone().expect("present");
    let item = |k: u32| by_key(t, k).expect("present").clone();
    match p {
        P::LeafYIn => c.leaf.x = t.leaf.y.expect("present"),
        P::OptIn => c.leaf = opt(),
        P::OptInX => c.leaf.x = opt().x,
        P::OptInY => c.leaf.y = opt().y,
        P::OptInYIn => c.leaf.x = opt().y.expect("present"),
        P::Item(i) => c.leaf = t.list[i].clone(),
        P::ItemX(i) => c.leaf.x = t.list[i].x,
        P::ItemY(i) => c.leaf.y = t.list[i].y,
        P::ItemYIn(i) => c.leaf.x = t.list[i].y.expect("present"),
        P::ByKey(k) | P::ByKeyX(k) | P::ByKeyY(k) => (c.leaf.x, c.leaf.y) = (item(k).x, item(k).y),
        P::ByKeyYIn(k) => c.leaf.x = item(k).y.expect("present"),
        P::MapKey(k) | P::MapKeyX(k) | P::MapKeyY(k) => c.leaf = t.map[&k].clone(),
        P::MapKeyYIn(k) => c.leaf.x = t.map[&k].y.expect("present"),
        P::At(i) | P::AtX(i) | P::AtY(i) => (c.leaf.x, c.leaf.y) = (t.items[i].x, t.items[i].y),
        P::AtYIn(i) => c.leaf.x = t.items[i].y.expect("present"),
        _ => {}
    }
    c
}

/// The writes a patch of `p` in `s` with `t`'s value there makes, by the documented rules:
/// leaves are compared, structs patch field by field, an `Option` patches its inner value
/// while `Some` on both sides, a `Vec` by index patches its common length then its tail, and a
/// keyed `Vec` patches the items it keeps by key, then writes its membership if that changed,
/// and a map does the same by key.
fn patch_writes(s: &Shape, p: P, t: &Shape, out: &mut Vec<Write>) {
    let leaf = |p: P, out: &mut Vec<Write>| {
        if value(s, p) != value(t, p) {
            out.push(Write::Set(p, carry(t, p)));
        }
    };
    let option = |p: P, inner: P, out: &mut Vec<Write>| match (
        value(s, inner).is_some(),
        value(t, inner).is_some(),
    ) {
        (true, true) => patch_writes(s, inner, t, out),
        (false, false) => {}
        _ => out.push(Write::Set(p, carry(t, p))),
    };
    match p {
        P::Root => {
            for f in [P::A, P::Leaf, P::Opt, P::List, P::Items, P::Map] {
                patch_writes(s, f, t, out);
            }
        }
        P::A
        | P::LeafX
        | P::LeafYIn
        | P::OptInX
        | P::OptInYIn
        | P::ItemX(_)
        | P::ItemYIn(_)
        | P::ByKeyId(_)
        | P::ByKeyX(_)
        | P::ByKeyYIn(_)
        | P::MapKeyX(_)
        | P::MapKeyYIn(_)
        | P::AtX(_)
        | P::AtYIn(_) => leaf(p, out),
        P::AtId(i) => {
            if s.items[i].id != t.items[i].id {
                out.push(Write::KRekeyAt(i, t.items[i].id));
            }
        }
        P::Leaf => {
            patch_writes(s, P::LeafX, t, out);
            patch_writes(s, P::LeafY, t, out);
        }
        P::OptIn => {
            patch_writes(s, P::OptInX, t, out);
            patch_writes(s, P::OptInY, t, out);
        }
        P::Item(i) => {
            patch_writes(s, P::ItemX(i), t, out);
            patch_writes(s, P::ItemY(i), t, out);
        }
        P::At(i) => {
            patch_writes(s, P::AtId(i), t, out);
            patch_writes(s, P::AtX(i), t, out);
            patch_writes(s, P::AtY(i), t, out);
        }
        P::ByKey(k) => {
            patch_writes(s, P::ByKeyId(k), t, out);
            patch_writes(s, P::ByKeyX(k), t, out);
            patch_writes(s, P::ByKeyY(k), t, out);
        }
        P::LeafY => option(p, P::LeafYIn, out),
        P::Opt => option(p, P::OptIn, out),
        P::OptInY => option(p, P::OptInYIn, out),
        P::ItemY(i) => option(p, P::ItemYIn(i), out),
        P::ByKeyY(k) => option(p, P::ByKeyYIn(k), out),
        P::MapKey(k) => {
            patch_writes(s, P::MapKeyX(k), t, out);
            patch_writes(s, P::MapKeyY(k), t, out);
        }
        P::MapKeyY(k) => option(p, P::MapKeyYIn(k), out),
        P::Map => {
            for k in t.map.keys() {
                if s.map.contains_key(k) {
                    patch_writes(s, P::MapKey(*k), t, out);
                }
            }
            if !s.map.keys().eq(t.map.keys()) {
                out.push(Write::MMembers(t.map.clone()));
            }
        }
        P::AtY(i) => option(p, P::AtYIn(i), out),
        P::List => {
            let common = s.list.len().min(t.list.len());
            for i in 0..common {
                patch_writes(s, P::Item(i), t, out);
            }
            if t.list.len() > common {
                out.push(Write::Extend(t.list[common..].to_vec()));
            } else if s.list.len() > common {
                out.push(Write::Truncate(common));
            }
        }
        P::Items => {
            for it in &t.items {
                if by_key(s, it.id).is_some() {
                    patch_writes(s, P::ByKey(it.id), t, out);
                }
            }
            let keys = |v: &[Item]| v.iter().map(|it| it.id).collect::<Vec<_>>();
            if keys(&s.items) != keys(&t.items) {
                out.push(Write::KMembers(t.items.clone()));
            }
        }
    }
}

/// Copies the value at `p` from `new` into `s`.
fn set_model(s: &mut Shape, p: P, new: &Shape) {
    match p {
        P::Root => *s = new.clone(),
        P::A => s.a = new.a,
        P::Leaf => s.leaf = new.leaf.clone(),
        P::LeafX => s.leaf.x = new.leaf.x,
        P::LeafY => s.leaf.y = new.leaf.y,
        P::LeafYIn => s.leaf.y = Some(new.leaf.x),
        P::Opt => s.opt = new.opt.clone(),
        P::OptIn => s.opt = Some(new.leaf.clone()),
        P::OptInX => s.opt.as_mut().unwrap().x = new.leaf.x,
        P::OptInY => s.opt.as_mut().unwrap().y = new.leaf.y,
        P::OptInYIn => s.opt.as_mut().unwrap().y = Some(new.leaf.x),
        P::List => s.list = new.list.clone(),
        P::Item(i) => s.list[i] = new.leaf.clone(),
        P::ItemX(i) => s.list[i].x = new.leaf.x,
        P::ItemY(i) => s.list[i].y = new.leaf.y,
        P::ItemYIn(i) => s.list[i].y = Some(new.leaf.x),
        P::Items => s.items = new.items.clone(),
        P::ByKey(k) => {
            let it = s.items.iter_mut().find(|it| it.id == k).unwrap();
            (it.x, it.y) = (new.leaf.x, new.leaf.y);
        }
        P::ByKeyId(_) => unreachable!("re-keyed by KRekey"),
        P::ByKeyX(k) => s.items.iter_mut().find(|it| it.id == k).unwrap().x = new.leaf.x,
        P::ByKeyY(k) => s.items.iter_mut().find(|it| it.id == k).unwrap().y = new.leaf.y,
        P::ByKeyYIn(k) => s.items.iter_mut().find(|it| it.id == k).unwrap().y = Some(new.leaf.x),
        P::Map => s.map = new.map.clone(),
        P::MapKey(k) => *s.map.get_mut(&k).unwrap() = new.leaf.clone(),
        P::MapKeyX(k) => s.map.get_mut(&k).unwrap().x = new.leaf.x,
        P::MapKeyY(k) => s.map.get_mut(&k).unwrap().y = new.leaf.y,
        P::MapKeyYIn(k) => s.map.get_mut(&k).unwrap().y = Some(new.leaf.x),
        P::At(i) => (s.items[i].x, s.items[i].y) = (new.leaf.x, new.leaf.y),
        P::AtId(_) => unreachable!("re-keyed by KRekeyAt"),
        P::AtX(i) => s.items[i].x = new.leaf.x,
        P::AtY(i) => s.items[i].y = new.leaf.y,
        P::AtYIn(i) => s.items[i].y = Some(new.leaf.x),
    }
}

/// Makes the write `w` through the store.
fn apply_store(store: Store<Shape>, w: &Write) {
    let (s, a, leaf, opt, list, items, map) = handles!(store);
    match w {
        Write::Set(p, new) => match *p {
            P::Root => s.set(new.clone()),
            P::A => a.set(new.a),
            P::Leaf => leaf.set(new.leaf.clone()),
            P::LeafX => leaf_x(&leaf).set(new.leaf.x),
            P::LeafY => leaf_y(&leaf).set(new.leaf.y),
            P::LeafYIn => leaf_y(&leaf).inner().set(new.leaf.x),
            P::Opt => opt.set(new.opt.clone()),
            P::OptIn => opt.inner().set(new.leaf.clone()),
            P::OptInX => leaf_x(&opt.inner()).set(new.leaf.x),
            P::OptInY => leaf_y(&opt.inner()).set(new.leaf.y),
            P::OptInYIn => leaf_y(&opt.inner()).inner().set(new.leaf.x),
            P::List => list.set(new.list.clone()),
            P::Item(i) => list.at(i).set(new.leaf.clone()),
            P::ItemX(i) => leaf_x(&list.at(i)).set(new.leaf.x),
            P::ItemY(i) => leaf_y(&list.at(i)).set(new.leaf.y),
            P::ItemYIn(i) => leaf_y(&list.at(i)).inner().set(new.leaf.x),
            P::Items => items.set(new.items.clone()),
            P::ByKey(k) => items.by_key(k).set(Item {
                id: k,
                x: new.leaf.x,
                y: new.leaf.y,
            }),
            P::ByKeyId(_) => unreachable!("re-keyed by KRekey"),
            P::ByKeyX(k) => item_x(&items.by_key(k)).set(new.leaf.x),
            P::ByKeyY(k) => item_y(&items.by_key(k)).set(new.leaf.y),
            P::ByKeyYIn(k) => item_y(&items.by_key(k)).inner().set(new.leaf.x),
            P::Map => map.set(new.map.clone()),
            P::MapKey(k) => map.by_key(k).set(new.leaf.clone()),
            P::MapKeyX(k) => leaf_x(&map.by_key(k)).set(new.leaf.x),
            P::MapKeyY(k) => leaf_y(&map.by_key(k)).set(new.leaf.y),
            P::MapKeyYIn(k) => leaf_y(&map.by_key(k)).inner().set(new.leaf.x),
            P::At(i) => {
                if let Some(id) = item_id(&items.at(i)).try_get_untracked() {
                    items.at(i).set(Item {
                        id,
                        x: new.leaf.x,
                        y: new.leaf.y,
                    });
                }
            }
            P::AtId(_) => unreachable!("re-keyed by KRekeyAt"),
            P::AtX(i) => item_x(&items.at(i)).set(new.leaf.x),
            P::AtY(i) => item_y(&items.at(i)).set(new.leaf.y),
            P::AtYIn(i) => item_y(&items.at(i)).inner().set(new.leaf.x),
        },
        Write::Push(l) => list.push(l.clone()),
        Write::Pop => {
            list.pop();
        }
        Write::Insert(i, l) => list.insert(*i, l.clone()),
        Write::Remove(i) => list.remove(*i),
        Write::Truncate(n) => list.truncate(*n),
        Write::RetainEvenX => list.retain(|l| l.x % 2 == 0),
        Write::Clear => list.clear(),
        Write::Swap(i, j) => list.swap(*i, *j),
        Write::SortByX => list.sort_by(|l, r| l.x.cmp(&r.x)),
        Write::KPush(it) => items.push(it.clone()),
        Write::KRemove(k) => {
            items.remove_by_key(k);
        }
        Write::KSwap(i, j) => items.swap(*i, *j),
        Write::KSortByX => items.sort_by(|l, r| l.x.cmp(&r.x)),
        Write::KRetainEvenX => items.retain(|it| it.x % 2 == 0),
        Write::KRekey(k, to) => item_id(&items.by_key(*k)).set(*to),
        Write::MInsert(k, l) => map.insert(*k, l.clone()),
        Write::MRemove(k) => {
            map.remove(k);
        }
        Write::MRetainEvenX => map.retain(|_, l| l.x % 2 == 0),
        Write::MClear => map.clear(),
        Write::Extend(_) | Write::KMembers(_) | Write::MMembers(_) => {
            unreachable!("only inside a patch")
        }
        Write::KRekeyAt(i, to) => item_id(&items.at(*i)).set(*to),
        Write::Patch(p, t) => {
            let opt_value = || t.opt.clone().expect("present");
            let item = |k: u32| by_key(t, k).expect("present").clone();
            let y_in = |y: Option<u32>| y.expect("present");
            match *p {
                P::Root => s.patch((**t).clone()),
                P::A => a.patch(t.a),
                P::Leaf => leaf.patch(t.leaf.clone()),
                P::LeafX => leaf_x(&leaf).patch(t.leaf.x),
                P::LeafY => leaf_y(&leaf).patch(t.leaf.y),
                P::LeafYIn => leaf_y(&leaf).inner().patch(y_in(t.leaf.y)),
                P::Opt => opt.patch(t.opt.clone()),
                P::OptIn => opt.inner().patch(opt_value()),
                P::OptInX => leaf_x(&opt.inner()).patch(opt_value().x),
                P::OptInY => leaf_y(&opt.inner()).patch(opt_value().y),
                P::OptInYIn => leaf_y(&opt.inner()).inner().patch(y_in(opt_value().y)),
                P::List => list.patch(t.list.clone()),
                P::Item(i) => list.at(i).patch(t.list[i].clone()),
                P::ItemX(i) => leaf_x(&list.at(i)).patch(t.list[i].x),
                P::ItemY(i) => leaf_y(&list.at(i)).patch(t.list[i].y),
                P::ItemYIn(i) => leaf_y(&list.at(i)).inner().patch(y_in(t.list[i].y)),
                P::Items => items.patch(t.items.clone()),
                P::ByKey(k) => items.by_key(k).patch(item(k)),
                P::ByKeyId(_) => unreachable!("re-keyed by KRekey"),
                P::ByKeyX(k) => item_x(&items.by_key(k)).patch(item(k).x),
                P::ByKeyY(k) => item_y(&items.by_key(k)).patch(item(k).y),
                P::ByKeyYIn(k) => item_y(&items.by_key(k)).inner().patch(y_in(item(k).y)),
                P::Map => map.patch(t.map.clone()),
                P::MapKey(k) => map.by_key(k).patch(t.map[&k].clone()),
                P::MapKeyX(k) => leaf_x(&map.by_key(k)).patch(t.map[&k].x),
                P::MapKeyY(k) => leaf_y(&map.by_key(k)).patch(t.map[&k].y),
                P::MapKeyYIn(k) => leaf_y(&map.by_key(k)).inner().patch(y_in(t.map[&k].y)),
                P::At(i) => items.at(i).patch(t.items[i].clone()),
                P::AtId(_) => unreachable!("re-keyed by KRekeyAt"),
                P::AtX(i) => item_x(&items.at(i)).patch(t.items[i].x),
                P::AtY(i) => item_y(&items.at(i)).patch(t.items[i].y),
                P::AtYIn(i) => item_y(&items.at(i)).inner().patch(y_in(t.items[i].y)),
            }
        }
    }
}

/// The path a write is made at, on the model before it.
fn written(w: &Write, before: &Shape) -> P {
    match w {
        Write::Set(p, _) => *p,
        Write::KRekey(k, _) => P::ByKeyId(*k),
        Write::KRekeyAt(i, _) => P::AtId(*i),
        w if w.keyed_members() => P::Items,
        Write::MInsert(k, _) if before.map.contains_key(k) => P::MapKey(*k),
        w if w.map_members() => P::Map,
        _ => P::List,
    }
}

fn random_shape(rng: &mut Rng) -> Shape {
    Shape {
        a: rng.below(100) as u32,
        leaf: rng.leaf(),
        opt: (rng.below(3) > 0).then(|| rng.leaf()),
        list: (0..rng.below(MAX_LEN)).map(|_| rng.leaf()).collect(),
        items: rng.items(),
        map: rng.map(),
    }
}

fn random_write(rng: &mut Rng, s: &Shape) -> Write {
    if rng.below(5) > 0 {
        return random_plain_write(rng, s);
    }
    let mut t = s.clone();
    for _ in 0..=rng.below(3) {
        let w = random_plain_write(rng, &t);
        apply_model(&mut t, &w);
    }
    let paths: Vec<P> = all_paths()
        .into_iter()
        .filter(|p| !matches!(p, P::ByKeyId(_) | P::AtId(_)) && value(&t, *p).is_some())
        // Keys stay distinct: an index patch may re-key only to a key no other item has.
        .filter(|p| match *p {
            P::At(i) => s.items.get(i).is_none_or(|it| {
                let to = t.items[i].id;
                to == it.id || by_key(s, to).is_none()
            }),
            _ => true,
        })
        .collect();
    let p = paths[rng.below(paths.len())];
    Write::Patch(p, Box::new(t))
}

fn random_plain_write(rng: &mut Rng, s: &Shape) -> Write {
    let len = s.list.len();
    let items = s.items.len();
    match rng.below(26) {
        0..=3 => {
            let paths: Vec<P> = all_paths()
                .into_iter()
                .filter(|p| !matches!(p, P::ByKeyId(_) | P::AtId(_)))
                .collect();
            let p = paths[rng.below(paths.len())];
            let mut new = random_shape(rng);
            new.list.truncate(MAX_LEN - 1);
            Write::Set(p, new)
        }
        4 if len < MAX_LEN => Write::Push(rng.leaf()),
        5 => Write::Pop,
        6 if len < MAX_LEN => Write::Insert(rng.below(len + 1), rng.leaf()),
        7 if len > 0 => Write::Remove(rng.below(len)),
        8 => Write::Truncate(rng.below(MAX_LEN)),
        9 => Write::RetainEvenX,
        10 if rng.below(3) == 0 => Write::Clear,
        11 if len > 0 => Write::Swap(rng.below(len), rng.below(len)),
        12 => Write::SortByX,
        13 | 14 if items < MAX_LEN => match rng.free_key(&s.items) {
            Some(k) => Write::KPush(rng.item(k)),
            None => Write::KSortByX,
        },
        15 => Write::KRemove(rng.below(KEYS as usize) as u32),
        16 if items > 0 => Write::KSwap(rng.below(items), rng.below(items)),
        17 => Write::KSortByX,
        18 => Write::KRetainEvenX,
        19 => match rng.free_key(&s.items) {
            Some(to) => Write::KRekey(rng.below(KEYS as usize) as u32, to),
            None => Write::KSortByX,
        },
        20 | 21 => Write::MInsert(rng.below(KEYS as usize) as u32, rng.leaf()),
        22 => Write::MRemove(rng.below(KEYS as usize) as u32),
        23 => Write::MRetainEvenX,
        24 if rng.below(3) == 0 => Write::MClear,
        25 => match rng.free_key(&s.items) {
            Some(to) => Write::KRekeyAt(rng.below(MAX_LEN), to),
            None => Write::KSortByX,
        },
        _ => Write::Set(P::A, random_shape(rng)),
    }
}

struct Reader {
    path: P,
    kind: Kind,
    runs: Rc<RefCell<Vec<String>>>,
    scope: Scope,
}

fn add_reader(store: Store<Shape>, path: P, kind: Kind) -> Reader {
    let runs = Rc::new(RefCell::new(Vec::new()));
    let r = runs.clone();
    let scope = Scope::new();
    scope.enter(|| Effect::new(move |_| r.borrow_mut().push(read(store, path, kind))));
    Reader {
        path,
        kind,
        runs,
        scope,
    }
}

/// Adds a reader of a random path and kind; plain readers only of present paths.
fn random_reader(rng: &mut Rng, store: Store<Shape>, s: &Shape) -> Reader {
    loop {
        let paths = all_paths();
        let p = paths[rng.below(paths.len())];
        let kind = match rng.below(3) {
            0 => Kind::Plain,
            1 => Kind::Try,
            _ => Kind::Members,
        };
        let members_path = matches!(p, P::List | P::Opt | P::LeafY | P::Items | P::Map);
        match kind {
            Kind::Members if !members_path => continue,
            Kind::Plain if value(s, p).is_none() => continue,
            _ => return add_reader(store, p, kind),
        }
    }
}

/// Whether the rules rerun a `kind` reader of `r` after the write `write`, given the model
/// before and after.
fn reruns(r: P, kind: Kind, write: &Write, before: &Shape, after: &Shape) -> bool {
    targets(write, before, after)
        .into_iter()
        .any(|w| reruns_at(r, kind, w, write, before, after))
}

/// The paths a write is made at: where it is written, and that path's alias (rule 2a) where
/// the alias is present after the write. An alias the write made absent, as a re-key does to
/// the old key, follows rule 6 instead.
fn targets(write: &Write, before: &Shape, after: &Shape) -> Vec<P> {
    let w = written(write, before);
    let mut out = vec![w];
    if let Some(a) = alias(w, before)
        && value(after, a).is_some()
    {
        out.push(a);
    }
    out
}

/// As `reruns`, for the write made at `w`.
fn reruns_at(r: P, kind: Kind, w: P, write: &Write, before: &Shape, after: &Shape) -> bool {
    let (was, is) = (value(before, r).is_some(), value(after, r).is_some());
    let rekey = matches!(write, Write::KRekey(..) | Write::KRekeyAt(..));
    if rekey && r == P::Items && kind == Kind::Members {
        return true;
    }
    if r == w {
        return true;
    }
    if under(w, r) {
        return kind != Kind::Members;
    }
    if under(r, w) {
        if let (Some(i), Some(changed)) = (list_index(r), list_changed(write, before))
            && !changed(i)
        {
            return false;
        }
        if let Some(i) = item_index(r)
            && write.keyed_members()
            && !item_changed(write, before, after, i)
        {
            return false;
        }
        let by_key = (write.keyed_members() && key_of(r).is_some())
            || (w == P::Map && write.map_members() && map_key(r).is_some());
        if by_key {
            return match (was, is) {
                (false, true) => true,
                (true, false) => kind == Kind::Try,
                _ => false,
            };
        }
        return match (was, is) {
            (_, true) => true,
            (true, false) => kind == Kind::Try,
            (false, false) => false,
        };
    }
    if rekey {
        return match (was, is) {
            (false, true) => true,
            (true, false) => kind == Kind::Try,
            _ => false,
        };
    }
    false
}

/// The index of `list` that `r` is at or under.
fn list_index(r: P) -> Option<usize> {
    match r {
        P::Item(i) | P::ItemX(i) | P::ItemY(i) | P::ItemYIn(i) => Some(i),
        _ => None,
    }
}

/// The index of an item of `items` that `r` is at or under, by index.
fn item_index(r: P) -> Option<usize> {
    match r {
        P::At(i) | P::AtId(i) | P::AtX(i) | P::AtY(i) | P::AtYIn(i) => Some(i),
        _ => None,
    }
}

/// Whether a membership write to `items` changed index `i`: with distinct keys, whether it
/// holds another item or none, and both indices of a swap.
fn item_changed(write: &Write, before: &Shape, after: &Shape, i: usize) -> bool {
    if let Write::KSwap(a, b) = write {
        return i == *a || i == *b;
    }
    let key = |s: &Shape| s.items.get(i).map(|it| it.id);
    key(before) != key(after)
}

/// For a collection operation on `list`, whether it changed the value at an index (rule 7);
/// `None` for any other write.
fn list_changed(write: &Write, before: &Shape) -> Option<Box<dyn Fn(usize) -> bool>> {
    let len = before.list.len();
    Some(match write {
        Write::Push(_) | Write::Extend(_) => Box::new(move |i| i >= len),
        Write::Pop => Box::new(move |i| i + 1 == len),
        Write::Insert(k, _) | Write::Remove(k) | Write::Truncate(k) => {
            let k = *k;
            Box::new(move |i| i >= k)
        }
        Write::RetainEvenX => {
            let first = before.list.iter().position(|l| l.x % 2 != 0);
            Box::new(move |i| first.is_some_and(|f| i >= f))
        }
        Write::Clear => Box::new(|_| true),
        Write::Swap(a, b) => {
            let (a, b) = (*a, *b);
            Box::new(move |i| i == a || i == b)
        }
        Write::SortByX => {
            let mut order: Vec<usize> = (0..len).collect();
            order.sort_by_key(|&k| before.list[k].x);
            Box::new(move |i| order.get(i).is_some_and(|&from| from != i))
        }
        _ => return None,
    })
}

/// A value a path kept: what a plain read there or below reads.
#[derive(Clone)]
enum Kept {
    /// The store before a `set`: read the path in it.
    Before(Box<Shape>),
    /// An element a collection operation removed, kept by its index.
    Element(Leaf),
    /// An item a collection operation removed, kept by its key.
    Item(Item),
    /// A re-keyed item: read it under its new key.
    Redirect(u32),
}

/// Updates the kept values after a write at `w`: a path the write made absent, whose parent is
/// present, keeps the value removed; paths under it, and every path present again, keep nothing.
fn update_kept(
    kept: &mut HashMap<P, Kept>,
    write: &Write,
    before: &Shape,
    after: &Shape,
    dropped: &Option<Dropped>,
) {
    for w in targets(write, before, after) {
        kept_under(kept, w, before, after, dropped);
    }
    let rekeyed = match write {
        Write::KRekey(k, to) => Some((*k, *to)),
        Write::KRekeyAt(i, to) => Some((before.items[*i].id, *to)),
        _ => None,
    };
    if let Some((k, to)) = rekeyed {
        kept.retain(|c, _| key_of(*c) != Some(k) && key_of(*c) != Some(to));
        kept.insert(P::ByKey(k), Kept::Redirect(to));
    }
}

/// `update_kept` for the paths at and under `w`, one path the write was made at.
fn kept_under(
    kept: &mut HashMap<P, Kept>,
    w: P,
    before: &Shape,
    after: &Shape,
    dropped: &Option<Dropped>,
) {
    let newly_absent = |c: P| value(before, c).is_some() && value(after, c).is_none();
    for c in all_paths() {
        if c != w && !under(c, w) {
            continue;
        }
        if value(after, c).is_some() {
            kept.remove(&c);
            continue;
        }
        let mut above = parent(c);
        let mut under_removed = false;
        while let Some(a) = above {
            if (a == w || under(a, w)) && newly_absent(a) {
                under_removed = true;
            }
            above = parent(a);
        }
        if under_removed {
            kept.remove(&c);
        } else if newly_absent(c) {
            let k = match dropped {
                None => Some(Kept::Before(Box::new(before.clone()))),
                Some(Dropped::List(dropped)) => match c {
                    P::Item(i) => dropped
                        .iter()
                        .find(|(at, _)| *at == i)
                        .map(|(_, e)| Kept::Element(e.clone())),
                    // A path under an element that an operation moved keeps nothing.
                    _ => None,
                },
                Some(Dropped::Items(removed)) => match c {
                    P::ByKey(k) => removed
                        .iter()
                        .find(|(_, it)| it.id == k)
                        .map(|(_, it)| Kept::Item(it.clone())),
                    P::At(i) => removed
                        .iter()
                        .find(|(at, _)| *at == i)
                        .map(|(_, it)| Kept::Item(it.clone())),
                    _ => None,
                },
                Some(Dropped::Map(removed)) => match c {
                    P::MapKey(k) => removed
                        .iter()
                        .find(|(at, _)| *at == k)
                        .map(|(_, l)| Kept::Element(l.clone())),
                    _ => None,
                },
            };
            match k {
                Some(k) => kept.insert(c, k),
                None => kept.remove(&c),
            };
        }
    }
}

/// Drops the kept values of paths that no live reader reads, at or under, and that no kept
/// redirect still held points at: they are released once their last reader goes.
fn release(kept: &mut HashMap<P, Kept>, readers: &[Reader]) {
    let mut held: Vec<P> = kept
        .keys()
        .copied()
        .filter(|c| readers.iter().any(|r| r.path == *c || under(r.path, *c)))
        .collect();
    loop {
        let pinned: Vec<u32> = held
            .iter()
            .filter_map(|c| match kept.get(c) {
                Some(Kept::Redirect(to)) => Some(*to),
                _ => None,
            })
            .collect();
        let more: Vec<P> = kept
            .keys()
            .copied()
            .filter(|c| !held.contains(c) && key_of(*c).is_some_and(|k| pinned.contains(&k)))
            .collect();
        if more.is_empty() {
            break;
        }
        held.extend(more);
    }
    kept.retain(|c, _| held.contains(c));
}

/// What a plain read of the absent `r` returns: the kept value of the nearest path at or above
/// it, among `r` and its absent ancestors.
fn kept_value(kept: &HashMap<P, Kept>, after: &Shape, r: P) -> Option<String> {
    let mut cur = Some(r);
    while let Some(c) = cur {
        if value(after, c).is_some() {
            return None;
        }
        if let Some(k) = kept.get(&c) {
            return match k {
                Kept::Before(shape) => value(shape, r),
                Kept::Element(e) => leaf_value(e, r),
                Kept::Item(it) => item_value(it, r),
                Kept::Redirect(to) => {
                    let r = with_key(r, *to);
                    value(after, r).or_else(|| kept_value(kept, after, r))
                }
            };
        }
        cur = parent(c);
    }
    None
}

/// Runs one seed, returning what every reader saw after every step.
fn run(seed: u64) -> Vec<String> {
    let mut trace = Vec::new();
    let mut rng = Rng(seed);
    let mut model = random_shape(&mut rng);
    let store = Store::new(model.clone());
    let mut readers: Vec<Reader> = (0..12)
        .map(|_| random_reader(&mut rng, store, &model))
        .collect();
    let mut kept: HashMap<P, Kept> = HashMap::new();

    for step in 0..60 {
        let w = random_write(&mut rng, &model);
        let counts: Vec<usize> = readers.iter().map(|r| r.runs.borrow().len()).collect();
        let steps = match &w {
            Write::Patch(p, t) if value(&model, *p).is_some() => {
                let mut out = Vec::new();
                patch_writes(&model, *p, t, &mut out);
                out
            }
            Write::Patch(..) => Vec::new(),
            w => vec![w.clone()],
        };
        let mut applied = Vec::new();
        for part in steps {
            let before = model.clone();
            let (happened, dropped) = apply_model(&mut model, &part);
            if happened {
                applied.push((part, before, model.clone(), dropped));
            }
        }
        apply_store(store, &w);
        let context = format!("seed {seed} step {step}: {w:?}");

        for (reader, count) in readers.iter().zip(&counts) {
            let runs = reader.runs.borrow().len() - *count;
            let expected = applied
                .iter()
                .any(|(w, before, after, _)| reruns(reader.path, reader.kind, w, before, after));
            assert_eq!(
                runs,
                usize::from(expected),
                "{context}: a {:?} reader of {:?} reran this many times",
                reader.kind,
                reader.path
            );
        }

        for (w, before, after, dropped) in &applied {
            update_kept(&mut kept, w, before, after, dropped);
        }
        release(&mut kept, &readers);

        for reader in &readers {
            let seen = reader.runs.borrow().last().cloned().unwrap();
            let now = match reader.kind {
                Kind::Try => format!("{:?}", value(&model, reader.path).map(Raw)),
                Kind::Members => members(&model, reader.path),
                Kind::Plain => match value(&model, reader.path) {
                    Some(v) => v,
                    None => continue,
                },
            };
            trace.push(seen.clone());
            assert_eq!(
                seen, now,
                "{context}: a {:?} reader of {:?} saw",
                reader.kind, reader.path
            );
        }

        for reader in readers.iter().filter(|r| r.kind == Kind::Plain) {
            if value(&model, reader.path).is_some() {
                continue;
            }
            let expected = kept_value(&kept, &model, reader.path);
            let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                read_untracked(store, reader.path)
            }))
            .ok();
            trace.push(format!("{got:?}"));
            assert_eq!(
                got, expected,
                "{context}: a plain read of the absent {:?} returned",
                reader.path
            );
        }

        if rng.below(4) == 0 {
            readers.push(random_reader(&mut rng, store, &model));
        }
        if !readers.is_empty() && rng.below(5) == 0 {
            let reader = readers.swap_remove(rng.below(readers.len()));
            reader.scope.dispose();
        }
    }
    trace
}

/// `Debug` text printed as is, so `Some(Raw(text))` prints as `Some(text)`.
struct Raw(String);

impl std::fmt::Debug for Raw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A plain untracked read of `p`.
fn read_untracked(store: Store<Shape>, p: P) -> String {
    let mut out = String::new();
    floem_reactive::Effect::untrack(|| out = read(store, p, Kind::Plain));
    out
}

#[test]
fn random_writes_and_readers_follow_the_rules() {
    for seed in 1..=40u64 {
        run(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    }
}

#[test]
fn derived_handles_give_the_same_results_as_hand_built_ones() {
    for seed in 1..=40u64 {
        let seed = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let by_hand = run(seed);
        DERIVED.with(|d| d.set(true));
        let derived = run(seed);
        DERIVED.with(|d| d.set(false));
        assert!(!by_hand.is_empty(), "seed {seed} observed something");
        assert_eq!(derived, by_hand, "seed {seed}");
    }
}
