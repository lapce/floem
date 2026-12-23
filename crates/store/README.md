# floem_store

A store for structured app state, for [Floem](https://github.com/lapce/floem) apps. A handle
names a path into the store, and a write through one runs again only what has read that path.

```rust
use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};
use floem_store::Store;

#[derive(Store)]
struct Settings {
    volume: u8,
    theme: String,
}

let store = Store::new(Settings { volume: 3, theme: "light".into() });
let (volume, theme) = (store.volume(), store.theme());

let runs = RwSignal::new(0);
Effect::new(move |_| {
    volume.get();
    runs.update(|runs| *runs += 1);
});

theme.set("dark".into());
assert_eq!(runs.get_untracked(), 1);
volume.set(4);
assert_eq!(runs.get_untracked(), 2);
```

The traits `SignalGet` and `SignalUpdate` are also in `floem::reactive`.
