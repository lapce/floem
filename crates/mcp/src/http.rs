use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use floem::automation::AutomationHandle;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::header::{AUTHORIZATION, HOST, ORIGIN, WWW_AUTHENTICATE};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use subtle::ConstantTimeEq;
use tokio_util::sync::CancellationToken;
use tower_service::Service;

use crate::tools::Tools;

pub(crate) struct Settings {
    pub(crate) port: u16,
    pub(crate) token: String,
    pub(crate) shutdown: CancellationToken,
    pub(crate) handle: AutomationHandle,
}

/// Runs the server on its own thread and runtime until `settings.shutdown` is cancelled.
pub(crate) fn spawn(listener: std::net::TcpListener, settings: Settings) -> std::io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    std::thread::Builder::new()
        .name("floem-mcp".into())
        .spawn(move || runtime.block_on(serve(listener, settings)))?;
    Ok(())
}

async fn serve(listener: std::net::TcpListener, settings: Settings) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    let Settings {
        port,
        token,
        shutdown,
        handle,
    } = settings;
    let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    let mcp = StreamableHttpService::new(
        move || Ok(Tools::new(handle.clone())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_allowed_hosts(hosts.clone())
            .enforce_origin_validation()
            .with_cancellation_token(shutdown.child_token()),
    );
    let gate = Arc::new(Gate {
        hosts,
        authorization: format!("Bearer {token}").into_bytes(),
    });
    let service = hyper::service::service_fn(move |request| {
        let mut mcp = mcp.clone();
        let gate = gate.clone();
        async move {
            gate.handle::<hyper::body::Incoming, _>(request, &mut mcp)
                .await
        }
    });
    accept_connections(listener, Limits::DEFAULT, shutdown, service).await;
}

/// Bounds on what clients can hold of the server: the port is open to every local user.
#[derive(Clone, Copy)]
struct Limits {
    /// How long a connection may take to send a request's headers.
    header_read: Duration,
    /// Connections served at once; further ones wait in the listener's backlog.
    connections: usize,
    /// The pause after a failed accept, such as one refused for lack of file descriptors.
    accept_retry: Duration,
}

impl Limits {
    const DEFAULT: Limits = Limits {
        header_read: Duration::from_secs(10),
        connections: 32,
        accept_retry: Duration::from_millis(100),
    };
}

/// Serves each accepted connection with `service` until `shutdown` is cancelled.
async fn accept_connections<S>(
    listener: tokio::net::TcpListener,
    limits: Limits,
    shutdown: CancellationToken,
    service: S,
) where
    S: hyper::service::Service<
            Request<hyper::body::Incoming>,
            Response = Response<Body>,
            Error = Infallible,
        > + Clone
        + Send
        + 'static,
    S::Future: Send + 'static,
{
    let permits = Arc::new(tokio::sync::Semaphore::new(limits.connections));
    loop {
        let permit = tokio::select! {
            _ = shutdown.cancelled() => return,
            permit = permits.clone().acquire_owned() => {
                permit.expect("the semaphore is never closed")
            }
        };
        let stream = tokio::select! {
            _ = shutdown.cancelled() => return,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(_) => {
                    tokio::select! {
                        _ = shutdown.cancelled() => return,
                        _ = tokio::time::sleep(limits.accept_retry) => continue,
                    }
                }
            },
        };
        let service = service.clone();
        tokio::spawn(async move {
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(limits.header_read)
                .serve_connection(TokioIo::new(stream), service)
                .await;
            drop(permit);
        });
    }
}

type Body = BoxBody<Bytes, Infallible>;

/// Refuses what must not reach the MCP service.
struct Gate {
    hosts: [String; 2],
    authorization: Vec<u8>,
}

impl Gate {
    async fn handle<B, S>(
        &self,
        mut request: Request<B>,
        mcp: &mut S,
    ) -> Result<Response<Body>, Infallible>
    where
        S: Service<Request<B>, Response = Response<Body>, Error = Infallible>,
    {
        if let Some(refusal) = self.refusal(&request) {
            return Ok(refusal);
        }
        // rmcp hands the request's headers to handlers and may trace them.
        request.headers_mut().remove(AUTHORIZATION);
        mcp.call(request).await
    }

