//! Common types and functionality shared across all async signal types.

#[doc(hidden)]
pub mod executors;
mod traits;
mod type_state;

// Re-export everything for convenience
pub use traits::*;
pub use type_state::*;
