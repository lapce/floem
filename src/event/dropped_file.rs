use std::{path::PathBuf, rc::Rc};

use peniko::kurbo::Point;

/// A standard `DragEvent` for file drag events.
#[derive(Clone, Debug)]
pub enum FileDragEvent {
    /// A file drag operation has entered an element.
    Enter(FileDragEnterEvent),
    /// A file drag operation has moved over an element.
    Move(FileDragMoveEvent),
    /// A file drag operation has left an element.
    Leave(FileDragLeaveEvent),
    /// The file drag operation has dropped file(s).
    Drop(FileDragDropEvent),
}

/// A file drag operation has entered an element.
#[derive(Clone, Debug)]
pub struct FileDragEnterEvent {
    /// List of paths that are being dragged.
    pub paths: Rc<[PathBuf]>,
    /// Logical position (x,y) relative to the window's top-left corner.
    pub position: Point,
}

/// A file drag operation has moved over an element.
#[derive(Clone, Debug)]
pub struct FileDragMoveEvent {
    /// List of paths that are being dragged.
    pub paths: Rc<[PathBuf]>,
    /// Logical position (x,y) relative to the window's top-left corner.
    pub position: Point,
}

/// A file drag operation has left an element.
#[derive(Clone, Debug)]
pub struct FileDragLeaveEvent {
    /// Logical position (x,y) relative to the window's top-left corner.
    pub position: Point,
}

/// The file drag operation has dropped file(s).
#[derive(Clone, Debug)]
pub struct FileDragDropEvent {
    /// List of paths that were dropped.
    pub paths: Rc<[PathBuf]>,
    /// Logical position (x,y) relative to the window's top-left corner.
    pub position: Point,
}

impl FileDragEvent {
    pub fn logical_point(&self) -> Point {
        match self {
            FileDragEvent::Enter(e) => e.position,
            FileDragEvent::Move(e) => e.position,
            FileDragEvent::Leave(e) => e.position,
            FileDragEvent::Drop(e) => e.position,
        }
    }

    pub fn paths(&self) -> Option<&Rc<[PathBuf]>> {
        match self {
            FileDragEvent::Enter(e) => Some(&e.paths),
            FileDragEvent::Move(e) => Some(&e.paths),
            FileDragEvent::Leave(_) => None,
            FileDragEvent::Drop(e) => Some(&e.paths),
        }
    }
}
