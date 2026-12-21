#[path = "support/common.rs"]
mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use base64::Engine;
use floem::accesskit::{Role, Toggled};
use floem::event::KeyEvent;
use floem::event::listener;
use floem::headless::{HeadlessHarness, TestRoot};
use floem::prelude::*;
use floem::ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
use floem::unit::Pct;
use floem::views::slider::Slider;
use floem::views::{Button, Scroll, TextInput};
use floem_mcp::{Config, McpServer};
use reqwest::header::{AUTHORIZATION, HOST, ORIGIN};
use serde_json::{Value, json};

use common::{Endpoint, call_all, call_one, composed_bounds, drive, error_text, node, ok_text};

fn serve(harness: &HeadlessHarness) -> (McpServer, Endpoint) {
    let server = floem_mcp::start_with(harness.automation_handle(), Config::default())
        .expect("the server starts");
    let endpoint = Endpoint::of(&server);
    (server, endpoint)
}

fn plain_harness() -> HeadlessHarness {
    let root = TestRoot::new();
    HeadlessHarness::new_with_size(root, Empty::new(), 300.0, 200.0)
}

const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#;

/// Posts an initialize request with `headers` and returns the status code.
fn post_status(
    harness: &mut HeadlessHarness,
    endpoint: &Endpoint,
    headers: Vec<(reqwest::header::HeaderName, String)>,
) -> u16 {
    drive(harness, endpoint, move |endpoint| async move {
        let mut request = reqwest::Client::new()
            .post(&endpoint.url)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(INITIALIZE);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        request
            .send()
            .await
            .expect("the request is answered")
            .status()
            .as_u16()
    })
}

#[test]
fn a_request_without_the_token_or_with_a_wrong_one_is_refused_with_401() {
    let mut harness = plain_harness();
    let (_server, endpoint) = serve(&harness);
    let bearer = |token: &str| (AUTHORIZATION, format!("Bearer {token}"));

    assert_eq!(
        post_status(&mut harness, &endpoint, vec![]),
        401,
        "no token"
    );
    let wrong = format!("{}x", endpoint.token);
    assert_eq!(
        post_status(&mut harness, &endpoint, vec![bearer(&wrong)]),
        401,
        "a wrong token"
    );
    assert_eq!(
        post_status(
            &mut harness,
            &endpoint,
            vec![(AUTHORIZATION, endpoint.token.clone())]
        ),
        401,
        "the token without the Bearer scheme"
    );
    assert_eq!(
        post_status(&mut harness, &endpoint, vec![bearer(&endpoint.token)]),
        200,
        "the token"
    );
}

#[test]
fn a_foreign_host_or_any_origin_is_refused_with_403() {
    let mut harness = plain_harness();
    let (_server, endpoint) = serve(&harness);
    let port = endpoint
        .url
        .split(':')
        .nth(2)
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .to_string();
    let bearer = (AUTHORIZATION, format!("Bearer {}", endpoint.token));

    for host in [
        "example.com".to_string(),
        format!("example.com:{port}"),
        format!("127.0.0.2:{port}"),
    ] {
        assert_eq!(
            post_status(
                &mut harness,
                &endpoint,
                vec![bearer.clone(), (HOST, host.clone())]
            ),
            403,
            "Host {host}"
        );
    }
    assert_eq!(
        post_status(
            &mut harness,
            &endpoint,
            vec![bearer.clone(), (HOST, format!("localhost:{port}"))]
        ),
        200,
        "Host localhost with the port"
    );
    for origin in [
        format!("http://127.0.0.1:{port}"),
        "null".to_string(),
        "https://example.com".to_string(),
    ] {
        assert_eq!(
            post_status(
                &mut harness,
                &endpoint,
                vec![bearer.clone(), (ORIGIN, origin.clone())]
            ),
            403,
            "Origin {origin}"
        );
    }
}

#[test]
fn the_server_listens_on_loopback() {
    let harness = plain_harness();
    let (server, _endpoint) = serve(&harness);
    let url = server.url();
    assert!(url.starts_with("http://127.0.0.1:"), "url {url}");
    assert!(url.ends_with("/mcp"), "url {url}");
}

#[test]
fn generated_tokens_differ_and_hold_32_random_bytes() {
    let harness = plain_harness();
    let (first, _) = serve(&harness);
    let (second, _) = serve(&harness);
    for token in [first.token(), second.token()] {
        assert_eq!(token.len(), 64, "32 bytes as hex: {token}");
        assert!(token.bytes().all(|b| b.is_ascii_hexdigit()), "hex: {token}");
    }
    assert_ne!(first.token(), second.token());
}

#[test]
fn a_supplied_token_is_the_one_required() {
    let mut harness = plain_harness();
    let server = floem_mcp::start_with(
        harness.automation_handle(),
        Config {
            token: Some("supplied-token".to_string()),
            ..Config::default()
        },
    )
    .unwrap();
    assert_eq!(server.token(), "supplied-token");
    let endpoint = Endpoint::of(&server);
    let windows = call_one(&mut harness, &endpoint, "list_windows", json!({}));
    ok_text(&windows);
}

#[test]
fn list_windows_gives_each_windows_id_title_size_scale_and_focus() {
    let mut harness = plain_harness();
    harness.set_scale(2.0);
    let (_server, endpoint) = serve(&harness);
    let result = call_one(&mut harness, &endpoint, "list_windows", json!({}));
    let windows: Value = serde_json::from_str(&ok_text(&result)).unwrap();
    assert_eq!(
        windows,
        json!([{
            "id": harness.window_id().into_raw(),
            "title": "",
            "width": 300.0,
            "height": 200.0,
            "scale": 2.0,
            "focused": true,
        }])
    );
}

