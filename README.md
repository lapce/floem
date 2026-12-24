<div align="center">
<img width=120 height=120 src="https://lap.dev/images/floem.svg"></img>


# Floem

A native Rust UI library with fine-grained reactivity and great ergonomics

[![crates.io](https://img.shields.io/crates/v/floem.svg)](https://crates.io/crates/floem)
[![docs.rs](https://docs.rs/floem/badge.svg)](https://docs.rs/floem)
[![Discord](https://img.shields.io/discord/946858761413328946?color=%237289DA&label=discord)](https://discord.gg/RB6cRYerXX)

</div>

_The project is still maturing. We will make occasional breaking changes and add missing features on our way to v1._

An app on Floem 0.2 has some changes to make: [Upgrading to 0.3](docs/upgrading-to-0.3.md) goes through them.

## Quickstart

```rust,no_run
use floem::prelude::*;

fn main() {
    Application::launch(counter_view);
}

fn counter_view() -> impl IntoView {
    let mut counter = RwSignal::new(0);

    Stack::horizontal()
        .children((
            Button::new().children("Increment").on_click(move |_| counter += 1),
            Label::new(move || format!("Value: {counter}")),
            Button::new().children("Decrement").on_click(move |_| counter -= 1),
        ))
        .style(|s| s.size_full().items_center().justify_center().gap(10))
}

```


<img src="docs/img/quickstart.jpg" width="300"/>


## Features

Inspired by [Xilem](https://github.com/linebender/xilem), [Leptos](https://github.com/leptos-rs/leptos) and [rui](https://github.com/audulus/rui), Floem aims to be a high performance declarative UI library with a highly ergonomic API.

- **Cross-platform**: Floem supports Windows, macOS and Linux with rendering using [wgpu](https://github.com/gfx-rs/wgpu) via [vger](https://github.com/audulus/vger-rs) or [vello](https://github.com/linebender/vello), or via AnyRender's GPU-backed [Skia](https://github.com/dioxuslabs/anyrender) renderer. In case a GPU is unavailable, a CPU renderer powered by [tiny-skia](https://github.com/RazrFalcon/tiny-skia) will be used.
- **Fine-grained reactivity**: The entire library is built around reactive primitives inspired by [leptos_reactive](https://crates.io/crates/leptos_reactive). The reactive "signals" allow you to keep your UI up-to-date with minimal effort, all while maintaining very high performance.
- **Performance**: The view tree is constructed only once, safeguarding you from accidentally creating a bottleneck in a view generation function that slows down your entire application. Floem also provides tools to help you write efficient UI code, such as a [virtual list](https://github.com/lapce/floem/tree/main/examples/virtual_list).
- **Flexbox & Grid layout**: Using [Taffy](https://crates.io/crates/taffy), the library provides the Flexbox and Grid layout systems, which can be applied to any View node.
- **Customizable widgets**: Widgets are highly customizable. You can customize both the appearance and behavior of widgets using the styling API, which supports theming with classes. You can also install third-party themes.
- **Transitions and Animations**: Floem supports both transitions and animations. Transitions, like css transitions, can animate any property that can be interpolated and can be applied alongside other styles, including in classes.
    Floem also supports full keyframe animations that build on the ergonomics of the style system. In both transitions and animations, Floem supports easing with spring functions.
- **Element inspector**: Inspired by your browser's developer tools, Floem provides a [diagnostic tool](docs/img/inspector.jpg) to debug your layout.
- **Global themes**: Support for light and dark themes, a built-in design system, and an easy way to declare your own
- **Localization**: With the feature `localization`, which is off by default, Floem supports localizations via the [Fluent](https://github.com/projectfluent/fluent-rs) crate, with fallbacks, switching the language at runtime, or another language for a part of your app

To sample Floem's capabilities, check out the repo and run the [widget gallery](examples/widget-gallery/src/main.rs) example with cargo.


<img src="docs/img/widget-gallery-dark.jpg" width="900"/>

<details>
    <summary>Light Mode</summary>

<img src="docs/img/widget-gallery-light.jpg" width="900"/>
</details>




<img src="docs/img/inspector.jpg" width="900"/>

To help you master Floem, we provide [documentation](https://docs.rs/floem) and [code examples](examples/).

## Contributions

<a href="https://ws.lap.dev/#https://github.com/lapce/floem" target="_blank">
      <img src="https://lap.dev/images/open-in-lapdev.svg?version=8" alt="Open in Lapdev">
</a>

[Lapdev](https://lap.dev/), developed by the Lapce team, is a cloud dev env service similar to GitHub Codespaces. By clicking the button above, you'll be taken to a fully set up Floem dev env where you can browse the code and start developing. All dependencies are pre-installed, so you can get straight to code.

[Contributions welcome!](CONTRIBUTING.md) If you'd like to improve how Floem works and fix things, feel free to open an issue or submit a PR. If you'd like a conversation with Floem devs, you can join in the #floem channel on this [Discord](https://discord.gg/RB6cRYerXX).
