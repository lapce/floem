//! Failing tests on the problems floem detects at run time.
//!
//! floem_reactive reports each [`Diagnostic`] it raises, such as an effect that stops updating
//! because a signal it read was disposed, to the hooks registered on its thread. A
//! [`DiagnosticsGuard`] collects them while it lives and, when dropped, panics if any was not
//! expected. [`HeadlessHarness`](crate::headless::HeadlessHarness) holds one by default.
//!
//! ```
//! use floem::diagnostics::{DiagnosticKind, DiagnosticsGuard};
//! use floem::prelude::*;
//!
//! let mut guard = DiagnosticsGuard::new();
//! let owner = floem::reactive::Scope::new();
//! let signal = owner.enter(|| RwSignal::new(0));
//! floem::reactive::Effect::new(move |_| {
//!     signal.get();
//! });
//! owner.dispose();
//! // Only builds of floem_reactive with debug assertions raise diagnostics.
//! for diagnostic in guard.collected() {
//!     assert_eq!(diagnostic.kind, DiagnosticKind::DisposedReader);
//! }
//! guard.ignore();
//! ```

use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;

pub use floem_reactive::{Diagnostic, DiagnosticKind};

/// Collects the diagnostics raised on its thread while it lives, and when dropped panics if one
/// was not expected or an expectation was not met. It does not panic while the thread is already
/// panicking, so a failing test reports its own panic.
pub struct DiagnosticsGuard {
    seen: Rc<RefCell<Vec<Diagnostic>>>,
    expected: Vec<Expected>,
    checking: bool,
    _hook: floem_reactive::DiagnosticHook,
}

/// A diagnostic a test expects: its kind and, optionally, one of its sites.
struct Expected {
    kind: DiagnosticKind,
    at: Option<(String, u32)>,
}

impl Expected {
    fn matches(&self, diagnostic: &Diagnostic) -> bool {
        diagnostic.kind == self.kind
            && self.at.as_ref().is_none_or(|(file, line)| {
                diagnostic
                    .sites
                    .iter()
                    .any(|site| site.line() == *line && site.file().ends_with(file.as_str()))
            })
    }
}

impl std::fmt::Display for Expected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.kind)?;
        if let Some((file, line)) = &self.at {
            write!(f, " at {file}:{line}")?;
        }
        Ok(())
    }
}

thread_local! {
    /// How many harnesses on this thread are tearing down their window.
    static HARNESS_TEARDOWNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Runs a harness's teardown, during which no harness's guard collects.
pub(crate) fn harness_teardown<R>(teardown: impl FnOnce() -> R) -> R {
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            HARNESS_TEARDOWNS.with(|n| n.set(n.get() - 1));
        }
    }
    HARNESS_TEARDOWNS.with(|n| n.set(n.get() + 1));
    let _leave = Leave;
    teardown()
}

impl DiagnosticsGuard {
    /// Starts collecting the diagnostics raised on this thread.
    pub fn new() -> Self {
        Self::collecting(false)
    }

    /// A harness's guard, which leaves out the diagnostics raised while any harness on this
    /// thread tears down its window.
    pub(crate) fn for_harness() -> Self {
        Self::collecting(true)
    }

    fn collecting(skip_harness_teardowns: bool) -> Self {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let hook = {
            let seen = seen.clone();
            floem_reactive::on_diagnostic(move |diagnostic| {
                if !(skip_harness_teardowns && HARNESS_TEARDOWNS.with(|n| n.get()) > 0) {
                    seen.borrow_mut().push(diagnostic.clone());
                }
            })
        };
        Self {
            seen,
            expected: Vec::new(),
            checking: true,
            _hook: hook,
        }
    }

    /// Expects at least one diagnostic of `kind`. Every diagnostic of that kind then passes.
    pub fn expect(&mut self, kind: DiagnosticKind) -> &mut Self {
        self.expected.push(Expected { kind, at: None });
        self
    }

    /// Expects at least one diagnostic of `kind` that names the site at `line` of a file whose
    /// path ends with `file`, such as `file!()`.
    pub fn expect_at(&mut self, kind: DiagnosticKind, file: &str, line: u32) -> &mut Self {
        self.expected.push(Expected {
            kind,
            at: Some((file.to_string(), line)),
        });
        self
    }