    fn refusal<B>(&self, request: &Request<B>) -> Option<Response<Body>> {
        if request.headers().contains_key(ORIGIN) || !self.host_is_allowed(request) {
            return Some(plain(StatusCode::FORBIDDEN, "Forbidden"));
        }
        let authorized = request
            .headers()
            .get(AUTHORIZATION)
            .is_some_and(|value| bool::from(value.as_bytes().ct_eq(&self.authorization)));
        if !authorized {
            let mut response = plain(StatusCode::UNAUTHORIZED, "Unauthorized");
            response
                .headers_mut()
                .insert(WWW_AUTHENTICATE, "Bearer".parse().unwrap());
            return Some(response);
        }
        if request.uri().path() != "/mcp" {
            return Some(plain(StatusCode::NOT_FOUND, "Not Found"));
        }
        None
    }

    fn host_is_allowed<B>(&self, request: &Request<B>) -> bool {
        let mut hosts = request.headers().get_all(HOST).iter();
        match (hosts.next(), hosts.next()) {
            (Some(host), None) => host
                .to_str()
                .is_ok_and(|host| self.hosts.iter().any(|h| h.eq_ignore_ascii_case(host))),
            _ => false,
        }
    }
}

fn plain(status: StatusCode, text: &'static str) -> Response<Body> {
    let mut response = Response::new(Full::new(Bytes::from_static(text.as_bytes())).boxed());
    *response.status_mut() = status;
    response
}

#[cfg(test)]
mod tests {
    use super::Gate;
    use hyper::{Request, StatusCode};

    fn gate() -> Gate {
        Gate {
            hosts: ["127.0.0.1:4100".into(), "localhost:4100".into()],
            authorization: b"Bearer secret".to_vec(),
        }
    }

