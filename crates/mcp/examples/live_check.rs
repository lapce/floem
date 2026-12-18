//! Drives a running `mcp-server` example over MCP and exits 0 when every step sees what it
//! expects. Arguments: the server's URL and token, as the example prints them.

use base64::Engine;
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, ClientConfig};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use serde_json::{Value, json};

const TOOLS: [&str; 13] = [
    "list_windows",
    "snapshot",
    "click",
    "focus",
    "scroll_into_view",
    "set_value",
    "perform_action",
    "click_at",
    "type_text",
    "press_key",
    "screenshot",
    "counts",
    "close_window",
];

fn text(result: &CallToolResult) -> Result<String, String> {
    let text: Vec<String> = result
        .content
        .iter()
        .filter_map(|content| content.as_text().map(|text| text.text.clone()))
        .collect();
    let text = text.join("\n");
    if result.is_error == Some(true) {
        Err(format!("the tool failed: {text}"))
    } else {
        Ok(text)
    }
}

async fn run(url: String, token: String) -> Result<(), String> {
    let transport = StreamableHttpClientTransport::with_client(
        reqwest::Client::new(),
        StreamableHttpClientTransportConfig::with_uri(url).auth_header(token),
    );
    let client = ClientConfig::default()
        .serve(transport)
        .await
        .map_err(|e| format!("initialise: {e}"))?;
    println!("initialised");

    let tools = client
        .list_all_tools()
        .await
        .map_err(|e| format!("list tools: {e}"))?;
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    println!("tools: {}", names.join(", "));
    if let Some(missing) = TOOLS.iter().find(|tool| !names.contains(tool)) {
        return Err(format!("no {missing} tool"));
    }

    let call = |name: &'static str, arguments: Value| {
        let client = &client;
        async move {
            let Value::Object(arguments) = arguments else {
                unreachable!()
            };
            client
                .call_tool(CallToolRequestParams::new(name).with_arguments(arguments))
                .await
                .map_err(|e| format!("{name}: {e}"))
        }
    };

    let windows: Value = serde_json::from_str(&text(&call("list_windows", json!({})).await?)?)
        .map_err(|e| format!("list_windows is not JSON: {e}"))?;
    println!("windows: {windows}");
    let window = &windows[0];
    let physical = |side: &str| {
        (window[side].as_f64().unwrap() * window["scale"].as_f64().unwrap()).round() as u32
    };
    let size = (physical("width"), physical("height"));

    let snapshot = text(&call("snapshot", json!({})).await?)?;
    println!("snapshot:\n{snapshot}");
    let button = snapshot
        .lines()
        .find(|line| line.trim_start().starts_with("Button \"Press\""))
        .and_then(|line| line.split(" #").nth(1))
        .and_then(|rest| rest.split(' ').next())
        .and_then(|id| id.parse::<u64>().ok())
        .ok_or("no Press button in the snapshot")?;

    let reply = text(&call("click", json!({ "node": button })).await?)?;
    let pressed = reply.contains("Label value=\"presses 1\"");
    println!("click reply shows \"presses 1\": {pressed}");
    if !pressed {
        return Err(format!("the click reply does not show the press:\n{reply}"));
    }

    let counts = |reply: &CallToolResult| -> Result<[u64; 3], String> {
        let counts: Value =
            serde_json::from_str(&text(reply)?).map_err(|e| format!("counts is not JSON: {e}"))?;
        let count = |kind: &str| {
            counts[kind]
                .as_u64()
                .ok_or(format!("no {kind} in {counts}"))
        };
        Ok([count("restyles")?, count("layouts")?, count("paints")?])
    };
    // The window paints its next frame after the click's reply, so read until it has.
    let mut work = [0; 3];
    for _ in 0..50 {
        let read = counts(&call("counts", json!({})).await?)?;
        work = [work[0] + read[0], work[1] + read[1], work[2] + read[2]];
        if work.iter().all(|&count| count > 0) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    println!("after the click: restyles, layouts, paints {work:?}");
    if work.contains(&0) {
        return Err("the click did not count a restyle, a layout pass and a paint".into());
    }
    let again = counts(&call("counts", json!({})).await?)?;
    println!("a second read: {again:?}");
    if again != [0; 3] {
        return Err("a second read is not zeros".into());
    }

    let (x, y, w, h) = snapshot
        .lines()
        .find(|line| line.trim_start().starts_with("Button \"Press\""))
        .and_then(|line| line.split(" @").nth(1))
        .and_then(|rest| {
            let (at, size) = rest.split_once(' ')?;
            let (x, y) = at.split_once(',')?;
            let (w, h) = size.split_whitespace().next()?.split_once('x')?;
            Some((
                x.parse::<f64>().ok()?,
                y.parse::<f64>().ok()?,
                w.parse::<f64>().ok()?,
                h.parse::<f64>().ok()?,
            ))
        })
        .ok_or("no bounds for the Press button")?;
    let reply = text(
        &call(
            "click_at",
            json!({ "x": x + w / 2.0, "y": y + h / 2.0, "button": "middle" }),
        )
        .await?,
    )?;
    let middle = reply.contains("Label value=\"middle down 1 up 1\"");
    println!("middle click_at reply shows \"middle down 1 up 1\": {middle}");
    if !middle {
        return Err(format!("the middle click did not register:\n{reply}"));
    }

    let shot = call("screenshot", json!({})).await?;
    let image = shot
        .content
        .iter()
        .find_map(|content| content.as_image())
        .ok_or("the screenshot has no image")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&image.data)
        .map_err(|e| format!("the image is not base64: {e}"))?;
    let png = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|e| format!("the image is not a PNG: {e}"))?;
    println!(
        "screenshot: {} PNG {}x{}, window {}x{}",
        image.mime_type,
        png.width(),
        png.height(),
        size.0,
        size.1
    );
    if image.mime_type != "image/png" || (png.width(), png.height()) != size {
        return Err("the screenshot is not a PNG of the window's physical size".into());
    }

    let window_ids = || async {
        let listed: Value = serde_json::from_str(&text(&call("list_windows", json!({})).await?)?)
            .map_err(|e| format!("list_windows is not JSON: {e}"))?;
        Ok::<Vec<u64>, String>(
            listed
                .as_array()
                .ok_or("list_windows is not a list")?
                .iter()
                .filter_map(|window| window["id"].as_u64())
                .collect(),
        )
    };
    let first = window_ids().await?;
    let snapshot = text(&call("snapshot", json!({})).await?)?;
    let open = snapshot
        .lines()
        .find(|line| line.trim_start().starts_with("Button \"Open window\""))
        .and_then(|line| line.split(" #").nth(1))
        .and_then(|rest| rest.split(' ').next())
        .and_then(|id| id.parse::<u64>().ok())
        .ok_or("no Open window button in the snapshot")?;
    text(&call("click", json!({ "node": open })).await?)?;
    let mut ids = window_ids().await?;
    for _ in 0..50 {
        if ids.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        ids = window_ids().await?;
    }
    let second = *ids
        .iter()
        .find(|id| !first.contains(id))
        .ok_or(format!("no second window: {ids:?}"))?;
    let reply = text(&call("close_window", json!({ "window": second })).await?)?;
    let left = window_ids().await?;
    println!("close_window on the second window: {reply}; windows left {left:?}");
    if reply != "closed" || left != first {
        return Err("closing the second window did not leave the first open".into());
    }

    // Closing the last window ends the app, which may end the connection before the reply.
    match call("close_window", json!({})).await {
        Ok(reply) => {
            let reply = text(&reply)?;
            println!("close_window on the last window: {reply}");
            if reply != "closed" {
                return Err(format!("closing the last window answered {reply}"));
            }
        }
        Err(error) => println!("close_window on the last window ended the connection: {error}"),
    }
    let _ = client.cancel().await;
    Ok(())
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(url), Some(token)) = (args.next(), args.next()) else {
        eprintln!("usage: live_check <url> <token>");
        std::process::exit(2);
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    match runtime.block_on(run(url, token)) {
        Ok(()) => println!("ok"),
        Err(error) => {
            eprintln!("failed: {error}");
            std::process::exit(1);
        }
    }
}
