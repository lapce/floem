//! In its own test binary: it installs the process's global tracing subscriber.

#[path = "support/common.rs"]
mod common;

use std::fmt::Write;
use std::sync::{Arc, Mutex};

use floem::headless::{HeadlessHarness, TestRoot};
use floem::prelude::*;
use floem::views::{Button, TextInput};
use floem_mcp::Config;
use serde_json::json;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

use common::{Endpoint, call, drive, node};

/// Every event and span field, as text.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<String>>);

struct Fields<'a>(&'a mut String);

impl Visit for Fields<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = writeln!(self.0, "{}={:?}", field.name(), value);
    }
}

impl<S: Subscriber> Layer<S> for Capture {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut text = self.0.lock().unwrap();
        let _ = writeln!(text, "event {}", event.metadata().target());
        event.record(&mut Fields(&mut text));
    }

    fn on_new_span(&self, attrs: &Attributes<'_>, _: &Id, _: Context<'_, S>) {
        let mut text = self.0.lock().unwrap();
        let _ = writeln!(text, "span {}", attrs.metadata().name());
        attrs.record(&mut Fields(&mut text));
    }

    fn on_record(&self, _: &Id, values: &Record<'_>, _: Context<'_, S>) {
        values.record(&mut Fields(&mut self.0.lock().unwrap()));
    }
}

#[test]
fn the_token_never_reaches_a_tracing_event_through_every_tool() {
    let capture = Capture::default();
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(capture.clone()))
        .unwrap();

    let root = TestRoot::new();
    let text = RwSignal::new(String::new());
    let input = TextInput::new_rw(text).style(|s| s.width(200.0));
    let button = Button::new()
        .children("Press")
        .style(|s| s.size(80.0, 30.0));
    let (input_id, button_id) = (input.id(), button.id());
    let mut harness = HeadlessHarness::new_with_size(
        root,
        Stack::new()
            .children((button, input))
            .style(|s| s.flex_col()),
        300.0,
        200.0,
    );
    let server = floem_mcp::start_with(harness.automation_handle(), Config::default()).unwrap();
    let endpoint = Endpoint::of(&server);
    let token = endpoint.token.clone();
    let (button, input) = (node(button_id), node(input_id));

    drive(&mut harness, &endpoint, move |endpoint| async move {
        for authorization in [
            format!("Bearer {}", endpoint.token),
            format!("Bearer {}x", endpoint.token),
        ] {
            reqwest::Client::new()
                .post(&endpoint.url)
                .header("authorization", authorization)
                .header("origin", "https://example.com")
                .body("{}")
                .send()
                .await
                .unwrap();
        }
        let client = endpoint.connect().await;
        for (tool, arguments) in [
            ("list_windows", json!({})),
            ("snapshot", json!({})),
            ("click", json!({ "node": button })),
            ("focus", json!({ "node": input })),
            ("type_text", json!({ "text": "typed" })),
            ("set_value", json!({ "node": input, "value": "set" })),
            ("press_key", json!({ "key": "Enter" })),
            ("scroll_into_view", json!({ "node": button })),
            (
                "perform_action",
                json!({ "node": button, "action": "Click" }),
            ),
            ("click_at", json!({ "x": 10, "y": 10 })),
            ("screenshot", json!({})),
            ("snapshot", json!({ "window": 1 })),
        ] {
            call(&client, tool, arguments).await;
        }
        let _ = client.cancel().await;
    });
    drop(server);

    let captured = capture.0.lock().unwrap().clone();
    assert!(
        captured.contains("event rmcp"),
        "rmcp's events were not captured, so the check saw nothing:\n{captured}"
    );
    assert!(
        !captured.contains(&token),
        "the token was traced:\n{captured}"
    );
}
