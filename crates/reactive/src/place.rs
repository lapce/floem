//! Where code runs: in one of the host's windows, or in none.
//!
//! This crate knows no windows. The host names each by a number, and the runtime keeps which one
//! an observer was made in and which one's code wrote what it reads.

use std::cell::Cell;

/// Where code runs, as the host says with [`set_place`] and [`run_at`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The host has not said yet.
    Unset,
    /// In no window.
    Outside,
    /// In the window the host gave this number.
    In(u64),
}

// Neither has a destructor, so code that runs as the thread exits can still ask.
thread_local! {
    static PLACE: Cell<Place> = const { Cell::new(Place::Unset) };
    static LAST: Cell<Place> = const { Cell::new(Place::Unset) };
}

/// Where the code running now runs.
pub fn place() -> Place {
    PLACE.with(Cell::get)
}

/// Puts the code that runs from now on at `place`, until the next call, and makes it the last
/// place set.
pub fn set_place(place: Place) {
    PLACE.with(|p| p.set(place));
    LAST.with(|p| p.set(place));
}

/// Runs `f` at `place`, then puts back where the code around it runs.
pub fn run_at<T>(place: Place, f: impl FnOnce() -> T) -> T {
    struct PutBack(Place);
    impl Drop for PutBack {
        fn drop(&mut self) {
            PLACE.with(|p| p.set(self.0));
        }
    }
    let _put_back = PutBack(PLACE.with(|p| p.replace(place)));
    f()
}

/// The last place [`set_place`] set.
pub(crate) fn last_place() -> Place {
    LAST.with(Cell::get)
}
