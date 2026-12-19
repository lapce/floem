//! Traces of observer runs: every run of an effect, updater or signal tracker, and every delivery
//! of an emitted value, in the order they happen on this thread, each by where its observer or
//! emitter was created. Only builds with debug assertions trace; they are the builds that record
//! call sites.
//!
//! Tracing is on when the environment variable `FLOEM_RUN_TRACES_DIR` names a directory. Each
//! thread then writes its trace to `run-trace-<test>-<process id>-<thread number>.tsv` in that
//! directory when its runtime drops and whenever [`write_run_trace`] is called on it. The test is
//! nextest's binary id and test name, joined by `$`, when nextest runs the process, else
//! `FLOEM_RUN_TRACES_LABEL` when a harness sets it; characters other than letters, digits, `_`,
//! `-` and `.` become `_`. With neither, the file is `run-trace-<process id>-<thread number>.tsv`.
//! Two runs' traces pair by test, then by each thread's position among the test's threads.

use std::panic::Location;

/// What ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObserverKind {
    /// An [`Effect`](crate::Effect).
    Effect,
    /// An [`UpdaterEffect`](crate::UpdaterEffect).
    Updater,
    /// A [`SignalTracker`](crate::SignalTracker): its tracking function or its `on_change`.
    Tracker,
    /// The delivery of one value emitted by an [`Emitter`](crate::Emitter) to its handlers.
    Delivery,
}

impl ObserverKind {
    /// The kind's name in a trace file.
    pub fn name(self) -> &'static str {
        match self {
            ObserverKind::Effect => "effect",
            ObserverKind::Updater => "updater",
            ObserverKind::Tracker => "tracker",
            ObserverKind::Delivery => "delivery",
        }
    }
}

/// One run in a trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObserverRun {
    /// What ran.
    pub kind: ObserverKind,
    /// Where the observer was created, or for a delivery, the emitter.
    pub site: &'static Location<'static>,
}

/// This thread's runs so far, in run order. Empty when tracing is off, and always in builds
/// without debug assertions.
pub fn run_trace() -> Vec<ObserverRun> {
    #[cfg(debug_assertions)]
    {
        crate::runtime::RUNTIME.with(|runtime| runtime.run_traces.runs())
    }
    #[cfg(not(debug_assertions))]
    {
        Vec::new()
    }
}

/// Replaces this thread's trace file with its runs so far, when tracing is on. A failed write
/// prints one line to stderr and does not panic. Does nothing in builds without debug
/// assertions.
pub fn write_run_trace() {
    #[cfg(debug_assertions)]
    {
        let _ = crate::runtime::RUNTIME.try_with(|runtime| runtime.run_traces.write_report());
    }
}

#[cfg(debug_assertions)]
pub(crate) use imp::RunTraces;

#[cfg(debug_assertions)]
mod imp {
    use std::{
        cell::{Cell, RefCell},
        io::Write,
        path::PathBuf,
        sync::{
            OnceLock,
            atomic::{AtomicU64, Ordering},
        },
    };

    use rustc_hash::FxHashMap;

    use super::{ObserverKind, ObserverRun};
    use crate::id::Id;

    /// The directory `FLOEM_RUN_TRACES_DIR` names, read once per process.
    fn env_dir() -> Option<PathBuf> {
        static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
        DIR.get_or_init(|| dir_from(std::env::var_os("FLOEM_RUN_TRACES_DIR")))
            .clone()
    }

    /// The directory a value of `FLOEM_RUN_TRACES_DIR` names: none when unset or empty.
    pub(super) fn dir_from(var: Option<std::ffi::OsString>) -> Option<PathBuf> {
        var.filter(|dir| !dir.is_empty()).map(PathBuf::from)
    }

    /// The test this process runs, read once per process.
    fn env_label() -> Option<String> {
        static LABEL: OnceLock<Option<String>> = OnceLock::new();
        LABEL
            .get_or_init(|| {
                label_from(
                    std::env::var_os("NEXTEST_BINARY_ID"),
                    std::env::var_os("NEXTEST_TEST_NAME"),
                    std::env::var_os("FLOEM_RUN_TRACES_LABEL"),
                )
            })
            .clone()
    }

    /// The test a process runs: nextest's binary id and test name when nextest sets both, else
    /// `FLOEM_RUN_TRACES_LABEL` when set and not empty.
    pub(super) fn label_from(
        binary: Option<std::ffi::OsString>,
        test: Option<std::ffi::OsString>,
        label: Option<std::ffi::OsString>,
    ) -> Option<String> {
        match (binary, test) {
            (Some(binary), Some(test)) => Some(format!(
                "{}${}",
                binary.to_string_lossy(),
                test.to_string_lossy()
            )),
            _ => label
                .filter(|label| !label.is_empty())
                .map(|label| label.to_string_lossy().into_owned()),
        }
    }