    /// Stops the check when dropped. The guard still collects.
    pub fn ignore(&mut self) -> &mut Self {
        self.checking = false;
        self
    }

    /// The diagnostics collected so far.
    pub fn collected(&self) -> Vec<Diagnostic> {
        self.seen.borrow().clone()
    }

    /// Ends the guard without its drop check, returning what the check would panic with.
    pub(crate) fn finish(mut self) -> Option<String> {
        let problems = if self.checking && !std::thread::panicking() {
            self.problems()
        } else {
            None
        };
        self.checking = false;
        problems
    }

    /// What the check finds wrong: the diagnostics no expectation matches and the expectations
    /// no diagnostic met.
    fn problems(&self) -> Option<String> {
        let seen = self.seen.borrow();
        let unexpected: Vec<&Diagnostic> = seen
            .iter()
            .filter(|diagnostic| !self.expected.iter().any(|e| e.matches(diagnostic)))
            .collect();
        let unmet: Vec<&Expected> = self
            .expected
            .iter()
            .filter(|expected| !seen.iter().any(|d| expected.matches(d)))
            .collect();
        if unexpected.is_empty() && unmet.is_empty() {
            return None;
        }
        let mut report = String::new();
        for diagnostic in unexpected {
            let _ = writeln!(report, "unexpected diagnostic: {diagnostic}");
        }
        for expected in unmet {
            let _ = writeln!(
                report,
                "expected a diagnostic that was not raised: {expected}"
            );
        }
        Some(report)
    }
}

impl Default for DiagnosticsGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for DiagnosticsGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiagnosticsGuard")
            .field("collected", &self.seen.borrow().len())
            .field("checking", &self.checking)
            .finish_non_exhaustive()
    }
}

