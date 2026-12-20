//! Random reactive programs, each run on the runtime and on `Model`, a separate interpreter of
//! the scheduling rule, compared line by line: every observer run with the values it read, and
//! every memo compute. The runtime's runs are also checked against three properties that need no
//! model, and four hand-written programs pin the order the rule gives.
//!
//! The rule: a write marks its direct readers dirty and everything downstream of a marked memo
//! check. Memos are never queued; every observer the marks reach is queued at the write's
//! number, a later mark before its round moving it to the later write's place. The flush runs
//! queued observers and deliveries in (write number, creation) order. A dirty observer runs; a
//! check observer first brings its memo sources up to date in creation order, stopping at the
//! first that changed, and runs only if one did. A read of a stale memo brings it up to date.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    fmt::Write as _,
    rc::Rc,
};

use floem_reactive::{
    Effect, Emitter, Memo, RwSignal, Scope, SignalGet, SignalTracker, SignalUpdate, UpdaterEffect,
};

const PROGRAMS: u64 = 1_000;
/// The first seed of the programs whose memos choose what they read by a signal's value.
const DYNAMIC_SEEDS: u64 = 1_000_000;
/// The first seed of the programs whose memos write signals.
const WRITING_SEEDS: u64 = 2_000_000;

/// splitmix64: every program is a function of its seed alone.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }

    fn range(&mut self, low: usize, high: usize) -> usize {
        low + self.below(high - low + 1)
    }
}

// ---------------------------------------------------------------------------------------------
// Programs, as data.

/// Something a memo or an observer reads. Signals sort before memos, each in creation order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Source {
    Signal(usize),
    Memo(usize),
}

#[derive(Clone, Copy, Debug)]
struct Input {
    source: Source,
    tracked: bool,
}

impl Input {
    fn name(&self) -> String {
        let name = match self.source {
            Source::Signal(i) => format!("s{i}"),
            Source::Memo(i) => format!("m{i}"),
        };
        if self.tracked { name } else { name + "~" }
    }
}

#[derive(Clone, Debug)]
struct MemoSpec {
    inputs: Vec<Input>,
    divisor: i64,
    /// Reads `.1` instead of `inputs` while signal `.0` is odd.
    choice: Option<(usize, Vec<Input>)>,
    /// An input signal the memo writes its value to when it computes, one it never reads.
    writes: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Effect,
    Updater,
    Tracker,
    Handler,
}

#[derive(Clone, Debug)]
struct ObserverSpec {
    kind: Kind,
    inputs: Vec<Input>,
    /// Writes its output signal, `inputs + index`, which only later observers read.
    writes: bool,
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Set(usize, i64),
    Emit(i64),
}

#[derive(Clone, Debug)]
enum Step {
    Set(usize, i64),
    Batch(Vec<Op>),
    Emit(i64),
    Read(Input),
    DisposeObserver(usize),
    DisposeMemo(usize),
    Retrack(usize),
}

#[derive(Clone, Debug)]
struct Spec {
    /// Signals `0..inputs` are inputs; signal `inputs + i` is observer `i`'s output.
    inputs: usize,
    signals: usize,
    memos: Vec<MemoSpec>,
    observers: Vec<ObserverSpec>,
    steps: Vec<Step>,
}

impl Spec {
    fn output(&self, observer: usize) -> usize {
        self.inputs + observer
    }

    /// Everything memo `memo` may read, both choices included.
    fn memo_reads(&self, memo: usize) -> Vec<Input> {
        let spec = &self.memos[memo];
        let mut all = spec.inputs.clone();
        if let Some((choice, odd)) = &spec.choice {
            all.push(Input {
                source: Source::Signal(*choice),
                tracked: true,
            });
            all.extend(odd.iter().copied());
        }
        all
    }

    /// Memo `memo`'s value from the signals' values alone.
    fn pure(&self, memo: usize, signal: &dyn Fn(usize) -> i64) -> i64 {
        let spec = &self.memos[memo];
        let read = match &spec.choice {
            Some((choice, odd)) if signal(*choice) % 2 != 0 => odd,
            _ => &spec.inputs,
        };
        let sum = read.iter().fold(0i64, |sum, input| {
            let value = match input.source {
                Source::Signal(i) => signal(i),
                Source::Memo(i) => self.pure(i, signal),
            };
            sum.wrapping_add(value)
        });
        sum / spec.divisor
    }

    /// Whether memo `memo` reads a memo that writes a signal and that signal too, so its value
    /// can be behind that signal as soon as it is computed.
    fn reads_a_write_it_causes(&self, memo: usize) -> bool {
        let reads = self.memo_reads(memo);
        (0..self.memos.len()).any(|writer| {
            self.memos[writer].writes.is_some_and(|signal| {
                reads
                    .iter()
                    .any(|input| reads_signal(self, input.source, signal))
                    && reads
                        .iter()
                        .any(|input| reads_memo(self, input.source, writer))
            })
        })
    }

    /// Whether `memo` feeds `target`, directly or through other memos.
    fn feeds(&self, memo: usize, target: Source) -> bool {
        match target {
            Source::Signal(_) => false,
            Source::Memo(j) => {
                j == memo
                    || self
                        .memo_reads(j)
                        .iter()
                        .any(|input| input.tracked && self.feeds(memo, input.source))
            }
        }
    }
}

fn pick_inputs(
    rng: &mut Rng,
    live_memos: &[usize],
    signals: usize,
    untracked_percent: u64,
) -> Vec<Input> {
    (0..rng.range(1, 3))
        .map(|_| {
            let source = if !live_memos.is_empty() && rng.chance(60) {
                Source::Memo(live_memos[rng.below(live_memos.len())])
            } else {
                Source::Signal(rng.below(signals))
            };
            Input {
                source,
                tracked: !rng.chance(untracked_percent),
            }
        })
        .collect()
}

/// Whether reading `source` may read signal `target`.
fn reads_signal(spec: &Spec, source: Source, target: usize) -> bool {
    match source {
        Source::Signal(i) => i == target,
        Source::Memo(i) => spec
            .memo_reads(i)
            .iter()
            .any(|input| reads_signal(spec, input.source, target)),
    }
}

/// What a program's memos may do beyond reading.
#[derive(Clone, Copy, Debug)]
enum Programs {
    Fixed,
    /// About half the memos choose what they read by a signal.
    Choosing,
    /// As `Choosing`, and some memos write an input signal they never read.
    Writing,
}

