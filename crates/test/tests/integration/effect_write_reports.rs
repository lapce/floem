//! Effect write reports from floem's headless harness and app. Each test runs one ignored test
//! of this file in a child process with `FLOEM_EFFECT_WRITES_DIR` set, since the variable is read
//! once per process.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use floem::reactive::{Effect, SignalGet, SignalTrack, SignalUpdate, effect_write_counts};
use floem_test::prelude::*;

const DIR: &str = "FLOEM_EFFECT_WRITES_DIR";

/// Whether this build counts effect writes: only builds with debug assertions do.
const COUNTS: bool = cfg!(debug_assertions);

fn run_child(test: &str, dir: &Path) -> Output {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("effect_write_reports::{test}"),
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

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "floem-effect-write-reports-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The reports in `dir`, by file name.
fn reports(dir: &Path) -> Vec<(String, String)> {
    let mut reports: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().into_string().unwrap(),
                std::fs::read_to_string(entry.path()).unwrap(),
            )
        })
        .collect();
    reports.sort();
    reports
}

/// An effect that writes a signal another effect reads, once when created and once per write
/// of the returned signal.
fn writing_effect() -> RwSignal<u32> {
    let source = RwSignal::new(0);
    let target = RwSignal::new(0);
    Effect::new(move |_| target.track());
    Effect::new(move |_| target.set(source.get()));
    source
}

fn written_rows(report: &str) -> Vec<&str> {
    report
        .lines()
        .filter(|line| line.starts_with(file!()))
        .collect()
}

#[test]
#[ignore = "run by a_harness_writes_its_threads_report_when_it_drops in a child process"]
fn child_drops_one_of_two_harnesses() {
    let dir = PathBuf::from(std::env::var_os(DIR).unwrap());
    let root = TestRoot::new();
    let first = HeadlessHarness::new(root, {
        let source = writing_effect();
        source.set(1);
        Empty::new()
    });
    let _second = HeadlessHarness::new(TestRoot::new(), Empty::new());
    assert_eq!(
        effect_write_counts().len(),
        usize::from(COUNTS),
        "{:?}",
        effect_write_counts()
    );
    assert!(reports(&dir).is_empty(), "nothing is written before a drop");

    drop(first);
    let reports = reports(&dir);
    assert_eq!(reports.len(), usize::from(COUNTS), "{reports:?}");
    if !COUNTS {
        return;
    }
    assert_eq!(
        written_rows(&reports[0].1).len(),
        1,
        "the first harness's drop wrote the thread's counts: {reports:?}"
    );
}

#[test]
fn a_harness_writes_its_threads_report_when_it_drops() {
    let dir = scratch_dir("harness");
    std::fs::create_dir(&dir).unwrap();
    let output = run_child("child_drops_one_of_two_harnesses", &dir);
    let reports = reports(&dir);
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(output.status.success(), "{}", child_output(&output));
    if !COUNTS {
        assert!(reports.is_empty(), "{reports:?}");
        return;
    }
    let row = written_rows(&reports[0].1)[0];
    let columns: Vec<_> = row.split('\t').collect();
    assert_eq!(columns.len(), 4, "{row}");
    assert_eq!(
        &columns[2..],
        ["2", "2"],
        "two writes, each read by the other effect"
    );
}

#[test]
#[ignore = "run by a_headless_app_writes_its_threads_report_when_it_drops in a child process"]
fn child_drops_a_headless_app() {
    let dir = PathBuf::from(std::env::var_os(DIR).unwrap());
    let app = Application::new_headless(AppConfig::default())
        .open_window(
            |_| {
                writing_effect();
                Empty::new()
            },
            None,
        )
        .run_headless();
    assert!(reports(&dir).is_empty(), "nothing is written before a drop");

    drop(app);
    let reports = reports(&dir);
    assert_eq!(reports.len(), usize::from(COUNTS), "{reports:?}");
    if !COUNTS {
        return;
    }
    assert_eq!(
        written_rows(&reports[0].1).len(),
        1,
        "the app's drop wrote the thread's counts: {reports:?}"
    );
}