    fn status(headers: &[(&str, &str)], path: &str) -> Option<StatusCode> {
        let mut request = Request::builder().uri(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        gate()
            .refusal(&request.body(()).unwrap())
            .map(|response| response.status())
    }

    const AUTH: (&str, &str) = ("authorization", "Bearer secret");

    #[test]
    fn a_request_with_an_allowed_host_and_the_token_passes() {
        assert_eq!(status(&[("host", "127.0.0.1:4100"), AUTH], "/mcp"), None);
        assert_eq!(status(&[("host", "LOCALHOST:4100"), AUTH], "/mcp"), None);
    }

    #[test]
    fn a_missing_wrong_or_repeated_host_is_forbidden() {
        let forbidden = Some(StatusCode::FORBIDDEN);
        assert_eq!(status(&[AUTH], "/mcp"), forbidden);
        assert_eq!(status(&[("host", "127.0.0.1"), AUTH], "/mcp"), forbidden);
        assert_eq!(
            status(&[("host", "127.0.0.1:4101"), AUTH], "/mcp"),
            forbidden
        );
        assert_eq!(
            status(
                &[("host", "127.0.0.1:4100"), ("host", "evil:4100"), AUTH],
                "/mcp"
            ),
            forbidden
        );
    }

    #[test]
    fn a_token_that_differs_or_only_prefixes_is_unauthorized() {
        let host = ("host", "127.0.0.1:4100");
        let unauthorized = Some(StatusCode::UNAUTHORIZED);
        assert_eq!(
            status(&[host, ("authorization", "Bearer secre")], "/mcp"),
            unauthorized
        );
        assert_eq!(
            status(&[host, ("authorization", "Bearer secrets")], "/mcp"),
            unauthorized
        );
        assert_eq!(
            status(&[host, ("authorization", "bearer secret")], "/mcp"),
            unauthorized
        );
    }

    /// Records the headers of each request it receives.
    #[derive(Default)]
    struct Recorder(Vec<hyper::HeaderMap>);

    impl tower_service::Service<Request<()>> for Recorder {
        type Response = hyper::Response<super::Body>;
        type Error = std::convert::Infallible;
        type Future = std::future::Ready<Result<Self::Response, Self::Error>>;

        fn poll_ready(
            &mut self,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), Self::Error>> {
            std::task::Poll::Ready(Ok(()))
        }

        fn call(&mut self, request: Request<()>) -> Self::Future {
            self.0.push(request.headers().clone());
            std::future::ready(Ok(super::plain(StatusCode::OK, "OK")))
        }
    }

    #[test]
    fn a_passed_request_reaches_the_service_without_its_authorization() {
        let request = Request::builder()
            .uri("/mcp")
            .header("host", "127.0.0.1:4100")
            .header("authorization", "Bearer secret")
            .header("mcp-session-id", "s")
            .body(())
            .unwrap();
        let mut recorder = Recorder::default();
        let response = block_on(gate().handle(request, &mut recorder)).unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(recorder.0.len(), 1);
        assert!(
            !recorder.0[0].contains_key("authorization"),
            "{:?}",
            recorder.0[0]
        );
        assert!(recorder.0[0].contains_key("mcp-session-id"));
    }

    #[test]
    fn a_refused_request_never_reaches_the_service() {
        let request = Request::builder()
            .uri("/mcp")
            .header("host", "127.0.0.1:4100")
            .body(())
            .unwrap();
        let mut recorder = Recorder::default();
        let response = block_on(gate().handle(request, &mut recorder)).unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(recorder.0.is_empty());
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    /// Serves every request with 200 under `limits` on a thread of its own, until the returned
    /// token is cancelled.
    fn serve_ok(
        limits: super::Limits,
    ) -> (std::net::SocketAddr, tokio_util::sync::CancellationToken) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let shutdown = tokio_util::sync::CancellationToken::new();
        let stop = shutdown.clone();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let service = hyper::service::service_fn(|_request| async {
                    Ok::<_, std::convert::Infallible>(super::plain(StatusCode::OK, "OK"))
                });
                super::accept_connections(listener, limits, stop, service).await;
            });
        });
        (address, shutdown)
    }

    /// The bytes read before the connection closes or `wait` passes, and whether it closed.
    fn read_for(stream: &mut std::net::TcpStream, wait: std::time::Duration) -> (Vec<u8>, bool) {
        use std::io::Read;
        stream.set_read_timeout(Some(wait)).unwrap();
        let mut read = Vec::new();
        let mut buffer = [0; 1024];
        loop {
            match stream.read(&mut buffer) {
                Ok(0) => return (read, true),
                Ok(n) => {
                    read.extend_from_slice(&buffer[..n]);
                    if read.windows(4).any(|w| w == b"\r\n\r\n") {
                        return (read, false);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => return (read, true),
                Err(_) => return (read, false),
            }
        }
    }

    const GET: &[u8] = b"GET / HTTP/1.1\r\nhost: x\r\n\r\n";

    #[test]
    fn a_connection_that_sends_no_headers_is_closed_after_the_header_timeout() {
        let (address, shutdown) = serve_ok(super::Limits {
            header_read: std::time::Duration::from_millis(200),
            ..super::Limits::DEFAULT
        });
        let mut idle = std::net::TcpStream::connect(address).unwrap();
        let (read, closed) = read_for(&mut idle, std::time::Duration::from_secs(5));
        assert!(closed, "still open after 5 s, read {read:?}");
        shutdown.cancel();
    }

    #[test]
    fn a_connection_past_the_cap_waits_until_one_closes() {
        use std::io::Write;
        let (address, shutdown) = serve_ok(super::Limits {
            connections: 1,
            ..super::Limits::DEFAULT
        });
        let held = std::net::TcpStream::connect(address).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let mut waiting = std::net::TcpStream::connect(address).unwrap();
        waiting.write_all(GET).unwrap();
        let (read, _) = read_for(&mut waiting, std::time::Duration::from_millis(500));
        assert!(
            read.is_empty(),
            "answered past the cap: {:?}",
            String::from_utf8_lossy(&read)
        );

        drop(held);
        let (read, _) = read_for(&mut waiting, std::time::Duration::from_secs(5));
        assert!(
            read.starts_with(b"HTTP/1.1 200"),
            "{:?}",
            String::from_utf8_lossy(&read)
        );
        shutdown.cancel();
    }

    #[test]
    fn another_path_is_not_found_once_authorized() {
        assert_eq!(
            status(&[("host", "127.0.0.1:4100"), AUTH], "/other"),
            Some(StatusCode::NOT_FOUND)
        );
        assert_eq!(
            status(&[("host", "127.0.0.1:4100")], "/other"),
            Some(StatusCode::UNAUTHORIZED)
        );
    }
}