    /// A trace file's name: the test's label, if any, with characters other than letters,
    /// digits, `_`, `-` and `.` replaced by `_`, then the process id and thread number.
    pub(super) fn file_name(label: Option<&str>, process: u32, thread: u64) -> String {
        match label {
            Some(label) => {
                let label: String = label
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect();
                format!("run-trace-{label}-{process}-{thread}.tsv")
            }
            None => format!("run-trace-{process}-{thread}.tsv"),
        }
    }

    /// One thread's trace, kept by its runtime.
    pub(crate) struct RunTraces {
        on: Cell<bool>,
        dir: RefCell<Option<PathBuf>>,
        thread: u64,
        runs: RefCell<Vec<ObserverRun>>,
        /// The kind of each live effect, updater and tracker, by id.
        kinds: RefCell<FxHashMap<Id, ObserverKind>>,
    }

    impl RunTraces {
        pub(crate) fn new() -> Self {
            static THREADS: AtomicU64 = AtomicU64::new(0);
            let dir = env_dir();
            Self {
                on: Cell::new(dir.is_some()),
                dir: RefCell::new(dir),
                thread: THREADS.fetch_add(1, Ordering::Relaxed),
                runs: RefCell::default(),
                kinds: RefCell::default(),
            }
        }

        /// Notes that observer `id` is of `kind`, for its runs.
        pub(crate) fn observer(&self, id: Id, kind: ObserverKind) {
            if self.on.get() {
                self.kinds.borrow_mut().insert(id, kind);
            }
        }

        /// Forgets observer `id`, disposed.
        pub(crate) fn forget(&self, id: Id) {
            if self.on.get() {
                self.kinds.borrow_mut().remove(&id);
            }
        }

        /// Records a run of observer `id`. An id with no kind noted is a memo, or an observer
        /// made before tracing was turned on, and records nothing.
        pub(crate) fn ran(&self, id: Id) {
            if !self.on.get() {
                return;
            }
            let Some(kind) = self.kinds.borrow().get(&id).copied() else {
                return;
            };
            self.runs.borrow_mut().push(ObserverRun {
                kind,
                site: id.created_at(),
            });
        }

        /// Records a delivery of a value emitted by the emitter created at `site`.
        pub(crate) fn delivered(&self, site: &'static std::panic::Location<'static>) {
            if self.on.get() {
                self.runs.borrow_mut().push(ObserverRun {
                    kind: ObserverKind::Delivery,
                    site,
                });
            }
        }

        #[cfg(test)]
        pub(super) fn thread(&self) -> u64 {
            self.thread
        }

        pub(crate) fn runs(&self) -> Vec<ObserverRun> {
            self.runs.borrow().clone()
        }

        pub(super) fn report_path(&self) -> Option<PathBuf> {
            let dir = self.dir.borrow();
            let dir = dir.as_ref()?;
            Some(dir.join(file_name(
                env_label().as_deref(),
                std::process::id(),
                self.thread,
            )))
        }

        fn report(&self) -> String {
            let mut report = String::from("kind\tsite\n");
            for run in self.runs.borrow().iter() {
                report.push_str(&format!("{}\t{}\n", run.kind.name(), run.site));
            }
            report
        }

        /// Replaces the trace file, returning its path, or the path and the error.
        pub(super) fn try_write_report(
            &self,
        ) -> Option<Result<PathBuf, (PathBuf, std::io::Error)>> {
            if !self.on.get() {
                return None;
            }
            let path = self.report_path()?;
            Some(match std::fs::write(&path, self.report()) {
                Ok(()) => Ok(path),
                Err(err) => Err((path, err)),
            })
        }

        pub(crate) fn write_report(&self) {
            if let Some(Err((path, err))) = self.try_write_report() {
                // `eprintln!` panics when stderr is a closed pipe, which aborts inside a `Drop`.
                let _ = writeln!(
                    std::io::stderr(),
                    "floem_reactive: could not write the run trace to {}: {err}",
                    path.display()
                );
            }
        }
    }

    impl Drop for RunTraces {
        fn drop(&mut self) {
            self.write_report();
        }
    }

    #[cfg(test)]
    impl RunTraces {
        pub(crate) fn trace_here(&self, dir: Option<PathBuf>) {
            self.on.set(true);
            *self.dir.borrow_mut() = dir;
        }

