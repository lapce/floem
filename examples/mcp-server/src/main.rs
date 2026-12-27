//! Starts floem_mcp over a small app and prints what an MCP client needs to connect.

use floem::event::listener;
use floem::prelude::*;
use floem::ui_events::pointer::PointerButton;
use floem::views::{Button, TextInput};

fn app_view() -> impl IntoView {
    let presses = RwSignal::new(0);
    let middle = RwSignal::new((0, 0));
    let text = RwSignal::new(String::new());
    Stack::new()
        .children((
            Button::new()
                .children("Press")
                .on_click(move |_| presses.update(|n| *n += 1))
                .on_event_cont(listener::PointerDown, move |_, e| {
                    if e.button == Some(PointerButton::Auxiliary) {
                        middle.update(|(down, _)| *down += 1);
                    }
                })
                .on_event_cont(listener::PointerUp, move |_, e| {
                    if e.button == Some(PointerButton::Auxiliary) {
                        middle.update(|(_, up)| *up += 1);
                    }
                })
                .style(|s| s.size(160.0, 60.0)),
            Label::new(move || format!("presses {}", presses.get())),
            Label::new(move || {
                let (down, up) = middle.get();
                format!("middle down {down} up {up}")
            }),
            TextInput::new_rw(text)
                .placeholder("Type here")
                .style(|s| s.width(200.0)),
            Button::new()
                .children("Open window")
                .on_click(|_| Window::open(|_| app_view(), None)),
        ))
        .style(|s| s.flex_col().gap(16.0).padding(24.0))
}

fn main() {
    let server = floem_mcp::start(floem_mcp::Config::default()).expect("the MCP server starts");
    println!("url: {}", server.url());
    println!("token: {}", server.token());
    println!(
        r#"client config: {{"mcpServers": {{"floem-app": {{"type": "http", "url": "{}", "headers": {{"Authorization": "Bearer {}"}}}}}}}}"#,
        server.url(),
        server.token()
    );
    Application::launch(app_view);
    drop(server);
}