impl Drop for DiagnosticsGuard {
    fn drop(&mut self) {
        if !self.checking || std::thread::panicking() {
            return;
        }
        if let Some(problems) = self.problems() {
            panic!("{problems}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use floem_reactive::{Effect, RwSignal, Scope, SignalTrack, SignalUpdate};

    use super::{DiagnosticKind, DiagnosticsGuard};
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::views::Empty;

    /// The message `f` panics with.
    fn panic_message(f: impl FnOnce()) -> String {
        let payload = catch_unwind(AssertUnwindSafe(f)).expect_err("it panics");
        if let Some(s) = payload.downcast_ref::<String>() {
            s.clone()
        } else if let Some(s) = payload.downcast_ref::<&str>() {
            s.to_string()
        } else {
            panic!("unexpected panic payload")
        }
    }

    /// Disposes a signal that an effect outside its scope reads, which raises
    /// [`DiagnosticKind::DisposedReader`] in builds with debug assertions. Returns the signal's
    /// and the effect's lines.
    fn dispose_an_outside_reader() -> (u32, u32) {
        let owner = Scope::new();
        let (signal, signal_line) = owner.enter(|| (RwSignal::new(0), line!()));
        let effect_line = Scope::new().enter(|| (Effect::new(move |_| signal.track()), line!()).1);
        owner.dispose();
        (signal_line, effect_line)
    }

    fn harness() -> HeadlessHarness {
        let root = TestRoot::new();
        HeadlessHarness::new(root, Empty::new())
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_harness_fails_on_an_unexpected_diagnostic_naming_its_sites() {
        let mut lines = (0, 0);
        let message = panic_message(|| {
            let harness = harness();
            lines = dispose_an_outside_reader();
            drop(harness);
        });
        assert!(message.contains("unexpected diagnostic"), "{message}");
        for line in [lines.0, lines.1] {
            assert!(
                message.contains(&format!("{}:{line}:", file!())),
                "{message}"
            );
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_harness_passes_on_a_diagnostic_it_expects_by_kind_and_site() {
        let mut harness = harness();
        let (signal_line, _) = dispose_an_outside_reader();
        harness.expect_diagnostic_at(DiagnosticKind::DisposedReader, file!(), signal_line);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_harness_passes_on_a_diagnostic_it_expects_by_kind() {
        let mut harness = harness();
        dispose_an_outside_reader();
        harness.expect_diagnostic(DiagnosticKind::DisposedReader);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_harness_fails_when_the_site_it_expects_is_not_the_one_raised() {
        let message = panic_message(|| {
            let mut harness = harness();
            dispose_an_outside_reader();
            harness.expect_diagnostic_at(DiagnosticKind::DisposedReader, file!(), 1);
        });
        assert!(message.contains("not raised"), "{message}");
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_diagnostic_of_another_kind_than_expected_is_unexpected() {
        let by_kind = panic_message(|| {
            let mut harness = harness();
            dispose_an_outside_reader();
            harness.expect_diagnostic(DiagnosticKind::RunLimit);
        });
        let by_site = panic_message(|| {
            let mut harness = harness();
            let (signal_line, _) = dispose_an_outside_reader();
            harness.expect_diagnostic_at(DiagnosticKind::RunLimit, file!(), signal_line);
        });
        for message in [by_kind, by_site] {
            assert!(
                message.contains("unexpected diagnostic: an effect stops updating"),
                "{message}"
            );
        }
    }

    #[test]
    fn a_harness_fails_when_an_expected_diagnostic_is_not_raised() {
        let message = panic_message(|| {
            let mut harness = harness();
            harness.expect_diagnostic(DiagnosticKind::RunLimit);
        });
        assert!(message.contains("expected a diagnostic that was not raised: RunLimit"));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_harness_whose_check_is_off_passes_on_an_unexpected_diagnostic() {
        let mut harness = harness();
        harness.ignore_diagnostics();
        dispose_an_outside_reader();
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_guard_without_a_harness_fails_on_an_unexpected_diagnostic() {
        let message = panic_message(|| {
            let guard = DiagnosticsGuard::new();
            dispose_an_outside_reader();
            drop(guard);
        });
        assert!(message.contains("unexpected diagnostic"), "{message}");
    }

    #[test]
    fn a_guard_collects_only_its_own_threads_diagnostics() {
        let guard = DiagnosticsGuard::new();
        std::thread::spawn(|| {
            let mut guard = DiagnosticsGuard::new();
            guard.ignore();
            let signal = RwSignal::new(0);
            Effect::new(move |_| {
                signal.track();
                signal.update(|v| *v += 1);
            });
            assert!(
                !guard.collected().is_empty(),
                "the run limit was raised there"
            );
        })
        .join()
        .unwrap();
        assert_eq!(guard.collected(), []);
    }

    /// An effect that the window's scope does not have, on a signal of that scope, which the
    /// teardown disposes.
    #[cfg(debug_assertions)]
    fn reads_what_the_teardown_disposes(harness: &HeadlessHarness) {
        let signal = harness.with_window(|window| window.scope().enter(|| RwSignal::new(0)));
        Scope::new().enter(|| Effect::new(move |_| signal.track()));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_harnesss_own_teardown_is_not_checked() {
        let mut teardown = DiagnosticsGuard::new();
        teardown.ignore();
        let harness = harness();
        reads_what_the_teardown_disposes(&harness);
        drop(harness);
        assert!(
            !teardown.collected().is_empty(),
            "the teardown raised diagnostics the harness did not check"
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn another_harnesss_teardown_is_not_checked_either() {
        let mut teardown = DiagnosticsGuard::new();
        teardown.ignore();
        let outer = harness();
        let root = TestRoot::new();
        let inner = HeadlessHarness::new(root, Empty::new());
        reads_what_the_teardown_disposes(&inner);
        drop(inner);
        assert!(
            !teardown.collected().is_empty(),
            "the inner harness's teardown raised no diagnostic"
        );
        drop(outer);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_test_that_panics_with_an_unexpected_diagnostic_reports_its_own_panic() {
        let message = panic_message(|| {
            let _harness = harness();
            dispose_an_outside_reader();
            panic!("the test's own failure");
        });
        assert_eq!(message, "the test's own failure");
    }
}