        pub(super) fn env_dir_is_set() -> bool {
            env_dir().is_some()
        }

        pub(super) fn env_label() -> Option<String> {
            env_label()
        }
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use std::{cell::Cell, panic::Location, path::PathBuf, rc::Rc};

    use super::{ObserverKind, ObserverRun, imp::RunTraces, run_trace, write_run_trace};
    use crate::{
        Effect, Emitter, Memo, RwSignal, Scope, SignalGet, SignalTrack, SignalTracker,
        SignalUpdate, UpdaterEffect, runtime::RUNTIME,
    };

    type Site = &'static Location<'static>;

    fn trace_here() {
        RUNTIME.with(|runtime| runtime.run_traces.trace_here(None));
    }

    fn run(kind: ObserverKind, site: Site) -> ObserverRun {
        ObserverRun { kind, site }
    }

    #[track_caller]
    fn effect_at(f: impl Fn() + 'static) -> Site {
        Effect::new(move |_| f());
        Location::caller()
    }

    #[track_caller]
    fn tracker_at() -> (SignalTracker, Site) {
        (SignalTracker::new(|| {}), Location::caller())
    }

    #[track_caller]
    fn emitter_at() -> (Emitter<u32>, Site) {
        (Emitter::new(), Location::caller())
    }

    #[test]
    fn an_effect_records_one_line_per_run_in_run_order() {
        trace_here();
        let source = RwSignal::new(0);
        let site = effect_at(move || {
            source.get();
        });
        source.set(1);
        source.set(2);

        assert_eq!(
            run_trace(),
            vec![run(ObserverKind::Effect, site); 3],
            "the first run and one per write"
        );
    }

    #[test]
    fn an_updater_records_one_line_per_run() {
        #[track_caller]
        fn updater_at(source: RwSignal<u32>) -> Site {
            UpdaterEffect::new(move || source.get(), |_| {});
            Location::caller()
        }
        trace_here();
        let source = RwSignal::new(0);
        let site = updater_at(source);
        source.set(1);

        assert_eq!(run_trace(), vec![run(ObserverKind::Updater, site); 2]);
    }

    #[test]
    fn a_tracker_records_each_track_and_each_change() {
        trace_here();
        let source = RwSignal::new(0);
        let (tracker, site) = tracker_at();
        tracker.track(move || source.get());
        source.set(1);
        tracker.track(move || source.get());

        assert_eq!(
            run_trace(),
            vec![run(ObserverKind::Tracker, site); 3],
            "track, the change, track again"
        );
    }

    #[test]
    fn a_delivery_records_one_line_by_the_emitters_site() {
        trace_here();
        let (emitter, site) = emitter_at();
        let seen = Rc::new(Cell::new(0));
        for _ in 0..2 {
            emitter.on({
                let seen = seen.clone();
                move |_| seen.set(seen.get() + 1)
            });
        }
        emitter.emit(1);

        assert_eq!(seen.get(), 2, "both handlers ran");
        assert_eq!(
            run_trace(),
            vec![run(ObserverKind::Delivery, site)],
            "one line for the value, not one per handler"
        );
    }

    #[test]
    fn runs_of_different_kinds_record_in_the_order_they_ran() {
        trace_here();
        let source = RwSignal::new(0);
        let (emitter, emitter_site) = emitter_at();
        emitter.on(|_| {});
        let (tracker, tracker_site) = tracker_at();
        tracker.track(move || source.get());
        let effect_site = effect_at(move || {
            if source.get() > 0 {
                emitter.emit(source.get_untracked());
            }
        });
        source.set(1);

        assert_eq!(
            run_trace(),
            vec![
                run(ObserverKind::Tracker, tracker_site),
                run(ObserverKind::Effect, effect_site),
                run(ObserverKind::Tracker, tracker_site),
                run(ObserverKind::Effect, effect_site),
                run(ObserverKind::Delivery, emitter_site),
            ],
            "the write runs the tracker and the effect in creation order, then the emit the \
             effect queued"
        );
    }

    #[test]
    fn a_memo_compute_records_nothing() {
        trace_here();
        let source = RwSignal::new(0);
        let memo = Memo::new(move |_| source.get());
        source.set(1);
        assert_eq!(memo.get(), 1);

        assert_eq!(run_trace(), Vec::new());
    }

    #[test]
    fn a_disposed_effect_records_no_more_runs() {
        trace_here();
        let source = RwSignal::new(0);
        let scope = Scope::new();
        let site = scope.enter(|| effect_at(move || source.track()));
        source.set(1);
        scope.dispose();
        source.set(2);

        assert_eq!(run_trace(), vec![run(ObserverKind::Effect, site); 2]);
    }

