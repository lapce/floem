//! Counts of signal writes made while an effect runs, by where the write was made and where the
//! effect was created. Only builds with debug assertions count; they are the builds that record
//! call sites.
//!
//! Counting is on when the environment variable `FLOEM_EFFECT_WRITES_DIR` names a directory.
//! Each thread then writes its counts to `effect-writes-<process id>-<thread number>.tsv` in that
//! directory when its runtime drops and whenever [`write_effect_write_report`] is called on it.

use std::panic::Location;

/// Signal writes made at one call site while one effect ran, on this thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectWriteCount {
    /// Where the write was made.
    pub write_site: &'static Location<'static>,
    /// Where the running effect was created.
    pub effect_site: &'static Location<'static>,
    /// Every write.
    pub writes: u64,
    /// Writes that queued at least one effect or memo other than the running effect.
    pub queued_reader: u64,
}

/// This thread's counts so far, most writes first. Empty when counting is off, and always in
/// builds without debug assertions.
pub fn effect_write_counts() -> Vec<EffectWriteCount> {
    #[cfg(debug_assertions)]
    {
        crate::runtime::RUNTIME.with(|runtime| runtime.effect_writes.counts())
    }
    #[cfg(not(debug_assertions))]
    {
        Vec::new()
    }
}

/// Replaces this thread's report file with its counts so far, when counting is on. A failed
/// write prints one line to stderr and does not panic. Does nothing in builds without debug
/// assertions.
pub fn write_effect_write_report() {
    #[cfg(debug_assertions)]
    {
        let _ = crate::runtime::RUNTIME.try_with(|runtime| runtime.effect_writes.write_report());
    }
}

#[cfg(debug_assertions)]
pub(crate) use imp::*;

#[cfg(debug_assertions)]
mod imp {
    use std::{
        cell::{Cell, RefCell},
        panic::Location,
        path::PathBuf,
        sync::{
            OnceLock,
            atomic::{AtomicU64, Ordering},
        },
    };

    use rustc_hash::FxHashMap;

    use super::EffectWriteCount;
    use crate::id::Id;

    pub(crate) type WriteSite = &'static Location<'static>;

