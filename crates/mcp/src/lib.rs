//! An [MCP](https://modelcontextprotocol.io) server that lets an agent read and drive a running
//! floem app.
//!
//! Nothing runs unless the app calls [`start`]. The server listens on `127.0.0.1` only, over
//! MCP's streamable HTTP transport, on its own thread. Every request must carry the server's
//! token as `Authorization: Bearer <token>`, since a loopback port is open to every local user.
//! Requests whose `Host` is not `127.0.0.1` or `localhost` with the server's port, or that carry
//! any `Origin` header, are refused.
//!
//! ```no_run
//! let server = floem_mcp::start(floem_mcp::Config::default()).expect("the MCP server starts");
//! println!("MCP server at {} with token {}", server.url(), server.token());
//! floem::launch(|| "Hello");
//! drop(server);
//! ```
//!
//! A client config, in the shape most MCP clients take:
//!
//! ```json
//! {
//!   "mcpServers": {
//!     "my-app": {
//!       "type": "http",
//!       "url": "http://127.0.0.1:4100/mcp",
//!       "headers": { "Authorization": "Bearer <token>" }
//!     }
//!   }
//! }
//! ```
//!
//! # Tools
//!
//! Every tool takes an optional `window`, a window id from `list_windows`. Without one it uses
//! the focused window, else the only window, and otherwise fails, listing the windows. `node` is
//! a node id from `snapshot`. Coordinates are window logical pixels, the space of the snapshot's
//! bounds.
//!
//! | Tool | Arguments | Result |
//! | --- | --- | --- |
//! | `list_windows` | | JSON: `id`, `title`, `width`, `height`, `scale`, `focused` per window |
//! | `snapshot` | `window` | the outline below |
//! | `click` | `window`, `node` | the outline after the click |
//! | `focus` | `window`, `node` | the outline after focusing |
//! | `scroll_into_view` | `window`, `node` | the outline after scrolling |
//! | `set_value` | `window`, `node`, `value` | the outline after setting it |
//! | `perform_action` | `window`, `node`, `action`, `value` | the outline after the action |
//! | `click_at` | `window`, `x`, `y`, `button` | the outline after the click |
//! | `pointer_down` | `window`, `x`, `y`, `button` | the outline after the press |
//! | `pointer_up` | `window`, `x`, `y`, `button` | the outline after the release |
//! | `type_text` | `window`, `text` | the outline after the text |
//! | `press_key` | `window`, `key` or `code`, `layout`, `os`, `modifiers` | the outline after the key press |
//! | `settle` | `window`, `timeout_ms` | the outline once the window has no work left |
//! | `screenshot` | `window` | a PNG image of the window at its physical size |
//! | `diagnostics` | | JSON: `diagnostics` raised since the last call (`kind`, `message`, `sites`), and `dropped`, the count past the bound |
//! | `close_window` | `window` | `closed`, or `still open` when a `WindowCloseRequested` handler kept it; closing the last window may end the app and the connection first |
//! | `counts` | `window` | JSON: the work done since the last call: `effect_runs` on the app's thread, and the window's `restyles`, `layouts` and `paints` |
//!
//! `value` is a JSON number, sent as AccessKit's numeric value, or a string, sent as its text
//! value. `action` is an AccessKit action name such as `Click`, `Increment` or `Expand`.
//! `key` is a W3C key value (`Enter`, `Tab`, `ArrowDown`, `a`) and `modifiers` a list of
//! `ctrl`, `shift`, `alt` and `meta`; the key's code is its US-layout code where it has one.
//! `code` instead is a W3C physical key code (`KeyA`, `Digit7`) typed on `layout` (`us`,
//! `us-intl`, `de`, `fr`, `es`, `ru`; `us` by default) as `os` (`macos`, `windows`, `linux`; the
//! app's own by default) reports it, dead keys included; with it `modifiers` may name `altgr`.
//! `button` is `primary` (the default), `middle` or `secondary`. `click` is the accessibility
//! click keyboard activation performs, and takes no button.
//!
//! A request that floem does not deliver, because the node is gone, disabled or in another
//! window, and any other failure, is a tool error with a message.
//!
//! # The outline
//!
//! One line per node a screen reader would see: plain layout containers are left out and their
//! children take their place. Each line is indented two spaces per depth and reads
//!
//! ```text
//! Role "name" value="text" description="text" states #id @x,y widthxheight
//! ```
//!
//! The name, value, description and states appear only when present. A numeric value is written
//! bare (`value=40`). The states are `focused`, `disabled`, `selected`, `checked`, `mixed`,
//! `expanded`, `collapsed` and `offscreen`: `collapsed` for a node that can expand and is not
//! expanded, and `offscreen` for a node outside an ancestor that clips it, such as a scrolled-out
//! row.