/// Whether reading `source` may read memo `target`.
fn reads_memo(spec: &Spec, source: Source, target: usize) -> bool {
    match source {
        Source::Signal(_) => false,
        Source::Memo(i) => {
            i == target
                || spec
                    .memo_reads(i)
                    .iter()
                    .any(|input| reads_memo(spec, input.source, target))
        }
    }
}

/// Program `seed`.
fn generate(seed: u64, programs: Programs) -> Spec {
    let dynamic = !matches!(programs, Programs::Fixed);
    let mut rng = Rng(seed);
    let inputs = rng.range(2, 4);
    let observers = rng.range(2, 6);
    let mut spec = Spec {
        inputs,
        signals: inputs + observers,
        memos: Vec::new(),
        observers: Vec::new(),
        steps: Vec::new(),
    };
    for i in 0..rng.range(2, 7) {
        let earlier: Vec<usize> = (0..i).collect();
        let mut memo_inputs = pick_inputs(&mut rng, &earlier, inputs, 0);
        if rng.chance(30) && observers > 1 {
            // An observer's output, so writes made by observers reach memos.
            memo_inputs.push(Input {
                source: Source::Signal(inputs + rng.below(observers - 1)),
                tracked: true,
            });
        }
        let divisor = rng.range(1, 3) as i64;
        let choice = (dynamic && rng.chance(50)).then(|| {
            let odd = pick_inputs(&mut rng, &earlier, inputs, 0);
            (rng.below(inputs), odd)
        });
        let writes = if matches!(programs, Programs::Writing) && rng.chance(40) {
            let mut reads = memo_inputs.clone();
            if let Some((choice, odd)) = &choice {
                reads.push(Input {
                    source: Source::Signal(*choice),
                    tracked: true,
                });
                reads.extend(odd.iter().copied());
            }
            let reads_any = |signal: usize| {
                reads
                    .iter()
                    .any(|input| reads_signal(&spec, input.source, signal))
            };
            // No memo that writes reads an observer's output or what a memo writes, so no write
            // comes back to the memo that made it.
            let written: Vec<usize> = spec.memos.iter().filter_map(|memo| memo.writes).collect();
            let feeds_back = (inputs..inputs + observers).any(reads_any)
                || written.iter().any(|&signal| reads_any(signal));
            let unread: Vec<usize> = (0..inputs)
                .filter(|&signal| {
                    !reads_any(signal)
                        && !(0..spec.memos.len()).any(|j| {
                            spec.memos[j].writes.is_some()
                                && spec
                                    .memo_reads(j)
                                    .iter()
                                    .any(|input| reads_signal(&spec, input.source, signal))
                        })
                })
                .collect();
            (!feeds_back && !unread.is_empty()).then(|| unread[rng.below(unread.len())])
        } else {
            None
        };
        spec.memos.push(MemoSpec {
            inputs: memo_inputs,
            divisor,
            choice,
            writes,
        });
    }
    let all_memos: Vec<usize> = (0..spec.memos.len()).collect();
    for index in 0..observers {
        let mut observer_inputs = pick_inputs(&mut rng, &all_memos, inputs, 15);
        if index > 0 && rng.chance(50) {
            observer_inputs.push(Input {
                source: Source::Signal(inputs + rng.below(index)),
                tracked: true,
            });
        }
        // An observer writes only if it reads no output of its own or a later observer's, so no
        // write comes back to the observer that made it.
        let reads_later_output = observer_inputs.iter().any(|input| {
            (inputs + index..inputs + observers)
                .any(|target| reads_signal(&spec, input.source, target))
        });
        let kind = [Kind::Effect, Kind::Updater, Kind::Tracker, Kind::Handler][rng.below(4)];
        let writes = !reads_later_output && rng.chance(50);
        spec.observers.push(ObserverSpec {
            kind,
            inputs: observer_inputs,
            writes,
        });
    }

    let mut memo_alive = vec![true; spec.memos.len()];
    let mut observer_alive = vec![true; observers];
    let memo_is_read = |spec: &Spec, memo_alive: &[bool], observer_alive: &[bool], memo: usize| {
        let reads = |inputs: &[Input]| {
            inputs
                .iter()
                .any(|input| input.source == Source::Memo(memo))
        };
        (0..spec.memos.len()).any(|j| memo_alive[j] && reads(&spec.memo_reads(j)))
            || (0..spec.observers.len())
                .any(|o| observer_alive[o] && reads(&spec.observers[o].inputs))
    };
    for _ in 0..rng.range(15, 40) {
        let step = match rng.below(100) {
            0..=34 => Step::Set(rng.below(inputs), rng.below(9) as i64),
            35..=49 => Step::Batch(
                (0..rng.range(2, 4))
                    .map(|_| {
                        if rng.chance(25) {
                            Op::Emit(rng.below(9) as i64)
                        } else {
                            Op::Set(rng.below(inputs), rng.below(9) as i64)
                        }
                    })
                    .collect(),
            ),
            50..=59 => Step::Emit(rng.below(9) as i64),
            60..=74 => {
                let live: Vec<usize> = (0..spec.memos.len()).filter(|&i| memo_alive[i]).collect();
                if live.is_empty() {
                    continue;
                }
                Step::Read(Input {
                    source: Source::Memo(live[rng.below(live.len())]),
                    tracked: rng.chance(50),
                })
            }
            75..=82 => {
                let live: Vec<usize> = (0..observers).filter(|&i| observer_alive[i]).collect();
                if live.is_empty() {
                    continue;
                }
                let index = live[rng.below(live.len())];
                observer_alive[index] = false;
                Step::DisposeObserver(index)
            }
            83..=88 => {
                let unread: Vec<usize> = (0..spec.memos.len())
                    .filter(|&i| {
                        memo_alive[i] && !memo_is_read(&spec, &memo_alive, &observer_alive, i)
                    })
                    .collect();
                if unread.is_empty() {
                    continue;
                }
                let index = unread[rng.below(unread.len())];
                memo_alive[index] = false;
                Step::DisposeMemo(index)
            }
            89..=94 => {
                let trackers: Vec<usize> = (0..observers)
                    .filter(|&i| observer_alive[i] && spec.observers[i].kind == Kind::Tracker)
                    .collect();
                if trackers.is_empty() {
                    continue;
                }
                Step::Retrack(trackers[rng.below(trackers.len())])
            }
            _ => continue,
        };
        spec.steps.push(step);
    }
    spec
}

