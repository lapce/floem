//! Starts floem_mcp over a small app and prints what an MCP client needs to connect.

use floem::prelude::*;
use floem::views::{Button, TextInput};

fn app_view() -> impl IntoView {
    let presses = RwSignal::new(0);
    let text = RwSignal::new(String::new());
    Stack::new()
        .children((
            Button::new()
                .children("Press")
                .action(move || presses.update(|n| *n += 1))
                .style(|s| s.size(160.0, 60.0)),
            Label::new(move || format!("presses {}", presses.get())),
            TextInput::new(text)
                .placeholder("Type here")
                .style(|s| s.width(200.0)),
            Button::new()
                .children("Open window")
                .action(|| floem::new_window(|_| app_view(), None)),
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
    floem::launch(app_view);
    drop(server);
}
