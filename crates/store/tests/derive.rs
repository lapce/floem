//! `#[derive(Store)]` field methods, reached through every kind of handle. These run under
//! Miri at review: `cargo +nightly miri test -p floem_store --test derive`.

use floem_reactive::{Effect, SignalGet, SignalUpdate};
use floem_store::{RcStore, Store};

mod app {
    use floem_reactive::SignalGet;
    use floem_store::Store;

    #[derive(Store, Clone, Debug, PartialEq)]
    pub struct Root {
        pub a: Mid,
        pub opt: Option<Mid>,
        pub list: Vec<Mid>,
        pub span: std::time::Duration,
        pub len: u32,
        pub inner: u32,
        #[store(rename = key)]
        pub id: u32,
        secret: u8,
    }

    #[derive(Store, Clone, Debug, PartialEq)]
    pub struct Mid {
        pub b: Leaf,
    }

    #[derive(Store, Clone, Debug, PartialEq)]
    pub struct Leaf {
        pub c: u32,
    }

    #[derive(Store, Clone, Debug, PartialEq)]
    pub struct Tree {
        pub label: u32,
        pub children: Vec<Self>,
        pub next: Option<Box<Self>>,
        pub tag: [u8; Self::TAG],
    }

    impl Tree {
        pub const TAG: usize = 2;
    }

    #[allow(non_camel_case_types)]
    #[derive(Store, Clone, Debug, PartialEq)]
    pub struct r#match {
        pub kids: Vec<Self>,
    }

    pub fn mid(c: u32) -> Mid {
        Mid { b: Leaf { c } }
    }

    pub fn root() -> Root {
        Root {
            a: mid(1),
            opt: Some(mid(2)),
            list: vec![mid(3), mid(4)],
            span: std::time::Duration::from_secs(5),
            len: 6,
            inner: 7,
            id: 8,
            secret: 9,
        }
    }

    /// A private field's method, called in the struct's own module.
    pub fn secret(store: Store<Root>) -> u8 {
        store.secret().get()
    }
}

/// Reaches derived fields with nothing imported but the derive and the app's types.
mod user {
    use crate::app::Root;
    use floem_store::Store;

    pub fn from_store(s: Store<Root>) -> [floem_store::Field<u32>; 3] {
        [
            s.a().b().c().to_field(),
            s.opt().inner().b().c().to_field(),
            s.list().at(1).b().c().to_field(),
        ]
    }

    pub fn from_rc_store(s: floem_store::RcStore<Root>) -> [floem_store::Field<u32>; 3] {
        [
            s.a().b().c().to_field(),
            s.opt().inner().b().c().to_field(),
            s.list().at(1).b().c().to_field(),
        ]
    }

    pub fn from_field(f: floem_store::Field<Root>) -> floem_store::Field<u32> {
        f.a().b().c().to_field()
    }

    pub fn from_rc_field(f: floem_store::RcField<Root>) -> floem_store::Field<u32> {
        f.a().b().c().to_field()
    }

    pub fn from_a_field_of_a_chain(s: Store<Root>) -> floem_store::Field<u32> {
        s.a().to_field().b().to_rc_field().c().to_field()
    }
}

fn values(fields: [floem_store::Field<u32>; 3]) -> [u32; 3] {
    fields.map(|f| f.get())
}

#[test]
fn a_store_reaches_nested_option_and_vec_fields() {
    let s = Store::new(app::root());
    assert_eq!(values(user::from_store(s)), [1, 2, 4]);
    s.list().at(1).b().c().set(40);
    assert_eq!(s.list().get_untracked()[1], app::mid(40));
}

#[test]
fn an_rc_store_reaches_nested_option_and_vec_fields() {
    let s = RcStore::new(app::root());
    assert_eq!(values(user::from_rc_store(s.clone())), [1, 2, 4]);
    s.opt().inner().b().c().set(20);
    assert_eq!(s.opt().get_untracked(), Some(app::mid(20)));
}

#[test]
fn fields_and_rc_fields_reach_their_fields() {
    let s = Store::new(app::root());
    assert_eq!(user::from_field(s.to_field()).get(), 1);
    assert_eq!(user::from_rc_field(s.to_rc_field()).get(), 1);
    let c = user::from_a_field_of_a_chain(s);
    c.set(10);
    assert_eq!(s.a().get_untracked(), app::mid(10));
}

#[test]
fn leaves_renames_and_vec_and_option_method_names_reach_their_fields() {
    let s = Store::new(app::root());
    assert_eq!(s.span().get(), std::time::Duration::from_secs(5));
    assert_eq!(s.len().get(), 6, "a field named as a Vec handle method");
    assert_eq!(
        s.inner().get(),
        7,
        "a field named as an Option handle method"
    );
    assert_eq!(s.key().get(), 8, "the renamed `id`");
    assert_eq!(app::secret(s), 9, "the private field, from its module");
}

#[test]
fn a_write_through_a_derived_handle_reruns_its_readers_and_not_its_siblings() {
    let s = Store::new(app::root());
    let runs = std::rc::Rc::new(std::cell::Cell::new(0));
    let r = runs.clone();
    Effect::new(move |_| {
        s.a().b().c().get();
        r.set(r.get() + 1);
    });
    s.len().set(60);
    assert_eq!(runs.get(), 1, "a sibling's write");
    s.a().b().c().set(11);
    assert_eq!(runs.get(), 2, "the path's write");
}

#[test]
fn fields_whose_type_names_self_reach_their_fields() {
    let leaf = |label| app::Tree {
        label,
        children: vec![],
        next: None,
        tag: [0; 2],
    };
    let s = Store::new(app::Tree {
        label: 1,
        children: vec![app::Tree {
            label: 2,
            children: vec![leaf(3)],
            next: None,
            tag: [0; 2],
        }],
        next: Some(Box::new(leaf(4))),
        tag: [5, 6],
    });
    assert_eq!(s.children().at(0).children().at(0).label().get(), 3);
    assert_eq!(s.next().inner().get().label, 4);
    s.children().at(0).label().set(20);
    assert_eq!(s.children().at(0).get_untracked().label, 20);
    assert_eq!(s.tag().get(), [5, 6]);

    let m = Store::new(app::r#match {
        kids: vec![app::r#match { kids: vec![] }],
    });
    assert_eq!(m.kids().at(0).kids().len(), 0);
}
