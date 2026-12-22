# floem_test

Tests for [Floem](https://github.com/lapce/floem) views, with no window. Add it to your
`[dev-dependencies]`.

```rust
use floem_test::prelude::*;

let root = TestRoot::new();
let clicks = RwSignal::new(0);
let button = Button::new()
    .children("Add")
    .action(move || clicks.update(|n| *n += 1))
    .style(|s| s.size(100.0, 40.0));

let mut harness = HeadlessHarness::new_with_size(root, button, 100.0, 40.0);
harness.click(50.0, 20.0);
assert_eq!(clicks.get(), 1);
```

Make the `TestRoot` before the view: a view belongs to the root that was there when it was
built.