fn step_line(index: usize, step: &Step) -> String {
    match step {
        Step::Set(signal, value) => format!("step {index}: set s{signal} {value}"),
        Step::Batch(ops) => {
            let ops: Vec<String> = ops
                .iter()
                .map(|op| match op {
                    Op::Set(signal, value) => format!("s{signal}={value}"),
                    Op::Emit(value) => format!("emit {value}"),
                })
                .collect();
            format!("step {index}: batch {}", ops.join(", "))
        }
        Step::Emit(value) => format!("step {index}: emit {value}"),
        Step::Read(input) => format!("step {index}: read {}", input.name()),
        Step::DisposeObserver(o) => format!("step {index}: dispose observer {o}"),
        Step::DisposeMemo(m) => format!("step {index}: dispose memo {m}"),
        Step::Retrack(o) => format!("step {index}: retrack {o}"),
    }
}

// ---------------------------------------------------------------------------------------------
// The runtime.

/// What a runtime run of a program records: its trace, and each property it broke.
#[derive(Default)]
struct Record {
    trace: Vec<String>,
    broken: Vec<String>,
    /// Writes of each signal so far.
    writes: Vec<u64>,
    /// Computes of each memo so far that gave a value other than the one before.
    changes: Vec<u64>,
    /// The tracked sources each observer read on its last run, with the write or change count
    /// each had then.
    last_read: Vec<Vec<(Source, u64)>>,
    /// Observer runs and memo computes in progress, and top-level reads.
    reading: u32,
}

struct Driver {
    spec: Rc<Spec>,
    record: Rc<RefCell<Record>>,
    signals: Rc<Vec<RwSignal<i64>>>,
    memos: Rc<RefCell<Vec<Option<Memo<i64>>>>>,
    live_observers: Rc<RefCell<Vec<bool>>>,
}

impl Clone for Driver {
    fn clone(&self) -> Self {
        Driver {
            spec: self.spec.clone(),
            record: self.record.clone(),
            signals: self.signals.clone(),
            memos: self.memos.clone(),
            live_observers: self.live_observers.clone(),
        }
    }
}

impl Driver {
    fn set(&self, signal: usize, value: i64) {
        self.record.borrow_mut().writes[signal] += 1;
        self.signals[signal].set(value);
    }

    fn signal_now(&self, signal: usize) -> i64 {
        self.signals[signal].get_untracked()
    }

    fn pure(&self, memo: usize) -> i64 {
        self.spec.pure(memo, &|i| self.signal_now(i))
    }

    fn read(&self, input: Input) -> i64 {
        match input.source {
            Source::Signal(i) => {
                let signal = self.signals[i];
                if input.tracked {
                    signal.get()
                } else {
                    signal.get_untracked()
                }
            }
            Source::Memo(i) => {
                let memo = self.memos.borrow()[i].expect("a live memo");
                if input.tracked {
                    memo.get()
                } else {
                    memo.get_untracked()
                }
            }
        }
    }

    /// Reads `inputs` for observer `observer`'s run (or a handler's, or a top-level read) and
    /// records them under `label`, returning their sum.
    fn read_all(&self, label: &str, inputs: &[Input], observer: Option<usize>) -> i64 {
        self.record.borrow_mut().reading += 1;
        let mut line = format!("{label}:");
        let mut sum = 0i64;
        let mut read = Vec::new();
        for input in inputs {
            let value = self.read(*input);
            if let Source::Memo(i) = input.source
                && !self.spec.reads_a_write_it_causes(i)
            {
                let pure = self.pure(i);
                if pure != value {
                    self.record.borrow_mut().broken.push(format!(
                        "{label} read m{i} = {value}, a fresh compute gives {pure}"
                    ));
                }
            }
            if input.tracked {
                let record = self.record.borrow();
                let count = match input.source {
                    Source::Signal(i) => record.writes[i],
                    Source::Memo(i) => record.changes[i],
                };
                read.push((input.source, count));
            }
            let _ = write!(line, " {}={value}", input.name());
            sum = sum.wrapping_add(value);
        }
        let mut record = self.record.borrow_mut();
        record.trace.push(line);
        if let Some(observer) = observer {
            record.last_read[observer] = read;
        }
        record.reading -= 1;
        sum
    }

    /// Records that observer `observer` reruns, and whether a source it read changed.
    fn rerun(&self, observer: usize, label: &str) {
        let mut record = self.record.borrow_mut();
        let changed = record.last_read[observer]
            .iter()
            .any(|&(source, count)| match source {
                Source::Signal(i) => record.writes[i] > count,
                Source::Memo(i) => record.changes[i] > count,
            });
        if !changed {
            record
                .broken
                .push(format!("{label} reran with no source it read changed"));
        }
    }

    fn memo_compute(&self, memo: usize, previous: Option<&i64>) -> i64 {
        {
            let mut record = self.record.borrow_mut();
            record.trace.push(format!("m{memo} compute"));
            if previous.is_some() && record.reading == 0 && !self.observed(memo) {
                record.broken.push(format!(
                    "m{memo} computed with no read in progress and no observer downstream"
                ));
            }
            record.reading += 1;
        }
        let spec = &self.spec.memos[memo];
        let read = match &spec.choice {
            Some((choice, odd)) if self.signals[*choice].get() % 2 != 0 => odd,
            _ => &spec.inputs,
        };
        let sum = read
            .iter()
            .fold(0i64, |sum, input| sum.wrapping_add(self.read(*input)));
        let value = sum / spec.divisor;
        if let Some(signal) = spec.writes {
            self.set(signal, value.rem_euclid(5));
        }
        let mut record = self.record.borrow_mut();
        if previous.is_some_and(|previous| *previous != value) {
            record.changes[memo] += 1;
        }
        record.reading -= 1;
        value
    }

    /// Whether a live effect, updater or tracker may read `memo`, directly or through memos.
    fn observed(&self, memo: usize) -> bool {
        let live = self.live_observers.borrow();
        self.spec.observers.iter().enumerate().any(|(o, observer)| {
            live[o]
                && observer.kind != Kind::Handler
                && observer
                    .inputs
                    .iter()
                    .any(|input| input.tracked && self.spec.feeds(memo, input.source))
        })
    }
}

