use std::convert::Infallible;
use std::sync::Arc;

use bytes::Bytes;
use floem::automation::AutomationHandle;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{AUTHORIZATION, HOST, ORIGIN, WWW_AUTHENTICATE};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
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
    loop {
        let stream = tokio::select! {
            _ = shutdown.cancelled() => return,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(_) => continue,
            },
        };
        let mcp = mcp.clone();
        let gate = gate.clone();
        let service = hyper::service::service_fn(move |request| {
            let mut mcp = mcp.clone();
            let gate = gate.clone();
            async move { gate.handle(request, &mut mcp).await }
        });
        tokio::spawn(async move {
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .await;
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
    async fn handle(
        &self,
        mut request: Request<Incoming>,
        mcp: &mut StreamableHttpService<Tools, LocalSessionManager>,
    ) -> Result<Response<Body>, Infallible> {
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
