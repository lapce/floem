//! Tests of a whole floem app, each run in either of two backends: a headless app, the default,
//! or real windows, which need a display.
//!
//! ```text
//! cargo nextest run -p floem_test --test window
//! cargo test -p floem_test --test window
//! FLOEM_TEST_BACKEND=window cargo nextest run -p floem_test --test window
//! ```
//!
//! A test is an app and a body, in [`tests::ALL`]. The app runs on its process's main thread, and
//! the body drives it from another thread through [`driver::App`], without knowing which backend
//! runs it. Each test has a process to itself, killed at [`BOUND`].
//!
//! A test fails when its body or its app panics, when it is killed at its bound, and when a floem
//! diagnostic is raised that it did not expect ([`driver::App::expect_diagnostic`]).
//!
//! This is the place for a test of what only a whole app or a real window does. A test of a view
//! belongs on `floem::headless::HeadlessHarness`. In a test here:
//!
//! - Wait with [`driver::App::settle`], never for a time. The frame that shows a change may come
//!   after it.
//! - Assert nothing the platform decides: whether the window has the OS focus, the exact size it
//!   grants, the work done at start-up, font metrics.
//! - Say so if only one backend can run it ([`Test::only_in`]). The other reports it as ignored.

mod driver;
mod runner;
mod tests;

use std::time::Duration;

use driver::{App, Backend};
use floem::Application;

/// How long one test's process may run before it is killed.
pub const BOUND: Duration = Duration::from_secs(60);

pub struct Test {
    name: &'static str,
    run: Run,
    /// The one backend that can run it, if only one can.
    only_in: Option<Backend>,
    /// Run only by another test, which checks how it fails; never listed.
    inner: bool,
}

#[derive(Clone, Copy)]
pub enum Run {
    App {
        app: fn(Application) -> Application,
        body: fn(&App),
    },
    /// A test of the runner, which starts no app of its own.
    Runner(fn()),
}

impl Test {
    pub const fn new(
        name: &'static str,
        app: fn(Application) -> Application,
        body: fn(&App),
    ) -> Test {
        Test {
            name,
            run: Run::App { app, body },
            only_in: None,
            inner: false,
        }
    }

    pub const fn of_the_runner(name: &'static str, run: fn()) -> Test {
        Test {
            name,
            run: Run::Runner(run),
            only_in: None,
            inner: false,
        }
    }

    pub const fn only_in(mut self, backend: Backend) -> Test {
        self.only_in = Some(backend);
        self
    }

    pub const fn inner(mut self) -> Test {
        self.inner = true;
        self
    }

    /// Whether `backend` leaves this test out.
    fn ignored_in(&self, backend: Backend) -> bool {
        self.only_in.is_some_and(|only| only != backend)
    }
}

fn main() {
    runner::main();
}