#[test]
fn without_a_window_id_the_only_window_is_used_and_an_unknown_id_fails() {
    let mut harness = plain_harness();
    let (_server, endpoint) = serve(&harness);
    let unknown = harness.window_id().into_raw() + 1;
    let results = call_all(
        &mut harness,
        &endpoint,
        vec![
            ("snapshot", json!({})),
            ("snapshot", json!({ "window": unknown })),
        ],
    );
    assert!(
        ok_text(&results[0]).starts_with("Window #"),
        "{}",
        ok_text(&results[0])
    );
    let error = error_text(&results[1]);
    assert!(error.contains(&unknown.to_string()), "{error}");
    assert!(
        error.contains(&harness.window_id().into_raw().to_string()),
        "the error lists the windows: {error}"
    );
}

#[test]
fn snapshot_is_the_outline_a_screen_reader_sees() {
    let root = TestRoot::new();
    let title = Label::new("Title").style(|s| s.size(100.0, 20.0));
    let ok = Button::new().children("OK").style(|s| s.size(80.0, 30.0));
    let off = Label::new("Off").style(|s| s.size(100.0, 20.0).set_disabled(true));
    let check = Empty::new()
        .semantics(|n| {
            n.set_role(Role::CheckBox);
            n.set_toggled(Toggled::True);
        })
        .style(|s| s.size(20.0, 20.0));
    let combo = Empty::new()
        .semantics(|n| {
            n.set_role(Role::ComboBox);
            n.set_label("Pick");
            n.set_expanded(true);
        })
        .style(|s| s.size(60.0, 20.0));
    let tab = Empty::new()
        .semantics(|n| {
            n.set_role(Role::Tab);
            n.set_label("One \"1\"");
            n.set_selected(true);
        })
        .style(|s| s.size(40.0, 20.0));
    let rows: Vec<_> = ["row 1", "row 2", "row 3"]
        .into_iter()
        .map(|text| Label::new(text).style(|s| s.size(100.0, 20.0)))
        .collect();
    let row_ids: Vec<_> = rows.iter().map(|row| row.id()).collect();
    let scroll = Scroll::new(Stack::vertical().children(rows)).style(|s| s.size(100.0, 30.0));
    let ids = [
        title.id(),
        ok.id(),
        off.id(),
        check.id(),
        combo.id(),
        tab.id(),
        scroll.id(),
    ];
    let ok_id = ok.id();
    let view = Stack::new()
        .children((title, ok, off, check, combo, tab, scroll))
        .style(|s| s.flex_col());
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    ok_id.request_focus();
    harness.rebuild();
    let (_server, endpoint) = serve(&harness);

    let result = call_one(&mut harness, &endpoint, "snapshot", json!({}));
    let snapshot = ok_text(&result);
    let id = |view: floem::ViewId| view.accesskit_id().0;
    let ok_label = ok_id.children()[0];
    let expected = [
        format!("Window #{} @0,0 300x200", id(harness.root_id())),
        format!("  Label value=\"Title\" #{} @0,0 100x20", id(ids[0])),
        format!("  Button \"OK\" focused #{} @0,20 80x30", id(ids[1])),
        format!("    Label value=\"OK\" #{} @", id(ok_label)),
        format!(
            "  Label value=\"Off\" disabled #{} @0,50 100x20",
            id(ids[2])
        ),
        format!("  CheckBox checked #{} @0,70 20x20", id(ids[3])),
        format!("  ComboBox \"Pick\" expanded #{} @0,90 60x20", id(ids[4])),
        format!(
            "  Tab \"One \\\"1\\\"\" selected #{} @0,110 40x20",
            id(ids[5])
        ),
        format!("  ScrollView #{} @0,130 100x30", id(ids[6])),
        format!(
            "    Label value=\"row 1\" #{} @0,130 100x20",
            id(row_ids[0])
        ),
        format!(
            "    Label value=\"row 2\" #{} @0,150 100x20",
            id(row_ids[1])
        ),
        format!(
            "    Label value=\"row 3\" offscreen #{} @0,170 100x20",
            id(row_ids[2])
        ),
    ];
    let lines: Vec<&str> = snapshot.lines().collect();
    assert_eq!(lines.len(), expected.len(), "snapshot:\n{snapshot}");
    for (line, expected) in lines.iter().zip(&expected) {
        if expected.ends_with('@') {
            assert!(
                line.starts_with(expected.as_str()),
                "{line:?} vs {expected:?}\n{snapshot}"
            );
        } else {
            assert_eq!(*line, expected, "snapshot:\n{snapshot}");
        }
    }
}

