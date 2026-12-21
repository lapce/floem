//! A `Vec` of a type with a `#[store(key)]` field: items by key, rule 6, re-keying, duplicate
//! keys, and the removed items it keeps.

use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

use floem_reactive::{Effect, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith};
use floem_store::{RcStore, Store};

/// While one tracing dispatcher exists, tracing-core takes a log site's interest from the first
/// thread to reach it, so a test thread with no subscriber could turn the site off for a capture
/// running alongside. Two idle dispatchers make it ask every live dispatcher under a lock that
/// waits for a capture's registration; with one, it skips the lock whenever no capture is alive.
fn keep_idle_dispatchers() {
    static IDLE: std::sync::OnceLock<[tracing::Dispatch; 2]> = std::sync::OnceLock::new();
    IDLE.get_or_init(|| {
        [(), ()].map(|()| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()))
    });
}

#[derive(Store, Clone, Debug, PartialEq)]
struct Todo {
    #[store(key, rename = key)]
    id: u32,
    title: String,
    done: bool,
    note: Option<String>,
}

#[derive(Store, Clone, Debug, PartialEq)]
struct App {
    todos: Vec<Todo>,
    count: u32,
}

fn todo(id: u32) -> Todo {
    Todo {
        id,
        title: format!("todo {id}"),
        done: false,
        note: Some(format!("note {id}")),
    }
}

