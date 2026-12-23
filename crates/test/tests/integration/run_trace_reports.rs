//! Run traces from floem's headless harness and app. Each test runs one ignored test of this file
//! in a child process with `FLOEM_RUN_TRACES_DIR` set, since the variable is read once per
//! process.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use floem::reactive::{Effect, SignalGet, SignalUpdate, debug::run_trace};
use floem_test::prelude::*;

const DIR: &str = "FLOEM_RUN_TRACES_DIR";

/// Whether this build traces observer runs: only builds with debug assertions do.
const TRACES: bool = cfg!(debug_assertions);

fn run_child(test: &str, dir: &Path) -> Output {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("run_trace_reports::{test}"),
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(DIR, dir)
        .output()
        .unwrap()
}

fn child_output(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Whether `file`, a caller site's file, is in floem's own `src` directory.
fn is_in_floems_src(file: &str) -> bool {
    file.replace('\\', "/").starts_with("src/")
}

#[test]
fn a_site_in_floems_src_is_recognised_with_either_separator() {
    assert!(is_in_floems_src("src/ext_event.rs"));
    assert!(
        is_in_floems_src("src\\ext_event.rs"),
        "as Windows writes it"
    );
    assert!(!is_in_floems_src("crates/reactive/src/runtime.rs"));
    assert!(!is_in_floems_src("crates\\reactive\\src\\runtime.rs"));
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "floem-run-trace-reports-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The traces in `dir`, by file name.
fn traces(dir: &Path) -> Vec<(String, String)> {
    let mut traces: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().into_string().unwrap(),
                std::fs::read_to_string(entry.path()).unwrap(),
            )
        })
        .collect();
    traces.sort();
    traces
}

/// An effect of the returned signal, run once when created and once per write of the signal.
fn effect_here() -> RwSignal<u32> {
    let source = RwSignal::new(0);
    Effect::new(move |_| {
        source.get();
    });
    source
}

fn rows_here(trace: &str) -> Vec<&str> {
    trace
        .lines()
        .filter(|line| line.contains(file!()))
        .collect()
}

#[test]
#[ignore = "run by a_harness_writes_its_threads_run_trace_when_it_drops in a child process"]
fn child_drops_one_of_two_harnesses() {
    let dir = PathBuf::from(std::env::var_os(DIR).unwrap());
    let first = HeadlessHarness::new(TestRoot::new(), {
        let source = effect_here();
        source.set(1);
        Empty::new()
    });
    let _second = HeadlessHarness::new(TestRoot::new(), Empty::new());
    assert_eq!(
        run_trace().iter().any(|run| run.site.file() == file!()),
        TRACES,
        "{:?}",
        run_trace()
    );
    assert!(traces(&dir).is_empty(), "nothing is written before a drop");

    drop(first);
    let traces = traces(&dir);
    assert_eq!(traces.len(), usize::from(TRACES), "{traces:?}");
    if !TRACES {
        return;
    }
    assert_eq!(
        rows_here(&traces[0].1).len(),
        2,
        "the first harness's drop wrote the thread's trace: {traces:?}"
    );
}

#[test]
fn a_harness_writes_its_threads_run_trace_when_it_drops() {
    let dir = scratch_dir("harness");
    std::fs::create_dir(&dir).unwrap();
    let output = run_child("child_drops_one_of_two_harnesses", &dir);
    let traces = traces(&dir);
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(output.status.success(), "{}", child_output(&output));
    if !TRACES {
        assert!(traces.is_empty(), "{traces:?}");
        return;
    }
    assert_eq!(traces[0].1.lines().next(), Some("kind\tsite"));
    for row in rows_here(&traces[0].1) {
        assert!(
            row.starts_with("effect\t"),
            "the effect's first run and its run on the write: {row}"
        );
    }
}

#[test]
#[ignore = "run by a_headless_app_writes_its_threads_run_trace_when_it_drops in a child process"]
fn child_drops_a_headless_app() {
    let dir = PathBuf::from(std::env::var_os(DIR).unwrap());
    let app = Application::new_headless(AppConfig::default())
        .open_window(
            |_| {
                effect_here();
                Empty::new()
            },
            None,
        )
        .run_headless();
    assert!(traces(&dir).is_empty(), "nothing is written before a drop");

    drop(app);
    let traces = traces(&dir);
    assert_eq!(traces.len(), usize::from(TRACES), "{traces:?}");
    if !TRACES {
        return;
    }
    assert_eq!(
        rows_here(&traces[0].1).len(),
        1,
        "the app's drop wrote the thread's trace: {traces:?}"
    );
}