#[test]
fn snapshot_writes_a_description_after_the_value_and_collapsed_beside_expanded() {
    let root = TestRoot::new();
    let node = |role, label: &'static str, setup: fn(&mut floem::accesskit::Node)| {
        Empty::new()
            .semantics(move |n| {
                n.set_role(role);
                n.set_label(label);
                setup(n);
            })
            .style(|s| s.size(40.0, 20.0))
    };
    let described = Empty::new()
        .semantics(|n| {
            n.set_role(Role::TextInput);
            n.set_label("Name");
            n.set_value("Ada");
            n.set_description("Your \"full\"\nname");
        })
        .style(|s| s.size(40.0, 20.0));
    let collapsed = node(Role::TreeItem, "src", |n| n.set_expanded(false));
    let expanded = node(Role::TreeItem, "docs", |n| n.set_expanded(true));
    let unset = node(Role::TreeItem, "README", |_| {});
    let ids = [described.id(), collapsed.id(), expanded.id(), unset.id()];
    let view = Stack::new()
        .children((described, collapsed, expanded, unset))
        .style(|s| s.flex_col());
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    let (_server, endpoint) = serve(&harness);

    let snapshot = ok_text(&call_one(&mut harness, &endpoint, "snapshot", json!({})));
    let id = |view: floem::ViewId| view.accesskit_id().0;
    let expected = [
        format!("Window #{} @0,0 300x200", id(harness.root_id())),
        format!(
            "  TextInput \"Name\" value=\"Ada\" description=\"Your \\\"full\\\"\\nname\" #{} @0,0 40x20",
            id(ids[0])
        ),
        format!("  TreeItem \"src\" collapsed #{} @0,20 40x20", id(ids[1])),
        format!("  TreeItem \"docs\" expanded #{} @0,40 40x20", id(ids[2])),
        format!("  TreeItem \"README\" #{} @0,60 40x20", id(ids[3])),
    ];
    assert_eq!(
        snapshot.lines().collect::<Vec<_>>(),
        expected,
        "snapshot:\n{snapshot}"
    );
}

#[test]
fn a_focused_view_with_no_role_of_its_own_shows_in_the_snapshot_as_focused() {
    let root = TestRoot::new();
    let plain = Empty::new().style(|s| s.size(40.0, 20.0).focusable());
    let plain_id = plain.id();
    let view = Stack::new()
        .children((Label::new("Name"), plain))
        .style(|s| s.flex_col());
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    plain_id.request_focus();
    harness.rebuild();
    let (_server, endpoint) = serve(&harness);

    let snapshot = ok_text(&call_one(&mut harness, &endpoint, "snapshot", json!({})));
    let line = format!(
        "  GenericContainer focused #{} @0,",
        plain_id.accesskit_id().0
    );
    assert!(
        snapshot.lines().any(|l| l.starts_with(&line)),
        "{line:?} in\n{snapshot}"
    );
}

/// A button that counts its presses and a label that shows the count.
fn counter() -> (impl IntoView, floem::ViewId) {
    counter_styled(false)
}

/// [`counter`], its button without the theme's background transition when `still`.
fn counter_styled(still: bool) -> (impl IntoView, floem::ViewId) {
    let presses = RwSignal::new(0);
    let button = Button::new()
        .children("Press")
        .action(move || presses.update(|n| *n += 1))
        .style(move |s| {
            let s = s.size(80.0, 30.0);
            if still {
                s.transition(
                    floem::style::Background,
                    floem::style::Transition::linear(Duration::ZERO),
                )
            } else {
                s
            }
        });
    let button_id = button.id();
    let view = Stack::new()
        .children((
            button,
            Label::new(move || format!("presses {}", presses.get())),
        ))
        .style(|s| s.flex_col());
    (view, button_id)
}

#[test]
fn click_runs_a_button_and_the_reply_shows_it() {
    let root = TestRoot::new();
    let (view, button) = counter();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    let (_server, endpoint) = serve(&harness);
    let reply = ok_text(&call_one(
        &mut harness,
        &endpoint,
        "click",
        json!({ "node": node(button) }),
    ));
    assert!(reply.contains("Label value=\"presses 1\""), "{reply}");
}

#[test]
fn click_at_the_centre_of_a_nodes_bounds_hits_it_at_scale_two() {
    let root = TestRoot::new();
    let (view, button) = counter();
    let view = Stack::new()
        .children((view,))
        .style(|s| s.padding(20.0).padding_left(70.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    harness.set_scale(2.0);
    harness.rebuild();
    let bounds = composed_bounds(
        &floem::accessibility::tree_update(harness.root_id()),
        button.accesskit_id(),
    )
    .expect("the button's bounds");
    let (_server, endpoint) = serve(&harness);
    let reply = ok_text(&call_one(
        &mut harness,
        &endpoint,
        "click_at",
        json!({ "x": (bounds.x0 + bounds.x1) / 2.0, "y": (bounds.y0 + bounds.y1) / 2.0 }),
    ));
    assert!(reply.contains("Label value=\"presses 1\""), "{reply}");
}

#[test]
fn press_key_enter_runs_the_focused_button() {
    let root = TestRoot::new();
    let (view, button) = counter();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    button.request_focus();
    harness.rebuild();
    let (_server, endpoint) = serve(&harness);
    let reply = ok_text(&call_one(
        &mut harness,
        &endpoint,
        "press_key",
        json!({ "key": "Enter" }),
    ));
    assert!(reply.contains("Label value=\"presses 1\""), "{reply}");
}

#[test]
fn press_key_sends_the_key_its_us_layout_code_and_the_modifiers() {
    let root = TestRoot::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0).focusable())
        .on_event_stop(listener::KeyDown, move |_, e: &KeyEvent| {
            record
                .borrow_mut()
                .push((e.key.clone(), e.code, e.modifiers));
        });
    let view_id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    view_id.request_focus();
    harness.rebuild();
    let (_server, endpoint) = serve(&harness);
    let results = call_all(
        &mut harness,
        &endpoint,
        vec![
            (
                "press_key",
                json!({ "key": "a", "modifiers": ["ctrl", "shift"] }),
            ),
            ("press_key", json!({ "key": "ArrowDown" })),
            (
                "press_key",
                json!({ "key": "Tab", "modifiers": ["alt", "meta"] }),
            ),
            ("press_key", json!({ "key": "!" })),
        ],
    );
    for result in &results {
        ok_text(result);
    }
    assert_eq!(
        *seen.borrow(),
        vec![
            (
                Key::Character("a".into()),
                Code::KeyA,
                Modifiers::CONTROL | Modifiers::SHIFT
            ),
            (
                Key::Named(NamedKey::ArrowDown),
                Code::ArrowDown,
                Modifiers::empty()
            ),
            (
                Key::Named(NamedKey::Tab),
                Code::Tab,
                Modifiers::ALT | Modifiers::META
            ),
            (Key::Character("!".into()), Code::Digit1, Modifiers::empty()),
        ]
    );
}