mod http;
mod keys;
mod outline;
mod tools;

use std::net::{Ipv4Addr, SocketAddr, TcpListener};

use floem::automation::AutomationHandle;
use tokio_util::sync::CancellationToken;

/// How [`start`] runs the server.
#[derive(Clone, Default)]
pub struct Config {
    /// The port on `127.0.0.1`; 0 lets the OS pick a free one.
    pub port: u16,
    /// The token requests must carry. `None` generates one from the OS's random source.
    pub token: Option<String>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("port", &self.port)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Why the server did not start.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The supplied token is empty or holds a character a header value cannot carry.
    InvalidToken,
    /// The OS refused the listener, the random source or the server's thread.
    Io(std::io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::InvalidToken => f.write_str("the token must be visible ASCII without spaces"),
            Error::Io(error) => write!(f, "the MCP server could not start: {error}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::InvalidToken => None,
            Error::Io(error) => Some(error),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}

/// A running server. Dropping it stops the server.
///
/// The drop does not wait for calls in flight, so dropping it on the UI thread cannot deadlock
/// on a call that needs that thread; those calls end without a result and their clients see the
/// connection close.
pub struct McpServer {
    url: String,
    token: String,
    shutdown: CancellationToken,
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer")
            .field("url", &self.url)
            .field("token", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl McpServer {
    /// The URL clients connect to, such as `http://127.0.0.1:4100/mcp`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The token clients send as `Authorization: Bearer <token>`.
    pub fn token(&self) -> &str {
        &self.token
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

/// Starts the server over a new [`AutomationHandle`]. Call it on the UI thread.
///
/// # Panics
///
/// As [`AutomationHandle::new`] does: off the thread that runs the app, at once if the app is
/// running, otherwise when the app starts.
pub fn start(config: Config) -> Result<McpServer, Error> {
    start_with(AutomationHandle::new(), config)
}

/// Starts the server over `handle`, from any thread. Tests pass the headless harness's handle.
pub fn start_with(handle: AutomationHandle, config: Config) -> Result<McpServer, Error> {
    let token = match config.token {
        Some(token) if is_valid_token(&token) => token,
        Some(_) => return Err(Error::InvalidToken),
        None => generate_token()?,
    };
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, config.port)))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let shutdown = CancellationToken::new();
    http::spawn(
        listener,
        http::Settings {
            port,
            token: token.clone(),
            shutdown: shutdown.clone(),
            handle,
        },
    )?;
    Ok(McpServer {
        url: format!("http://127.0.0.1:{port}/mcp"),
        token,
        shutdown,
    })
}

fn is_valid_token(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic())
}

fn generate_token() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| Error::Io(error.into()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::{Config, Error, McpServer, is_valid_token};

    #[test]
    fn debug_output_leaves_the_token_out() {
        let config = Config {
            port: 4100,
            token: Some("config-token".into()),
        };
        let config = format!("{config:?}");
        assert!(!config.contains("config-token"), "{config}");
        assert!(config.contains("4100"), "{config}");

        let server = McpServer {
            url: "http://127.0.0.1:4100/mcp".into(),
            token: "server-token".into(),
            shutdown: tokio_util::sync::CancellationToken::new(),
        };
        let server = format!("{server:?}");
        assert!(!server.contains("server-token"), "{server}");
        assert!(server.contains("127.0.0.1:4100"), "{server}");
    }

    #[test]
    fn a_token_is_visible_ascii_without_spaces() {
        assert!(is_valid_token("abc-DEF_123.~"));
        assert!(!is_valid_token(""));
        assert!(!is_valid_token("a b"));
        assert!(!is_valid_token("a\nb"));
        assert!(!is_valid_token("é"));
    }

    #[test]
    fn an_invalid_supplied_token_does_not_start_a_server() {
        let handle = floem::automation::AutomationHandle::new();
        let config = super::Config {
            token: Some("two words".into()),
            ..Default::default()
        };
        assert!(matches!(
            super::start_with(handle, config),
            Err(Error::InvalidToken)
        ));
    }
}
