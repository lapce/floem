//! Lists and runs the tests as libtest does, so `cargo test` and `cargo nextest` both take them.

use std::fs::{File, TryLockError};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::driver::{self, BACKEND_VAR, Backend};
use crate::{BOUND, Run, Test, tests};

/// Set in a test's own process to the name of the test it runs.
const RUN_ONE: &str = "FLOEM_TEST_RUN";

/// Names the file of the [`Lock`], for a test of the lock.
const LOCK_VAR: &str = "FLOEM_TEST_LOCK";

/// libtest's options that take a value as their next argument.
const WITH_VALUE: [&str; 7] = [
    "--color",
    "--format",
    "--logfile",
    "--shuffle-seed",
    "--skip",
    "--test-threads",
    "-Z",
];

#[derive(Default)]
struct Args {
    list: bool,
    ignored: bool,
    exact: bool,
    nocapture: bool,
    threads: Option<usize>,
    filters: Vec<String>,
    skips: Vec<String>,
}

impl Args {
    fn parse(args: impl Iterator<Item = String>) -> Args {
        let mut parsed = Args::default();
        let mut args = args;
        while let Some(arg) = args.next() {
            let (option, value) = match arg.split_once('=') {
                Some((option, value)) if arg.starts_with('-') => {
                    (option.to_string(), Some(value.to_string()))
                }
                _ if WITH_VALUE.contains(&arg.as_str()) => {
                    let value = args.next();
                    (arg, value)
                }
                _ => (arg, None),
            };
            match option.as_str() {
                "--list" => parsed.list = true,
                "--ignored" => parsed.ignored = true,
                "--exact" => parsed.exact = true,
                "--nocapture" | "--no-capture" => parsed.nocapture = true,
                "--test-threads" => parsed.threads = value.and_then(|n| n.parse().ok()),
                "--skip" => parsed.skips.extend(value),
                other if other.starts_with('-') => {}
                _ => parsed.filters.push(option),
            }
        }
        parsed
    }

    fn selects(&self, test: &Test) -> bool {
        let name = test.name;
        if test.inner && !(self.exact && self.filters.iter().any(|filter| filter == name)) {
            return false;
        }
        let matches = |pattern: &String| {
            if self.exact {
                name == pattern
            } else {
                name.contains(pattern.as_str())
            }
        };
        (self.filters.is_empty() || self.filters.iter().any(matches))
            && !self.skips.iter().any(matches)
    }
}

pub fn main() {
    let backend = Backend::from_env().unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(101);
    });
    if let Ok(name) = std::env::var(RUN_ONE) {
        end_with_the_runner();
        let test = named(&name);
        match test.run {
            Run::App { app, body } => driver::run(test.backend(backend), test, app, body),
            Run::Runner(run) | Run::RunnerAlone(run) => return run(),
        }
    }

    let args = Args::parse(std::env::args().skip(1));
    let selected = || tests::ALL.iter().filter(|test| args.selects(test));
    if args.list {
        for test in selected().filter(|test| !args.ignored || test.ignored_in(backend).is_some()) {
            println!("{}: test", test.name);
        }
        return;
    }

    let selected: Vec<&Test> = selected()
        .filter(|test| !args.ignored || test.ignored_in(backend).is_some())
        .collect();
    println!("\nrunning {} tests", selected.len());
    let threads = args
        .threads
        .unwrap_or_else(|| thread::available_parallelism().map_or(1, |n| n.get()));
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(Vec::new());
    let (passed, ignored) = (AtomicUsize::new(0), AtomicUsize::new(0));
    thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                while let Some(test) = selected.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let name = test.name;
                    if let Some(why) = test.ignored_in(backend) {
                        println!("test {name} ... ignored, {why}");
                        ignored.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    let outcome = run_alone(name, BOUND);
                    if outcome.passed() {
                        let output = if args.nocapture { &outcome.output } else { "" };
                        println!("{output}test {name} ... ok");
                        passed.fetch_add(1, Ordering::Relaxed);
                    } else {
                        println!("test {name} ... FAILED\n{}", outcome.report());
                        failed.lock().unwrap().push(name);
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    println!(
        "\ntest result: {}. {} passed; {} failed; {} ignored",
        if failed.is_empty() { "ok" } else { "FAILED" },
        passed.into_inner(),
        failed.len(),
        ignored.into_inner()
    );
    if !failed.is_empty() {
        println!("failures: {}", failed.join(", "));
        std::process::exit(101);
    }
}

fn named(name: &str) -> &'static Test {
    tests::ALL
        .iter()
        .find(|test| test.name == name)
        .unwrap_or_else(|| panic!("no test named {name}"))
}