#[test]
fn press_key_with_an_unknown_modifier_fails() {
    let mut harness = plain_harness();
    let (_server, endpoint) = serve(&harness);
    let result = call_one(
        &mut harness,
        &endpoint,
        "press_key",
        json!({ "key": "a", "modifiers": ["hyper"] }),
    );
    assert!(error_text(&result).contains("hyper"));
}

#[test]
fn press_key_with_a_code_types_it_on_the_layout_and_os() {
    let root = TestRoot::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0).focusable())
        .on_event_stop(listener::KeyDown, move |_, e: &KeyEvent| {
            record
                .borrow_mut()
                .push((e.key.clone(), e.code, e.modifiers, e.dead_char));
        });
    let view_id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    view_id.request_focus();
    harness.rebuild();
    let (_server, endpoint) = serve(&harness);
    let results = call_all(
        &mut harness,
        &endpoint,
        vec![
            (
                "press_key",
                json!({ "code": "Digit7", "layout": "de", "os": "linux", "modifiers": ["ctrl", "shift"] }),
            ),
            (
                "press_key",
                json!({ "code": "Backquote", "layout": "de", "os": "windows" }),
            ),
            (
                "press_key",
                json!({ "code": "KeyA", "layout": "de", "os": "windows" }),
            ),
            (
                "press_key",
                json!({ "code": "Digit8", "layout": "de", "os": "macos", "modifiers": ["alt"] }),
            ),
            (
                "press_key",
                json!({ "code": "KeyQ", "layout": "de", "os": "linux", "modifiers": ["altgr"] }),
            ),
            ("press_key", json!({ "code": "KeyA", "os": "linux" })),
        ],
    );
    for result in &results {
        ok_text(result);
    }
    let character = |c: &str| Key::Character(c.into());
    assert_eq!(
        *seen.borrow(),
        vec![
            (
                character("/"),
                Code::Digit7,
                Modifiers::CONTROL | Modifiers::SHIFT,
                None
            ),
            (
                Key::Named(NamedKey::Dead),
                Code::Backquote,
                Modifiers::empty(),
                Some('^')
            ),
            (character("â"), Code::KeyA, Modifiers::empty(), None),
            (character("{"), Code::Digit8, Modifiers::ALT, None),
            (character("@"), Code::KeyQ, Modifiers::empty(), None),
            (character("a"), Code::KeyA, Modifiers::empty(), None),
        ]
    );
}

#[test]
fn press_key_rejects_a_bad_code_layout_os_or_mix() {
    let mut harness = plain_harness();
    let (_server, endpoint) = serve(&harness);
    for (args, mentions) in [
        (json!({ "code": "NoSuchKey" }), "NoSuchKey"),
        (json!({ "code": "KeyA", "layout": "xx" }), "xx"),
        (json!({ "code": "KeyA", "os": "beos" }), "beos"),
        (json!({ "key": "a", "code": "KeyA" }), "not both"),
        (json!({ "key": "a", "layout": "de" }), "with code"),
        (json!({}), "key or code"),
    ] {
        let result = call_one(&mut harness, &endpoint, "press_key", args.clone());
        assert!(
            error_text(&result).contains(mentions),
            "{args}: {}",
            error_text(&result)
        );
    }
}

#[test]
fn focus_and_type_text_reach_a_text_input() {
    let root = TestRoot::new();
    let text = RwSignal::new(String::new());
    let input = TextInput::new(text).style(|s| s.width(200.0));
    let input_id = input.id();
    let mut harness = HeadlessHarness::new_with_size(root, input, 300.0, 200.0);
    let (_server, endpoint) = serve(&harness);
    let results = call_all(
        &mut harness,
        &endpoint,
        vec![
            ("focus", json!({ "node": node(input_id) })),
            ("type_text", json!({ "text": "hi" })),
        ],
    );
    let marker = format!("#{}", input_id.accesskit_id().0);
    let line = |reply: &str| {
        reply
            .lines()
            .find(|line| line.contains(&marker))
            .unwrap_or_else(|| panic!("no line for the input in {reply}"))
            .to_string()
    };
    assert!(
        line(&ok_text(&results[0])).contains("focused"),
        "{}",
        ok_text(&results[0])
    );
    let typed = line(&ok_text(&results[1]));
    assert!(typed.contains("value=\"hi\""), "{typed}");
    assert_eq!(text.get_untracked(), "hi");
}

