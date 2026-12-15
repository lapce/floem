//! Marker types that tell apart the two forms an argument takes: a value, taken as it is, and a
//! closure returning one, rerun when what it reads changes.

/// Marks an argument given as a value: it is taken once and never rebuilt.
#[doc(hidden)]
pub struct Static;

/// Marks an argument given as a closure: it runs now and again when what it read changes.
#[doc(hidden)]
pub struct Reactive;