/// Ends this process, a test's own, when the runner that started it ends: the runner holds the
/// other end of its standard input.
fn end_with_the_runner() {
    thread::spawn(|| {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        std::process::exit(101);
    });
}

/// Held while a test has a real window open, so tests of every process take turns: a window
/// another one covers is told so, and holds back paints. The system releases it when the process
/// that holds it ends, however it ends.
pub struct Lock {
    _file: File,
}

impl Lock {
    /// The file [`LOCK_VAR`] names, or one shared by every checkout.
    pub fn path() -> PathBuf {
        std::env::var_os(LOCK_VAR).map_or_else(
            || std::env::temp_dir().join("floem-window-tests.lock"),
            PathBuf::from,
        )
    }

    fn open(path: &Path) -> File {
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .unwrap_or_else(|error| panic!("opening {}: {error}", path.display()))
    }

    pub fn take(path: &Path) -> Lock {
        let file = Lock::open(path);
        file.lock().expect("the lock of the window tests");
        Lock { _file: file }
    }

    /// Whether some process holds the lock at `path`.
    pub fn is_held(path: &Path) -> bool {
        matches!(Lock::open(path).try_lock(), Err(TryLockError::WouldBlock))
    }
}

/// How a test's own process ended.
pub struct Outcome {
    /// What it wrote, standard output first.
    pub output: String,
    /// `None` if it was killed at its bound.
    status: Option<ExitStatus>,
    bound: Duration,
}

impl Outcome {
    pub fn passed(&self) -> bool {
        self.status.is_some_and(|status| status.success())
    }

    /// The output and how the process ended.
    pub fn report(&self) -> String {
        let ended = match self.status {
            Some(status) => format!("the test's process ended with {status}"),
            None => format!(
                "the test did not end and was killed at its bound, {:?}",
                self.bound
            ),
        };
        format!("{}\n{ended}", self.output)
    }
}

/// Runs the test called `name` in a process of its own, killed after `bound`. In a real window
/// it first waits for its turn, which does not count.
pub fn run_alone(name: &str, bound: Duration) -> Outcome {
    let test = named(name);
    let takes_a_turn = !matches!(test.run, Run::Runner(_));
    let backend = Backend::from_env().map(|asked| test.backend(asked));
    let _turn = (takes_a_turn && backend == Ok(Backend::Window)).then(|| Lock::take(&Lock::path()));
    let mut command = this_binary();
    command.env(RUN_ONE, name);
    for (variable, value) in test.env {
        match value {
            Some(value) => command.env(variable, value),
            None => command.env_remove(variable),
        };
    }
    wait(start(&mut command), bound)
}

/// Starts this binary as cargo does, with `args`, `backend`, and `lock` as its [`Lock`].
pub fn start_runner(backend: &str, lock: Option<&Path>, args: &[&str]) -> Child {
    let mut command = this_binary();
    command
        .args(args)
        .env_remove(RUN_ONE)
        .env(BACKEND_VAR, backend);
    if let Some(lock) = lock {
        command.env(LOCK_VAR, lock);
    }
    start(&mut command)
}

fn this_binary() -> Command {
    Command::new(std::env::current_exe().expect("this binary's path"))
}

fn start(command: &mut Command) -> Child {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the test's process starts")
}

/// Waits for `child` to end, and kills it after `bound`.
pub fn wait(mut child: Child, bound: Duration) -> Outcome {
    let started = Instant::now();
    let stdout = read(child.stdout.take().unwrap());
    let stderr = read(child.stderr.take().unwrap());
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed() >= bound {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(5));
    };
    Outcome {
        output: stdout.join().unwrap() + &stderr.join().unwrap(),
        status,
        bound,
    }
}

/// Reads `pipe` to its end on a thread, so the process never waits for a full pipe.
fn read(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    })
}
