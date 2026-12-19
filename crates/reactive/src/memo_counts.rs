//! Counts of memo computes, by where the memo was created. Only builds with debug assertions
//! count; they are the builds that record call sites.
//!
//! Counting is on when the environment variable `FLOEM_MEMO_COUNTS_DIR` names a directory. Each
//! thread then writes its counts to `memo-counts-<process id>-<thread number>.tsv` in that
//! directory when its runtime drops and whenever [`write_memo_count_report`] is called on it.

use std::panic::Location;

/// Computes of the memos created at one call site, on this thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoCount {
    /// Where the memos were created.
    pub site: &'static Location<'static>,
    /// Every compute, the first included.
    pub computes: u64,
    /// Computes whose value nothing read before the memo computed again or was disposed.
    pub unread: u64,
    /// Computes that gave a value equal to the one before, so reran no reader.
    pub equal: u64,
    /// Computes not read yet, of memos that have neither computed again nor been disposed.
    pub pending: u64,
    /// Computes made in the flush while no observer other than a memo (an effect, an updater
    /// or a signal tracker) was downstream of the memo, directly or through other memos. The
    /// first compute is not made in the flush.
    pub flush_unneeded: u64,
    /// Of `flush_unneeded`, the computes whose value nothing read before the memo computed
    /// again or was disposed.
    pub flush_unread: u64,
    /// Signal writes made while the memo computed.
    pub writes: u64,
}

/// This thread's counts so far, most computes first. Empty when counting is off, and always in
/// builds without debug assertions.
pub fn memo_counts() -> Vec<MemoCount> {
    #[cfg(debug_assertions)]
    {
        crate::runtime::RUNTIME.with(|runtime| runtime.memo_counts.counts())
    }
    #[cfg(not(debug_assertions))]
    {
        Vec::new()
    }
}

/// Replaces this thread's report file with its counts so far, when counting is on. A failed
/// write prints one line to stderr and does not panic. Does nothing in builds without debug
/// assertions.
pub fn write_memo_count_report() {
    #[cfg(debug_assertions)]
    {
        let _ = crate::runtime::RUNTIME.try_with(|runtime| runtime.memo_counts.write_report());
    }
}

#[cfg(debug_assertions)]
pub(crate) use imp::MemoCounts;

#[cfg(debug_assertions)]
mod imp {
    use std::{
        cell::{Cell, RefCell},
        io::Write,
        panic::Location,
        path::PathBuf,
        sync::{
            OnceLock,
            atomic::{AtomicU64, Ordering},
        },
    };

    use rustc_hash::FxHashMap;

    use super::MemoCount;

    type Site = &'static Location<'static>;

    /// The directory `FLOEM_MEMO_COUNTS_DIR` names, read once per process.
    fn env_dir() -> Option<PathBuf> {
        static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
        DIR.get_or_init(|| dir_from(std::env::var_os("FLOEM_MEMO_COUNTS_DIR")))
            .clone()
    }

    /// The directory a value of `FLOEM_MEMO_COUNTS_DIR` names: none when unset or empty.
    fn dir_from(var: Option<std::ffi::OsString>) -> Option<PathBuf> {
        var.filter(|dir| !dir.is_empty()).map(PathBuf::from)
    }

    #[derive(Clone, Copy, Default)]
    struct Counts {
        computes: u64,
        unread: u64,
        equal: u64,
        pending: u64,
        flush_unneeded: u64,
        flush_unread: u64,
        writes: u64,
    }

    /// One thread's counts, kept by its runtime.
    pub(crate) struct MemoCounts {
        on: Cell<bool>,
        dir: RefCell<Option<PathBuf>>,
        thread: u64,
        counts: RefCell<FxHashMap<Site, Counts>>,
        /// Whether the flush is bringing a memo up to date, rather than a read.
        in_flush: Cell<bool>,
        /// The memos computing, innermost last.
        computing: RefCell<Vec<(Site, crate::id::Id)>>,
    }