    /// The directory `FLOEM_EFFECT_WRITES_DIR` names, read once per process.
    fn env_dir() -> Option<PathBuf> {
        static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
        DIR.get_or_init(|| {
            std::env::var_os("FLOEM_EFFECT_WRITES_DIR")
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from)
        })
        .clone()
    }

    /// One thread's counts, kept by its runtime.
    pub(crate) struct EffectWrites {
        on: Cell<bool>,
        dir: RefCell<Option<PathBuf>>,
        thread: u64,
        /// The runs in progress, innermost last: an effect, memo or tracker by its id, or a
        /// delivery as `None`.
        running: RefCell<Vec<Option<Id>>>,
        counts: RefCell<FxHashMap<(WriteSite, WriteSite), (u64, u64)>>,
    }

    impl EffectWrites {
        pub(crate) fn new() -> Self {
            static THREADS: AtomicU64 = AtomicU64::new(0);
            let dir = env_dir();
            Self {
                on: Cell::new(dir.is_some()),
                dir: RefCell::new(dir),
                thread: THREADS.fetch_add(1, Ordering::Relaxed),
                running: RefCell::new(Vec::new()),
                counts: RefCell::default(),
            }
        }

        pub(crate) fn is_on(&self) -> bool {
            self.on.get()
        }

        pub(crate) fn enter(&self, run: Option<Id>) {
            self.running.borrow_mut().push(run);
        }

        pub(crate) fn exit(&self) {
            self.running.borrow_mut().pop();
        }

        /// Counts a write at `site` that reached `readers`, if an effect is the innermost run.
        pub(crate) fn record(&self, site: WriteSite, readers: &[Id], is_memo: impl Fn(Id) -> bool) {
            if !self.on.get() {
                return;
            }
            let Some(Some(effect)) = self.running.borrow().last().copied() else {
                return;
            };
            if is_memo(effect) {
                return;
            }
            let queued = readers.iter().any(|reader| *reader != effect);
            let mut counts = self.counts.borrow_mut();
            let count = counts.entry((site, effect.created_at())).or_default();
            count.0 += 1;
            if queued {
                count.1 += 1;
            }
        }

        pub(crate) fn counts(&self) -> Vec<EffectWriteCount> {
            let mut counts: Vec<_> = self
                .counts
                .borrow()
                .iter()
                .map(
                    |(&(write_site, effect_site), &(writes, queued_reader))| EffectWriteCount {
                        write_site,
                        effect_site,
                        writes,
                        queued_reader,
                    },
                )
                .collect();
            counts.sort_by(|a, b| {
                b.writes
                    .cmp(&a.writes)
                    .then(b.queued_reader.cmp(&a.queued_reader))
                    .then(a.write_site.cmp(b.write_site))
                    .then(a.effect_site.cmp(b.effect_site))
            });
            counts
        }

        fn report_path(&self) -> Option<PathBuf> {
            let dir = self.dir.borrow();
            let dir = dir.as_ref()?;
            Some(dir.join(format!(
                "effect-writes-{}-{}.tsv",
                std::process::id(),
                self.thread
            )))
        }

        fn report(&self) -> String {
            let mut report =
                String::from("write site\teffect site\twrites\twrites that queued a reader\n");
            for count in self.counts() {
                report.push_str(&format!(
                    "{}\t{}\t{}\t{}\n",
                    count.write_site, count.effect_site, count.writes, count.queued_reader
                ));
            }
            report
        }

        /// Replaces the report file, returning its path, or the path and the error.
        fn try_write_report(&self) -> Option<Result<PathBuf, (PathBuf, std::io::Error)>> {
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
                eprintln!(
                    "floem_reactive: could not write effect write counts to {}: {err}",
                    path.display()
                );
            }
        }
    }

    impl Drop for EffectWrites {
        fn drop(&mut self) {
            self.write_report();
        }
    }

    #[cfg(test)]
    impl EffectWrites {
        pub(crate) fn count_here(&self, dir: Option<PathBuf>) {
            self.on.set(true);
            *self.dir.borrow_mut() = dir;
        }
    }

    #[cfg(test)]
    mod tests {
        use std::{cell::Cell, panic::Location, path::PathBuf, rc::Rc};

        use super::super::{EffectWriteCount, effect_write_counts};
        use crate::{
            Effect, Emitter, Memo, RwSignal, SignalGet, SignalTrack, SignalUpdate,
            runtime::RUNTIME,
        };

        fn count_here() {
            RUNTIME.with(|runtime| runtime.effect_writes.count_here(None));
        }

        #[track_caller]
        fn effect_at(f: impl Fn() + 'static) -> &'static Location<'static> {
            Effect::new(move |_| f());
            Location::caller()
        }

        #[track_caller]
        fn write_at(signal: RwSignal<u32>, value: u32) -> &'static Location<'static> {
            signal.set(value);
            Location::caller()
        }

        fn sites() -> Rc<Cell<Option<&'static Location<'static>>>> {
            Rc::new(Cell::new(None))
        }

        #[test]
        fn an_effects_write_is_counted_under_its_write_site_and_the_effects_site() {
            count_here();
            let source = RwSignal::new(0);
            let target = RwSignal::new(0);
            let write_site = sites();
            let effect_site = effect_at({
                let write_site = write_site.clone();
                move || {
                    let value = source.get();
                    write_site.set(Some(write_at(target, value)));
                }
            });
            source.set(1);
            source.set(2);

            assert_eq!(
                effect_write_counts(),
                vec![EffectWriteCount {
                    write_site: write_site.get().unwrap(),
                    effect_site,
                    writes: 3,
                    queued_reader: 0,
                }],
                "three runs, each writing a signal nothing reads"
            );
        }

        #[test]
        fn an_effects_write_read_by_another_effect_or_a_memo_is_counted_as_queuing_a_reader() {
            count_here();
            let source = RwSignal::new(0);
            let to_effect = RwSignal::new(0);
            let to_memo = RwSignal::new(0);
            Effect::new(move |_| to_effect.track());
            let memo = Memo::new(move |_| to_memo.get());
            Effect::new(move |_| memo.track());
            let effect_write = sites();
            let memo_write = sites();
            let effect_site = effect_at({
                let effect_write = effect_write.clone();
                let memo_write = memo_write.clone();
                move || {
                    let value = source.get();
                    effect_write.set(Some(write_at(to_effect, value)));
                    memo_write.set(Some(write_at(to_memo, value)));
                }
            });
            source.set(1);

            let mut counts = effect_write_counts();
            counts.sort_by_key(|count| count.write_site.line());
            assert_eq!(
                counts,
                vec![
                    EffectWriteCount {
                        write_site: effect_write.get().unwrap(),
                        effect_site,
                        writes: 2,
                        queued_reader: 2,
                    },
                    EffectWriteCount {
                        write_site: memo_write.get().unwrap(),
                        effect_site,
                        writes: 2,
                        queued_reader: 2,
                    },
                ],
                "each write reached another effect or a memo on both runs"
            );
        }

        #[test]
        fn an_untracked_write_inside_an_effect_is_counted() {
            count_here();
            let target = RwSignal::new(0);
            let write_site = sites();
            let effect_site = effect_at({
                let write_site = write_site.clone();
                move || write_site.set(Some(Effect::untrack(|| write_at(target, 1))))
            });

            assert_eq!(
                effect_write_counts(),
                vec![EffectWriteCount {
                    write_site: write_site.get().unwrap(),
                    effect_site,
                    writes: 1,
                    queued_reader: 0,
                }]
            );
        }

        #[test]
        fn writes_at_top_level_in_a_batch_in_a_handler_and_in_a_memo_body_are_not_counted() {
            count_here();
            let target = RwSignal::new(0);
            Effect::new(move |_| target.track());

            target.set(1);
            Effect::batch(|| target.set(2));

            let emitter = Emitter::<u32>::new();
            emitter.on(move |value| target.set(*value));
            emitter.emit(3);

            let source = RwSignal::new(0);
            let memo = Memo::new(move |_| {
                let value = source.get();
                target.set(value);
                value
            });
            Effect::new(move |_| memo.track());
            source.set(4);

            assert_eq!(target.get(), 4, "every write ran");
            assert_eq!(effect_write_counts(), vec![]);
        }

        #[test]
        fn nothing_is_counted_when_counting_is_off() {
            let source = RwSignal::new(0);
            let target = RwSignal::new(0);
            Effect::new(move |_| target.track());
            Effect::new(move |_| target.set(source.get()));
            source.set(1);

            assert_eq!(target.get(), 1);
            assert_eq!(effect_write_counts(), vec![]);
        }

        fn scratch_dir(name: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!(
                "floem-effect-writes-{}-{name}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            dir
        }

        #[test]
        fn the_report_replaces_the_threads_file_with_its_counts_so_far() {
            let dir = scratch_dir("report");
            std::fs::create_dir(&dir).unwrap();
            RUNTIME.with(|runtime| runtime.effect_writes.count_here(Some(dir.clone())));
            let path = RUNTIME.with(|runtime| runtime.effect_writes.report_path().unwrap());
            assert_eq!(
                path.parent(),
                Some(dir.as_path()),
                "the report is in the directory named"
            );
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(
                name.starts_with(&format!("effect-writes-{}-", std::process::id()))
                    && name.ends_with(".tsv"),
                "{name}"
            );

            let source = RwSignal::new(0);
            let target = RwSignal::new(0);
            Effect::new(move |_| target.track());
            let write_site = sites();
            let effect_site = effect_at({
                let write_site = write_site.clone();
                move || {
                    let value = source.get();
                    write_site.set(Some(write_at(target, value)));
                }
            });
            super::super::write_effect_write_report();
            source.set(1);
            super::super::write_effect_write_report();

            let report = std::fs::read_to_string(&path).unwrap();
            RUNTIME.with(|runtime| runtime.effect_writes.count_here(None));
            std::fs::remove_dir_all(&dir).unwrap();
            assert_eq!(
                report,
                format!(
                    "write site\teffect site\twrites\twrites that queued a reader\n{}\t{effect_site}\t2\t2\n",
                    write_site.get().unwrap()
                )
            );
        }

        #[test]
        fn a_missing_directory_fails_the_write_without_creating_it() {
            let dir = scratch_dir("missing");
            RUNTIME.with(|runtime| runtime.effect_writes.count_here(Some(dir.clone())));

            let result = RUNTIME.with(|runtime| runtime.effect_writes.try_write_report());
            let Some(Err((path, _))) = result else {
                panic!("expected a failed write, got {result:?}");
            };
            assert_eq!(path.parent(), Some(dir.as_path()));
            assert!(!dir.exists(), "the directory is not created");

            super::super::write_effect_write_report();
            RUNTIME.with(|runtime| runtime.effect_writes.count_here(None));
        }
    }
}
