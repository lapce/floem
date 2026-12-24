# Contributing

Floem aims to be a high performance UI library. New contributions are always welcome!

The best way to start contributing to Floem is to learn how it works by looking at the examples. If you think there are more examples that can be added, feel free to send in a PR!

Alternatively, you can have a look at issues to see if there is anything you'd like to pick up.

Filing bugs with clear, reproducible steps is a great way to contribute as well.

It's not a good library if there isn't good documentation. So, all contributions to the documentation are very appreciated!

If you would like a conversation with the developers of Floem, you can join in the #floem channel on this [Discord](https://discord.gg/RB6cRYerXX).

## Releasing

Every crate here but `floem-vger` has the version of `[workspace.package]` in the root `Cargo.toml`. What the crates ask of each other is under `[workspace.dependencies]` in the same file. Both move at every release, patch releases too, so that an app never gets a new Floem on an old crate of ours.

1. In the root `Cargo.toml`, set the new version in `[workspace.package]` and in the entries of `[workspace.dependencies]` that have a `path`. If `floem-vger` changed since the last release, give it a new number in `crates/vger/Cargo.toml` and in its entry. A change that breaks its API needs a new minor number, or published versions of Floem that use it stop building.
2. Run `cargo check --workspace`, which writes the new numbers to `Cargo.lock`. No other file has them.
3. Check that the crates ask for each other's current versions. This prints nothing when they do:

   ```sh
   cargo metadata --no-deps --format-version 1 | jq -r '
     (.packages | map({(.name): .version}) | add) as $versions
     | .packages[] | select(.publish == null) | .name as $name | .dependencies[]
     | select(.path and .kind != "dev" and .req != "^" + $versions[.name])
     | "\($name) asks for \(.name) \(.req), and it is \($versions[.name])"'
   ```

4. In `CHANGELOG.md`, put the date in the heading of the version in place of `Unreleased`, and under it a link to what changed: `https://github.com/lapce/floem/compare/v<last version>...v<version>`. If apps have a lot to change, there is a guide to it in `docs/` as well, linked from the changelog and the release notes.
5. Build every crate from its package, without uploading:

   ```sh
   cargo publish --workspace --dry-run
   ```

6. When all of that is on `main`, publish from there:

   ```sh
   cargo publish --workspace
   ```

   Cargo uploads each crate after the ones it needs, so `floem` goes up after most of the others. crates.io lets an account publish only a few new crate names at once and then makes it wait. The command then stops. Start it again when crates.io says, with `--exclude <name>` for each crate that is already up. An upload cannot be undone, only yanked.
7. Tag the commit `v<version>`, push the tag, and make a GitHub release of it with the version's part of the changelog.

crates.io shows the README's pictures from `docs/img` on `main`, for old versions too, so do not rename or delete them.