/// Runs `spec` on the runtime, on a thread of its own so it has a fresh runtime.
fn run_runtime(spec: &Spec) -> Record {
    let spec = Rc::new(spec.clone());
    let record = Rc::new(RefCell::new(Record {
        writes: vec![0; spec.signals],
        changes: vec![0; spec.memos.len()],
        last_read: vec![Vec::new(); spec.observers.len()],
        ..Record::default()
    }));
    let driver = Driver {
        spec: spec.clone(),
        record: record.clone(),
        signals: Rc::new((0..spec.signals).map(|_| RwSignal::new(0)).collect()),
        memos: Rc::default(),
        live_observers: Rc::new(RefCell::new(vec![true; spec.observers.len()])),
    };
    let mut memo_scopes = Vec::new();
    for m in 0..spec.memos.len() {
        let scope = Scope::new();
        let memo = scope.enter(|| {
            let driver = driver.clone();
            Memo::new(move |previous| driver.memo_compute(m, previous))
        });
        driver.memos.borrow_mut().push(Some(memo));
        memo_scopes.push(scope);
    }
    let emitter = Emitter::<i64>::new();
    let mut observer_scopes = Vec::new();
    let trackers: RefCell<HashMap<usize, Rc<SignalTracker>>> = RefCell::default();
    let track = |o: usize, tracker: &SignalTracker| {
        let driver = driver.clone();
        let inputs = spec.observers[o].inputs.clone();
        tracker.track(move || driver.read_all(&format!("t{o} track"), &inputs, Some(o)));
    };
    for (o, observer) in spec.observers.iter().enumerate() {
        let scope = Scope::new();
        let output = observer.writes.then(|| spec.output(o));
        let inputs = observer.inputs.clone();
        scope.enter(|| match observer.kind {
            Kind::Effect => {
                let driver = driver.clone();
                Effect::new(move |previous: Option<()>| {
                    let label = format!("e{o}");
                    if previous.is_some() {
                        driver.rerun(o, &label);
                    }
                    let sum = driver.read_all(&label, &inputs, Some(o));
                    if let Some(output) = output {
                        driver.set(output, sum % 7);
                    }
                });
            }
            Kind::Updater => {
                let first = Rc::new(Cell::new(true));
                let compute = {
                    let driver = driver.clone();
                    move || {
                        let label = format!("u{o} compute");
                        if !first.replace(false) {
                            driver.rerun(o, &label);
                        }
                        driver.read_all(&label, &inputs, Some(o))
                    }
                };
                let on_change = {
                    let driver = driver.clone();
                    move |value: i64| {
                        driver
                            .record
                            .borrow_mut()
                            .trace
                            .push(format!("u{o} change {value}"));
                        if let Some(output) = output {
                            driver.set(output, value % 5);
                        }
                    }
                };
                UpdaterEffect::new(compute, on_change);
            }
            Kind::Tracker => {
                let fired = {
                    let driver = driver.clone();
                    move || {
                        let label = format!("t{o} fired");
                        driver.rerun(o, &label);
                        driver.record.borrow_mut().trace.push(label);
                    }
                };
                let tracker = Rc::new(SignalTracker::new(fired));
                track(o, &tracker);
                trackers.borrow_mut().insert(o, tracker);
            }
            Kind::Handler => {
                let driver = driver.clone();
                emitter.on(move |value| {
                    let sum = driver.read_all(&format!("h{o} got {value}"), &inputs, None);
                    if let Some(output) = output {
                        driver.set(output, (sum + value) % 3);
                    }
                });
            }
        });
        observer_scopes.push(scope);
    }

    for (index, step) in spec.steps.iter().enumerate() {
        record.borrow_mut().trace.push(step_line(index, step));
        match step {
            Step::Set(signal, value) => driver.set(*signal, *value),
            Step::Batch(ops) => Effect::batch(|| {
                for op in ops {
                    match *op {
                        Op::Set(signal, value) => driver.set(signal, value),
                        Op::Emit(value) => emitter.emit(value),
                    }
                }
            }),
            Step::Emit(value) => emitter.emit(*value),
            Step::Read(input) => {
                driver.read_all(&format!("step {index}: read"), &[*input], None);
            }
            Step::DisposeObserver(o) => {
                driver.live_observers.borrow_mut()[*o] = false;
                trackers.borrow_mut().remove(o);
                observer_scopes[*o].dispose();
            }
            Step::DisposeMemo(m) => {
                driver.memos.borrow_mut()[*m] = None;
                memo_scopes[*m].dispose();
            }
            Step::Retrack(o) => {
                let tracker = trackers.borrow()[o].clone();
                track(*o, &tracker);
            }
        }
    }
    drop(trackers);
    std::mem::take(&mut *record.borrow_mut())
}

