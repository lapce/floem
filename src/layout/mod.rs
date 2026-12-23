//! Layout utilities for screen positioning, responsive design, and layout computation.
//!
//! This module provides:
//! - [`ScreenLayout`] - Tools for computing screen locations from view coordinates
//! - [`responsive`] - Responsive design breakpoints and size flags
//! - `LayoutCx` - Context for computing Taffy layout nodes
//! - `ComputeLayoutCx` - Context for computing view positions after Taffy layout

#[doc(inline)]
pub use floem_style::responsive;
mod screen;

#[doc(hidden)]
#[allow(deprecated)]
pub use responsive::range;
pub use responsive::{GridBreakpoints, ScreenSize};
pub use screen::ScreenLayout;
pub(crate) use screen::{screen_layout_for_window, try_create_screen_layout};
