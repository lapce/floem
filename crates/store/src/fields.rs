use std::{hash::Hash, ops::Deref};

use crate::{handle::Handle, path::Path};

/// The field methods `#[derive(Store)]` gives a struct's handles. Only the derive implements it.
///
/// # Safety
///
/// `Fields<H>` is a `#[repr(transparent)]` struct whose one field is an `H`, so that a `&H`
/// cast to a `&Fields<H>` points at a valid `Fields<H>`.
#[allow(unsafe_code)]
pub unsafe trait HasFields {
    type Fields<H>;
}

impl<S, P: Path> Deref for Handle<S, P>
where
    P::Value: HasFields,
{
    type Target = <P::Value as HasFields>::Fields<Self>;

    #[allow(unsafe_code)]
    fn deref(&self) -> &Self::Target {
        const {
            assert!(size_of::<Self::Target>() == size_of::<Self>());
            assert!(align_of::<Self::Target>() == align_of::<Self>());
        }
        // SAFETY: by `HasFields`' contract `Self::Target` is `repr(transparent)` over `Self`, and
        // the block above checks their size and alignment agree for this instantiation.
        unsafe { &*(self as *const Self).cast::<Self::Target>() }
    }
}

/// A struct with a `#[store(key)]` field, which `#[derive(Store)]` implements it for.
pub trait Keyed: 'static {
    type Key: Clone + Eq + Hash + 'static;
    /// The key field's position in the struct.
    const KEY_FIELD: u32;
    fn key(&self) -> &Self::Key;
}
