//! `#[derive(Store)]` in a crate that forbids unsafe code, takes floem_store under another
//! name, and defines its own types with the names a derive might generate.

#![forbid(unsafe_code)]

use app_store::{RcStore, Store};
use floem::reactive::{SignalGet, SignalUpdate};

#[derive(Store)]
#[store(crate = app_store)]
pub struct User {
    pub name: String,
    pub address: Option<Address>,
    pub tags: Vec<Address>,
}

#[derive(Store)]
#[store(crate = ::app_store)]
pub struct Address {
    pub city: String,
}

pub struct UserFields;
pub struct AddressFields;

fn user() -> User {
    User {
        name: "Ada".into(),
        address: Some(Address {
            city: "London".into(),
        }),
        tags: vec![Address {
            city: "Paris".into(),
        }],
    }
}

#[test]
fn every_handle_kind_reaches_the_fields() {
    let _ = (UserFields, AddressFields);
    let s = Store::new(user());
    assert_eq!(s.name().get(), "Ada");
    assert_eq!(s.address().inner().city().get(), "London");
    assert_eq!(s.tags().at(0).city().get(), "Paris");
    assert_eq!(s.to_field().address().inner().city().get(), "London");
    assert_eq!(s.to_rc_field().tags().at(0).city().get(), "Paris");

    let r = RcStore::new(user());
    r.address().inner().city().set("Oslo".into());
    assert_eq!(r.address().inner().city().get(), "Oslo");
}