    #[test]
    fn an_unset_or_empty_variable_names_no_directory() {
        assert_eq!(super::imp::dir_from(None), None);
        assert_eq!(super::imp::dir_from(Some("".into())), None);
        assert_eq!(
            super::imp::dir_from(Some("traces".into())),
            Some(PathBuf::from("traces"))
        );
    }

    #[test]
    fn nextests_test_names_the_trace_before_the_label() {
        use super::imp::label_from;
        let some = |value: &str| Some(value.into());
        assert_eq!(
            label_from(some("floem_test::integration"), some("a::b"), some("lapce")),
            Some("floem_test::integration$a::b".to_string())
        );
        assert_eq!(
            label_from(None, None, some("lapce test")),
            Some("lapce test".to_string())
        );
        assert_eq!(
            label_from(some("floem"), None, some("lapce")),
            Some("lapce".to_string()),
            "nextest sets both or neither"
        );
        assert_eq!(label_from(None, None, some("")), None);
        assert_eq!(label_from(None, None, None), None);
    }

    #[test]
    fn a_trace_files_name_carries_its_test() {
        use super::imp::file_name;
        assert_eq!(
            file_name(Some("floem_test::integration$a::b_c-d.e"), 12, 3),
            "run-trace-floem_test__integration_a__b_c-d.e-12-3.tsv",
            "characters other than letters, digits, _, - and . become _"
        );
        assert_eq!(file_name(None, 12, 3), "run-trace-12-3.tsv");
    }

    #[test]
    fn tracing_is_on_only_when_the_variable_names_a_directory() {
        let source = RwSignal::new(0);
        effect_at(move || {
            source.get();
        });
        source.set(1);

        assert_eq!(
            run_trace().len(),
            if RunTraces::env_dir_is_set() { 2 } else { 0 },
            "FLOEM_RUN_TRACES_DIR is {:?}",
            std::env::var_os("FLOEM_RUN_TRACES_DIR")
        );
    }

    fn scratch_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("floem-run-traces-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_trace_file_is_replaced_with_the_runs_so_far() {
        let dir = scratch_dir("report");
        std::fs::create_dir(&dir).unwrap();
        RUNTIME.with(|runtime| runtime.run_traces.trace_here(Some(dir.clone())));
        let path = RUNTIME.with(|runtime| runtime.run_traces.report_path().unwrap());
        assert_eq!(path.parent(), Some(dir.as_path()));
        let name = path.file_name().unwrap().to_str().unwrap();
        assert_eq!(
            name,
            super::imp::file_name(
                RunTraces::env_label().as_deref(),
                std::process::id(),
                RUNTIME.with(|runtime| runtime.run_traces.thread())
            )
        );
        assert!(name.starts_with("run-trace-"), "{name}");

        let source = RwSignal::new(0);
        let site = effect_at(move || {
            source.get();
        });
        write_run_trace();
        source.set(1);
        write_run_trace();

        let report = std::fs::read_to_string(&path).unwrap();
        RUNTIME.with(|runtime| runtime.run_traces.trace_here(None));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            report,
            format!("kind\tsite\neffect\t{site}\neffect\t{site}\n")
        );
    }

    #[test]
    fn a_threads_runtime_writes_its_trace_when_the_thread_ends() {
        let dir = scratch_dir("thread");
        std::fs::create_dir(&dir).unwrap();
        let (path, line) = std::thread::spawn({
            let dir = dir.clone();
            move || {
                RUNTIME.with(|runtime| runtime.run_traces.trace_here(Some(dir)));
                let site = effect_at(|| {});
                let path = RUNTIME.with(|runtime| runtime.run_traces.report_path().unwrap());
                assert!(!path.exists(), "nothing is written before the thread ends");
                (path, format!("effect\t{site}"))
            }
        })
        .join()
        .unwrap();

        let report = std::fs::read_to_string(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(report.unwrap().lines().nth(1), Some(line.as_str()));
    }

    #[test]
    fn a_missing_directory_fails_the_write_without_creating_it() {
        let dir = scratch_dir("missing");
        RUNTIME.with(|runtime| runtime.run_traces.trace_here(Some(dir.clone())));

        let result = RUNTIME.with(|runtime| runtime.run_traces.try_write_report());
        let Some(Err((path, _))) = result else {
            panic!("expected a failed write, got {result:?}");
        };
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert!(!dir.exists(), "the directory is not created");

        write_run_trace();
        RUNTIME.with(|runtime| runtime.run_traces.trace_here(None));
    }
}