fn app() -> App {
    App {
        todos: vec![todo(1), todo(2), todo(3)],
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

#[test]
fn items_are_reached_by_key() {
    let s = Store::new(app());
    let todos = s.todos();
    assert_eq!(todos.by_key(2).title().get(), "todo 2");
    assert_eq!(todos.keys(), vec![1, 2, 3]);
    assert!(todos.contains_key(&3));
    assert!(!todos.contains_key(&4));
    assert_eq!(todos.by_key(4).try_get(), None);
    todos.by_key(2).done().set(true);
    assert!(todos.get_untracked()[1].done);
    assert!(todos.remove_by_key(&2));
    assert!(!todos.remove_by_key(&2), "already removed");
    assert_eq!(todos.keys(), vec![1, 3]);
}

#[test]
fn membership_changes_rerun_no_reader_of_an_item_whose_key_stays() {
    let s = Store::new(app());
    let todos = s.todos();
    let (one, two) = (todos.by_key(1), todos.by_key(2));
    let first = reruns(move || one.title().track());
    let second = reruns(move || two.done().track());
    let len = reruns(move || {
        todos.len();
    });
    let at0 = reruns(move || todos.at(0).track());

    todos.push(todo(4));
    todos.insert(0, todo(5));
    todos.remove(4);
    assert!(todos.remove_by_key(&3));
    todos.retain(|t| t.id != 5);
    todos.swap(0, 1);
    todos.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(todos.keys(), vec![1, 2]);
    assert_eq!((first.get(), second.get()), (0, 0), "keyed readers");
    assert_eq!(len.get(), 7, "membership readers rerun on each");
    assert_eq!(
        at0.get(),
        4,
        "index 0's reader reruns on the insert, retain, swap and sort that change it (rule 7)"
    );
}

#[test]
fn writing_a_key_field_re_keys_the_item() {
    let s = Store::new(app());
    let todos = s.todos();
    let (old, new) = (todos.by_key(1), todos.by_key(10));
    let old_plain = reruns(move || old.title().track());
    let old_try = reruns(move || old.title().try_track());
    let new_try = reruns(move || new.title().try_track());

    old.key().set(10);
    assert_eq!(old_plain.get(), 0, "the old key's plain readers");
    assert_eq!(old_try.get(), 1, "the old key's try_ readers");
    assert_eq!(new_try.get(), 1, "the new key's readers");
    assert_eq!(old.try_get(), None);
    assert_eq!(new.title().get(), "todo 1");
    assert_eq!(todos.keys(), vec![10, 2, 3]);

    new.title().set("renamed".into());
    assert_eq!(
        old.title().get_untracked(),
        "renamed",
        "the old key reads the item under its new key"
    );
}

#[test]
fn a_key_written_through_a_vec_not_yet_reached_by_key_finds_the_item_under_its_new_key() {
    let s = Store::new(app());
    let todos = s.todos();
    todos.by_key(1).key().set(10);
    assert_eq!(todos.by_key(10).title().try_get(), Some("todo 1".into()));
    assert_eq!(todos.by_key(1).try_get(), None);
}

#[test]
fn a_removed_item_is_kept_by_its_key_for_paths_under_it() {
    let s = Store::new(app());
    let todos = s.todos();
    let two = todos.by_key(2);
    let reader = reruns(move || {
        two.title().try_track();
    });
    assert!(todos.remove_by_key(&2));
    assert_eq!(reader.get(), 1);
    assert_eq!(two.title().get_untracked(), "todo 2", "the path read");
    assert!(!two.done().get_untracked(), "a path never read");
    assert_eq!(two.note().inner().get_untracked(), "note 2", "deeper");
    assert_eq!(two.try_get(), None);

    todos.push(todo(2));
    todos.by_key(2).title().set("back".into());
    assert_eq!(two.title().get_untracked(), "back", "present again");
}

#[test]
fn two_items_with_one_key_find_the_first_and_log_one_error() {
    let errors = Arc::new(AtomicU32::new(0));
    let subscriber = errors::Count(errors.clone());
    keep_idle_dispatchers();
    tracing::subscriber::with_default(
        tracing_subscriber::layer::SubscriberExt::with(tracing_subscriber::registry(), subscriber),
        || {
            let s = Store::new(app());
            let todos = s.todos();
            let mut twin = todo(2);
            twin.title = "twin".into();
            todos.push(twin);
            let two = todos.by_key(2);
            let reader = reruns(move || two.title().track());
            assert_eq!(two.title().get(), "todo 2");
            todos.push(todo(4));
            assert_eq!(reader.get(), 0, "a key that stays present");
            assert_eq!(two.title().get(), "todo 2");
        },
    );
    assert_eq!(errors.load(Ordering::Relaxed), logged_errors(1));
}

#[test]
fn duplicates_seen_by_two_index_rebuilds_log_one_error() {
    let errors = Arc::new(AtomicU32::new(0));
    let subscriber = errors::Count(errors.clone());
    keep_idle_dispatchers();
    tracing::subscriber::with_default(
        tracing_subscriber::layer::SubscriberExt::with(tracing_subscriber::registry(), subscriber),
        || {
            let twin = Todo {
                title: "twin".into(),
                ..todo(1)
            };
            let s = Store::new(App {
                todos: vec![todo(1), twin],
                count: 0,
            });
            let todos = s.todos();
            assert_eq!(todos.by_key(1).title().get_untracked(), "todo 1");
            todos.update(|v| v[0].title = "first".into());
            assert_eq!(todos.by_key(1).title().get_untracked(), "first");
        },
    );
    assert_eq!(errors.load(Ordering::Relaxed), logged_errors(1));
}

#[test]
fn a_pop_reruns_the_popped_keys_readers_only() {
    let s = Store::new(app());
    let todos = s.todos();
    let three = reruns(move || {
        todos.by_key(3).title().try_track();
    });
    let two = reruns(move || todos.by_key(2).title().track());
    assert!(todos.pop());
    assert_eq!((three.get(), two.get()), (1, 0));
    assert_eq!(todos.by_key(3).title().try_get_untracked(), None);
}

#[test]
fn an_untracked_read_by_a_key_with_no_node_under_a_kept_value_finds_its_item() {
    let s = Store::new(Some(app().todos));
    let todos = s.inner();
    Effect::new(move |_| todos.track());
    s.set(None);
    assert_eq!(todos.by_key(2).title().get_untracked(), "todo 2");
}

/// A key whose `Hash` writes nothing, so every key's hash collides, which `Hash` allows.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Colliding(u32);

impl std::hash::Hash for Colliding {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) {}
}

#[derive(Store, Clone, Debug, PartialEq)]
struct Row {
    #[store(key)]
    k: Colliding,
    title: String,
}

#[test]
fn keys_whose_hashes_collide_rerun_only_their_own_readers() {
    let row = |n: u32| Row {
        k: Colliding(n),
        title: format!("row {n}"),
    };
    let rows = Store::new(vec![row(1), row(2)]);
    let one = reruns(move || rows.by_key(Colliding(1)).title().track());
    let two = reruns(move || rows.by_key(Colliding(2)).title().track());
    rows.by_key(Colliding(2)).title().set("two".into());
    assert_eq!((one.get(), two.get()), (0, 1));
    rows.by_key(Colliding(1)).title().set("one".into());
    assert_eq!((one.get(), two.get()), (1, 1));
    assert_eq!(rows.by_key(Colliding(2)).title().get_untracked(), "two");
}

mod errors {
    use std::{
        fmt,
        sync::{
            Arc,
            atomic::{AtomicU32, Ordering},
        },
    };

    use tracing::{Event, Level, Subscriber, field::Visit};
    use tracing_subscriber::layer::{Context, Layer};

    /// Counts error events whose message names `Todo`.
    pub struct Count(pub Arc<AtomicU32>);

    struct Message(String);

    impl Visit for Message {
        fn record_debug(&mut self, _field: &tracing::field::Field, value: &dyn fmt::Debug) {
            self.0 += &format!("{value:?}");
        }
    }

    impl<S: Subscriber> Layer<S> for Count {
        fn on_event(&self, event: &Event<'_>, _cx: Context<'_, S>) {
            let mut message = Message(String::new());
            event.record(&mut message);
            if *event.metadata().level() == Level::ERROR && message.0.contains("Todo") {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// Removes item 2 while an effect reads it, then disposes the effect, so nothing reads it.
fn kept_and_unread(s: Store<App>) {
    let scope = Scope::new();
    let two = s.todos().by_key(2);
    scope.enter(|| Effect::new(move |_| two.title().try_track()));
    assert!(s.todos().remove_by_key(&2));
    scope.dispose();
}

#[test]
fn an_effect_reads_a_kept_value_across_its_own_write() {
    let s = Store::new(app());
    let go = RwSignal::new(false);
    let seen = Rc::new(Cell::new(0));
    let n = seen.clone();
    Effect::new(move |_| {
        let two = s.todos().by_key(2).title();
        two.track();
        if !go.get() {
            return;
        }
        assert_eq!(two.get(), "todo 2");
        s.count().update(|c| *c += 1);
        assert_eq!(two.get(), "todo 2", "after a tracked write");
        Effect::untrack(|| s.count().update(|c| *c += 1));
        assert_eq!(two.get(), "todo 2", "after an untracked write");
        n.set(n.get() + 1);
    });
    assert!(s.todos().remove_by_key(&2));
    go.set(true);
    assert_eq!(seen.get(), 1);
}

#[test]
fn a_kept_value_goes_when_its_last_reader_does_with_no_write() {
    let s = Store::new(app());
    kept_and_unread(s);
    let read = catch_unwind(AssertUnwindSafe(|| {
        s.todos().by_key(2).title().get_untracked()
    }));
    assert!(read.is_err(), "released with the value it kept");
    s.with(|a| assert_eq!(a.todos.len(), 2));
}

#[test]
fn a_rerun_that_disposes_a_child_reader_of_a_kept_path_still_reads_it() {
    let s = Store::new(app());
    let two = s.todos().by_key(2).title();
    let go = RwSignal::new(0);
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let out = seen.clone();
    Effect::new(move |_| {
        if go.get() == 0 {
            Effect::new(move |_| two.track());
        } else {
            out.borrow_mut().push(two.get_untracked());
        }
    });
    assert!(s.todos().remove_by_key(&2));
    go.set(1);
    assert_eq!(*seen.borrow(), ["todo 2"], "the rerun read the kept value");
    let read = catch_unwind(AssertUnwindSafe(|| two.get_untracked()));
    assert!(read.is_err(), "released after the rerun");
}

#[test]
fn a_twice_re_keyed_item_is_read_under_its_newest_key() {
    let s = Store::new(app());
    let todos = s.todos();
    let one = todos.by_key(1);
    let poke = RwSignal::new(0);
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let out = seen.clone();
    Effect::new(move |_| {
        poke.track();
        out.borrow_mut().push(one.title().get());
    });
    one.key().set(10);
    todos.by_key(10).key().set(20);
    poke.set(1);
    assert_eq!(*seen.borrow(), ["todo 1", "todo 1"]);
    todos.by_key(20).title().set("twenty".into());
    assert_eq!(one.title().get_untracked(), "twenty");
}

#[test]
fn a_re_keyed_item_removed_under_its_new_key_is_kept_for_the_old_keys_reader() {
    let s = Store::new(app());
    let todos = s.todos();
    let one = todos.by_key(1);
    let poke = RwSignal::new(0);
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let out = seen.clone();
    Effect::new(move |_| {
        poke.track();
        out.borrow_mut().push(one.title().get());
    });
    one.key().set(10);
    assert!(todos.remove_by_key(&10));
    poke.set(1);
    assert_eq!(*seen.borrow(), ["todo 1", "todo 1"]);
}

#[test]
fn a_path_under_a_re_keyed_item_removed_by_a_set_under_its_new_key_is_kept_for_the_old_keys_reader()
{
    let s = Store::new(app());
    let todos = s.todos();
    let one = todos.by_key(1);
    let poke = RwSignal::new(0);
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let out = seen.clone();
    Effect::new(move |_| {
        poke.track();
        out.borrow_mut().push(one.note().inner().get());
    });
    one.key().set(10);
    todos.by_key(10).note().set(None);
    poke.set(1);
    assert_eq!(*seen.borrow(), ["note 1", "note 1"]);
}

#[test]
fn an_old_key_present_again_no_longer_follows_the_re_keyed_item() {
    let s = Store::new(app());
    let todos = s.todos();
    let one = todos.by_key(1);
    Effect::new(move |_| {
        one.note().inner().try_track();
    });
    one.key().set(10);
    todos.push(Todo {
        note: None,
        ..todo(1)
    });
    assert_eq!(todos.by_key(10).note().inner().get(), "note 1");
    let read = catch_unwind(AssertUnwindSafe(|| one.note().inner().get_untracked()));
    assert!(read.is_err(), "read {read:?} through the old redirect");
}

#[test]
fn a_re_keyed_item_whose_vec_goes_no_longer_follows_its_new_key() {
    let s = Store::new(Some(app().todos));
    let one = s.inner().by_key(1);
    Effect::new(move |_| {
        one.note().inner().try_track();
    });
    one.key().set(10);
    s.set(None);
    let read = catch_unwind(AssertUnwindSafe(|| one.note().inner().get_untracked()));
    assert!(read.is_err(), "read {read:?} through the old redirect");
}

#[test]
fn duplicate_keys_under_push_and_pop_find_the_first() {
    let errors = Arc::new(AtomicU32::new(0));
    let subscriber = errors::Count(errors.clone());
    keep_idle_dispatchers();
    tracing::subscriber::with_default(
        tracing_subscriber::layer::SubscriberExt::with(tracing_subscriber::registry(), subscriber),
        || {
            let s = Store::new(app());
            let todos = s.todos();
            assert_eq!(todos.by_key(2).title().get(), "todo 2", "builds the index");
            let mut twin = todo(2);
            twin.title = "twin".into();
            todos.push(twin);
            assert_eq!(
                todos.by_key(2).title().get(),
                "todo 2",
                "after a push of a duplicate"
            );
            assert!(todos.pop());
            assert_eq!(
                todos.by_key(2).title().get(),
                "todo 2",
                "after a pop of a duplicate whose first is earlier"
            );
            assert!(todos.pop());
            assert_eq!(
                todos.by_key(3).try_get(),
                None,
                "after a pop of the only item with its key"
            );
            assert_eq!(todos.by_key(2).title().get(), "todo 2");
        },
    );
    assert_eq!(
        errors.load(Ordering::Relaxed),
        logged_errors(1),
        "one error"
    );
}

/// Readers of the titles at indices 0 and 1 and by keys 1 and 2.
fn title_readers(s: Store<App>) -> [Rc<Cell<i32>>; 4] {
    let todos = s.todos();
    [
        reruns(move || todos.at(0).title().track()),
        reruns(move || todos.at(1).title().track()),
        reruns(move || todos.by_key(1).title().track()),
        reruns(move || todos.by_key(2).title().track()),
    ]
}

fn counts<const N: usize>(readers: &[Rc<Cell<i32>>; N]) -> [i32; N] {
    readers.each_ref().map(|r| r.get())
}

#[test]
fn a_write_by_key_reruns_the_readers_of_the_items_index() {
    let s = Store::new(app());
    let r = title_readers(s);
    s.todos().by_key(2).title().set("two".into());
    assert_eq!(counts(&r), [0, 1, 0, 1]);
    s.todos().by_key(2).update(|t| t.title = "deux".into());
    assert_eq!(counts(&r), [0, 2, 0, 2]);
}

#[test]
fn a_write_by_index_reruns_the_readers_of_the_items_key() {
    let s = Store::new(app());
    let r = title_readers(s);
    let whole = {
        let todos = s.todos();
        reruns(move || todos.by_key(2).track())
    };
    s.todos().at(1).title().set("two".into());
    assert_eq!(counts(&r), [0, 1, 0, 1]);
    assert_eq!(whole.get(), 1);
    s.todos().at(1).set(Todo {
        title: "deux".into(),
        ..todo(2)
    });
    assert_eq!(counts(&r), [0, 2, 0, 2]);
    s.todos().at(1).title().update(|t| t.push('!'));
    assert_eq!(counts(&r), [0, 3, 0, 3]);
    assert_eq!(whole.get(), 3);
    assert_eq!(s.todos().by_key(2).title().get_untracked(), "deux!");
}

#[test]
fn a_re_key_by_index_leaves_the_old_keys_plain_readers_to_rule_6() {
    let s = Store::new(app());
    let todos = s.todos();
    let plain = reruns(move || todos.by_key(2).title().track());
    let tried = reruns(move || todos.by_key(2).title().try_track());
    let new = reruns(move || todos.by_key(9).title().try_track());
    let index = reruns(move || todos.at(1).title().track());
    todos.at(1).key().set(9);
    assert_eq!(
        [plain.get(), tried.get(), new.get(), index.get()],
        [0, 1, 1, 0]
    );
    assert_eq!(todos.by_key(2).title().get_untracked(), "todo 2");
}

#[test]
fn a_re_key_by_key_reruns_the_readers_of_the_items_index() {
    let s = Store::new(app());
    let todos = s.todos();
    let key = reruns(move || todos.at(1).key().track());
    let whole = reruns(move || todos.at(1).track());
    let title = reruns(move || todos.at(1).title().track());
    todos.by_key(2).key().set(9);
    assert_eq!([key.get(), whole.get(), title.get()], [1, 1, 0]);
}

#[test]
fn a_write_by_key_reruns_the_index_the_item_is_at_now() {
    let s = Store::new(app());
    let todos = s.todos();
    assert!(todos.remove_by_key(&2));
    let at1 = reruns(move || todos.at(1).title().track());
    let at2 = reruns(move || todos.at(2).title().try_track());
    todos.by_key(3).title().set("three".into());
    assert_eq!([at1.get(), at2.get()], [1, 0]);
}

#[test]
fn a_write_through_a_later_duplicates_index_reruns_no_reader_by_its_key() {
    let s = Store::new(App {
        todos: vec![todo(1), todo(2), todo(2)],
        count: 0,
    });
    let todos = s.todos();
    let by_key = reruns(move || todos.by_key(2).title().track());
    todos.at(2).title().set("later".into());
    assert_eq!(by_key.get(), 0, "the later duplicate");
    todos.at(1).title().set("first".into());
    assert_eq!(by_key.get(), 1, "the first");
}

#[derive(Store, Clone, Debug, PartialEq)]
struct Line {
    #[store(key, rename = key)]
    id: u32,
    title: String,
}

#[derive(Store, Clone, Debug, PartialEq)]
struct Group {
    #[store(key, rename = key)]
    id: u32,
    rows: Vec<Line>,
}

#[test]
fn aliases_hold_at_every_keyed_level() {
    let row = |id: u32| Line {
        id,
        title: format!("row {id}"),
    };
    let s = Store::new(vec![
        Group {
            id: 1,
            rows: vec![row(5), row(6)],
        },
        Group {
            id: 2,
            rows: vec![row(7)],
        },
    ]);
    let readers = [
        reruns(move || s.at(0).rows().at(0).title().track()),
        reruns(move || s.at(0).rows().by_key(5).title().track()),
        reruns(move || s.by_key(1).rows().at(0).title().track()),
        reruns(move || s.by_key(1).rows().by_key(5).title().track()),
        reruns(move || s.by_key(1).rows().by_key(6).title().track()),
        reruns(move || s.at(1).rows().at(0).title().track()),
    ];
    s.at(0).rows().by_key(5).title().set("five".into());
    assert_eq!(counts(&readers), [1, 1, 1, 1, 0, 0]);
}

#[test]
fn a_re_key_under_one_alias_is_found_by_key_under_the_other() {
    let row = |id: u32| Line {
        id,
        title: format!("row {id}"),
    };
    let s = Store::new(vec![Group {
        id: 1,
        rows: vec![row(5), row(6)],
    }]);
    let by_index = reruns(move || s.at(0).rows().by_key(9).title().try_track());
    let by_key = reruns(move || s.by_key(1).rows().by_key(9).title().try_track());
    let old = reruns(move || s.by_key(1).rows().by_key(5).title().try_track());
    s.at(0).rows().at(0).key().set(9);
    assert_eq!(
        [by_index.get(), by_key.get(), old.get()],
        [1, 1, 1],
        "the new key is present and the old absent through both"
    );
    assert_eq!(
        s.by_key(1).rows().by_key(9).title().try_get_untracked(),
        Some("row 5".to_string())
    );
    assert!(!s.by_key(1).rows().contains_key(&5));
}

#[test]
fn aliases_hold_through_fields_and_an_rc_store() {
    let s = Store::new(app());
    let r = title_readers(s);
    s.todos().by_key(2).to_field().title().set("field".into());
    assert_eq!(counts(&r), [0, 1, 0, 1], "a Field by key");
    s.todos().at(1).to_rc_field().title().set("rc field".into());
    assert_eq!(counts(&r), [0, 2, 0, 2], "an RcField by index");

    let rc = RcStore::new(app());
    let readers = [
        {
            let rc = rc.clone();
            reruns(move || rc.todos().at(1).title().track())
        },
        {
            let rc = rc.clone();
            reruns(move || rc.todos().by_key(2).title().track())
        },
    ];
    rc.todos().by_key(2).title().set("by key".into());
    assert_eq!(counts(&readers), [1, 1], "an RcStore by key");
    rc.todos().at(1).title().set("by index".into());
    assert_eq!(counts(&readers), [2, 2], "an RcStore by index");
}

#[test]
fn a_reader_of_both_aliases_reruns_once_per_write() {
    let s = Store::new(app());
    let todos = s.todos();
    let both = [reruns(move || {
        todos.at(1).title().track();
        todos.by_key(2).title().track();
    })];
    s.todos().by_key(2).title().set("by key".into());
    assert_eq!(counts(&both), [1], "a write by key");
    s.todos().at(1).title().set("by index".into());
    assert_eq!(counts(&both), [2], "a write by index");
    s.todos().at(1).set(todo(2));
    assert_eq!(counts(&both), [3], "a write of the item by index");
}

#[test]
fn writing_a_key_field_through_a_field_re_keys_the_item() {
    let s = Store::new(app());
    let todos = s.todos();
    let (old, new) = (todos.by_key(1), todos.by_key(10));
    let old_try = reruns(move || old.title().try_track());
    let new_try = reruns(move || new.title().try_track());

    old.to_field().key().set(10);
    assert_eq!(old_try.get(), 1, "the old key's try_ readers");
    assert_eq!(new_try.get(), 1, "the new key's readers");
    assert_eq!(old.try_get(), None);
    assert_eq!(new.title().get(), "todo 1");

    let rc = new.to_rc_field();
    rc.key().set(11);
    assert_eq!(new_try.get(), 2, "the key written through an RcField");
    assert_eq!(todos.by_key(11).title().get(), "todo 1");
}

#[test]
fn whole_readers_above_a_nested_item_rerun_through_either_alias() {
    let row = |id: u32| Line {
        id,
        title: format!("row {id}"),
    };
    let s = Store::new(vec![Group {
        id: 1,
        rows: vec![row(5), row(6)],
    }]);
    let readers = [
        reruns(move || s.at(0).rows().track()),
        reruns(move || s.at(0).track()),
        reruns(move || s.by_key(1).rows().track()),
        reruns(move || s.by_key(1).track()),
    ];
    s.at(0).rows().at(1).title().set("a".into());
    assert_eq!(counts(&readers), [1, 1, 1, 1], "at, at");
    s.by_key(1).rows().at(1).title().set("b".into());
    assert_eq!(counts(&readers), [2, 2, 2, 2], "by_key, at");
    s.at(0).rows().by_key(6).title().set("c".into());
    assert_eq!(counts(&readers), [3, 3, 3, 3], "at, by_key");
    s.by_key(1).rows().by_key(6).title().set("d".into());
    assert_eq!(counts(&readers), [4, 4, 4, 4], "by_key, by_key");
}

/// Only builds with debug assertions log duplicate keys.
fn logged_errors(n: u32) -> u32 {
    if cfg!(debug_assertions) { n } else { 0 }
}
