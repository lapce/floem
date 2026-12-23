//! Memo count reports from floem's headless harness and app. Each test runs one ignored test of
//! this file in a child process with `FLOEM_MEMO_COUNTS_DIR` set, since the variable is read once
//! per process.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use floem::reactive::{Memo, SignalGet, SignalUpdate, debug::memo_counts};
use floem_test::prelude::*;

const DIR: &str = "FLOEM_MEMO_COUNTS_DIR";

/// Whether this build counts memo computes: only builds with debug assertions do.
const COUNTS: bool = cfg!(debug_assertions);

fn run_child(test: &str, dir: &Path) -> Output {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("memo_count_reports::{test}"),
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
        "floem-memo-count-reports-{}-{name}",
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

/// A memo of the returned signal that nothing reads, computed once when created; a write of the
/// signal leaves it stale.
fn unread_memo() -> RwSignal<u32> {
    let source = RwSignal::new(0);
    Memo::new(move |_| source.get());
    source
}

fn rows_here(report: &str) -> Vec<&str> {
    report
        .lines()
        .filter(|line| line.starts_with(file!()))
        .collect()
}

#[test]
#[ignore = "run by a_harness_writes_its_threads_memo_counts_when_it_drops in a child process"]
fn child_drops_one_of_two_harnesses() {
    let dir = PathBuf::from(std::env::var_os(DIR).unwrap());
    let first = HeadlessHarness::new(TestRoot::new(), {
        let source = unread_memo();
        source.set(1);
        Empty::new()
    });
    let _second = HeadlessHarness::new(TestRoot::new(), Empty::new());
    assert_eq!(
        memo_counts()
            .iter()
            .any(|count| count.site.file() == file!()),
        COUNTS,
        "{:?}",
        memo_counts()
    );
    assert!(reports(&dir).is_empty(), "nothing is written before a drop");

    drop(first);
    let reports = reports(&dir);
    assert_eq!(reports.len(), usize::from(COUNTS), "{reports:?}");
    if !COUNTS {
        return;
    }
    assert_eq!(
        rows_here(&reports[0].1).len(),
        1,
        "the first harness's drop wrote the thread's counts: {reports:?}"
    );
}

#[test]
fn a_harness_writes_its_threads_memo_counts_when_it_drops() {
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
    assert_eq!(
        reports[0].1.lines().next(),
        Some("memo site\tcomputes\tunread\tequal\tpending\twrites")
    );
    let row = rows_here(&reports[0].1)[0];
    let columns: Vec<_> = row.split('\t').collect();
    assert_eq!(
        &columns[1..],
        ["1", "0", "0", "1", "0"],
        "the creation compute, pending; the write leaves the memo stale: {row}"
    );
}

#[test]
#[ignore = "run by a_headless_app_writes_its_threads_memo_counts_when_it_drops in a child process"]
fn child_drops_a_headless_app() {
    let dir = PathBuf::from(std::env::var_os(DIR).unwrap());
    let app = Application::new_headless(AppConfig::default())
        .open_window(
            |_| {
                unread_memo();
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
        rows_here(&reports[0].1).len(),
        1,
        "the app's drop wrote the thread's counts: {reports:?}"
    );
}

#[test]
fn a_headless_app_writes_its_threads_memo_counts_when_it_drops() {
    let dir = scratch_dir("app");
    std::fs::create_dir(&dir).unwrap();
    let output = run_child("child_drops_a_headless_app", &dir);
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(output.status.success(), "{}", child_output(&output));
}

#[test]
#[ignore = "run by a_missing_directory_gives_one_line_per_write_and_no_panic in a child process"]
fn child_drops_a_harness_then_asks_for_a_report() {
    let harness = HeadlessHarness::new(TestRoot::new(), {
        unread_memo();
        Empty::new()
    });
    drop(harness);
    eprintln!("{ASKED}");
    floem::reactive::debug::write_memo_count_report();
    eprintln!("{ANSWERED}");
}

const ASKED: &str = "memo_count_reports: report asked for";
const ANSWERED: &str = "memo_count_reports: report written";

#[test]
fn a_missing_directory_gives_one_line_per_write_and_no_panic() {
    let dir = scratch_dir("missing");
    let output = run_child("child_drops_a_harness_then_asks_for_a_report", &dir);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(output.status.success(), "{}", child_output(&output));
    assert!(!dir.exists(), "the directory is not created");
    let failed = |lines: &[&str]| {
        lines
            .iter()
            .filter(|line| line.contains("could not write memo counts"))
            .count()
    };
    let lines: Vec<_> = stderr.lines().collect();
    let asked = lines.iter().position(|line| *line == ASKED).unwrap();
    let answered = lines.iter().position(|line| *line == ANSWERED).unwrap();
    if !COUNTS {
        assert_eq!(failed(&lines), 0, "{stderr}");
        return;
    }
    assert!(failed(&lines[..asked]) > 0, "the harness's drop: {stderr}");
    assert_eq!(
        failed(&lines[asked..answered]),
        1,
        "one line for the report asked for: {stderr}"
    );
    assert!(
        failed(&lines[answered..]) > 0,
        "the test thread's runtime: {stderr}"
    );
    let failed: Vec<_> = lines
        .iter()
        .filter(|line| line.contains("could not write memo counts"))
        .collect();
    for line in &failed {
        assert!(
            line.contains(&*dir.to_string_lossy()),
            "each line names the path: {line}"
        );
    }
}