#[test]
fn set_value_sends_a_string_as_text_and_a_number_as_a_number() {
    let root = TestRoot::new();
    let text = RwSignal::new(String::new());
    let input = TextInput::new(text).style(|s| s.width(200.0));
    let input_id = input.id();
    let percent = RwSignal::new(Pct(20.0));
    let slider = Slider::new_rw(percent).style(|s| s.width(200.0));
    let slider_id = slider.id();
    let mut harness = HeadlessHarness::new_with_size(
        root,
        Stack::new()
            .children((input, slider))
            .style(|s| s.flex_col()),
        300.0,
        200.0,
    );
    let (_server, endpoint) = serve(&harness);
    let results = call_all(
        &mut harness,
        &endpoint,
        vec![
            (
                "set_value",
                json!({ "node": node(input_id), "value": "hello" }),
            ),
            (
                "set_value",
                json!({ "node": node(slider_id), "value": "40" }),
            ),
            ("set_value", json!({ "node": node(slider_id), "value": 40 })),
        ],
    );
    assert!(
        ok_text(&results[0]).contains("value=\"hello\""),
        "{}",
        ok_text(&results[0])
    );
    assert_eq!(text.get_untracked(), "hello");
    let slider_line = |reply: &str| {
        let marker = format!("#{}", slider_id.accesskit_id().0);
        reply
            .lines()
            .find(|line| line.contains(&marker))
            .unwrap()
            .to_string()
    };
    assert!(
        slider_line(&ok_text(&results[1])).contains("value=20 "),
        "{}",
        ok_text(&results[1])
    );
    assert!(
        slider_line(&ok_text(&results[2])).contains("value=40 "),
        "{}",
        ok_text(&results[2])
    );
    assert_eq!(percent.get_untracked(), Pct(40.0));
}

#[test]
fn perform_action_runs_any_accesskit_action_by_name() {
    let root = TestRoot::new();
    let percent = RwSignal::new(Pct(20.0));
    let slider = Slider::new_rw(percent).style(|s| s.width(200.0));
    let slider_id = slider.id();
    let mut harness = HeadlessHarness::new_with_size(root, slider, 300.0, 200.0);
    let (_server, endpoint) = serve(&harness);
    let results = call_all(
        &mut harness,
        &endpoint,
        vec![
            (
                "perform_action",
                json!({ "node": node(slider_id), "action": "Increment" }),
            ),
            (
                "perform_action",
                json!({ "node": node(slider_id), "action": "SetValue", "value": 75 }),
            ),
            (
                "perform_action",
                json!({ "node": node(slider_id), "action": "Fly" }),
            ),
        ],
    );
    assert!(
        ok_text(&results[0]).contains("value=30 "),
        "{}",
        ok_text(&results[0])
    );
    assert!(
        ok_text(&results[1]).contains("value=75 "),
        "{}",
        ok_text(&results[1])
    );
    assert!(error_text(&results[2]).contains("Fly"));
    assert_eq!(percent.get_untracked(), Pct(75.0));
}

#[test]
fn scroll_into_view_brings_a_scrolled_out_row_on_screen() {
    let root = TestRoot::new();
    let rows: Vec<_> = (0..6)
        .map(|i| Label::new(format!("row {i}")).style(|s| s.size(100.0, 20.0)))
        .collect();
    let last = rows[5].id();
    let view = Scroll::new(Stack::vertical().children(rows)).style(|s| s.size(100.0, 40.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    let (_server, endpoint) = serve(&harness);
    let marker = format!("#{}", last.accesskit_id().0);
    let results = call_all(
        &mut harness,
        &endpoint,
        vec![
            ("snapshot", json!({})),
            ("scroll_into_view", json!({ "node": node(last) })),
        ],
    );
    let line = |reply: &str| {
        reply
            .lines()
            .find(|line| line.contains(&marker))
            .unwrap()
            .to_string()
    };
    assert!(line(&ok_text(&results[0])).contains("offscreen"));
    assert!(
        !line(&ok_text(&results[1])).contains("offscreen"),
        "{}",
        ok_text(&results[1])
    );
}

#[test]
fn in_a_scrolled_list_snapshot_bounds_and_offscreen_marks_are_the_window_rects() {
    let root = TestRoot::new();
    let rows: Vec<_> = (0..5)
        .map(|i| Label::new(format!("row {i}")).style(|s| s.size(100.0, 20.0)))
        .collect();
    let row_ids: Vec<_> = rows.iter().map(|row| row.id()).collect();
    let scroll = Scroll::new(Stack::vertical().children(rows))
        .scroll_to(|| Some(floem::kurbo::Point::new(0.0, 25.0)))
        .style(|s| s.size(100.0, 30.0));
    let view = Stack::new()
        .children((Empty::new().style(|s| s.size(100.0, 10.0)), scroll))
        .style(|s| s.flex_col());
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    harness.rebuild();
    let (_server, endpoint) = serve(&harness);

    let snapshot = ok_text(&call_one(&mut harness, &endpoint, "snapshot", json!({})));
    let expected = [
        (-15.0, true),
        (5.0, false),
        (25.0, false),
        (45.0, true),
        (65.0, true),
    ];
    for (row, (y, offscreen)) in row_ids.iter().zip(expected) {
        let rect = row.get_visual_rect_no_clip();
        assert_eq!((rect.x0, rect.y0), (0.0, y), "the row's window rect");
        let marker = format!("#{}", row.accesskit_id().0);
        let line = snapshot
            .lines()
            .find(|line| line.contains(&marker))
            .unwrap_or_else(|| panic!("{marker} in\n{snapshot}"));
        assert!(
            line.ends_with(&format!("{marker} @0,{y} 100x20")),
            "{line:?}\n{snapshot}"
        );
        assert_eq!(line.contains("offscreen"), offscreen, "{line:?}");
    }
}

#[test]
fn an_action_on_a_disabled_or_removed_node_is_a_tool_error() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let (a, b) = (runs.clone(), runs.clone());
    let disabled = Empty::new()
        .action(move || a.set(a.get() + 1))
        .style(|s| s.size(40.0, 20.0).set_disabled(true));
    let removed = Empty::new()
        .action(move || b.set(b.get() + 1))
        .style(|s| s.size(40.0, 20.0));
    let (disabled_id, removed_id) = (disabled.id(), removed.id());
    let mut harness = HeadlessHarness::new_with_size(
        root,
        Stack::new().children((disabled, removed)),
        300.0,
        200.0,
    );
    removed_id.remove();
    harness.rebuild();
    let (_server, endpoint) = serve(&harness);
    let results = call_all(
        &mut harness,
        &endpoint,
        vec![
            ("click", json!({ "node": node(disabled_id) })),
            ("click", json!({ "node": node(removed_id) })),
        ],
    );
    for (result, id) in results.iter().zip([disabled_id, removed_id]) {
        let error = error_text(result);
        assert!(error.contains(&id.accesskit_id().0.to_string()), "{error}");
    }
    assert_eq!(runs.get(), 0);
}

#[test]
fn screenshot_in_the_headless_harness_is_a_png_of_the_physical_size() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, Empty::new(), 200.0, 100.0);
    harness.set_scale(2.0);
    let (_server, endpoint) = serve(&harness);
    let result = call_one(&mut harness, &endpoint, "screenshot", json!({}));
    let image = result
        .content
        .iter()
        .find_map(|content| content.as_image())
        .unwrap_or_else(|| panic!("no image: {}", common::text(&result)));
    assert_eq!(image.mime_type, "image/png");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&image.data)
        .expect("base64");
    let png = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).expect("a PNG");
    assert_eq!((png.width(), png.height()), (400, 200));
}