    /// Restores whether the flush is bringing a memo up to date when dropped.
    pub(crate) struct FlushUpdate<'a>(&'a MemoCounts, bool);

    impl Drop for FlushUpdate<'_> {
        fn drop(&mut self) {
            self.0.in_flush.set(self.1);
        }
    }

    /// Ends a memo's compute when dropped.
    pub(crate) struct Computing(bool);

    impl Drop for Computing {
        fn drop(&mut self) {
            if self.0 {
                let _ = crate::runtime::RUNTIME
                    .try_with(|runtime| runtime.memo_counts.computing.borrow_mut().pop());
            }
        }
    }

    impl MemoCounts {
        pub(crate) fn new() -> Self {
            static THREADS: AtomicU64 = AtomicU64::new(0);
            let dir = env_dir();
            Self {
                on: Cell::new(dir.is_some()),
                dir: RefCell::new(dir),
                thread: THREADS.fetch_add(1, Ordering::Relaxed),
                counts: RefCell::default(),
                in_flush: Cell::new(false),
                computing: RefCell::default(),
            }
        }

        pub(crate) fn is_on(&self) -> bool {
            self.on.get()
        }

        /// Marks the flush as bringing a memo up to date until the guard drops.
        pub(crate) fn flush_update(&self) -> FlushUpdate<'_> {
            FlushUpdate(self, self.in_flush.replace(true))
        }

        /// Whether the flush, not a read, is bringing a memo up to date.
        pub(crate) fn in_flush(&self) -> bool {
            self.in_flush.get()
        }

        /// Marks memo `id`, created at `site`, as computing until the guard drops.
        pub(crate) fn computing(&self, site: Site, id: crate::id::Id) -> Computing {
            let on = self.on.get();
            if on {
                self.computing.borrow_mut().push((site, id));
            }
            Computing(on)
        }

        /// The memos whose computes are in progress, innermost last.
        pub(crate) fn computing_memos(&self) -> Vec<crate::id::Id> {
            self.computing.borrow().iter().map(|&(_, id)| id).collect()
        }

        /// Counts a signal write for the memo computing, if any.
        pub(crate) fn write(&self) {
            if !self.on.get() {
                return;
            }
            let Some((site, _)) = self.computing.borrow().last().copied() else {
                return;
            };
            self.counts.borrow_mut().entry(site).or_default().writes += 1;
        }

        /// Counts a compute of a memo created at `site`. `unread` is whether the memo's last
        /// counted compute had not been read; `flush_unneeded` is whether it was made in the
        /// flush with no effect downstream.
        pub(crate) fn computed(&self, site: Site, unread: bool, equal: bool, flush_unneeded: bool) {
            let mut counts = self.counts.borrow_mut();
            let count = counts.entry(site).or_default();
            count.computes += 1;
            if flush_unneeded {
                count.flush_unneeded += 1;
            }
            if equal {
                count.equal += 1;
            }
            if unread {
                count.unread += 1;
            } else {
                count.pending += 1;
            }
        }

        /// A flush compute of a memo created at `site`, with no observer downstream, went unread
        /// until the memo computed again or was disposed.
        pub(crate) fn flush_unread(&self, site: Site) {
            if let Some(count) = self.counts.borrow_mut().get_mut(site) {
                count.flush_unread += 1;
            }
        }

        /// A pending compute of a memo created at `site` was read.
        pub(crate) fn read(&self, site: Site) {
            if let Some(count) = self.counts.borrow_mut().get_mut(site) {
                count.pending = count.pending.saturating_sub(1);
            }
        }

        /// A memo created at `site` was disposed with its last compute unread.
        pub(crate) fn disposed_unread(&self, site: Site) {
            if let Some(count) = self.counts.borrow_mut().get_mut(site) {
                count.pending = count.pending.saturating_sub(1);
                count.unread += 1;
            }
        }

        pub(crate) fn counts(&self) -> Vec<MemoCount> {
            let mut counts: Vec<_> = self
                .counts
                .borrow()
                .iter()
                .map(|(&site, count)| MemoCount {
                    site,
                    computes: count.computes,
                    unread: count.unread,
                    equal: count.equal,
                    pending: count.pending,
                    flush_unneeded: count.flush_unneeded,
                    flush_unread: count.flush_unread,
                    writes: count.writes,
                })
                .collect();
            counts.sort_by(|a, b| {
                b.computes
                    .cmp(&a.computes)
                    .then(b.unread.cmp(&a.unread))
                    .then(a.site.cmp(b.site))
            });
            counts
        }

        fn report_path(&self) -> Option<PathBuf> {
            let dir = self.dir.borrow();
            let dir = dir.as_ref()?;
            Some(dir.join(format!(
                "memo-counts-{}-{}.tsv",
                std::process::id(),
                self.thread
            )))
        }

        fn report(&self) -> String {
            let mut report = String::from(
                "memo site\tcomputes\tunread\tequal\tpending\tflush_unneeded\tflush_unread\twrites\n",
            );
            for count in self.counts() {
                report.push_str(&format!(
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                    count.site,
                    count.computes,
                    count.unread,
                    count.equal,
                    count.pending,
                    count.flush_unneeded,
                    count.flush_unread,
                    count.writes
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
                // `eprintln!` panics when stderr is a closed pipe, which aborts inside a `Drop`.
                let _ = writeln!(
                    std::io::stderr(),
                    "floem_reactive: could not write memo counts to {}: {err}",
                    path.display()
                );
            }
        }
    }

    impl Drop for MemoCounts {
        fn drop(&mut self) {
            self.write_report();
        }
    }

    #[cfg(test)]
    impl MemoCounts {
        pub(crate) fn count_here(&self, dir: Option<PathBuf>) {
            self.on.set(true);
            *self.dir.borrow_mut() = dir;
        }
    }

    #[cfg(test)]
    mod tests {
        use std::{cell::Cell, panic::Location, path::PathBuf, rc::Rc};

        use super::super::{memo_counts, write_memo_count_report};
        use crate::{
            Effect, Memo, RwSignal, Scope, SignalGet, SignalTrack, SignalTracker, SignalUpdate,
            SignalWith, UpdaterEffect, runtime::RUNTIME,
        };

        fn count_here() {
            RUNTIME.with(|runtime| runtime.memo_counts.count_here(None));
        }

        #[track_caller]
        fn memo_at<T: PartialEq + 'static>(
            f: impl Fn(Option<&T>) -> T + 'static,
        ) -> (Memo<T>, &'static Location<'static>) {
            (Memo::new(f), Location::caller())
        }

        type Row = (&'static Location<'static>, [u64; 4]);

        /// This thread's counts as computes, unread, equal and pending.
        fn read_counts() -> Vec<Row> {
            memo_counts()
                .iter()
                .map(|c| (c.site, [c.computes, c.unread, c.equal, c.pending]))
                .collect()
        }

        fn count(site: &'static Location<'static>, counts: [u64; 4]) -> Vec<Row> {
            vec![(site, counts)]
        }

        #[test]
        fn a_memo_read_after_each_source_write_has_every_compute_read() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            assert_eq!(memo.get(), 0);
            source.set(1);
            assert_eq!(memo.get(), 1);
            source.set(2);
            assert_eq!(memo.get(), 2);

            assert_eq!(read_counts(), count(site, [3, 0, 0, 0]));
        }

        #[test]
        fn a_memo_nothing_reads_computes_unread_on_each_source_write() {
            count_here();
            let source = RwSignal::new(0);
            let scope = Scope::new();
            let site = scope.enter(|| memo_at(move |_| source.get()).1);
            source.set(1);
            source.set(2);

            assert_eq!(
                read_counts(),
                count(site, [3, 2, 0, 1]),
                "each compute but the last was replaced unread; the last is pending"
            );
            scope.dispose();
            assert_eq!(read_counts(), count(site, [3, 3, 0, 0]));
        }

        #[test]
        fn two_writes_outside_a_batch_compute_twice_and_the_first_goes_unread() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            memo.get();
            source.set(1);
            source.set(2);
            assert_eq!(memo.get(), 2);

            assert_eq!(read_counts(), count(site, [3, 1, 0, 0]));
        }

        #[test]
        fn two_writes_in_one_batch_compute_once_and_it_is_read() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            memo.get();
            Effect::batch(|| {
                source.set(1);
                source.set(2);
            });
            assert_eq!(memo.get(), 2);

            assert_eq!(read_counts(), count(site, [2, 0, 0, 0]));
        }

        #[test]
        fn a_read_of_a_stale_memo_counts_for_the_compute_it_brings() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            memo.get();
            Effect::batch(|| {
                source.set(1);
                assert_eq!(memo.get(), 1, "the read computes the stale memo");
            });

            assert_eq!(read_counts(), count(site, [2, 0, 0, 0]));
        }

        #[test]
        fn disposing_a_memo_whose_last_compute_was_read_counts_nothing_unread() {
            count_here();
            let source = RwSignal::new(0);
            let scope = Scope::new();
            let (memo, site) = scope.enter(|| memo_at(move |_| source.get()));
            memo.get();
            source.set(1);
            memo.get();
            scope.dispose();

            assert_eq!(read_counts(), count(site, [2, 0, 0, 0]));
        }

        #[test]
        fn a_recompute_giving_an_equal_value_is_counted_as_equal() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get() / 10);
            memo.get();
            source.set(1);
            assert_eq!(memo.get(), 0);

            assert_eq!(read_counts(), count(site, [2, 0, 1, 0]));
        }

        #[test]
        fn untracked_reads_and_reads_in_plain_code_count_as_reads() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            Effect::new(move |_| {
                source.track();
                memo.get_untracked();
            });
            source.set(1);
            source.update(|value| *value += 1);
            assert_eq!(memo.with(|value| *value), 2);
            source.set(3);
            assert_eq!(memo.with_untracked(|value| *value), 3);

            assert_eq!(read_counts(), count(site, [4, 0, 0, 0]));
        }

        #[test]
        fn a_compute_unread_at_report_time_is_pending_until_the_memo_is_disposed() {
            count_here();
            let scope = Scope::new();
            let site = scope.enter(|| memo_at(|_| 1).1);
            assert_eq!(read_counts(), count(site, [1, 0, 0, 1]));
            scope.dispose();
            assert_eq!(read_counts(), count(site, [1, 1, 0, 0]));
        }

        #[test]
        fn counts_come_most_computes_first() {
            count_here();
            let source = RwSignal::new(0);
            let (once, once_site) = memo_at(|_| 1);
            let (twice, twice_site) = memo_at(move |_| source.get());
            source.set(1);
            once.get();
            twice.get();

            let computes: Vec<_> = memo_counts()
                .iter()
                .map(|count| (count.site, count.computes))
                .collect();
            assert_eq!(computes, [(twice_site, 2), (once_site, 1)]);
        }

        /// Computes, flush computes with no observer downstream, those of them nothing read, and
        /// writes made while computing.
        fn flush_counts(site: &'static Location<'static>) -> [u64; 4] {
            memo_counts()
                .iter()
                .find(|count| count.site == site)
                .map(|count| {
                    [
                        count.computes,
                        count.flush_unneeded,
                        count.flush_unread,
                        count.writes,
                    ]
                })
                .unwrap_or_else(|| panic!("no count for {site}"))
        }

        #[test]
        fn a_memo_nothing_reads_counts_each_flush_compute_as_unneeded() {
            count_here();
            let source = RwSignal::new(0);
            let scope = Scope::new();
            let site = scope.enter(|| memo_at(move |_| source.get()).1);
            source.set(1);
            source.set(2);

            assert_eq!(
                flush_counts(site),
                [3, 2, 1, 0],
                "the creation compute is not made in the flush; the second write marked the \
                 first flush compute stale unread"
            );
            scope.dispose();
            assert_eq!(flush_counts(site), [3, 2, 2, 0], "the last went unread too");
        }

        #[test]
        fn a_memo_an_effect_reads_has_no_unneeded_flush_compute() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            Effect::new(move |_| {
                memo.get();
            });
            source.set(1);
            source.set(2);

            assert_eq!(flush_counts(site), [3, 0, 0, 0]);
        }

        #[test]
        fn a_memo_only_an_updater_reads_has_no_unneeded_flush_compute() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            UpdaterEffect::new(move || memo.get(), |_| {});
            source.set(1);
            source.set(2);

            assert_eq!(flush_counts(site), [3, 0, 0, 0]);
        }

        #[test]
        fn a_memo_only_a_signal_tracker_reads_has_no_unneeded_flush_compute() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            let tracker = SignalTracker::new(|| {});
            for value in [1, 2] {
                tracker.track(|| memo.get());
                source.set(value);
            }

            assert_eq!(flush_counts(site), [3, 0, 0, 0]);
        }

        #[test]
        fn an_effect_at_the_end_of_a_memo_chain_is_downstream_of_every_memo_in_it() {
            count_here();
            let source = RwSignal::new(0);
            let (first, first_site) = memo_at(move |_| source.get());
            let (second, second_site) = memo_at(move |_| first.get() + 1);
            Effect::new(move |_| {
                second.get();
            });
            source.set(1);
            source.set(2);

            assert_eq!(flush_counts(first_site), [3, 0, 0, 0], "the first memo");
            assert_eq!(flush_counts(second_site), [3, 0, 0, 0], "the second memo");
        }

        #[test]
        fn a_memo_chain_with_no_effect_counts_every_flush_compute_of_each_memo() {
            count_here();
            let source = RwSignal::new(0);
            let (first, first_site) = memo_at(move |_| source.get());
            let (_second, second_site) = memo_at(move |_| first.get() + 1);
            source.set(1);
            source.set(2);

            assert_eq!(
                flush_counts(first_site),
                [3, 2, 0, 0],
                "the first memo, each flush compute read by the second's"
            );
            assert_eq!(flush_counts(second_site), [3, 2, 1, 0], "the second memo");
        }

        #[test]
        fn a_memo_whose_only_effect_was_disposed_counts_its_next_flush_compute() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            let scope = Scope::new();
            scope.enter(|| {
                Effect::new(move |_| {
                    memo.get();
                })
            });
            source.set(1);
            assert_eq!(flush_counts(site), [2, 0, 0, 0], "while the effect lives");
            scope.dispose();
            source.set(2);

            assert_eq!(flush_counts(site), [3, 1, 0, 0], "after it was disposed");
        }

        #[test]
        fn a_memo_read_only_untracked_by_plain_code_counts_its_flush_computes() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            source.set(1);
            assert_eq!(memo.get_untracked(), 1);
            source.set(2);
            assert_eq!(memo.get_untracked(), 2);

            assert_eq!(
                flush_counts(site),
                [3, 2, 0, 0],
                "each flush compute was read before the next write"
            );
        }

        #[test]
        fn a_compute_that_reads_a_stale_memo_computes_it_as_a_read_not_in_the_flush() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            memo.get();
            Effect::batch(|| {
                source.set(1);
                memo.get();
            });

            assert_eq!(flush_counts(site), [2, 0, 0, 0]);
        }

        #[test]
        fn a_flush_compute_left_current_by_an_equal_source_is_still_read_later() {
            count_here();
            let source = RwSignal::new(0);
            let (tens, _) = memo_at(move |_| source.get() / 10);
            let (next, site) = memo_at(move |_| tens.get() + 1);
            source.set(10);
            source.set(11);
            assert_eq!(next.get_untracked(), 2, "the value its flush compute gave");

            assert_eq!(
                flush_counts(site),
                [2, 1, 0, 0],
                "an equal source leaves the flush compute's value current, and it was read"
            );
        }

        #[test]
        fn a_memo_created_by_a_compute_in_the_flush_does_not_count_its_first_compute() {
            count_here();
            let source = RwSignal::new(0);
            let inner_site = Rc::new(Cell::new(None));
            let (_outer, outer_site) = memo_at({
                let inner_site = inner_site.clone();
                move |_| {
                    let value = source.get();
                    inner_site.set(Some(memo_at(move |_| value).1));
                    value
                }
            });
            source.set(1);

            assert_eq!(
                flush_counts(outer_site),
                [2, 1, 0, 0],
                "the memo computed in the flush"
            );
            assert_eq!(
                flush_counts(inner_site.get().unwrap()),
                [2, 0, 0, 0],
                "each memo it created, once per compute"
            );
        }

        #[test]
        fn a_read_compute_after_a_flush_compute_is_not_counted_as_a_flush_compute() {
            count_here();
            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            source.set(1);
            Effect::batch(|| {
                source.set(2);
                memo.get();
            });

            assert_eq!(
                flush_counts(site),
                [3, 1, 1, 0],
                "the flush compute, then the read in the batch"
            );
        }

        #[test]
        fn a_memo_computed_by_an_observed_memos_compute_in_the_flush_is_needed() {
            count_here();
            let source = RwSignal::new(0);
            let (first, _) = memo_at(move |_| source.get());
            let (read, site) = memo_at(move |_| first.get() + 1);
            let (observed, _) = memo_at(move |_| source.get() + read.get());
            Effect::new(move |_| {
                observed.get();
            });
            source.set(1);

            assert_eq!(
                flush_counts(site),
                [2, 0, 0, 0],
                "computed when the observed memo's compute read it"
            );
        }

        #[test]
        fn a_memo_computed_by_an_unobserved_memos_compute_in_the_flush_is_unneeded() {
            count_here();
            let source = RwSignal::new(0);
            let (first, _) = memo_at(move |_| source.get());
            let (read, site) = memo_at(move |_| first.get() + 1);
            let (_unobserved, _) = memo_at(move |_| source.get() + read.get());
            source.set(1);

            assert_eq!(
                flush_counts(site),
                [2, 1, 0, 0],
                "computed when an unobserved memo's flush compute read it"
            );
        }

        /// `w` sits behind two memos of `source`, so it is still stale when a compute in the flush
        /// reads it.
        #[test]
        fn a_memo_read_through_an_unobserved_memo_by_an_observed_one_is_needed() {
            count_here();
            let source = RwSignal::new(0);
            let (d, _) = memo_at(move |_| source.get());
            let (c, _) = memo_at(move |_| d.get());
            let (w, site) = memo_at(move |_| c.get() + 1);
            let (a, _) = memo_at(move |_| source.get());
            let (b, _) = memo_at(move |_| source.get());
            let (unobserved, _) = memo_at(move |_| b.get() + w.get());
            let (observed, _) = memo_at(move |_| a.get() + unobserved.get());
            Effect::new(move |_| {
                observed.get();
            });
            source.set(1);

            assert_eq!(
                flush_counts(site),
                [2, 0, 0, 0],
                "the outer memo reading it is observed"
            );
        }

        #[test]
        fn a_memo_read_by_an_observed_memo_inside_an_unobserved_ones_compute_is_needed() {
            count_here();
            let source = RwSignal::new(0);
            let (d, _) = memo_at(move |_| source.get());
            let (c, _) = memo_at(move |_| d.get());
            let (w, site) = memo_at(move |_| c.get() + 1);
            let (b, _) = memo_at(move |_| source.get());
            let (a, _) = memo_at(move |_| source.get());
            let (observed, _) = memo_at(move |_| a.get() + w.get());
            let (_unobserved, _) = memo_at(move |_| b.get() + observed.get());
            Effect::new(move |_| {
                observed.get();
            });
            source.set(1);

            assert_eq!(
                flush_counts(site),
                [2, 0, 0, 0],
                "the inner memo reading it is observed"
            );
        }

        #[test]
        fn a_memo_that_writes_a_signal_once_counts_one_write_per_compute() {
            count_here();
            let source = RwSignal::new(0);
            let written = RwSignal::new(0);
            let (_memo, site) = memo_at(move |_| {
                let value = source.get();
                written.set(value);
                value
            });
            source.set(1);
            source.set(2);

            assert_eq!(flush_counts(site), [3, 2, 1, 3]);
        }

        #[test]
        fn a_write_counts_for_the_memo_computing_it_not_the_memo_whose_compute_read_it() {
            count_here();
            let source = RwSignal::new(0);
            let written = RwSignal::new(0);
            let reads_inner = RwSignal::new(false);
            let (inner, inner_site) = memo_at(move |_| {
                let value = source.get();
                written.set(value);
                value
            });
            let (outer, outer_site) =
                memo_at(move |_| if reads_inner.get() { inner.get() } else { 0 });
            Effect::batch(|| {
                source.set(1);
                reads_inner.set(true);
                assert_eq!(
                    outer.get(),
                    1,
                    "the outer compute computes the stale inner memo"
                );
            });

            assert_eq!(flush_counts(inner_site)[3], 2, "the memo that wrote");
            assert_eq!(
                flush_counts(outer_site)[3],
                0,
                "the memo whose compute read it"
            );
        }

        #[test]
        fn an_unset_or_empty_variable_names_no_directory() {
            assert_eq!(super::dir_from(None), None);
            assert_eq!(super::dir_from(Some("".into())), None);
            assert_eq!(
                super::dir_from(Some("reports".into())),
                Some(PathBuf::from("reports"))
            );
        }

        #[test]
        fn counting_is_on_only_when_the_variable_names_a_directory() {
            let source = RwSignal::new(0);
            let (memo, _) = memo_at(move |_| source.get());
            source.set(1);
            memo.get();

            assert_eq!(
                memo_counts().len(),
                usize::from(super::env_dir().is_some()),
                "FLOEM_MEMO_COUNTS_DIR is {:?}",
                std::env::var_os("FLOEM_MEMO_COUNTS_DIR")
            );
        }

        fn scratch_dir(name: &str) -> PathBuf {
            let dir = std::env::temp_dir()
                .join(format!("floem-memo-counts-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            dir
        }

        #[test]
        fn the_report_replaces_the_threads_file_with_its_counts_so_far() {
            let dir = scratch_dir("report");
            std::fs::create_dir(&dir).unwrap();
            RUNTIME.with(|runtime| runtime.memo_counts.count_here(Some(dir.clone())));
            let path = RUNTIME.with(|runtime| runtime.memo_counts.report_path().unwrap());
            assert_eq!(
                path.parent(),
                Some(dir.as_path()),
                "the report is in the directory named"
            );
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(
                name.starts_with(&format!("memo-counts-{}-", std::process::id()))
                    && name.ends_with(".tsv"),
                "{name}"
            );

            let source = RwSignal::new(0);
            let (memo, site) = memo_at(move |_| source.get());
            write_memo_count_report();
            source.set(1);
            memo.get();
            write_memo_count_report();

            let report = std::fs::read_to_string(&path).unwrap();
            RUNTIME.with(|runtime| runtime.memo_counts.count_here(None));
            std::fs::remove_dir_all(&dir).unwrap();
            assert_eq!(
                report,
                format!(
                    "memo site\tcomputes\tunread\tequal\tpending\tflush_unneeded\tflush_unread\twrites\n\
                     {site}\t2\t1\t0\t0\t1\t0\t0\n"
                )
            );
        }

        #[test]
        fn a_threads_runtime_writes_its_report_when_the_thread_ends() {
            let dir = scratch_dir("thread");
            std::fs::create_dir(&dir).unwrap();
            let (path, row) = std::thread::spawn({
                let dir = dir.clone();
                move || {
                    RUNTIME.with(|runtime| runtime.memo_counts.count_here(Some(dir)));
                    let (_memo, site) = memo_at(|_| 1);
                    let path = RUNTIME.with(|runtime| runtime.memo_counts.report_path().unwrap());
                    assert!(!path.exists(), "nothing is written before the thread ends");
                    (path, format!("{site}\t1\t0\t0\t1\t0\t0\t0"))
                }
            })
            .join()
            .unwrap();

            let report = std::fs::read_to_string(&path);
            std::fs::remove_dir_all(&dir).unwrap();
            assert_eq!(report.unwrap().lines().nth(1), Some(row.as_str()));
        }

        #[test]
        fn a_missing_directory_fails_the_write_without_creating_it() {
            let dir = scratch_dir("missing");
            RUNTIME.with(|runtime| runtime.memo_counts.count_here(Some(dir.clone())));

            let result = RUNTIME.with(|runtime| runtime.memo_counts.try_write_report());
            let Some(Err((path, _))) = result else {
                panic!("expected a failed write, got {result:?}");
            };
            assert_eq!(path.parent(), Some(dir.as_path()));
            assert!(!dir.exists(), "the directory is not created");

            write_memo_count_report();
            RUNTIME.with(|runtime| runtime.memo_counts.count_here(None));
        }
    }
}