#[test]
fn a_headless_app_writes_its_threads_run_trace_when_it_drops() {
    let dir = scratch_dir("app");
    std::fs::create_dir(&dir).unwrap();
    let output = run_child("child_drops_a_headless_app", &dir);
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(output.status.success(), "{}", child_output(&output));
}

#[test]
#[ignore = "run by a_missing_directory_gives_one_line_per_write_and_no_panic in a child process"]
fn child_drops_a_harness_then_asks_for_a_trace() {
    let harness = HeadlessHarness::new(TestRoot::new(), {
        effect_here();
        Empty::new()
    });
    drop(harness);
    eprintln!("{ASKED}");
    floem::reactive::debug::write_run_trace();
    eprintln!("{ANSWERED}");
}

const ASKED: &str = "run_trace_reports: trace asked for";
const ANSWERED: &str = "run_trace_reports: trace written";

#[test]
fn a_missing_directory_gives_one_line_per_write_and_no_panic() {
    let dir = scratch_dir("missing");
    let output = run_child("child_drops_a_harness_then_asks_for_a_trace", &dir);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(output.status.success(), "{}", child_output(&output));
    assert!(!dir.exists(), "the directory is not created");
    let failed = |lines: &[&str]| {
        lines
            .iter()
            .filter(|line| line.contains("could not write the run trace"))
            .count()
    };
    let lines: Vec<_> = stderr.lines().collect();
    let asked = lines.iter().position(|line| *line == ASKED).unwrap();
    let answered = lines.iter().position(|line| *line == ANSWERED).unwrap();
    if !TRACES {
        assert_eq!(failed(&lines), 0, "{stderr}");
        return;
    }
    assert!(failed(&lines[..asked]) > 0, "the harness's drop: {stderr}");
    assert_eq!(
        failed(&lines[asked..answered]),
        1,
        "one line for the trace asked for: {stderr}"
    );
    assert!(
        failed(&lines[answered..]) > 0,
        "the test thread's runtime: {stderr}"
    );
    for line in lines
        .iter()
        .filter(|line| line.contains("could not write the run trace"))
    {
        assert!(
            line.contains(&*dir.to_string_lossy()),
            "each line names the path: {line}"
        );
    }
}

#[test]
#[ignore = "run by results_from_other_threads_trace_by_where_they_were_asked_for in a child process"]
fn child_delivers_a_sent_value_and_channel_values() {
    use floem::reactive::ChannelSignal;
    use floem::reactive::Scope;

    let action_written = RwSignal::new(0);
    let channel_written = RwSignal::new(None);
    let (signal_tx, signal_rx) = std::sync::mpsc::channel();
    let channel_signal = ChannelSignal::new(signal_rx);
    let mut harness = HeadlessHarness::new(TestRoot::new(), Empty::new());
    let (send, sender_line) = (
        Scope::new().create_sender(move |value: u32| action_written.set(value)),
        line!() - 1,
    );
    let (tx, rx) = std::sync::mpsc::channel();
    #[allow(deprecated)]
    floem::ext_event::update_signal_from_channel(channel_written.write_only(), rx);

    std::thread::spawn(move || {
        send(1);
        tx.send(2).unwrap();
        signal_tx.send(3).unwrap();
    })
    .join()
    .unwrap();
    let start = std::time::Instant::now();
    while channel_written.get_untracked().is_none() || channel_signal.get_untracked().is_none() {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        harness.settle().unwrap();
    }
    assert_eq!(action_written.get_untracked(), 1);
    if !TRACES {
        assert!(run_trace().is_empty(), "{:?}", run_trace());
        return;
    }

    let deliveries: Vec<_> = run_trace()
        .into_iter()
        .filter(|run| run.kind == floem::reactive::debug::ObserverKind::Delivery)
        .collect();
    assert!(deliveries.len() >= 3, "{deliveries:#?}");
    let (sent, channels): (Vec<_>, Vec<_>) = deliveries
        .iter()
        .cloned()
        .partition(|run| run.site.file() == file!());
    assert_eq!(sent.len(), 1, "{deliveries:#?}");
    assert_eq!(
        sent[0].site.line(),
        sender_line,
        "where the sender was made"
    );
    for run in channels {
        assert!(
            is_in_floems_src(run.site.file()),
            "a channel's is traced by where floem made its emitter: {run:?}"
        );
    }
}