/// A harness showing [`counter_styled`], served, and the point at the middle of its button.
fn served_counter(still: bool) -> (HeadlessHarness, McpServer, Endpoint, (f64, f64)) {
    let root = TestRoot::new();
    let (view, button) = counter_styled(still);
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    harness.rebuild();
    let bounds = composed_bounds(
        &floem::accessibility::tree_update(harness.root_id()),
        button.accesskit_id(),
    )
    .expect("the button's bounds");
    let point = ((bounds.x0 + bounds.x1) / 2.0, (bounds.y0 + bounds.y1) / 2.0);
    let (server, endpoint) = serve(&harness);
    (harness, server, endpoint, point)
}

/// Clicks at `point` through the server and settles.
fn click_through_the_server(harness: &mut HeadlessHarness, endpoint: &Endpoint, point: (f64, f64)) {
    ok_text(&call_one(
        harness,
        endpoint,
        "click_at",
        json!({ "x": point.0, "y": point.1 }),
    ));
    ok_text(&call_one(harness, endpoint, "settle", json!({})));
}

/// The restyles of one press and release at `point` through the server, with one update pass
/// more while the button is held when `extra_pass`.
fn restyles_of_a_press(
    harness: &mut HeadlessHarness,
    endpoint: &Endpoint,
    point: (f64, f64),
    extra_pass: bool,
) -> u64 {
    harness.counts();
    let at = json!({ "x": point.0, "y": point.1 });
    ok_text(&call_one(harness, endpoint, "pointer_down", at.clone()));
    if extra_pass {
        harness.process_update_no_paint();
    }
    ok_text(&call_one(harness, endpoint, "pointer_up", at));
    ok_text(&call_one(harness, endpoint, "settle", json!({})));
    harness.counts().restyles
}

/// With the harness holding the clock, a background transition never ends, so every update
/// pass while it runs restyles the button. A click through the server is several requests, and
/// how they land across the harness's polls sets how many passes run while it does.
#[test]
fn an_update_pass_while_pressed_restyles_only_a_button_with_a_transition() {
    for (still, label) in [
        (false, "the theme's button"),
        (true, "the counts test's button"),
    ] {
        let (mut harness, _server, endpoint, point) = served_counter(still);
        // The first press also moves the pointer onto the button, which restyles it for hover.
        restyles_of_a_press(&mut harness, &endpoint, point, false);
        let without = restyles_of_a_press(&mut harness, &endpoint, point, false);
        let with = restyles_of_a_press(&mut harness, &endpoint, point, true);
        assert_eq!(
            with != without,
            !still,
            "{label}: {without} restyles, {with} with one update pass more while held"
        );
    }
}

#[test]
fn counts_gives_what_the_harness_reads_for_the_same_click() {
    let (mut harness, _server, endpoint, point) = served_counter(true);
    let click = |harness: &mut HeadlessHarness| click_through_the_server(harness, &endpoint, point);
    // The first click also moves the pointer onto the button, which restyles it for hover.
    click(&mut harness);
    harness.counts();

    click(&mut harness);
    let through_harness = harness.counts();
    assert!(through_harness.restyles > 0, "{through_harness:?}");

    click(&mut harness);
    let reply = ok_text(&call_one(&mut harness, &endpoint, "counts", json!({})));
    let counts: Value = serde_json::from_str(&reply).unwrap_or_else(|e| panic!("{e}: {reply}"));
    assert_eq!(
        counts,
        json!({
            "effect_runs": through_harness.effect_runs,
            "restyles": through_harness.restyles,
            "layouts": through_harness.layouts,
            "paints": through_harness.paints,
        })
    );
    let again = ok_text(&call_one(&mut harness, &endpoint, "counts", json!({})));
    assert_eq!(
        serde_json::from_str::<Value>(&again).unwrap(),
        json!({ "effect_runs": 0, "restyles": 0, "layouts": 0, "paints": 0 }),
        "a second read"
    );
}

#[test]
fn close_window_closes_the_window_and_a_later_call_finds_no_window() {
    let mut harness = plain_harness();
    let (_server, endpoint) = serve(&harness);
    let listed: Value = serde_json::from_str(&ok_text(&call_one(
        &mut harness,
        &endpoint,
        "list_windows",
        json!({}),
    )))
    .unwrap();
    let window = listed[0]["id"].as_u64().expect("a window id");
    let reply = ok_text(&call_one(
        &mut harness,
        &endpoint,
        "close_window",
        json!({}),
    ));
    assert_eq!(reply, "closed");
    assert!(harness.is_window_closed());
    let again = error_text(&call_one(
        &mut harness,
        &endpoint,
        "close_window",
        json!({ "window": window }),
    ));
    assert!(again.contains("no open window"), "{again}");
}

