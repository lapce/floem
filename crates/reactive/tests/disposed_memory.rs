//! Creating and disposing signals leaves no memory behind, debug builds included. Its own test
//! binary, so no other test allocates while it measures.
#![cfg(target_os = "linux")]

use floem_reactive::{RwSignal, Scope, SignalGet};

fn resident_kb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("proc status");
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|kb| kb.parse().ok())
        .expect("VmRSS line")
}

fn create_and_dispose(signals: usize) {
    for _ in 0..signals {
        let scope = Scope::new();
        let signal = scope.enter(|| RwSignal::new(0u8));
        let _ = signal.get_untracked();
        scope.dispose();
    }
}

#[test]
fn creating_and_disposing_signals_leaves_resident_memory_flat() {
    create_and_dispose(20_000);
    let before = resident_kb();
    create_and_dispose(500_000);
    let grown = resident_kb().saturating_sub(before);
    assert!(
        grown < 4_096,
        "resident memory grew {grown} KB over 500,000 created and disposed signals"
    );
}
