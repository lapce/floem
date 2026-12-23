# floem_test

Tests for [Floem](https://github.com/lapce/floem) views, with no window. Add it to your
`[dev-dependencies]`.

```rust
use floem_test::prelude::*;

let clicks = RwSignal::new(0);
let mut harness = HeadlessHarness::open(
    move |_| {
        Button::new()
            .children("Add")
            .on_click(move |_| clicks.update(|n| *n += 1))
            .style(|s| s.size(100, 40))
    },
    (100., 40.),
);

harness.click(50., 20.);
assert_eq!(clicks.get(), 1);
```

`HeadlessHarness::open` runs the view's function as an app's window does, and gives it the
window.
