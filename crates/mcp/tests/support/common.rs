#![allow(dead_code)]

use std::collections::HashMap;
use std::future::Future;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use floem::accesskit::{Affine, Node, NodeId, Rect, TreeUpdate};
use floem::headless::HeadlessHarness;
use floem_mcp::McpServer;
use rmcp::model::{CallToolRequestParams, CallToolResult, ClientConfig};
use rmcp::service::RunningService;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::common::client_side_sse::NeverRetry;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};

/// Where a client reaches the server under test.
#[derive(Clone)]
pub struct Endpoint {
    pub url: String,
    pub token: String,
}

impl Endpoint {
    pub fn of(server: &McpServer) -> Self {
        Self {
            url: server.url().to_string(),
            token: server.token().to_string(),
        }
    }

    pub async fn connect(&self) -> RunningService<RoleClient, ClientConfig> {
        self.connect_with(self.config()).await
    }

    /// A client that reports a broken stream instead of reconnecting.
    pub async fn connect_without_retry(&self) -> RunningService<RoleClient, ClientConfig> {
        let mut config = self.config();
        config.retry_config = std::sync::Arc::new(NeverRetry::default());
        self.connect_with(config).await
    }

    fn config(&self) -> StreamableHttpClientTransportConfig {
        StreamableHttpClientTransportConfig::with_uri(self.url.clone())
            .auth_header(self.token.clone())
    }

    async fn connect_with(
        &self,
        config: StreamableHttpClientTransportConfig,
    ) -> RunningService<RoleClient, ClientConfig> {
        let transport = StreamableHttpClientTransport::with_client(reqwest::Client::new(), config);
        ClientConfig::default()
            .serve(transport)
            .await
            .expect("the client initialises")
    }
}

/// Runs `client` on its own thread with its own runtime while this thread serves the harness's
/// automation handle, as an app's event loop would. Panics after 20 s.
pub fn drive<T, F, Fut>(harness: &mut HeadlessHarness, endpoint: &Endpoint, client: F) -> T
where
    T: Send + 'static,
    F: FnOnce(Endpoint) -> Fut + Send + 'static,
    Fut: Future<Output = T>,
{
    let endpoint = endpoint.clone();
    let (done, result) = mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _ = done.send(runtime.block_on(client(endpoint)));
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        harness.serve_automation();
        match result.try_recv() {
            Ok(value) => return value,
            Err(mpsc::TryRecvError::Disconnected) => panic!("the client thread panicked"),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        assert!(
            Instant::now() < deadline,
            "the client did not finish in 20 s"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

pub async fn call(
    client: &RunningService<RoleClient, ClientConfig>,
    tool: &str,
    arguments: Value,
) -> CallToolResult {
    let Value::Object(arguments) = arguments else {
        panic!("arguments must be an object: {arguments}");
    };
    client
        .call_tool(CallToolRequestParams::new(tool.to_string()).with_arguments(arguments))
        .await
        .unwrap_or_else(|error| panic!("{tool} failed at the protocol level: {error}"))
}

/// Calls each tool in `calls` on one connection and returns their results in order.
pub fn call_all(
    harness: &mut HeadlessHarness,
    endpoint: &Endpoint,
    calls: Vec<(&'static str, Value)>,
) -> Vec<CallToolResult> {
    drive(harness, endpoint, move |endpoint| async move {
        let client = endpoint.connect().await;
        let mut results = Vec::new();
        for (tool, arguments) in calls {
            results.push(call(&client, tool, arguments).await);
        }
        let _ = client.cancel().await;
        results
    })
}

pub fn call_one(
    harness: &mut HeadlessHarness,
    endpoint: &Endpoint,
    tool: &'static str,
    arguments: Value,
) -> CallToolResult {
    call_all(harness, endpoint, vec![(tool, arguments)]).remove(0)
}

/// The result's text, panicking with it if the tool failed.
pub fn ok_text(result: &CallToolResult) -> String {
    let text = text(result);
    assert_ne!(result.is_error, Some(true), "the tool failed: {text}");
    text
}

/// The result's text, panicking if the tool succeeded.
pub fn error_text(result: &CallToolResult) -> String {
    let text = text(result);
    assert_eq!(result.is_error, Some(true), "the tool succeeded: {text}");
    text
}

pub fn text(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|content| content.as_text().map(|text| text.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn node(id: floem::ViewId) -> Value {
    json!(id.accesskit_id().0)
}

/// The bounds of node `id` in window logical coordinates: its own bounds through its own and its
/// ancestors' transforms, up to and not including the root's.
pub fn composed_bounds(update: &TreeUpdate, id: NodeId) -> Option<Rect> {
    let root = update.tree.as_ref().expect("a full update").root;
    let nodes: HashMap<NodeId, &Node> = update.nodes.iter().map(|(id, n)| (*id, n)).collect();
    let mut parents = HashMap::new();
    for (parent, node) in &update.nodes {
        for child in node.children() {
            parents.insert(*child, *parent);
        }
    }
    let bounds = nodes.get(&id)?.bounds()?;
    let mut transform = Affine::IDENTITY;
    let mut current = id;
    while current != root {
        if let Some(own) = nodes[&current].transform() {
            transform = *own * transform;
        }
        current = *parents.get(&current)?;
    }
    Some(transform.transform_rect_bbox(bounds))
}
