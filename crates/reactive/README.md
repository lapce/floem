# floem_reactive

The signals, effects and memos behind [Floem](https://github.com/lapce/floem). An effect or a
memo runs again when a signal it has read changes.

```rust
use floem_reactive::{Effect, Memo, RwSignal, SignalGet, SignalUpdate};

let count = RwSignal::new(1);
let doubled = Memo::new(move |_| count.get() * 2);
let seen = RwSignal::new(0);

Effect::new(move |_| seen.set(doubled.get()));
assert_eq!(seen.get_untracked(), 2);

count.set(5);
assert_eq!(seen.get_untracked(), 10);
```

A Floem app gets all of this from `floem::reactive` and need not add this crate.
