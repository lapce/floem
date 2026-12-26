# floem_rope

The rope that Floem's text editor keeps its text in: a persistent B-tree of strings. A clone is cheap, and an edit takes time by the depth of the tree. `Delta` is a change between two texts, `Transformer` moves an offset along with one, `Subset` marks parts of a text, and `spans` holds values on ranges of it.

```rust
use floem_rope::Rope;

let mut text = Rope::from("hello world");
text.edit(1..9, "era");
assert_eq!(String::from(text), "herald");
```

## Features

Both are off by default.

- `find`: the module `find`, which searches a rope for a string or a regular expression.
- `serde`: `Serialize` and `Deserialize` for a rope, a delta and a subset.

## Where it comes from

The code is that of [`lapce-xi-rope` 0.4.0](https://crates.io/crates/lapce-xi-rope), which is `rust/rope` in [lapce/xi-editor](https://github.com/lapce/xi-editor/tree/6ef2c3e14249b103e6abd81e979374e0b2d7bef0/rust/rope) at `6ef2c3e`, a fork of [xi-editor](https://github.com/xi-editor/xi-editor). What was changed:

- The modules `engine`, `compare`, `breaks` and `diff`, the benches and the example are gone.
- `find` is behind a feature.
- `Rope::at_or_next_codepoint_boundary`, `Delta::iter_inserts` and `Delta::iter_deletions` give the right answer where they gave a wrong one: from inside a letter, for two inserts at one place, and for a replacement.
- `UnitConverter`'s methods are `count_affinity` and `measure_affinity`. They were spelled `affinty`.
- The edition, the format and the lints are those of this repository.

`docs/MetricsAndBoundaries.md` explains the tree's metrics.

## License

[Apache License, Version 2.0](LICENSE). The copyright is that of the xi-editor authors, listed in [AUTHORS](AUTHORS), and of the Floem contributors.