// ---------------------------------------------------------------------------------------------
// The model: an interpreter of the scheduling rule over the same programs, sharing no code
// with the runtime.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Stale {
    Clean,
    Check,
    Dirty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Reader {
    Memo(usize),
    Observer(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Entry {
    Observer(usize),
    Delivery(usize),
}

struct Model<'a> {
    spec: &'a Spec,
    trace: Vec<String>,
    signals: Vec<i64>,
    signal_readers: Vec<BTreeSet<Reader>>,
    memo_value: Vec<i64>,
    memo_stale: Vec<Stale>,
    memo_sources: Vec<BTreeSet<Source>>,
    memo_readers: Vec<BTreeSet<Reader>>,
    memo_alive: Vec<bool>,
    observer_stale: Vec<Stale>,
    observer_sources: Vec<BTreeSet<Source>>,
    observer_alive: Vec<bool>,
    /// Creation order of observers and deliveries, which breaks ties in the queue.
    observer_stamp: Vec<u64>,
    delivery_stamp: Vec<u64>,
    stamps: u64,
    first_run_done: Vec<bool>,
    handlers: Vec<usize>,
    deliveries: Vec<Option<(Vec<usize>, i64)>>,
    pending: Vec<Entry>,
    pending_set: HashSet<Entry>,
    queued_by: HashMap<Entry, u64>,
    last_write: u64,
    batch_write: Option<u64>,
    busy: u32,
    current: Vec<Option<Reader>>,
    /// The observer whose memo sources are being brought up to date, and whether a check
    /// reached it meanwhile.
    walking: Option<(usize, bool)>,
}

impl<'a> Model<'a> {
    fn new(spec: &'a Spec) -> Self {
        Model {
            spec,
            trace: Vec::new(),
            signals: vec![0; spec.signals],
            signal_readers: vec![BTreeSet::new(); spec.signals],
            memo_value: vec![0; spec.memos.len()],
            memo_stale: vec![Stale::Clean; spec.memos.len()],
            memo_sources: vec![BTreeSet::new(); spec.memos.len()],
            memo_readers: vec![BTreeSet::new(); spec.memos.len()],
            memo_alive: vec![true; spec.memos.len()],
            observer_stale: vec![Stale::Clean; spec.observers.len()],
            observer_sources: vec![BTreeSet::new(); spec.observers.len()],
            observer_alive: vec![true; spec.observers.len()],
            observer_stamp: vec![0; spec.observers.len()],
            delivery_stamp: Vec::new(),
            stamps: 0,
            first_run_done: vec![false; spec.observers.len()],
            handlers: Vec::new(),
            deliveries: Vec::new(),
            pending: Vec::new(),
            pending_set: HashSet::new(),
            queued_by: HashMap::new(),
            last_write: 0,
            batch_write: None,
            busy: 0,
            current: Vec::new(),
            walking: None,
        }
    }

    fn stamp(&mut self) -> u64 {
        self.stamps += 1;
        self.stamps
    }

    fn write_number(&mut self) -> u64 {
        match self.batch_write {
            Some(write) => write,
            None => {
                self.last_write += 1;
                self.last_write
            }
        }
    }

    fn hold(&mut self, f: impl FnOnce(&mut Self)) {
        self.busy += 1;
        f(self);
        self.busy -= 1;
        if self.busy == 0 {
            self.flush();
        }
    }

    fn queue(&mut self, entry: Entry, write: u64) {
        if self.pending_set.insert(entry) {
            self.pending.push(entry);
            self.queued_by.insert(entry, write);
        } else if let Some(queued) = self.queued_by.get_mut(&entry) {
            *queued = write;
        }
    }

    /// Raises `reader` to `stale` and everything downstream of it to check, queueing every
    /// observer reached at `write`, or, with none, an observer not yet queued at a number taken
    /// once, when first needed.
    fn mark(
        &mut self,
        reader: Reader,
        stale: Stale,
        write: Option<u64>,
        lazy: &mut Option<u64>,
        seen: &mut HashSet<usize>,
    ) {
        match reader {
            Reader::Memo(m) => {
                if !self.memo_alive[m] {
                    return;
                }
                self.memo_stale[m] = self.memo_stale[m].max(stale);
                if seen.insert(m) {
                    for reader in self.memo_readers[m].clone() {
                        self.mark(reader, Stale::Check, write, lazy, seen);
                    }
                }
            }
            Reader::Observer(o) => {
                if !self.observer_alive[o] {
                    return;
                }
                if self.walking == Some((o, false)) && stale == Stale::Check {
                    self.walking = Some((o, true));
                }
                self.observer_stale[o] = self.observer_stale[o].max(stale);
                let entry = Entry::Observer(o);
                match write {
                    Some(write) => self.queue(entry, write),
                    None if !self.pending_set.contains(&entry) => {
                        let write = match *lazy {
                            Some(write) => write,
                            None => {
                                let write = self.write_number();
                                *lazy = Some(write);
                                write
                            }
                        };
                        self.queue(entry, write);
                    }
                    None => {}
                }
            }
        }
    }

    fn set(&mut self, signal: usize, value: i64) {
        self.signals[signal] = value;
        let write = self.write_number();
        let mut seen = HashSet::new();
        for reader in self.signal_readers[signal].clone() {
            self.mark(reader, Stale::Dirty, Some(write), &mut None, &mut seen);
        }
        if self.busy == 0 {
            self.flush();
        }
    }

    fn emit(&mut self, value: i64) {
        let handlers: Vec<usize> = self
            .handlers
            .iter()
            .copied()
            .filter(|&h| self.observer_alive[h])
            .collect();
        self.hold(|model| {
            let delivery = model.deliveries.len();
            model.deliveries.push(Some((handlers, value)));
            let stamp = model.stamp();
            model.delivery_stamp.push(stamp);
            let write = model.last_write + 1;
            model.last_write = write + 1;
            if model.batch_write.is_some() {
                model.batch_write = Some(write + 1);
            }
            model.queue(Entry::Delivery(delivery), write);
        });
    }

    fn batch(&mut self, ops: &[Op]) {
        let outer = self.batch_write;
        if outer.is_none() {
            let write = self.write_number();
            self.batch_write = Some(write);
        }
        self.hold(|model| {
            for op in ops {
                match *op {
                    Op::Set(signal, value) => model.set(signal, value),
                    Op::Emit(value) => model.emit(value),
                }
            }
            if outer.is_none() {
                model.batch_write = None;
            }
        });
    }

    fn subscribe(&mut self, source: Source) {
        let Some(Some(reader)) = self.current.last().copied() else {
            return;
        };
        match source {
            Source::Signal(i) => self.signal_readers[i].insert(reader),
            Source::Memo(i) => self.memo_readers[i].insert(reader),
        };
        match reader {
            Reader::Memo(m) => self.memo_sources[m].insert(source),
            Reader::Observer(o) => self.observer_sources[o].insert(source),
        };
    }

    fn unsubscribe(&mut self, reader: Reader) {
        let sources = match reader {
            Reader::Memo(m) => std::mem::take(&mut self.memo_sources[m]),
            Reader::Observer(o) => std::mem::take(&mut self.observer_sources[o]),
        };
        for source in sources {
            match source {
                Source::Signal(i) => self.signal_readers[i].remove(&reader),
                Source::Memo(i) => self.memo_readers[i].remove(&reader),
            };
        }
    }

    fn read(&mut self, input: Input) -> i64 {
        match input.source {
            Source::Signal(i) => {
                if input.tracked {
                    self.subscribe(input.source);
                }
                self.signals[i]
            }
            Source::Memo(i) => {
                self.update(i);
                if input.tracked {
                    self.subscribe(input.source);
                }
                self.memo_value[i]
            }
        }
    }

    fn read_all(&mut self, label: &str, inputs: &[Input]) -> i64 {
        let mut line = format!("{label}:");
        let mut sum = 0i64;
        for input in inputs {
            let value = self.read(*input);
            let _ = write!(line, " {}={value}", input.name());
            sum = sum.wrapping_add(value);
        }
        self.trace.push(line);
        sum
    }

    fn compute(&mut self, m: usize) -> i64 {
        self.trace.push(format!("m{m} compute"));
        let spec = &self.spec.memos[m];
        let read = match &spec.choice {
            Some((choice, odd)) => {
                let value = self.read(Input {
                    source: Source::Signal(*choice),
                    tracked: true,
                });
                if value % 2 != 0 { odd } else { &spec.inputs }
            }
            None => &spec.inputs,
        };
        let sum = read
            .iter()
            .fold(0i64, |sum, input| sum.wrapping_add(self.read(*input)));
        let value = sum / spec.divisor;
        if let Some(signal) = spec.writes {
            self.set(signal, value.rem_euclid(5));
        }
        value
    }

    /// Brings memo `m` up to date.
    fn update(&mut self, m: usize) {
        if self.memo_stale[m] == Stale::Check {
            for source in self.memo_sources[m].clone() {
                if let Source::Memo(j) = source {
                    self.update(j);
                }
                if self.memo_stale[m] == Stale::Dirty {
                    break;
                }
            }
            if self.memo_stale[m] == Stale::Check {
                self.memo_stale[m] = Stale::Clean;
            }
        }
        if self.memo_stale[m] == Stale::Dirty {
            self.memo_stale[m] = Stale::Clean;
            self.unsubscribe(Reader::Memo(m));
            self.hold(|model| {
                model.current.push(Some(Reader::Memo(m)));
                let value = model.compute(m);
                model.current.pop();
                if value != model.memo_value[m] {
                    model.memo_value[m] = value;
                    let mut lazy = None;
                    let mut seen = HashSet::new();
                    for reader in model.memo_readers[m].clone() {
                        model.mark(reader, Stale::Dirty, None, &mut lazy, &mut seen);
                    }
                }
            });
        }
    }

    fn run_observer(&mut self, o: usize) {
        self.unsubscribe(Reader::Observer(o));
        self.observer_stale[o] = Stale::Clean;
        self.hold(|model| {
            model.current.push(Some(Reader::Observer(o)));
            model.body(o);
            model.current.pop();
        });
    }

    fn body(&mut self, o: usize) {
        let observer = &self.spec.observers[o];
        let first = !std::mem::replace(&mut self.first_run_done[o], true);
        let output = observer.writes.then(|| self.spec.output(o));
        match observer.kind {
            Kind::Effect => {
                let sum = self.read_all(&format!("e{o}"), &observer.inputs);
                if let Some(output) = output {
                    self.set(output, sum % 7);
                }
            }
            Kind::Updater => {
                let value = self.read_all(&format!("u{o} compute"), &observer.inputs);
                if !first {
                    self.trace.push(format!("u{o} change {value}"));
                    if let Some(output) = output {
                        self.set(output, value % 5);
                    }
                }
            }
            Kind::Tracker => {
                if first {
                    self.read_all(&format!("t{o} track"), &observer.inputs);
                } else {
                    self.trace.push(format!("t{o} fired"));
                }
            }
            Kind::Handler => unreachable!("handlers run as deliveries"),
        }
    }

    fn deliver(&mut self, delivery: usize) {
        let (handlers, value) = self.deliveries[delivery].take().expect("delivered once");
        self.current.push(None);
        for h in handlers {
            if !self.observer_alive[h] {
                continue;
            }
            let observer = &self.spec.observers[h];
            let sum = self.read_all(&format!("h{h} got {value}"), &observer.inputs);
            if observer.writes {
                self.set(self.spec.output(h), (sum + value) % 3);
            }
        }
        self.current.pop();
    }

    fn flush(&mut self) {
        self.busy += 1;
        loop {
            let taken = std::mem::take(&mut self.pending);
            if taken.is_empty() {
                break;
            }
            let mut round: Vec<(Entry, u64)> = taken
                .into_iter()
                .map(|entry| (entry, self.queued_by.remove(&entry).unwrap_or(0)))
                .collect();
            round.sort_by_key(|&(entry, write)| {
                let stamp = match entry {
                    Entry::Observer(o) => self.observer_stamp[o],
                    Entry::Delivery(d) => self.delivery_stamp[d],
                };
                (write, stamp)
            });
            for (entry, _) in round {
                self.pending_set.remove(&entry);
                match entry {
                    Entry::Delivery(d) => self.deliver(d),
                    Entry::Observer(o) if self.observer_alive[o] => self.process(o),
                    Entry::Observer(_) => {}
                }
            }
        }
        self.busy -= 1;
    }

    fn process(&mut self, o: usize) {
        if self.observer_stale[o] == Stale::Check {
            self.walking = Some((o, false));
            for source in self.observer_sources[o].clone() {
                if let Source::Memo(j) = source {
                    self.update(j);
                }
                if self.observer_stale[o] == Stale::Dirty {
                    break;
                }
            }
            let checked_again = self.walking.take() == Some((o, true));
            if self.observer_stale[o] == Stale::Check && !checked_again {
                self.observer_stale[o] = Stale::Clean;
            }
        }
        if self.observer_stale[o] == Stale::Dirty {
            self.run_observer(o);
        }
    }

    fn dispose_observer(&mut self, o: usize) {
        self.observer_alive[o] = false;
        self.unsubscribe(Reader::Observer(o));
    }

    fn run(mut self) -> Vec<String> {
        let spec = self.spec;
        for m in 0..spec.memos.len() {
            self.hold(|model| {
                model.current.push(Some(Reader::Memo(m)));
                let value = model.compute(m);
                model.current.pop();
                model.memo_value[m] = value;
            });
        }
        for (o, observer) in spec.observers.iter().enumerate() {
            let stamp = self.stamp();
            self.observer_stamp[o] = stamp;
            match observer.kind {
                Kind::Handler => self.handlers.push(o),
                _ => self.hold(|model| {
                    model.current.push(Some(Reader::Observer(o)));
                    model.body(o);
                    model.current.pop();
                }),
            }
        }
        for (index, step) in spec.steps.iter().enumerate() {
            self.trace.push(step_line(index, step));
            match step {
                Step::Set(signal, value) => self.set(*signal, *value),
                Step::Batch(ops) => self.batch(ops),
                Step::Emit(value) => self.emit(*value),
                Step::Read(input) => {
                    self.current.push(None);
                    self.read_all(&format!("step {index}: read"), &[*input]);
                    self.current.pop();
                }
                Step::DisposeObserver(o) => self.dispose_observer(*o),
                Step::DisposeMemo(m) => {
                    self.memo_alive[*m] = false;
                    self.unsubscribe(Reader::Memo(*m));
                }
                Step::Retrack(o) => {
                    self.unsubscribe(Reader::Observer(*o));
                    self.observer_stale[*o] = Stale::Clean;
                    self.first_run_done[*o] = false;
                    self.hold(|model| {
                        model.current.push(Some(Reader::Observer(*o)));
                        model.body(*o);
                        model.current.pop();
                    });
                }
            }
        }
        self.trace
    }
}

// ---------------------------------------------------------------------------------------------
// Tests.

fn describe(spec: &Spec) -> String {
    let mut out = String::new();
    for (m, memo) in spec.memos.iter().enumerate() {
        let names = |inputs: &[Input]| inputs.iter().map(Input::name).collect::<Vec<_>>().join(" ");
        if let Some(signal) = memo.writes {
            let _ = writeln!(out, "m{m} writes s{signal}");
        }
        match &memo.choice {
            Some((choice, odd)) => {
                let _ = writeln!(
                    out,
                    "m{m} = ({} if s{choice} even, else {}) / {}",
                    names(&memo.inputs),
                    names(odd),
                    memo.divisor
                );
            }
            None => {
                let _ = writeln!(out, "m{m} = ({}) / {}", names(&memo.inputs), memo.divisor);
            }
        }
    }
    for (o, observer) in spec.observers.iter().enumerate() {
        let inputs: Vec<String> = observer.inputs.iter().map(Input::name).collect();
        let _ = writeln!(
            out,
            "observer {o}: {:?} reads {}{}",
            observer.kind,
            inputs.join(" "),
            if observer.writes {
                ", writes its output"
            } else {
                ""
            }
        );
    }
    out
}

/// Runs program `seed` both ways and returns what disagrees, if anything.
fn check(seed: u64, programs: Programs) -> Option<String> {
    let spec = generate(seed, programs);
    let runtime = {
        let spec = spec.clone();
        std::thread::spawn(move || run_runtime(&spec))
            .join()
            .unwrap()
    };
    let model = Model::new(&spec).run();
    if runtime.trace == model && runtime.broken.is_empty() {
        return None;
    }
    let mut out = format!("program {seed}:\n{}", describe(&spec));
    if let Some(at) =
        (0..runtime.trace.len().max(model.len())).find(|&i| runtime.trace.get(i) != model.get(i))
    {
        let from = at.saturating_sub(6);
        let _ = writeln!(out, "first difference at line {at}:");
        for i in from..(at + 4) {
            let _ = writeln!(
                out,
                "  {i:4} runtime {:<40} model {}",
                runtime.trace.get(i).map_or("<end>", String::as_str),
                model.get(i).map_or("<end>", String::as_str),
            );
        }
    }
    for broken in &runtime.broken {
        let _ = writeln!(out, "broken: {broken}");
    }
    Some(out)
}

fn check_all(seeds: std::ops::Range<u64>, programs: Programs) {
    let failed: Vec<String> = seeds.filter_map(|seed| check(seed, programs)).collect();
    assert!(
        failed.is_empty(),
        "{} programs disagree; the first:\n{}",
        failed.len(),
        failed[0]
    );
}

#[test]
fn programs_whose_memos_read_fixed_sources_run_as_the_model_says() {
    check_all(0..PROGRAMS, Programs::Fixed);
}

#[test]
fn programs_whose_memos_choose_their_sources_run_as_the_model_says() {
    check_all(DYNAMIC_SEEDS..DYNAMIC_SEEDS + PROGRAMS, Programs::Choosing);
}

#[test]
fn programs_whose_memos_write_signals_run_as_the_model_says() {
    check_all(WRITING_SEEDS..WRITING_SEEDS + PROGRAMS, Programs::Writing);
}

type Log = Rc<RefCell<Vec<String>>>;

fn log_memo(log: &Log, name: &'static str, memo: Memo<i32>, out: Option<(RwSignal<i32>, i32)>) {
    let log = log.clone();
    Effect::new(move |_| {
        log.borrow_mut().push(format!("{name}={}", memo.get()));
        if let Some((out, value)) = out {
            out.set(value);
        }
    });
}

/// Neither memo's sources depend on values; only whether `m`'s recompute changes its value
/// differs between the two. Observers run by their write and creation alone, so both give one
/// order.
#[test]
fn which_memos_change_moves_no_observer() {
    for divisor in [1, 10] {
        let log: Log = Rc::default();
        let a = RwSignal::new(0);
        let b = RwSignal::new(0);
        let m = Memo::new(move |_| a.get() / divisor);
        let y = Memo::new(move |_| a.get());
        let q = Memo::new(move |_| b.get());
        let x = Memo::new(move |_| y.get() * 10);
        let o3 = Memo::new(move |_| q.get() * 10);
        let _v = Memo::new(move |_| m.get() + o3.get());
        log_memo(&log, "E3", o3, None);
        log_memo(&log, "EX", x, None);
        log.borrow_mut().clear();
        Effect::batch(|| {
            a.set(1);
            b.set(1);
        });
        assert_eq!(
            *log.borrow(),
            ["E3=10", "EX=10"],
            "m = a / {divisor}: one write, so creation order"
        );
    }
}

/// An unobserved memo switches from a plain signal to an observed memo in the same batch that
/// changes the memo's source; it moves neither observer.
#[test]
fn an_unobserved_memo_switching_to_an_observed_one_moves_no_observer() {
    let log: Log = Rc::default();
    let a = RwSignal::new(0);
    let s = RwSignal::new(true);
    let c = RwSignal::new(100);
    let t = RwSignal::new(0);
    let p = Memo::new(move |_| a.get());
    let o1 = Memo::new(move |_| p.get() + 1);
    let o2 = Memo::new(move |_| p.get() + 2);
    log_memo(&log, "E1", o1, Some((t, 1)));
    log_memo(&log, "E2", o2, Some((t, 2)));
    let _u = Memo::new(move |_| if s.get() { c.get() } else { o2.get() });
    log.borrow_mut().clear();
    Effect::batch(|| {
        s.set(false);
        a.set(1);
    });
    assert_eq!(*log.borrow(), ["E1=2", "E2=3"]);
    assert_eq!(t.get_untracked(), 2, "E2 wrote last");
}

/// An unobserved memo chooses between two observed memos by a flag that flips in the same batch
/// as their source.
#[test]
fn an_unobserved_memo_choosing_between_observed_ones_moves_no_observer() {
    let log: Log = Rc::default();
    let source = RwSignal::new(0);
    let use_b = RwSignal::new(false);
    let x = Memo::new(move |_| source.get());
    let a = Memo::new(move |_| x.get() + 1);
    let b = Memo::new(move |_| x.get() + 2);
    let _choice = Memo::new(move |_| if use_b.get() { b.get() } else { a.get() });
    log_memo(&log, "a", a, None);
    log_memo(&log, "b", b, None);
    log.borrow_mut().clear();
    Effect::batch(|| {
        source.set(10);
        use_b.set(true);
    });
    assert_eq!(*log.borrow(), ["a=11", "b=12"]);
}

/// In one batch, a write, an emit and a second write: the second write moves the effect behind
/// the delivery, through a memo as directly.
#[test]
fn a_later_write_in_a_batch_moves_an_effect_behind_an_earlier_emit() {
    for through_memo in [false, true] {
        let log: Log = Rc::default();
        let s = RwSignal::new(0);
        let read = Memo::new(move |_| s.get());
        let emitter = Emitter::<i32>::new();
        {
            let log = log.clone();
            Effect::new(move |_| {
                let value = if through_memo { read.get() } else { s.get() };
                log.borrow_mut().push(format!("E={value}"));
            });
        }
        {
            let log = log.clone();
            emitter.on(move |value| log.borrow_mut().push(format!("H={value}")));
        }
        log.borrow_mut().clear();
        Effect::batch(|| {
            s.set(1);
            emitter.emit(7);
            s.set(2);
        });
        assert_eq!(
            *log.borrow(),
            ["H=7", "E=2"],
            "through a memo: {through_memo}"
        );
    }
}

/// While an effect brings its memo sources up to date, a memo it pulls writes the signal of a
/// memo source already brought up to date. The write reaches the effect, so it runs with that
/// memo's new value.
#[test]
fn a_write_by_a_pulled_memo_reaches_a_source_already_brought_up_to_date() {
    let log: Log = Rc::default();
    let s1 = RwSignal::new(0);
    let s2 = RwSignal::new(0);
    let m1 = Memo::new(move |_| s1.get());
    let m2 = Memo::new(move |_| {
        s1.set(s2.get());
        0
    });
    {
        let log = log.clone();
        Effect::new(move |_| {
            log.borrow_mut()
                .push(format!("E m1={} m2={}", m1.get(), m2.get()));
        });
    }
    log.borrow_mut().clear();
    s2.set(5);
    assert_eq!(*log.borrow(), ["E m1=5 m2=0"]);
}

/// A memo change found while an effect runs leaves an observer the effect's writes queued in
/// that write's place: Y, queued by the write to `sa`, runs before Z, queued by the later write
/// to `sz`.
#[test]
fn a_memo_change_found_by_a_pull_leaves_a_queued_observer_in_its_writes_place() {
    let log: Log = Rc::default();
    let sa = RwSignal::new(0);
    let sz = RwSignal::new(0);
    let trigger = RwSignal::new(0);
    let m = Memo::new(move |_| sa.get());
    {
        let log = log.clone();
        Effect::new(move |_| log.borrow_mut().push(format!("Z sz={}", sz.get())));
    }
    {
        let log = log.clone();
        Effect::new(move |_| log.borrow_mut().push(format!("Y m={}", m.get())));
    }
    Effect::new(move |previous: Option<()>| {
        let value = trigger.get();
        if previous.is_some() {
            sa.set(value);
            sz.set(value);
            m.get_untracked();
        }
    });
    log.borrow_mut().clear();
    trigger.set(1);
    assert_eq!(*log.borrow(), ["Y m=1", "Z sz=1"]);
}

/// An effect made inside a memo's compute reads a memo downstream of that memo, so no write
/// marks it: only that memo's change queues it, at a number taken then. It runs after V, which a
/// write earlier in the same round queued, and before Z, which a later write queued.
#[test]
fn an_observer_only_a_memo_change_reaches_is_queued_at_that_change() {
    let log: Log = Rc::default();
    let s = RwSignal::new(0);
    let sv = RwSignal::new(0);
    let sz = RwSignal::new(0);
    let downstream: Rc<Cell<Option<Memo<i32>>>> = Rc::default();
    {
        let log = log.clone();
        Effect::new(move |_| {
            let value = s.get();
            log.borrow_mut().push(format!("W s={value}"));
            sv.set(value);
        });
    }
    {
        let log = log.clone();
        Effect::new(move |_| log.borrow_mut().push(format!("V sv={}", sv.get())));
    }
    {
        let log = log.clone();
        Effect::new(move |_| log.borrow_mut().push(format!("Z sz={}", sz.get())));
    }
    let parent = {
        let log = log.clone();
        let downstream = downstream.clone();
        Memo::new(move |_| {
            let value = s.get();
            let log = log.clone();
            let downstream = downstream.clone();
            Effect::new(move |_| {
                let read = downstream.get().map(|q| q.get());
                log.borrow_mut().push(format!("X{value} q={read:?}"));
            });
            value
        })
    };
    let q = Memo::new(move |_| parent.get() * 10);
    downstream.set(Some(q));
    {
        let log = log.clone();
        Effect::new(move |_| {
            let value = q.get();
            log.borrow_mut().push(format!("Y q={value}"));
            sz.set(value);
        });
    }
    s.set(1);
    log.borrow_mut().clear();
    s.set(2);
    assert_eq!(
        *log.borrow(),
        [
            "W s=2",
            "X2 q=Some(10)",
            "Y q=20",
            "V sv=2",
            "X2 q=Some(20)",
            "Z sz=20"
        ]
    );
}
