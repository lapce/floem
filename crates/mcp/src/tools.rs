use std::io::Cursor;

use base64::Engine;
use floem::accesskit::{Action, ActionData, ActionRequest, NodeId, TreeId};
use floem::automation::{AutomationHandle, Screenshot, SyntheticInput, WindowInfo};
use floem::kurbo::Point;
use floem::window::WindowId;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData, ServerHandler, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;

use crate::{keys, outline};

#[derive(Clone)]
pub(crate) struct Tools {
    handle: AutomationHandle,
    tool_router: ToolRouter<Self>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub(crate) struct WindowArgs {
    /// A window id from list_windows. Without it, the focused window, else the only window.
    window: Option<u64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub(crate) struct NodeArgs {
    /// A window id from list_windows. Without it, the focused window, else the only window.
    window: Option<u64>,
    /// A node id from snapshot (the number after #).
    node: u64,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub(crate) enum Value {
    Number(f64),
    Text(String),
}

#[derive(Deserialize, schemars::JsonSchema)]
pub(crate) struct SetValueArgs {
    /// A window id from list_windows. Without it, the focused window, else the only window.
    window: Option<u64>,
    /// A node id from snapshot (the number after #).
    node: u64,
    /// A number, sent as a numeric value, or a string, sent as text.
    value: Value,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub(crate) struct ActionArgs {
    /// A window id from list_windows. Without it, the focused window, else the only window.
    window: Option<u64>,
    /// A node id from snapshot (the number after #).
    node: u64,
    /// An AccessKit action name, such as Click, Focus, Increment, Expand or ScrollIntoView.
    action: String,
    /// The action's value, if it takes one: a number or a string.
    value: Option<Value>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub(crate) struct PointArgs {
    /// A window id from list_windows. Without it, the focused window, else the only window.
    window: Option<u64>,
    /// In window logical pixels, the space of snapshot's bounds.
    x: f64,
    /// In window logical pixels, the space of snapshot's bounds.
    y: f64,
    /// The mouse button: primary (the default), middle, secondary, back or forward.
    button: Option<String>,
    /// Any of ctrl, shift, alt and meta, held for the press and release.
    #[serde(default)]
    modifiers: Vec<String>,
}

/// What a pointer tool presses: where, which button, and the modifiers held.
struct Press {
    point: Point,
    button: floem::automation::SyntheticButton,
    modifiers: floem::ui_events::keyboard::Modifiers,
}

impl PointArgs {
    fn press(&self) -> Result<Press, String> {
        use floem::automation::SyntheticButton;
        let button = match self.button.as_deref() {
            None | Some("primary") => SyntheticButton::Primary,
            Some("middle") => SyntheticButton::Middle,
            Some("secondary") => SyntheticButton::Secondary,
            Some("back") => SyntheticButton::Back,
            Some("forward") => SyntheticButton::Forward,
            Some(other) => {
                return Err(format!(
                    "no button {other}: give primary, middle, secondary, back or forward"
                ));
            }
        };
        Ok(Press {
            point: Point::new(self.x, self.y),
            button,
            modifiers: crate::keys::parse_modifiers(&self.modifiers)?,
        })
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
pub(crate) struct TextArgs {
    /// A window id from list_windows. Without it, the focused window, else the only window.
    window: Option<u64>,
    text: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub(crate) struct KeyArgs {
    /// A window id from list_windows. Without it, the focused window, else the only window.
    window: Option<u64>,
    /// A W3C key value: Enter, Tab, Escape, ArrowDown, Backspace, F5, or a single character.
    /// Give either key or code.
    key: Option<String>,
    /// A W3C physical key code (KeyA, Digit7, Backquote, Space), typed on layout and os.
    code: Option<String>,
    /// With code: us, us-intl, de, fr, es or ru. Without it, us.
    layout: Option<String>,
    /// With code: macos, windows or linux. Without it, the OS the app runs on.
    os: Option<String>,
    /// Any of ctrl, shift, alt and meta, and with code altgr.
    #[serde(default)]
    modifiers: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub(crate) struct SettleArgs {
    /// A window id from list_windows. Without it, the focused window, else the only window.
    window: Option<u64>,
    /// How long to wait, in milliseconds. Without it, floem's default of 10 seconds.
    timeout_ms: Option<u64>,
}

type ToolResult = Result<CallToolResult, ErrorData>;

fn failure(message: impl Into<String>) -> ToolResult {
    Ok(CallToolResult::error(vec![ContentBlock::text(message)]))
}

fn success(text: impl Into<String>) -> ToolResult {
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

fn diagnostics_json(report: &floem::automation::DiagnosticsReport) -> serde_json::Value {
    let diagnostics: Vec<_> = report
        .diagnostics
        .iter()
        .map(|diagnostic| {
            serde_json::json!({
                "kind": format!("{:?}", diagnostic.kind),
                "message": diagnostic.message,
                "sites": diagnostic.sites.iter().map(ToString::to_string).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::json!({ "diagnostics": diagnostics, "dropped": report.dropped })
}

const ACTIONS: [Action; 22] = [
    Action::Click,
    Action::Focus,
    Action::Blur,
    Action::Collapse,
    Action::Expand,
    Action::CustomAction,
    Action::Decrement,
    Action::Increment,
    Action::HideTooltip,
    Action::ShowTooltip,
    Action::ReplaceSelectedText,
    Action::ScrollDown,
    Action::ScrollLeft,
    Action::ScrollRight,
    Action::ScrollUp,
    Action::ScrollIntoView,
    Action::ScrollToPoint,
    Action::SetScrollOffset,
    Action::SetTextSelection,
    Action::SetSequentialFocusNavigationStartingPoint,
    Action::SetValue,
    Action::ShowContextMenu,
];

fn parse_action(name: &str) -> Result<Action, String> {
    ACTIONS
        .into_iter()
        .find(|action| format!("{action:?}").eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            let names: Vec<String> = ACTIONS.iter().map(|a| format!("{a:?}")).collect();
            format!("unknown action {name:?}; actions: {}", names.join(", "))
        })
}

fn action_data(value: Value) -> ActionData {
    match value {
        Value::Number(number) => ActionData::NumericValue(number),
        Value::Text(text) => ActionData::Value(text.into()),
    }
}

fn describe(window: &WindowInfo) -> String {
    format!("{} {:?}", window.id.into_raw(), window.title)
}

/// The window a tool acts on: `requested`, else the focused window, else the only one.
pub(crate) fn choose_window(
    windows: &[WindowInfo],
    requested: Option<u64>,
) -> Result<WindowId, String> {
    let listed = || {
        if windows.is_empty() {
            "there are no open windows".to_string()
        } else {
            let list: Vec<String> = windows.iter().map(describe).collect();
            format!("open windows: {}", list.join(", "))
        }
    };
    let chosen = match requested {
        Some(id) => windows
            .iter()
            .find(|window| window.id.into_raw() as u64 == id)
            .ok_or_else(|| format!("no window {id}; {}", listed()))?,
        None => match windows.iter().find(|window| window.focused) {
            Some(window) => window,
            None => match windows {
                [only] => only,
                _ => return Err(format!("no window given and none has focus; {}", listed())),
            },
        },
    };
    Ok(chosen.id)
}

fn png(shot: Screenshot) -> Result<Vec<u8>, String> {
    let image = image::RgbaImage::from_raw(shot.width, shot.height, shot.data)
        .ok_or("the screenshot's size does not match its pixels")?;
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|error| format!("PNG encoding failed: {error}"))?;
    Ok(bytes.into_inner())
}

impl Tools {
    pub(crate) fn new(handle: AutomationHandle) -> Self {
        Self {
            handle,
            tool_router: Self::tool_router(),
        }
    }

    async fn window(&self, requested: Option<u64>) -> Result<WindowId, String> {
        let windows = self.handle.windows().await.map_err(|e| e.to_string())?;
        choose_window(&windows, requested)
    }

    async fn outline(&self, window: WindowId) -> ToolResult {
        match self.handle.tree(window).await {
            Ok(tree) => success(outline::render(tree)),
            Err(error) => failure(error.to_string()),
        }
    }

    async fn act(
        &self,
        window: Option<u64>,
        node: u64,
        action: Action,
        data: Option<ActionData>,
    ) -> ToolResult {
        let window = match self.window(window).await {
            Ok(window) => window,
            Err(error) => return failure(error),
        };
        let request = ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: NodeId(node),
            data,
        };
        match self.handle.perform_action(window, request).await {
            Ok(true) => self.outline(window).await,
            Ok(false) => failure(format!(
                "node {node} did not take {action:?}: it is gone, disabled or not in window {}",
                window.into_raw()
            )),
            Err(error) => failure(error.to_string()),
        }
    }

    async fn input(&self, window: Option<u64>, input: SyntheticInput) -> ToolResult {
        let window = match self.window(window).await {
            Ok(window) => window,
            Err(error) => return failure(error),
        };
        match self.handle.input(window, input).await {
            Ok(()) => self.outline(window).await,
            Err(error) => failure(error.to_string()),
        }
    }
}

#[tool_router]
impl Tools {
    #[tool(
        description = "List the app's windows: id, title, logical width and height, scale, and whether each has focus."
    )]
    async fn list_windows(&self) -> ToolResult {
        match self.handle.windows().await {
            Ok(windows) => {
                let list: Vec<serde_json::Value> = windows
                    .iter()
                    .map(|window| {
                        serde_json::json!({
                            "id": window.id.into_raw(),
                            "title": window.title,
                            "width": window.size.width,
                            "height": window.size.height,
                            "scale": window.scale,
                            "focused": window.focused,
                        })
                    })
                    .collect();
                success(serde_json::Value::Array(list).to_string())
            }
            Err(error) => failure(error.to_string()),
        }
    }

    #[tool(
        description = "An outline of the window as a screen reader sees it. One line per node, indented by depth: role, quoted name, value, quoted description, states (focused, disabled, selected, checked, mixed, expanded, collapsed, offscreen), #id and @x,y widthxheight bounds in window logical pixels."
    )]
    async fn snapshot(&self, Parameters(args): Parameters<WindowArgs>) -> ToolResult {
        match self.window(args.window).await {
            Ok(window) => self.outline(window).await,
            Err(error) => failure(error),
        }
    }

    #[tool(
        description = "Click a node, as keyboard activation does. Replies with the snapshot after it."
    )]
    async fn click(&self, Parameters(args): Parameters<NodeArgs>) -> ToolResult {
        self.act(args.window, args.node, Action::Click, None).await
    }

    #[tool(description = "Focus a node. Replies with the snapshot after it.")]
    async fn focus(&self, Parameters(args): Parameters<NodeArgs>) -> ToolResult {
        self.act(args.window, args.node, Action::Focus, None).await
    }

    #[tool(description = "Scroll a node into view. Replies with the snapshot after it.")]
    async fn scroll_into_view(&self, Parameters(args): Parameters<NodeArgs>) -> ToolResult {
        self.act(args.window, args.node, Action::ScrollIntoView, None)
            .await
    }

    #[tool(
        description = "Set a node's value: a number for a slider, a string for a text input. Replies with the snapshot after it."
    )]
    async fn set_value(&self, Parameters(args): Parameters<SetValueArgs>) -> ToolResult {
        self.act(
            args.window,
            args.node,
            Action::SetValue,
            Some(action_data(args.value)),
        )
        .await
    }

    #[tool(
        description = "Perform any AccessKit action on a node, with an optional number or string value. Replies with the snapshot after it."
    )]
    async fn perform_action(&self, Parameters(args): Parameters<ActionArgs>) -> ToolResult {
        match parse_action(&args.action) {
            Ok(action) => {
                self.act(args.window, args.node, action, args.value.map(action_data))
                    .await
            }
            Err(error) => failure(error),
        }
    }

    #[tool(
        description = "Click at a point in window logical pixels with a button: primary (the default), middle, secondary, back or forward, and modifiers held. The press and release arrive together, as a fast click's do. Replies with the snapshot after it."
    )]
    async fn click_at(&self, Parameters(args): Parameters<PointArgs>) -> ToolResult {
        match args.press() {
            Ok(Press {
                point,
                button,
                modifiers,
            }) => {
                self.input(
                    args.window,
                    SyntheticInput::Click {
                        point,
                        button,
                        modifiers,
                    },
                )
                .await
            }
            Err(error) => failure(error),
        }
    }

    #[tool(
        description = "Press a button at a point in window logical pixels, without releasing it: primary (the default), middle, secondary, back or forward, and modifiers held. Replies with the snapshot after it."
    )]
    async fn pointer_down(&self, Parameters(args): Parameters<PointArgs>) -> ToolResult {
        match args.press() {
            Ok(Press {
                point,
                button,
                modifiers,
            }) => {
                self.input(
                    args.window,
                    SyntheticInput::PointerDown {
                        point,
                        button,
                        modifiers,
                    },
                )
                .await
            }
            Err(error) => failure(error),
        }
    }

    #[tool(
        description = "Release a button at a point in window logical pixels: primary (the default), middle, secondary, back or forward, and modifiers held. Replies with the snapshot after it."
    )]
    async fn pointer_up(&self, Parameters(args): Parameters<PointArgs>) -> ToolResult {
        match args.press() {
            Ok(Press {
                point,
                button,
                modifiers,
            }) => {
                self.input(
                    args.window,
                    SyntheticInput::PointerUp {
                        point,
                        button,
                        modifiers,
                    },
                )
                .await
            }
            Err(error) => failure(error),
        }
    }

    #[tool(description = "Type text into the focused view. Replies with the snapshot after it.")]
    async fn type_text(&self, Parameters(args): Parameters<TextArgs>) -> ToolResult {
        self.input(args.window, SyntheticInput::Text(args.text))
            .await
    }

    #[tool(
        description = "Press and release a key on the focused view, with modifiers held: a W3C key value, or a physical key code typed on a keyboard layout and OS. Replies with the snapshot after it."
    )]
    async fn press_key(&self, Parameters(args): Parameters<KeyArgs>) -> ToolResult {
        match keys::parse_key_input(
            args.key.as_deref(),
            args.code.as_deref(),
            args.layout.as_deref(),
            args.os.as_deref(),
            &args.modifiers,
        ) {
            Ok(input) => self.input(args.window, input).await,
            Err(error) => failure(error),
        }
    }

    #[tool(
        description = "Wait until the window has no work left: queued effects, update messages and the passes they need, values sent from other threads, due timers and work the app registered as pending. Replies with the snapshot after it, or fails naming what is still pending once timeout_ms has passed."
    )]
    async fn settle(&self, Parameters(args): Parameters<SettleArgs>) -> ToolResult {
        let window = match self.window(args.window).await {
            Ok(window) => window,
            Err(error) => return failure(error),
        };
        let bound = args.timeout_ms.map_or(
            floem::settle::DEFAULT_SETTLE_BOUND,
            std::time::Duration::from_millis,
        );
        match self.handle.settle_within(window, bound).await {
            Ok(()) => self.outline(window).await,
            Err(error) => failure(error.to_string()),
        }
    }

    #[tool(
        description = "The diagnostics the app raised since the last call, each once: JSON with diagnostics (kind, message, sites) and dropped, the count lost past the bound."
    )]
    async fn diagnostics(&self) -> ToolResult {
        match self.handle.diagnostics().await {
            Ok(report) => success(diagnostics_json(&report).to_string()),
            Err(error) => failure(error.to_string()),
        }
    }

    #[tool(
        description = "The work done since the last call, each read starting the next count at zero: JSON with effect_runs (effect and memo runs on the app's thread), and the window's restyles (views whose style was recomputed), layouts (layout passes) and paints (frames painted)."
    )]
    async fn counts(&self, Parameters(args): Parameters<WindowArgs>) -> ToolResult {
        let window = match self.window(args.window).await {
            Ok(window) => window,
            Err(error) => return failure(error),
        };
        match self.handle.counts(window).await {
            Ok(counts) => success(
                serde_json::json!({
                    "effect_runs": counts.effect_runs,
                    "restyles": counts.restyles,
                    "layouts": counts.layouts,
                    "paints": counts.paints,
                })
                .to_string(),
            ),
            Err(error) => failure(error.to_string()),
        }
    }

    #[tool(
        description = "Ask the window to close as its close button does. Its WindowCloseRequested handlers decide: replies closed, or still open when one kept it. Closing the app's last window may end the app, and with it this connection, before the reply arrives."
    )]
    async fn close_window(&self, Parameters(args): Parameters<WindowArgs>) -> ToolResult {
        let window = match self.window(args.window).await {
            Ok(window) => window,
            Err(error) => return failure(error),
        };
        match self.handle.close_window(window).await {
            Ok(floem::automation::CloseOutcome::Closed) => success("closed".to_string()),
            Ok(floem::automation::CloseOutcome::KeptOpen) => success("still open".to_string()),
            Err(error) => failure(error.to_string()),
        }
    }

    #[tool(description = "A PNG screenshot of the window at its physical size.")]
    async fn screenshot(&self, Parameters(args): Parameters<WindowArgs>) -> ToolResult {
        let window = match self.window(args.window).await {
            Ok(window) => window,
            Err(error) => return failure(error),
        };
        let shot = match self.handle.screenshot(window).await {
            Ok(shot) => shot,
            Err(error) => return failure(error.to_string()),
        };
        match png(shot) {
            Ok(bytes) => Ok(CallToolResult::success(vec![ContentBlock::image(
                base64::engine::general_purpose::STANDARD.encode(bytes),
                "image/png",
            )])),
            Err(error) => failure(error),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(
            "Reads and drives a running floem app. Take a snapshot for node ids, act on a node, \
             and read the snapshot each action replies with.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{choose_window, parse_action};
    use floem::accesskit::Action;
    use floem::automation::WindowInfo;
    use floem::kurbo::Size;
    use floem::window::WindowId;

    fn window(id: usize, title: &str, focused: bool) -> WindowInfo {
        WindowInfo {
            id: WindowId::from_raw(id),
            title: title.into(),
            size: Size::new(100.0, 100.0),
            scale: 1.0,
            focused,
        }
    }

    #[test]
    fn a_requested_window_wins_then_the_focused_then_the_only_one() {
        let windows = [window(1, "a", false), window(2, "b", true)];
        assert_eq!(choose_window(&windows, Some(1)), Ok(WindowId::from_raw(1)));
        assert_eq!(choose_window(&windows, None), Ok(WindowId::from_raw(2)));
        assert_eq!(
            choose_window(&[window(3, "c", false)], None),
            Ok(WindowId::from_raw(3))
        );
    }

    #[test]
    fn without_a_choice_the_error_lists_the_windows() {
        let windows = [window(1, "a", false), window(2, "b", false)];
        let error = choose_window(&windows, None).unwrap_err();
        assert!(
            error.contains("1 \"a\"") && error.contains("2 \"b\""),
            "{error}"
        );
        let error = choose_window(&windows, Some(9)).unwrap_err();
        assert!(
            error.contains("no window 9") && error.contains("2 \"b\""),
            "{error}"
        );
        let error = choose_window(&[], None).unwrap_err();
        assert!(error.contains("no open windows"), "{error}");
    }

    #[test]
    fn a_screenshot_encodes_as_a_png_of_its_pixels() {
        let data = vec![255, 0, 0, 255, 0, 0, 255, 128];
        let shot = floem::automation::Screenshot {
            width: 2,
            height: 1,
            data: data.clone(),
        };
        let png = super::png(shot).unwrap();
        let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .unwrap()
            .to_rgba8();
        assert_eq!((image.width(), image.height()), (2, 1));
        assert_eq!(image.into_raw(), data);
    }

    #[test]
    fn the_server_offers_tools() {
        use rmcp::ServerHandler;
        let tools = super::Tools::new(floem::automation::AutomationHandle::new());
        assert!(tools.get_info().capabilities.tools.is_some());
    }

    #[test]
    fn actions_parse_by_name_in_any_case() {
        assert_eq!(parse_action("Click"), Ok(Action::Click));
        assert_eq!(parse_action("scrollintoview"), Ok(Action::ScrollIntoView));
        assert_eq!(parse_action("SHOWCONTEXTMENU"), Ok(Action::ShowContextMenu));
        let error = parse_action("Fly").unwrap_err();
        assert!(
            error.contains("Fly") && error.contains("Increment"),
            "{error}"
        );
    }
}
