# Benchmarks

The criterion benches run with `cargo bench --bench <name>`.

To run each one once without timing it, which shows that they all still run:

```sh
cargo test -p floem --no-fail-fast \
  --bench accessibility_tree --bench animation --bench cross_thread \
  --bench editor_layout_cols --bench editor_screen_lines --bench event_dispatch \
  --bench layout --bench painting --bench style_computation --bench text \
  --bench view_creation --bench virtual_stack
```

## Dashboard

`dashboard` builds a dashboard app on floem's public API (sidebar, KPI cards,
an orders list, search, sort, filters, a menu, a messages page) and a
positioning scene (absolute badges, a fixed toolbar, sticky headers), drives
them headless, and counts the instructions each interaction takes under
callgrind through [gungraun](https://crates.io/crates/gungraun). It runs at
300 and 3,000 rows.

Linux only. It needs valgrind, `setarch` (util-linux; gungraun uses it to turn
off address randomisation) and the runner at the same version as the
`gungraun` dev-dependency in floem's `Cargo.toml`:

```sh
sudo apt-get install valgrind
cargo install gungraun-runner --version <gungraun version>
cargo bench --bench dashboard
cargo bench --bench dashboard -- 'dashboard::*::sort::*'   # one interaction
```

To compare two revisions, run each three times on the same machine and compare
the medians. Runs of one revision spread by under 1% for most interactions and
by up to 3% for hover and scroll at 3,000 rows; a difference inside that spread
is noise.

`benches/dashboard_cli.rs` runs the same scenes outside callgrind:

```sh
cargo run --release --example dashboard -- quick 3000 5        # wall clock per interaction
cargo run --release --example dashboard -- mem 3000            # heap and RSS added per row
cargo run --release --example dashboard -- fingerprint 300     # hash of every view's state
cargo run --release --example dashboard -- fingerprint 300 --text
```

The fingerprint covers each view's layout rect, window rect, background, text
colour and font size after every step of a fixed sequence. A change that should
not alter what is drawn keeps the hash; `--text` prints the lines to diff when it
does not.

`benches/dashboard_checks.rs` checks that each interaction does what its name
says. It runs with floem's tests (`cargo nextest run -p floem`).
