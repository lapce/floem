use std::{cell::RefCell, rc::Rc};

use smallvec::SmallVec;

use crate::{
    ElementId,
    event::{EventCallbackConfig, EventPropagation},
    platform::menu::Menu,
    style::recalc::StyleReason,
    view::ViewId,
};

/// What an event listener runs.
pub(crate) type EventCallback = dyn FnMut(&mut EventCx) -> EventPropagation;

pub(crate) type MenuCallback = dyn Fn() -> Menu;

/// The listeners of one event, most often one.
pub(crate) type EventListenerVec = SmallVec<[(Rc<RefCell<EventCallback>>, EventCallbackConfig); 1]>;

pub(crate) type CleanupListeners = Vec<Rc<dyn Fn()>>;

pub(crate) enum FrameUpdate {
    Style(ElementId, StyleReason),
    Layout,
    Paint(ViewId),
}

// Re-export EventCx from event module for backward compatibility
pub use crate::event::EventCx;

// Re-export style context types from style module for backward compatibility
pub use crate::style::{InteractionState, StyleCx};
// Re-export paint context types from paint module for backward compatibility
pub use crate::paint::PaintCx;
#[doc(hidden)]
pub use crate::paint::PaintState;
// Re-export update context types from message module for backward compatibility
pub use crate::message::UpdateCx;
