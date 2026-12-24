//! Runs the `dashboard` bench's scenes outside the bench.
//!
//! - `dashboard fingerprint <rows> [--text]`: a hash of every view after each step of a fixed
//!   sequence, or with `--text` the lines it hashes
//! - `dashboard mem <rows>`: heap and RSS the dashboard adds, in total and per row
//! - `dashboard quick <rows> [reps]`: wall-clock time of each interaction, median of `reps`

#[path = "dashboard/mod.rs"]
mod dashboard;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use dashboard::{Dashboard, Positioning, Step, fingerprint, fingerprint_text};

struct Counting;

static HEAP: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call forwards to `System` with the caller's arguments; the counter only
// observes sizes.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HEAP.fetch_add(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        HEAP.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        HEAP.fetch_add(new_size, Ordering::Relaxed);
        HEAP.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Resident set size in kB, where the platform reports it.
fn rss_kb() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4)
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

fn quick(rows: usize, reps: usize) {
    let dashboard: [Step<Dashboard>; 17] = [
        ("hover_row", Dashboard::hover_row),
        ("hover_nav", Dashboard::hover_nav),
        ("toggle", Dashboard::toggle),
        ("filter", Dashboard::filter_done),
        ("sort", Dashboard::sort),
        ("menu", Dashboard::open_menu),
        ("type", Dashboard::type_char),
        ("search_hide", Dashboard::search_hide),
        ("search_restore", Dashboard::search_restore),
        ("scroll", Dashboard::scroll),
        ("glide_frame", Dashboard::glide_frame),
        ("page_overview", Dashboard::page_overview),
        ("page_messages", Dashboard::page_messages),
        ("relayout_noop", Dashboard::relayout_noop),
        ("relayout_leaf", Dashboard::relayout_leaf),
        ("relayout_row", Dashboard::relayout_row),
        ("relayout_kpi", Dashboard::relayout_kpi),
    ];
    for (name, step) in dashboard {
        let times = (0..reps)
            .map(|_| {
                let mut d = Dashboard::new(rows);
                if name == "type" {
                    d.focus_search();
                }
                if name == "glide_frame" {
                    d.begin_glide();
                }
                if name == "search_restore" {
                    d.search_hide();
                    let start = Instant::now();
                    d.search_restore();
                    return start.elapsed();
                }
                let start = Instant::now();
                step(&mut d);
                start.elapsed()
            })
            .collect();
        println!("dashboard {name} {rows} {:?}", median(times));
    }
    let build = (0..reps)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(Positioning::new(rows));
            start.elapsed()
        })
        .collect();
    println!("positioning build {rows} {:?}", median(build));
    let positioning: [Step<Positioning>; 3] = [
        ("scroll", Positioning::scroll),
        ("relayout_row", Positioning::relayout_row),
        ("toggle_wrappers", Positioning::toggle_wrappers),
    ];
    for (name, step) in positioning {
        let times = (0..reps)
            .map(|_| {
                let mut p = Positioning::new(rows);
                let start = Instant::now();
                step(&mut p);
                start.elapsed()
            })
            .collect();
        println!("positioning {name} {rows} {:?}", median(times));
    }
}

fn mem(rows: usize) {
    let heap_before = HEAP.load(Ordering::Relaxed);
    let rss_before = rss_kb();
    let d = Dashboard::new(rows);
    let heap = HEAP.load(Ordering::Relaxed).saturating_sub(heap_before);
    let rss = rss_kb().zip(rss_before).map(|(a, b)| a.saturating_sub(b));
    println!(
        "mem rows={rows} heap_added_kb={} heap_per_row_kb={:.2} rss_added_kb={} rss_per_row_kb={}",
        heap / 1024,
        heap as f64 / 1024.0 / rows as f64,
        rss.map_or("n/a".to_string(), |r| r.to_string()),
        rss.map_or("n/a".to_string(), |r| format!(
            "{:.2}",
            r as f64 / rows as f64
        )),
    );
    drop(d);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rows = |i: usize| args.get(i).and_then(|r| r.parse().ok()).unwrap_or(300);
    match args.first().map(String::as_str) {
        Some("fingerprint") if args.iter().any(|a| a == "--text") => {
            print!("{}", fingerprint_text(rows(1)));
        }
        Some("fingerprint") => {
            let (hash, lines) = fingerprint(rows(1));
            println!(
                "fingerprint rows={} lines={lines} hash={hash:016x}",
                rows(1)
            );
        }
        Some("mem") => mem(rows(1)),
        Some("quick") => quick(
            rows(1),
            args.get(2).and_then(|r| r.parse().ok()).unwrap_or(5),
        ),
        _ => eprintln!(
            "usage: dashboard fingerprint <rows> [--text] | mem <rows> | quick <rows> [reps]"
        ),
    }
}
