# floem_mcp

An [MCP](https://modelcontextprotocol.io) server that lets an agent read and drive a running
[Floem](https://github.com/lapce/floem) app: list its windows, read their contents, click, type
and take screenshots.

```rust,no_run
let server = floem_mcp::start(floem_mcp::Config::default()).expect("the MCP server starts");
println!("MCP server at {} with token {}", server.url(), server.token());
floem::Application::launch(|| "Hello");
drop(server);
```

It runs only if the app starts it, listens on `127.0.0.1` alone, and refuses a request without
its token. The crate's documentation lists the tools.
