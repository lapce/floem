//! Tests of a whole floem app, each run in either of two backends: a headless app, the default,
//! or a real window, which needs a display.
//!
//! ```text
//! cargo nextest run -p floem_test --test window
//! cargo test -p floem_test --test window
//! FLOEM_TEST_BACKEND=window cargo nextest run -p floem_test --test window
//! ```
//!
//! A test is an app and a body, in [`tests::ALL`]. The app runs on its process's main thread, and
//! the body drives it from another thread through [`driver::App`], the same way in both backends.
//! Each test has a process to itself, killed at [`BOUND`]. Tests in a real window run one at a
//! time, whichever command starts them. They open without taking the focus on macOS and Windows; on
//! X11 and Wayland the desktop may give it to them.
//!
//! A test fails when its body or its app panics, when it is killed at its bound, and when a floem
//! diagnostic is raised that it did not expect ([`driver::App::expect_diagnostic`]).
//!
//! This is the place for a test of what only a whole app or a real window does. A test of a view
//! belongs on `floem::headless::HeadlessHarness`. In a test here:
//!
//! - Every call that acts on the app returns once it has settled. Let time pass only with
//!   [`driver::App::let_pass`].
//! - Assert nothing the platform decides: whether the window has the OS focus, the exact size it
//!   grants, the work done at start-up, font metrics.
//! - Say so if only one backend can run it ([`Test::only_in`]). The other reports it as ignored.

#[cfg(target_os = "macos")]
#[allow(dead_code)]
#[path = "../../../../src/platform/display_calls.rs"]
mod display_calls;
#[cfg(target_os = "macos")]
#[allow(dead_code)]
#[path = "../../../../src/platform/display_link.rs"]
mod display_link;
mod driver;
#[cfg(target_os = "windows")]
mod held;
mod runner;
mod tests;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod x11;

use std::time::Duration;

use driver::{App, Backend};
use floem::{AppConfig, Application};

/// How long one test's process may run before it is killed. nextest ends a test at two minutes,
/// which has to cover the wait for the windows of other tests too.
pub const BOUND: Duration = Duration::from_secs(30);

pub struct Test {
    name: &'static str,
    run: Run,
    config: fn(AppConfig) -> AppConfig,
    /// The one backend that can run it, if only one can.
    only_in: Option<Backend>,
    /// Whether it opens a real window whichever backend is asked for.
    in_a_window: bool,
    /// Whether it needs a build that raises diagnostics.
    needs_diagnostics: bool,
    /// Whether it needs a GPU.
    needs_gpu: bool,
    /// Variables of its process, set or, with `None`, removed.
    env: &'static [(&'static str, Option<&'static str>)],
    /// Checks the app once it has ended by itself. Without one, the driver ends the app.
    ended: Option<fn()>,
    /// Run only when named in full, by the test that checks how it ends; never listed.
    inner: bool,
}

#[derive(Clone, Copy)]
pub enum Run {
    App {
        app: fn(Application) -> Application,
        body: fn(&App),
    },
    /// A test of the runner, which runs inner tests and no app of its own.
    Runner(fn()),
    /// [`Self::Runner`], with no other test's window open meanwhile. Its inner tests need a
    /// [`runner::Lock`] of their own.
    RunnerAlone(fn()),
}

impl Test {
    pub const fn new(
        name: &'static str,
        app: fn(Application) -> Application,
        body: fn(&App),
    ) -> Test {
        Test::of(name, Run::App { app, body })
    }

    pub const fn of(name: &'static str, run: Run) -> Test {
        Test {
            name,
            run,
            config: |config| config,
            only_in: None,
            in_a_window: false,
            needs_diagnostics: false,
            needs_gpu: false,
            env: &[],
            ended: None,
            inner: false,
        }
    }

    /// Changes the config the test's app is made with.
    pub const fn config(mut self, config: fn(AppConfig) -> AppConfig) -> Test {
        self.config = config;
        self
    }

    pub const fn only_in(mut self, backend: Backend) -> Test {
        self.only_in = Some(backend);
        self
    }

    /// Opens a real window even where the backend asked for is the headless one, as in CI.
    #[cfg(target_os = "windows")]
    pub const fn in_a_window(mut self) -> Test {
        self.in_a_window = true;
        self
    }

    /// The backend it runs in where `asked` is asked for.
    fn backend(&self, asked: Backend) -> Backend {
        if self.in_a_window {
            Backend::Window
        } else {
            asked
        }
    }

    pub const fn needs_diagnostics(mut self) -> Test {
        self.needs_diagnostics = true;
        self
    }

    pub const fn needs_gpu(mut self) -> Test {
        self.needs_gpu = true;
        self
    }

    pub const fn env(mut self, env: &'static [(&'static str, Option<&'static str>)]) -> Test {
        self.env = env;
        self
    }

    /// The body makes the app end, with [`App::click_that_ends_the_app`], and `check` runs on the
    /// main thread once it has: `Application::run` has returned, or `HeadlessApp::exited` holds.
    pub const fn ended(mut self, check: fn()) -> Test {
        self.ended = Some(check);
        self
    }

    pub const fn inner(mut self) -> Test {
        self.inner = true;
        self
    }

    /// Why `backend` leaves this test out, if it does.
    fn ignored_in(&self, backend: Backend) -> Option<&'static str> {
        if self
            .only_in
            .is_some_and(|only| only != self.backend(backend))
        {
            Some("runs only in the other backend")
        } else if self.needs_diagnostics && !cfg!(debug_assertions) {
            Some("release builds raise no diagnostics")
        } else if self.needs_gpu && !driver::has_gpu() {
            Some("this machine has no GPU")
        } else {
            None
        }
    }
}

fn main() {
    runner::main();
}