/// A 100 by 50 view that records each pointer press and release with its button.
fn pressed_buttons() -> (impl IntoView, Rc<RefCell<Vec<String>>>) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (downs, ups) = (seen.clone(), seen.clone());
    let view = Empty::new()
        .style(|s| s.size(100.0, 50.0))
        .on_event_cont(listener::PointerDown, move |_, e| {
            downs.borrow_mut().push(format!("down {:?}", e.button));
        })
        .on_event_cont(listener::PointerUp, move |_, e| {
            ups.borrow_mut().push(format!("up {:?}", e.button));
        });
    (view, seen)
}

#[test]
fn click_at_with_a_button_and_pointer_down_and_up_reach_the_view_with_that_button() {
    let root = TestRoot::new();
    let (view, seen) = pressed_buttons();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    let (_server, endpoint) = serve(&harness);
    ok_text(&call_one(
        &mut harness,
        &endpoint,
        "click_at",
        json!({ "x": 50, "y": 25, "button": "middle" }),
    ));
    assert_eq!(
        *seen.borrow(),
        ["down Some(Auxiliary)", "up Some(Auxiliary)"]
    );
    seen.borrow_mut().clear();

    ok_text(&call_one(
        &mut harness,
        &endpoint,
        "pointer_down",
        json!({ "x": 50, "y": 25, "button": "secondary" }),
    ));
    assert_eq!(*seen.borrow(), ["down Some(Secondary)"]);
    ok_text(&call_one(
        &mut harness,
        &endpoint,
        "pointer_up",
        json!({ "x": 50, "y": 25, "button": "secondary" }),
    ));
    assert_eq!(
        *seen.borrow(),
        ["down Some(Secondary)", "up Some(Secondary)"]
    );

    let error = error_text(&call_one(
        &mut harness,
        &endpoint,
        "click_at",
        json!({ "x": 50, "y": 25, "button": "fourth" }),
    ));
    assert!(error.contains("no button fourth"), "{error}");
    for accepted in ["primary", "middle", "secondary", "back", "forward"] {
        assert!(error.contains(accepted), "names {accepted}: {error}");
    }
}

#[test]
fn click_at_with_back_and_forward_reaches_the_view_as_those_buttons() {
    let root = TestRoot::new();
    let (view, seen) = pressed_buttons();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    let (_server, endpoint) = serve(&harness);
    for button in ["back", "forward"] {
        ok_text(&call_one(
            &mut harness,
            &endpoint,
            "click_at",
            json!({ "x": 50, "y": 25, "button": button }),
        ));
    }
    assert_eq!(
        *seen.borrow(),
        [
            "down Some(X1)",
            "up Some(X1)",
            "down Some(X2)",
            "up Some(X2)"
        ]
    );
}

/// A 100 by 50 view that records the modifiers held at each pointer press and release.
fn pressed_modifiers() -> (impl IntoView, Rc<RefCell<Vec<String>>>) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (downs, ups) = (seen.clone(), seen.clone());
    let view = Empty::new()
        .style(|s| s.size(100.0, 50.0))
        .on_event_cont(listener::PointerDown, move |_, e| {
            downs
                .borrow_mut()
                .push(format!("down {:?}", e.state.modifiers));
        })
        .on_event_cont(listener::PointerUp, move |_, e| {
            ups.borrow_mut().push(format!("up {:?}", e.state.modifiers));
        });
    (view, seen)
}

#[test]
fn the_pointer_tools_hold_the_modifiers_given_for_the_press_and_release() {
    use floem::ui_events::keyboard::Modifiers;
    let root = TestRoot::new();
    let (view, seen) = pressed_modifiers();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    let (_server, endpoint) = serve(&harness);
    let ctrl = Modifiers::CONTROL;
    let ctrl_shift = Modifiers::CONTROL | Modifiers::SHIFT;
    let none = Modifiers::empty();

    ok_text(&call_one(
        &mut harness,
        &endpoint,
        "click_at",
        json!({ "x": 50, "y": 25, "button": "middle", "modifiers": ["ctrl"] }),
    ));
    ok_text(&call_one(
        &mut harness,
        &endpoint,
        "click_at",
        json!({ "x": 50, "y": 25, "button": "middle" }),
    ));
    ok_text(&call_one(
        &mut harness,
        &endpoint,
        "pointer_down",
        json!({ "x": 50, "y": 25, "modifiers": ["ctrl", "shift"] }),
    ));
    ok_text(&call_one(
        &mut harness,
        &endpoint,
        "pointer_up",
        json!({ "x": 50, "y": 25, "modifiers": ["ctrl", "shift"] }),
    ));
    assert_eq!(
        *seen.borrow(),
        [
            format!("down {ctrl:?}"),
            format!("up {ctrl:?}"),
            format!("down {none:?}"),
            format!("up {none:?}"),
            format!("down {ctrl_shift:?}"),
            format!("up {ctrl_shift:?}"),
        ]
    );
}

#[test]
fn a_pointer_tool_with_an_unknown_modifier_fails_naming_the_accepted_ones() {
    let mut harness = plain_harness();
    let (_server, endpoint) = serve(&harness);
    for tool in ["click_at", "pointer_down", "pointer_up"] {
        let error = error_text(&call_one(
            &mut harness,
            &endpoint,
            tool,
            json!({ "x": 5, "y": 5, "modifiers": ["hyper"] }),
        ));
        assert!(
            error.contains("hyper") && error.contains("ctrl, shift, alt or meta"),
            "{tool}: {error}"
        );
    }
}