#[test]
fn results_from_other_threads_trace_by_where_they_were_asked_for() {
    let dir = scratch_dir("ext");
    std::fs::create_dir(&dir).unwrap();
    let output = run_child("child_delivers_a_sent_value_and_channel_values", &dir);
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(output.status.success(), "{}", child_output(&output));
}

#[test]
#[ignore = "run by a_dropdowns_observers_trace_by_where_floem_made_them in a child process"]
fn child_builds_dropdowns() {
    use floem::views::dropdown::Dropdown;

    let active = RwSignal::new(2);
    let harness = HeadlessHarness::new(
        TestRoot::new(),
        Stack::new().children((Dropdown::new(1, 1..=3), Dropdown::new_rw(active, 1..=3))),
    );
    active.set(3);
    drop(harness);

    let runs = run_trace();
    assert_eq!(!runs.is_empty(), TRACES, "{runs:?}");
    for run in &runs {
        assert!(
            !run.site.file().starts_with("/rustc"),
            "each run is traced by where its observer was made, not core's call: {run:?}"
        );
    }
}

#[test]
fn a_dropdowns_observers_trace_by_where_floem_made_them() {
    let dir = scratch_dir("dropdown");
    std::fs::create_dir(&dir).unwrap();
    let output = run_child("child_builds_dropdowns", &dir);
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(output.status.success(), "{}", child_output(&output));
}

#[test]
#[ignore = "run by the trace file naming tests in a child process"]
fn child_writes_a_trace() {
    effect_here();
    floem::reactive::debug::write_run_trace();
}

/// The names of the trace files `child_writes_a_trace` writes with `env` set and `unset`
/// removed, with the child's process id.
fn trace_names(env: &[(&str, &str)], unset: &[&str]) -> (Vec<String>, u32) {
    let dir = scratch_dir(&format!("names-{}", env.len()));
    std::fs::create_dir(&dir).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "run_trace_reports::child_writes_a_trace",
            "--ignored",
            "--test-threads=1",
        ])
        .env(DIR, &dir)
        .envs(env.iter().cloned());
    for name in unset {
        command.env_remove(name);
    }
    let child = command.spawn().unwrap();
    let pid = child.id();
    let output = child.wait_with_output().unwrap();
    let names = traces(&dir).into_iter().map(|(name, _)| name).collect();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(output.status.success(), "{}", child_output(&output));
    (names, pid)
}

#[track_caller]
fn assert_named(names: &[String], prefix: &str) {
    if !TRACES {
        assert!(names.is_empty(), "{names:?}");
        return;
    }
    assert!(!names.is_empty(), "the child wrote a trace");
    for name in names {
        let thread = name
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(".tsv"));
        assert!(
            thread.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
            "{name} is {prefix}<thread number>.tsv"
        );
    }
}

#[test]
fn outside_nextest_a_trace_file_is_named_by_the_label() {
    let (names, pid) = trace_names(
        &[("FLOEM_RUN_TRACES_LABEL", "lapce test::a")],
        &["NEXTEST_BINARY_ID", "NEXTEST_TEST_NAME"],
    );
    assert_named(&names, &format!("run-trace-lapce_test__a-{pid}-"));
}

#[test]
fn under_nextest_a_trace_file_is_named_by_nextests_binary_and_test() {
    let (names, pid) = trace_names(
        &[
            ("NEXTEST_BINARY_ID", "floem_test::integration"),
            ("NEXTEST_TEST_NAME", "a::b"),
        ],
        &["FLOEM_RUN_TRACES_LABEL"],
    );
    assert_named(
        &names,
        &format!("run-trace-floem_test__integration_a__b-{pid}-"),
    );
}

#[test]
fn with_neither_a_trace_file_is_named_by_its_process_and_thread() {
    let (names, pid) = trace_names(
        &[],
        &[
            "NEXTEST_BINARY_ID",
            "NEXTEST_TEST_NAME",
            "FLOEM_RUN_TRACES_LABEL",
        ],
    );
    assert_named(&names, &format!("run-trace-{pid}-"));
}