#[test]
fn a_headless_app_writes_its_threads_report_when_it_drops() {
    let dir = scratch_dir("app");
    std::fs::create_dir(&dir).unwrap();
    let output = run_child("child_drops_a_headless_app", &dir);
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(output.status.success(), "{}", child_output(&output));
}

#[test]
#[ignore = "run by a_harness_dropped_while_its_test_panics_reports_a_missing_directory_without_panicking in a child process"]
fn child_panics_with_a_harness_alive() {
    let _harness = HeadlessHarness::new(TestRoot::new(), {
        writing_effect();
        Empty::new()
    });
    panic!("the test fails with its harness alive");
}

#[test]
fn a_harness_dropped_while_its_test_panics_reports_a_missing_directory_without_panicking() {
    let dir = scratch_dir("missing");
    let output = run_child("child_panics_with_a_harness_alive", &dir);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(!dir.exists(), "the directory is not created");
    assert_eq!(
        output.status.code(),
        Some(101),
        "the child failed as a test, without aborting: {stdout}\n{stderr}"
    );
    assert!(
        stderr.contains("the test fails with its harness alive"),
        "{stderr}"
    );
    assert!(
        !stderr.contains("panicked while"),
        "no panic inside the panic: {stderr}"
    );
    let failed: Vec<_> = stderr
        .lines()
        .filter(|line| line.contains("could not write effect write counts"))
        .collect();
    if !COUNTS {
        assert!(failed.is_empty(), "{stderr}");
        return;
    }
    assert!(!failed.is_empty(), "{stderr}");
    for line in &failed {
        assert!(
            line.contains(&*dir.to_string_lossy()),
            "each line names the path: {line}"
        );
    }
}

#[test]
fn a_report_that_cannot_reach_a_closed_stderr_does_not_abort_a_panicking_test() {
    let dir = scratch_dir("closed-stderr");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "effect_write_reports::child_panics_with_a_harness_alive",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(DIR, &dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stderr.take());
    let status = child.wait().unwrap();

    assert_eq!(
        status.code(),
        Some(101),
        "the child failed as a test, without aborting: {status:?}"
    );
}

#[test]
#[ignore = "run by results_from_other_threads_write_outside_any_effect in a child process"]
fn child_delivers_an_ext_action_and_channel_values() {
    use floem::ext_event::{create_ext_action, update_signal_from_channel};
    use floem::reactive::Scope;
    use floem::receiver_signal::ChannelSignal;

    let action_written = RwSignal::new(0);
    let channel_written = RwSignal::new(None);
    let (signal_tx, signal_rx) = std::sync::mpsc::channel();
    let channel_signal = ChannelSignal::new(signal_rx);
    let mut harness = HeadlessHarness::new(TestRoot::new(), {
        Effect::new(move |_| {
            action_written.track();
            channel_written.track();
            channel_signal.track();
        });
        Empty::new()
    });
    let send = create_ext_action(Scope::new(), move |value: u32| action_written.set(value));
    let (tx, rx) = std::sync::mpsc::channel();
    update_signal_from_channel(channel_written.write_only(), rx);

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

    let counted: Vec<_> = effect_write_counts()
        .into_iter()
        .filter(|count| {
            [count.write_site.file(), count.effect_site.file()]
                .iter()
                .any(|file| {
                    *file == file!()
                        || file.ends_with("ext_event.rs")
                        || file.ends_with("executors.rs")
                })
        })
        .collect();
    assert!(counted.is_empty(), "{counted:#?}");
}

#[test]
fn results_from_other_threads_write_outside_any_effect() {
    let dir = scratch_dir("ext");
    std::fs::create_dir(&dir).unwrap();
    let output = run_child("child_delivers_an_ext_action_and_channel_values", &dir);
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(output.status.success(), "{}", child_output(&output));
}