#[test]
fn close_window_answers_still_open_when_a_handler_keeps_the_window() {
    let root = TestRoot::new();
    let view = Empty::new()
        .on_event(listener::WindowCloseRequested, |cx, _| {
            cx.prevent_default();
            floem::event::EventPropagation::Continue
        })
        .style(|s| s.size_full());
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    let (_server, endpoint) = serve(&harness);
    let reply = ok_text(&call_one(
        &mut harness,
        &endpoint,
        "close_window",
        json!({}),
    ));
    assert_eq!(reply, "still open");
    assert!(!harness.is_window_closed());
}

#[test]
fn dropping_the_server_during_a_call_returns_at_once_and_the_call_fails() {
    let harness = plain_harness();
    let (server, endpoint) = serve(&harness);
    let (started, wait_for_start) = std::sync::mpsc::channel();
    let client = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let client = endpoint.connect_without_retry().await;
            started.send(()).unwrap();
            let arguments = json!({}).as_object().unwrap().clone();
            let call = client.call_tool(
                rmcp::model::CallToolRequestParams::new("snapshot").with_arguments(arguments),
            );
            tokio::time::timeout(Duration::from_secs(10), call).await
        })
    });
    wait_for_start.recv().unwrap();
    // The harness never serves, so the call stays in flight.
    std::thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    drop(server);
    assert!(
        start.elapsed() < Duration::from_millis(500),
        "drop took {:?}",
        start.elapsed()
    );
    let outcome = client
        .join()
        .unwrap()
        .expect("the call ends within 10 s of the drop");
    assert!(
        outcome.as_ref().is_err() || outcome.as_ref().is_ok_and(|r| r.is_error == Some(true)),
        "the call did not fail: {outcome:?}"
    );
    drop(harness);
}

#[test]
fn settle_waits_for_pending_work_and_replies_with_the_outline() {
    let root = TestRoot::new();
    let value = RwSignal::new(0);
    let view = Label::new(move || format!("value {}", value.get()));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    let (_server, endpoint) = serve(&harness);
    let send =
        floem::ext_event::create_ext_action(floem::reactive::Scope::new(), move |v| value.set(v));
    let guard = floem::settle::PendingWork::current().guard("sending the value");
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        send(4);
        drop(guard);
    });
    let reply = ok_text(&call_one(&mut harness, &endpoint, "settle", json!({})));
    assert!(reply.contains("Label value=\"value 4\""), "{reply}");
}

#[test]
fn settle_with_a_timeout_fails_naming_what_is_pending() {
    let mut harness = plain_harness();
    let (_server, endpoint) = serve(&harness);
    let _guard = floem::settle::PendingWork::current().guard("never done");
    let reply = error_text(&call_one(
        &mut harness,
        &endpoint,
        "settle",
        json!({ "timeout_ms": 50 }),
    ));
    assert!(reply.contains("guard \"never done\""), "{reply}");
}

/// Two effects that write each other's sources until the run limit skips one, raising one
/// `RunLimit` diagnostic.
fn run_past_the_limit() {
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let start = RwSignal::new(false);
    floem::reactive::Effect::new(move |_| {
        a.get();
        if start.get_untracked() {
            b.update(|v| *v += 1);
        }
    });
    floem::reactive::Effect::new(move |_| {
        b.get();
        if start.get_untracked() {
            a.update(|v| *v += 1);
        }
    });
    start.set(true);
    a.update(|v| *v += 1);
}

fn diagnostics(harness: &mut HeadlessHarness, endpoint: &Endpoint) -> Value {
    let reply = ok_text(&call_one(harness, endpoint, "diagnostics", json!({})));
    serde_json::from_str(&reply).unwrap_or_else(|e| panic!("{e}: {reply}"))
}

#[test]
fn diagnostics_returns_each_raised_since_the_last_read_once() {
    let mut harness = plain_harness();
    harness.expect_diagnostic(floem::diagnostics::DiagnosticKind::RunLimit);
    let (_server, endpoint) = serve(&harness);
    run_past_the_limit();
    let first = diagnostics(&mut harness, &endpoint);
    assert_eq!(first["dropped"], json!(0), "{first}");
    let list = first["diagnostics"].as_array().expect("a list");
    assert_eq!(list.len(), 1, "{first}");
    assert_eq!(list[0]["kind"], json!("RunLimit"), "{first}");
    assert!(
        list[0]["message"].as_str().is_some_and(|m| !m.is_empty()),
        "{first}"
    );
    assert!(list[0]["sites"].is_array(), "{first}");
    assert_eq!(
        diagnostics(&mut harness, &endpoint),
        json!({ "diagnostics": [], "dropped": 0 })
    );
}

#[test]
fn diagnostics_past_the_bound_reports_how_many_were_dropped() {
    let mut harness = plain_harness();
    harness.expect_diagnostic(floem::diagnostics::DiagnosticKind::RunLimit);
    let (_server, endpoint) = serve(&harness);
    for _ in 0..floem::automation::DIAGNOSTICS_BOUND + 3 {
        run_past_the_limit();
    }
    let report = diagnostics(&mut harness, &endpoint);
    assert_eq!(
        (
            report["diagnostics"].as_array().map(Vec::len),
            report["dropped"].clone()
        ),
        (Some(floem::automation::DIAGNOSTICS_BOUND), json!(3)),
    );
}
