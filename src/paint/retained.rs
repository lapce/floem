//! Per-view paint invalidation for retained painting.
//!
//! A renderer that supports fragments (see
//! [`floem_renderer::Renderer::supports_fragments`]) keeps what each view
//! painted. A view that is clean — neither it nor any descendant was marked
//! with [`ViewId::mark_paint_dirty`] since it was last painted — and that is
//! painted under the same paint context can then be replayed instead of
//! traversed and painted again.
//!
//! The dirty state is two flags per view: `paint_dirty` (its own output may
//! have changed) and `dirty_descendant` (some view below it is dirty). A mark
//! sets the first on the view and the second on every ancestor up to the
//! root. Painting a view in a retained pass clears both flags *before* the
//! view paints, so a view that requests a paint while painting stays dirty
//! for the next frame.

use std::cell::{Cell, RefCell};
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

use peniko::kurbo::{Affine, RoundedRect, Size};
use slotmap::Key;

use crate::view::ViewId;
use crate::view::state::ViewState;
use crate::view::storage::{VIEW_STORAGE, ViewStorage};

/// Upper bound on the ancestor walk of a mark, a guard against a malformed
/// parent chain. A longer walk counts as a lost mark.
const MAX_MARK_DEPTH: usize = 4096;

thread_local! {
    /// Set when a mark could not be stored because the view storage or a view
    /// state was borrowed at that moment. The next frame then paints without
    /// replaying anything, which is always correct.
    static LOST_MARK: Cell<bool> = const { Cell::new(false) };
}

/// Marks `id` as `paint_dirty` and every ancestor up to the root as having a
/// dirty descendant.
///
/// The walk deliberately does not stop at an ancestor that already has the
/// flag: a view that was skipped by the last paint (hidden, culled) keeps a
/// stale flag while its ancestors were painted and cleared, so stopping
/// early could leave the path to a newly dirty view clean.
pub(crate) fn mark_paint_dirty(id: ViewId) {
    let stored = VIEW_STORAGE
        .try_with(|storage| match storage.try_borrow() {
            Ok(storage) => mark_in(&storage, id),
            Err(_) => false,
        })
        // The thread's storage is gone (thread teardown): nothing paints.
        .unwrap_or(true);
    if !stored {
        LOST_MARK.set(true);
    }
}

/// Returns `false` when some flag could not be set.
fn mark_in(storage: &ViewStorage, id: ViewId) -> bool {
    if !storage.view_ids.contains_key(id) {
        return true;
    }
    let mut stored = set_flag(storage, id, |state| state.paint_dirty = true);
    let mut current = storage.parent.get(id).copied().flatten();
    let mut depth = 0;
    while let Some(parent) = current {
        if !storage.view_ids.contains_key(parent) {
            break;
        }
        depth += 1;
        if depth > MAX_MARK_DEPTH {
            return false;
        }
        stored &= set_flag(storage, parent, |state| state.dirty_descendant = true);
        current = storage.parent.get(parent).copied().flatten();
    }
    stored
}

fn set_flag(storage: &ViewStorage, id: ViewId, set: impl FnOnce(&mut ViewState)) -> bool {
    match storage.states.get(id) {
        // Created on first use with `paint_dirty` set.
        None => true,
        Some(state) => match state.try_borrow_mut() {
            Ok(mut state) => {
                set(&mut state);
                true
            }
            Err(_) => false,
        },
    }
}

/// `(paint_dirty, dirty_descendant)` of a live view; views without state yet
/// report what a new view has.
pub(crate) fn paint_dirty_flags(id: ViewId) -> (bool, bool) {
    VIEW_STORAGE
        .try_with(|storage| {
            let storage = storage.try_borrow().ok()?;
            if !storage.view_ids.contains_key(id) {
                return Some((false, false));
            }
            let state = storage.states.get(id)?.try_borrow().ok()?;
            Some((state.paint_dirty, state.dirty_descendant))
        })
        .ok()
        .flatten()
        .unwrap_or((true, false))
}

/// Whether the view and everything below it are clean, without clearing.
pub(crate) fn is_clean(id: ViewId) -> bool {
    paint_dirty_flags(id) == (false, false)
}

/// Reads and clears both flags of a view about to be painted; returns whether
/// it was clean. A state that cannot be borrowed counts as dirty.
pub(crate) fn take_paint_dirty(state: &RefCell<ViewState>) -> bool {
    match state.try_borrow_mut() {
        Ok(mut state) => {
            let clean = !state.paint_dirty && !state.dirty_descendant;
            state.paint_dirty = false;
            state.dirty_descendant = false;
            clean
        }
        Err(_) => false,
    }
}

/// Returns and resets whether a mark was lost since the last call.
pub(crate) fn take_lost_mark() -> bool {
    LOST_MARK.replace(false)
}

/// The fragment id of a view: its slotmap key, which includes the slot
/// version, so a reused slot never names an old fragment.
pub(crate) fn fragment_id(id: ViewId) -> u64 {
    id.data().as_ffi()
}

/// Hash of the paint context a view element is painted under: its device
/// transform, clip, z-index and size. A fragment is only replayed under an
/// equal key (renderers add their own state to it). Floats are hashed by
/// their bits: any change, however small, repaints.
pub(crate) fn fragment_key(
    transform: Affine,
    clip: Option<RoundedRect>,
    z_index: i32,
    size: Size,
) -> u64 {
    // `DefaultHasher::new()` uses fixed keys: deterministic within a process.
    let mut hasher = std::hash::DefaultHasher::new();
    for coeff in transform.as_coeffs() {
        coeff.to_bits().hash(&mut hasher);
    }
    match clip {
        Some(clip) => {
            1u8.hash(&mut hasher);
            let (rect, radii) = (clip.rect(), clip.radii());
            for value in [
                rect.x0,
                rect.y0,
                rect.x1,
                rect.y1,
                radii.top_left,
                radii.top_right,
                radii.bottom_right,
                radii.bottom_left,
            ] {
                value.to_bits().hash(&mut hasher);
            }
        }
        None => 0u8.hash(&mut hasher),
    }
    z_index.hash(&mut hasher);
    size.width.to_bits().hash(&mut hasher);
    size.height.to_bits().hash(&mut hasher);
    hasher.finish()
}

/// `FLOEM_RETAINED_PAINT=0` paints every view every frame. Read once.
pub(crate) fn retained_paint_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("FLOEM_RETAINED_PAINT").as_deref() != Ok("0"))
}

/// `FLOEM_RETAINED_VERIFY=1` paints every retained frame a second time in
/// full and compares the two (diagnostics); `=2` panics on a difference.
pub(crate) fn retained_verify_level() -> u8 {
    static LEVEL: OnceLock<u8> = OnceLock::new();
    *LEVEL.get_or_init(|| match std::env::var("FLOEM_RETAINED_VERIFY").as_deref() {
        Ok("2") => 2,
        Ok("1") => 1,
        _ => 0,
    })
}
