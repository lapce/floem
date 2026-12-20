<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest published UI Events Winit release is [0.1.0](#010-2025-05-08) which was released on 2025-05-08.
You can find its changes [documented below](#010-2025-05-08).

## [Unreleased]

This release has an [MSRV][] of 1.73.

### Added

- `WindowEventReducer::reduce_at` takes the time an event was received, which click and tap counts are measured on. `reduce` calls it with `Instant::now()`.

### Fixed

- A run of more than 255 presses at one place no longer overflows the click count: it stops at 255. A debug build used to panic on the 256th press, and a release build wrapped the count to 0.

## [0.1.0][] - 2025-05-08

This release has an [MSRV][] of 1.73.

This is the initial release.

[Unreleased]: https://github.com/endoli/ui-events/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/linebender/color/releases/tag/v0.1.0

[MSRV]: README.md#minimum-supported-rust-version-msrv
