mod prefetch;
mod refresh;
mod server;

pub use refresh::{RefreshOutcome, Refresher};
pub use server::RqmdServer;

use anyhow::{Result, bail};
use axum::{
    Json, Router,
    body::{Body, Bytes, HttpBody},
    extract::{Request, State},
    http::{Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use http_body::{Frame, SizeHint};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder as AutoBuilder;
use hyper_util::service::TowerToHyperService;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::timeout::RequestBodyTimeoutLayer;

type McpHttpService = StreamableHttpService<RqmdServer, LocalSessionManager>;

/// Cap on the body of any single HTTP request to the MCP server. Nothing this
/// server accepts (JSON-RPC tool calls) legitimately needs more than a few KB;
/// this bounds worst-case memory use per request against a client that sends
/// an oversized or endless body. 4 MiB comfortably covers a `multi_get` of
/// several large documents' worth of request framing while staying far below
/// what would let a handful of concurrent requests exhaust host memory.
const MAX_MCP_REQUEST_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Bounds on what one peer can hold open. They apply to every bind, loopback
/// or not, and are generous enough that no ordinary client reaches them.
#[derive(Clone, Copy, Debug)]
struct HttpLimits {
    /// Open TCP connections; one over the cap is closed on accept. Bounds file
    /// descriptors and per-connection memory.
    max_connections: usize,
    /// `/mcp` requests being answered at once; one over the cap gets a 503.
    /// `/health` is outside it, so a flood of tool calls cannot hide the
    /// server from `rqmd mcp status`.
    max_in_flight: usize,
    /// Time a client has to finish sending a request's headers, on a new or a
    /// kept-alive connection. Closes a connection that trickles them.
    header_timeout: Duration,
    /// Longest pause allowed between two chunks of a request body.
    body_idle_timeout: Duration,
}

impl Default for HttpLimits {
    fn default() -> Self {
        Self {
            max_connections: 512,
            max_in_flight: 64,
            header_timeout: Duration::from_secs(10),
            body_idle_timeout: Duration::from_secs(30),
        }
    }
}

/// Default `RQMD_MODEL_IDLE_TTL` in seconds — how long a GGUF model may sit
/// unused before the periodic sweep releases it. `0` disables the sweep.
const DEFAULT_MODEL_IDLE_TTL_SECS: u64 = 300;

/// Spawn a background task that periodically releases GGUF models idle for
/// longer than `RQMD_MODEL_IDLE_TTL` seconds (default 300; `0` disables).
/// Without this, query expansion (on by default) permanently ratchets a
/// long-lived daemon up by the ~2 GB generate model the first time it fires.
fn spawn_idle_eviction(server: RqmdServer) {
    let ttl_secs = std::env::var("RQMD_MODEL_IDLE_TTL")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(DEFAULT_MODEL_IDLE_TTL_SECS);

    if ttl_secs == 0 {
        return;
    }

    let ttl = Duration::from_secs(ttl_secs);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            let released = server.release_idle_models(ttl);
            if released > 0 {
                eprintln!("[rqmd-mcp] released {released} idle model(s) (ttl={ttl_secs}s)");
            }
        }
    });
}

/// Environment variable that makes the HTTP server exit after this many
/// seconds without a request.
pub const IDLE_EXIT_ENV: &str = "RQMD_MCP_IDLE_EXIT_SECS";

/// Parse `RQMD_MCP_IDLE_EXIT_SECS`: unset means no idle exit, anything but a
/// positive whole number of seconds is an error.
pub fn parse_idle_exit(value: Option<&str>) -> Result<Option<Duration>> {
    let Some(raw) = value else {
        return Ok(None);
    };
    match raw.trim().parse::<u64>() {
        Ok(secs) if secs > 0 => Ok(Some(Duration::from_secs(secs))),
        _ => bail!("{IDLE_EXIT_ENV} must be a positive whole number of seconds, got {raw:?}"),
    }
}

/// Idle-exit setting from the process environment.
pub fn idle_exit_from_env() -> Result<Option<Duration>> {
    parse_idle_exit(std::env::var(IDLE_EXIT_ENV).ok().as_deref())
}

/// Requests in progress, and when a request last began or ended. One lock, so
/// the idle check never pairs a zero count with a stale time.
struct Activity {
    state: Mutex<(usize, Instant)>,
}

/// Held while a request is being answered.
struct Busy(Arc<Activity>);

impl Activity {
    fn new() -> Self {
        Self {
            state: Mutex::new((0, Instant::now())),
        }
    }

    fn begin(self: &Arc<Self>) -> Busy {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        *state = (state.0 + 1, Instant::now());
        Busy(self.clone())
    }

    /// How long the server has had no request, or `None` while one is in progress.
    fn idle_for(&self) -> Option<Duration> {
        let (in_progress, last) = *self.state.lock().unwrap_or_else(|e| e.into_inner());
        (in_progress == 0).then(|| last.elapsed())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        *state = (state.0.saturating_sub(1), Instant::now());
    }
}

/// Resolves once the server has been idle for `ttl`.
async fn idle_expired(activity: Arc<Activity>, ttl: Duration) {
    loop {
        match activity.idle_for() {
            Some(idle) if idle >= ttl => return,
            Some(idle) => tokio::time::sleep(ttl - idle).await,
            None => tokio::time::sleep(ttl).await,
        }
    }
}

fn is_mcp_path(path: &str) -> bool {
    path == "/mcp" || path.starts_with("/mcp/")
}

/// Count requests to `/mcp` for the idle timer. `/health` and rejected hosts
/// never get here. A POST is answered over a response stream, so it stays in
/// progress until that stream ends; a GET is the long-lived event stream and
/// does not.
async fn track_activity(
    State(activity): State<Arc<Activity>>,
    req: Request,
    next: Next,
) -> Response {
    if !is_mcp_path(req.uri().path()) {
        return next.run(req).await;
    }
    let busy = activity.begin();
    let held = req.method() == Method::POST;
    let response = next.run(req).await;
    if !held {
        return response;
    }
    hold_until_finished(response, busy)
}

/// Keep `guard` alive until the response body is finished or dropped.
fn hold_until_finished<G: Send + Unpin + 'static>(response: Response, guard: G) -> Response {
    let (parts, body) = response.into_parts();
    Response::from_parts(
        parts,
        Body::new(Held {
            body,
            guard: Some(guard),
        }),
    )
}

/// Answer 503 to a `/mcp` request while `max_in_flight` of them are already
/// being answered. A POST holds its slot until its response stream ends; a GET
/// event stream lives as long as the client keeps it and holds none.
async fn limit_in_flight(
    State(slots): State<Arc<Semaphore>>,
    req: Request,
    next: Next,
) -> Response {
    if !is_mcp_path(req.uri().path()) {
        return next.run(req).await;
    }
    let Ok(slot) = slots.try_acquire_owned() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(axum::http::header::RETRY_AFTER, "1")],
            "too many requests in progress",
        )
            .into_response();
    };
    let held = req.method() == Method::POST;
    let response = next.run(req).await;
    if held {
        hold_until_finished(response, slot)
    } else {
        response
    }
}

/// Response body that keeps its guard alive until the body is finished or dropped.
struct Held<G> {
    body: Body,
    guard: Option<G>,
}

impl<G: Unpin> HttpBody for Held<G> {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let polled = Pin::new(&mut self.body).poll_frame(cx);
        if matches!(polled, Poll::Ready(None | Some(Err(_)))) {
            self.guard = None;
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

/// Run an MCP server over stdio (blocks until the client disconnects).
pub async fn run_stdio(server: RqmdServer) -> Result<()> {
    use rmcp::{serve_server, transport::stdio};
    spawn_idle_eviction(server.clone());
    server.track_prefetch(prefetch::spawn());
    let transport = stdio();
    serve_server(server, transport).await?.waiting().await?;
    Ok(())
}

/// Minimal, unauthenticated-safe response for `/health` — just confirms the
/// process behind this Host-validated endpoint is up. Anything more (pid,
/// on-disk paths) belongs behind `/health/daemon`, which only the CLI's own
/// daemon-lifecycle code (`rqmd mcp status`/`stop`) consumes.
#[derive(serde::Serialize)]
struct StatusBody {
    status: &'static str,
}

async fn health() -> Json<StatusBody> {
    Json(StatusBody { status: "ok" })
}

/// Full health payload used only by this CLI's own daemon lifecycle
/// (`daemon::fetch_health`) to confirm pid identity and index directory.
#[derive(serde::Serialize)]
struct DaemonHealthBody {
    pid: u32,
    index_dir: String,
}

/// The host as typed on the command line, minus the brackets a user may wrap
/// around an IPv6 literal (`[::1]` → `::1`). This is the form `bind` and
/// `IpAddr` parsing want.
pub fn bare_host(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host)
}

/// The host as it appears in a URL authority or `Host`/`Origin` header: IPv6
/// literals are canonicalised and bracketed (`0:0:0:0:0:0:0:1` → `[::1]`),
/// everything else is returned unchanged.
pub fn authority_host(host: &str) -> String {
    let bare = bare_host(host);
    match bare.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V6(ip)) => format!("[{ip}]"),
        _ => bare.to_string(),
    }
}

/// `host:port` safe to embed in a URL, with IPv6 literals bracketed.
pub fn host_port(host: &str, port: u16) -> String {
    format!("{}:{port}", authority_host(host))
}

/// Strip a trailing `:<port>` from a `Host` header value; a bracketed IPv6
/// literal (`[::1]:8181`) keeps its brackets (`[::1]`).
fn host_only(header_value: &str) -> &str {
    match header_value.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => host,
        _ => header_value,
    }
}

/// The host a request is addressed to, without its port: the `Host` header
/// (HTTP/1.1) or the URI authority (HTTP/2 `:authority`). `None` when neither
/// is present, the header is not text, or the two name different hosts.
fn requested_host(req: &Request) -> Option<&str> {
    let from_header = match req.headers().get(axum::http::header::HOST) {
        Some(value) => Some(host_only(value.to_str().ok()?)),
        None => None,
    };
    let from_authority = req.uri().authority().map(|a| a.host());
    match (from_header, from_authority) {
        (Some(header), Some(authority)) if header != authority => None,
        (Some(header), _) => Some(header),
        (None, authority) => authority,
    }
}

/// Reject any request whose host (see [`requested_host`]) isn't in the
/// allowlist, before it reaches `/health` or `/mcp` — closes the gap where
/// `/health` previously sat outside the Host validation
/// `StreamableHttpServerConfig` applies to `/mcp`, leaking to anything that
/// could reach the port regardless of Host.
async fn enforce_host_allowlist(
    State(allowed_hosts): State<Arc<Vec<String>>>,
    req: Request,
    next: Next,
) -> Response {
    let allowed = requested_host(&req)
        .map(|host| allowed_hosts.iter().any(|a| a == host))
        .unwrap_or(false);

    if allowed {
        next.run(req).await
    } else {
        (StatusCode::FORBIDDEN, "host not allowed").into_response()
    }
}

#[cfg(test)]
fn build_router(
    mcp_service: McpHttpService,
    allowed_hosts: Vec<String>,
    pid: u32,
    index_dir: String,
    activity: Arc<Activity>,
) -> Router {
    build_router_with(
        mcp_service,
        allowed_hosts,
        pid,
        index_dir,
        activity,
        HttpLimits::default(),
    )
}

/// The in-flight cap and the body-idle timeout, wrapped around `router`.
fn with_request_limits(router: Router, limits: HttpLimits) -> Router {
    router
        .layer(middleware::from_fn_with_state(
            Arc::new(Semaphore::new(limits.max_in_flight)),
            limit_in_flight,
        ))
        .layer(RequestBodyTimeoutLayer::new(limits.body_idle_timeout))
}

fn build_router_with(
    mcp_service: McpHttpService,
    allowed_hosts: Vec<String>,
    pid: u32,
    index_dir: String,
    activity: Arc<Activity>,
    limits: HttpLimits,
) -> Router {
    let allowed_hosts = Arc::new(allowed_hosts);
    let routes = Router::new()
        .route("/health", get(health))
        .route(
            "/health/daemon",
            get(move || {
                let index_dir = index_dir.clone();
                async move { Json(DaemonHealthBody { pid, index_dir }) }
            }),
        )
        .nest_service("/mcp", mcp_service)
        .layer(middleware::from_fn_with_state(activity, track_activity));
    with_request_limits(routes, limits)
        .layer(RequestBodyLimitLayer::new(MAX_MCP_REQUEST_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            allowed_hosts,
            enforce_host_allowlist,
        ))
}

/// Accept connections on `listener` and serve `router` on them until
/// `shutdown` completes, then let open connections finish. Unlike
/// `axum::serve` this enforces `limits.header_timeout` (hyper ignores it
/// without a timer) and `limits.max_connections`.
async fn serve_router(
    listener: tokio::net::TcpListener,
    router: Router,
    limits: HttpLimits,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let slots = Arc::new(Semaphore::new(limits.max_connections));
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let mut connections = tokio::task::JoinSet::new();
    tokio::pin!(shutdown);
    loop {
        let stream = tokio::select! {
            _ = &mut shutdown => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(err) => {
                    // Typically file-descriptor exhaustion; back off instead of spinning.
                    eprintln!("[rqmd-mcp] accept failed: {err}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
        };
        while connections.try_join_next().is_some() {}
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            drop(stream);
            continue;
        };
        let service = TowerToHyperService::new(router.clone());
        let mut stop = stop_rx.clone();
        connections.spawn(async move {
            let _slot = slot;
            // The auto builder reads the first bytes to pick HTTP/1 or HTTP/2
            // before any hyper timer runs, so bound that phase here.
            let detected =
                tokio::time::timeout(limits.header_timeout, protocol_detectable(&stream)).await;
            if !matches!(detected, Ok(true)) {
                return;
            }
            let mut builder = AutoBuilder::new(TokioExecutor::new());
            builder
                .http1()
                .timer(TokioTimer::new())
                .header_read_timeout(limits.header_timeout);
            builder
                .http2()
                .timer(TokioTimer::new())
                .keep_alive_interval(Some(limits.body_idle_timeout));
            let connection = builder.serve_connection_with_upgrades(TokioIo::new(stream), service);
            tokio::pin!(connection);
            tokio::select! {
                _ = connection.as_mut() => return,
                _ = stop.changed() => connection.as_mut().graceful_shutdown(),
            }
            let _ = connection.await;
        });
    }
    let _ = stop_tx.send(true);
    while connections.join_next().await.is_some() {}
    Ok(())
}

/// Wait until the peeked bytes are enough to tell HTTP/1 from the HTTP/2
/// preface, the same test the auto builder makes. Returns false when the
/// client closes first.
async fn protocol_detectable(stream: &tokio::net::TcpStream) -> bool {
    const PREFACE: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
    let mut buf = [0u8; 24];
    loop {
        match stream.peek(&mut buf).await {
            Ok(0) | Err(_) => return false,
            Ok(n) if n == PREFACE.len() || buf[..n] != PREFACE[..n] => return true,
            Ok(_) => tokio::time::sleep(Duration::from_millis(10)).await,
        }
    }
}

/// Wait for ctrl-c or SIGTERM so `serve_router` can shut down gracefully
/// instead of leaving the daemon as an orphan that never returns from
/// `serve()` (its stdin is `/dev/null`, so there is never an EOF to catch).
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

/// rmcp's own Host and Origin checks for `/mcp`. The Origin list mirrors the
/// Host allowlist with an explicit port — rmcp only applies its Origin
/// (DNS-rebinding) defense when it is non-empty, and it was previously never
/// set at all, silently disabling that check entirely.
fn http_server_config(allowed_hosts: &[String], port: u16) -> StreamableHttpServerConfig {
    let allowed_origins = allowed_hosts
        .iter()
        .flat_map(|h| [format!("http://{h}:{port}"), format!("https://{h}:{port}")])
        .collect();

    let mut config = StreamableHttpServerConfig::default();
    config.allowed_hosts = allowed_hosts.to_vec();
    config.allowed_origins = allowed_origins;
    config
}

/// Margin added on top of the longest a `query` call can run.
const SESSION_KEEP_ALIVE_MARGIN: Duration = Duration::from_secs(60);

/// How long an HTTP session may sit without a request before rmcp ends it.
/// A `query` can wait up to one tool timeout for the startup download and then
/// run for another, so the session must outlast two of them, and never less
/// than rmcp's own default.
fn session_keep_alive(tool_timeout: Duration) -> Duration {
    tool_timeout
        .saturating_mul(2)
        .saturating_add(SESSION_KEEP_ALIVE_MARGIN)
        .max(rmcp::transport::streamable_http_server::session::local::SessionConfig::DEFAULT_KEEP_ALIVE)
}

fn session_manager(tool_timeout: Duration) -> LocalSessionManager {
    let mut manager = LocalSessionManager::default();
    manager.session_config.keep_alive = Some(session_keep_alive(tool_timeout));
    manager
}

/// Run an MCP server over Streamable HTTP on the given host/port (blocks
/// until the server is shut down).
///
/// `idle_exit` (see [`parse_idle_exit`]) stops the server once no request has
/// arrived for that long.
///
/// `on_bound` fires once the listener has actually bound the port — the
/// right moment for a caller to record this process as the daemon (e.g.
/// write a pidfile), rather than doing so speculatively before the bind is
/// known to succeed.
pub async fn run_http(
    server: RqmdServer,
    host: &str,
    port: u16,
    idle_exit: Option<Duration>,
    on_bound: impl FnOnce() -> Result<()>,
) -> Result<()> {
    spawn_idle_eviction(server.clone());
    server.track_prefetch(prefetch::spawn());

    let mut allowed_hosts = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    let host_entry = authority_host(host);
    if !allowed_hosts.contains(&host_entry) {
        allowed_hosts.push(host_entry);
    }

    let addr = host_port(host, port);
    eprintln!("RQMD MCP server listening on http://{addr}/mcp");
    eprintln!("Health endpoint:            http://{addr}/health");

    let listener = tokio::net::TcpListener::bind((bare_host(host), port)).await?;
    on_bound()?;
    serve_http(
        listener,
        server,
        allowed_hosts,
        port,
        idle_exit,
        shutdown_signal(),
    )
    .await
}

/// Serve on an already-bound listener until `shutdown` completes or, when
/// `idle_exit` is set, no request has arrived for that long. Cancelling
/// the transport's token then ends every open SSE stream, so graceful
/// shutdown does not wait on a client that never disconnects.
async fn serve_http(
    listener: tokio::net::TcpListener,
    server: RqmdServer,
    allowed_hosts: Vec<String>,
    port: u16,
    idle_exit: Option<Duration>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    serve_http_with(
        listener,
        server,
        allowed_hosts,
        port,
        idle_exit,
        HttpLimits::default(),
        shutdown,
    )
    .await
}

async fn serve_http_with(
    listener: tokio::net::TcpListener,
    server: RqmdServer,
    allowed_hosts: Vec<String>,
    port: u16,
    idle_exit: Option<Duration>,
    limits: HttpLimits,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let config = http_server_config(&allowed_hosts, port);
    let streams = config.cancellation_token.clone();
    let sessions = session_manager(server.tool_timeout());

    let pid = std::process::id();
    let index_dir = server.index_dir().to_string_lossy().to_string();

    let service: McpHttpService =
        StreamableHttpService::new(move || Ok(server.clone()), Arc::new(sessions), config);

    let activity = Arc::new(Activity::new());
    let idle = {
        let activity = activity.clone();
        async move {
            match idle_exit {
                Some(ttl) => {
                    idle_expired(activity, ttl).await;
                    eprintln!("[rqmd-mcp] idle for {}s; shutting down", ttl.as_secs());
                }
                None => std::future::pending().await,
            }
        }
    };

    let router = build_router_with(service, allowed_hosts, pid, index_dir, activity, limits);
    serve_router(listener, router, limits, async move {
        tokio::select! {
            _ = shutdown => {}
            _ = idle => {}
        }
        streams.cancel();
    })
    .await
}

#[cfg(test)]
mod protocol_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::header::{CONTENT_LENGTH, HOST};
    use tower::ServiceExt;

    fn test_router() -> (Router, tempfile::TempDir) {
        test_router_with_hosts(&["localhost", "127.0.0.1"])
    }

    fn test_router_with_hosts(hosts: &[&str]) -> (Router, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let index_dir = dir.path().to_path_buf();
        let server = RqmdServer::new(index_dir.clone()).unwrap();
        let service: McpHttpService = StreamableHttpService::new(
            move || Ok(server.clone()),
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default(),
        );
        let router = build_router(
            service,
            hosts.iter().map(|h| h.to_string()).collect(),
            std::process::id(),
            index_dir.to_string_lossy().to_string(),
            Arc::new(Activity::new()),
        );
        (router, dir)
    }

    #[test]
    fn session_keep_alive_outlasts_the_tool_timeout() {
        let secs = Duration::from_secs;
        // Default timeout: never below rmcp's 300 s.
        assert_eq!(session_keep_alive(secs(120)), secs(300));
        assert_eq!(session_keep_alive(secs(1)), secs(300));
        // A raised timeout: two timeouts plus the margin.
        assert_eq!(session_keep_alive(secs(1500)), secs(3060));
        assert!(session_keep_alive(secs(1500)) > secs(1500));
        assert_eq!(
            session_manager(secs(1500)).session_config.keep_alive,
            Some(secs(3060))
        );
        // No overflow on an absurd value.
        assert!(session_keep_alive(Duration::MAX) >= secs(1500));
    }

    #[test]
    fn idle_exit_is_off_unless_set_and_takes_positive_whole_seconds() {
        assert_eq!(parse_idle_exit(None).unwrap(), None);
        assert_eq!(
            parse_idle_exit(Some("30")).unwrap(),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            parse_idle_exit(Some(" 7 ")).unwrap(),
            Some(Duration::from_secs(7))
        );
        for bad in ["0", "", "soon", "-1", "1.5", "10s"] {
            let err = parse_idle_exit(Some(bad)).unwrap_err().to_string();
            assert!(
                err.contains(IDLE_EXIT_ENV) && err.contains("positive whole number"),
                "{bad:?}: {err}"
            );
        }
    }

    /// A router that answers `/mcp` (POST and GET) and `/health` with a body
    /// the test controls, behind the activity middleware.
    fn activity_router(activity: Arc<Activity>) -> Router {
        Router::new()
            .route(
                "/mcp",
                axum::routing::post(|| async { "answered" }).get(|| async { "stream" }),
            )
            .route("/health", get(|| async { "ok" }))
            .layer(middleware::from_fn_with_state(activity, track_activity))
    }

    async fn send(router: &Router, method: &str, path: &str) -> Response {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        router.clone().oneshot(req).await.unwrap()
    }

    #[tokio::test]
    async fn only_mcp_requests_count_as_activity() {
        let activity = Arc::new(Activity::new());
        let router = activity_router(activity.clone());
        tokio::time::sleep(Duration::from_millis(60)).await;

        drop(send(&router, "GET", "/health").await);
        assert!(activity.idle_for().unwrap() >= Duration::from_millis(60));

        drop(send(&router, "GET", "/mcp").await);
        assert!(activity.idle_for().unwrap() < Duration::from_millis(60));
    }

    #[tokio::test]
    async fn a_post_stays_in_progress_until_its_response_is_finished() {
        let activity = Arc::new(Activity::new());
        let router = activity_router(activity.clone());

        let resp = send(&router, "POST", "/mcp").await;
        assert_eq!(activity.idle_for(), None, "response still being sent");
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], b"answered");
        assert!(activity.idle_for().is_some());

        let dropped = send(&router, "POST", "/mcp").await;
        assert_eq!(activity.idle_for(), None);
        drop(dropped);
        assert!(activity.idle_for().is_some());
    }

    #[tokio::test]
    async fn a_get_stream_is_not_counted_as_in_progress() {
        let activity = Arc::new(Activity::new());
        let router = activity_router(activity.clone());

        let stream = send(&router, "GET", "/mcp").await;
        assert!(activity.idle_for().is_some());
        drop(stream);
    }

    #[tokio::test]
    async fn health_allows_loopback_host_and_hides_internals() {
        let (router, _dir) = test_router();
        let req = Request::builder()
            .uri("/health")
            .header(HOST, "127.0.0.1")
            .body(Body::empty())
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(!text.contains("index_dir"), "response leaked: {text}");
        assert!(!text.contains("pid"), "response leaked: {text}");
    }

    #[tokio::test]
    async fn health_rejects_disallowed_host() {
        let (router, _dir) = test_router();
        let req = Request::builder()
            .uri("/health")
            .header(HOST, "evil.example.com")
            .body(Body::empty())
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn health_rejects_missing_host() {
        let (router, _dir) = test_router();
        let req = Request::builder()
            .uri("/health")
            .body(Body::empty())
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }

    /// An HTTP/2 request names its host in `:authority`, which reaches the
    /// router as the URI authority, usually with no `Host` header.
    async fn health_status(uri: &str, host: Option<&str>) -> StatusCode {
        let (router, _dir) = test_router();
        let mut req = Request::builder()
            .uri(uri)
            .version(axum::http::Version::HTTP_2);
        if let Some(host) = host {
            req = req.header(HOST, host);
        }
        let resp = router
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        resp.status()
    }

    #[tokio::test]
    async fn http2_authority_without_a_host_header_is_checked_against_the_allowlist() {
        for (uri, expected) in [
            ("http://127.0.0.1:8181/health", StatusCode::OK),
            ("http://localhost:8181/health", StatusCode::OK),
            ("http://[::1]:8181/health", StatusCode::FORBIDDEN),
            ("http://evil.example.com/health", StatusCode::FORBIDDEN),
        ] {
            assert_eq!(health_status(uri, None).await, expected, "{uri}");
        }
    }

    #[tokio::test]
    async fn a_host_header_that_disagrees_with_the_authority_is_rejected() {
        for (uri, host, expected) in [
            (
                "http://evil.example.com/health",
                "127.0.0.1",
                StatusCode::FORBIDDEN,
            ),
            (
                "http://127.0.0.1/health",
                "evil.example.com",
                StatusCode::FORBIDDEN,
            ),
            (
                "http://127.0.0.1:8181/health",
                "127.0.0.1:8181",
                StatusCode::OK,
            ),
        ] {
            assert_eq!(
                health_status(uri, Some(host)).await,
                expected,
                "{uri} {host}"
            );
        }
    }

    #[tokio::test]
    async fn oversized_request_body_is_rejected() {
        let (router, _dir) = test_router();
        let req = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header(HOST, "127.0.0.1")
            .header(CONTENT_LENGTH, (MAX_MCP_REQUEST_BODY_BYTES + 1).to_string())
            .body(Body::empty())
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn health_daemon_reports_pid_and_index_dir() {
        let (router, dir) = test_router();
        let req = Request::builder()
            .uri("/health/daemon")
            .header(HOST, "127.0.0.1")
            .body(Body::empty())
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["pid"], std::process::id());
        assert_eq!(json["index_dir"], dir.path().to_string_lossy().as_ref());
    }

    /// rmcp 3.x still serves a legacy (pre-2026-07-28) `initialize` handshake
    /// with a session, exactly as 2.x did — this pins that down as a
    /// regression guard for the rmcp 2.2.0 -> 3.4.1 upgrade.
    #[tokio::test]
    async fn legacy_initialize_returns_a_session_id() {
        let (router, _dir) = test_router();
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "1.0"}
            }
        });
        let req = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header(HOST, "127.0.0.1")
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .body(Body::from(body.to_string()))
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(
            resp.headers().get("Mcp-Session-Id").is_some(),
            "legacy initialize should still hand back a session id"
        );
    }

    /// rmcp 3.x's new `2026-07-28` protocol serves `server/discover` (and
    /// every other request) statelessly — no session is created, regardless
    /// of `legacy_session_mode` (which we never set and stays at its
    /// default). This is the one behavior genuinely new to 3.x that this
    /// daemon's clients could hit.
    ///
    /// A `2026-07-28` request also requires the `Mcp-Method` standard header
    /// (SEP-2243) once the server negotiates that version — omitting it is a
    /// hard 400 (`-32020`), confirmed by running this test against the real
    /// server before adding the header below.
    ///
    /// TODO(tyler): the assertions below are my best read of "stateless" for
    /// this test (200 OK, no `Mcp-Session-Id` issued) — see the rmcp 3.x
    /// migration guide (rust-sdk discussion #969, §10 "Stateless HTTP and
    /// subscription streams"). Since `RqmdServer` is a long-lived daemon
    /// with `Arc`-shared model/index state (`ml()`/`fts()` in `server.rs`),
    /// you may want this test to also assert something about the response
    /// body (e.g. `resultType`/`supportedVersions`) or about repeat calls
    /// never accumulating session state — adjust as you see fit.
    #[tokio::test]
    async fn discover_2026_07_28_is_stateless() {
        let (router, _dir) = test_router();
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "server/discover",
            "params": {
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                    "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1.0"},
                    "io.modelcontextprotocol/clientCapabilities": {}
                }
            }
        });
        let req = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header(HOST, "127.0.0.1")
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2026-07-28")
            .header("Mcp-Method", "server/discover")
            .body(Body::from(body.to_string()))
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(
            resp.headers().get("Mcp-Session-Id").is_none(),
            "a 2026-07-28 discover request must not create a session"
        );
    }

    #[test]
    fn host_port_brackets_and_canonicalises_ipv6_only() {
        assert_eq!(host_port("127.0.0.1", 8181), "127.0.0.1:8181");
        assert_eq!(host_port("localhost", 8181), "localhost:8181");
        assert_eq!(host_port("::1", 8181), "[::1]:8181");
        assert_eq!(host_port("[::1]", 8181), "[::1]:8181");
        assert_eq!(host_port("0:0:0:0:0:0:0:1", 8181), "[::1]:8181");
        assert_eq!(host_port("2001:DB8::1", 80), "[2001:db8::1]:80");
    }

    #[test]
    fn bare_host_strips_one_bracket_pair() {
        assert_eq!(bare_host("[::1]"), "::1");
        assert_eq!(bare_host("::1"), "::1");
        assert_eq!(bare_host("[::1"), "[::1");
    }

    #[test]
    fn host_only_keeps_ipv6_brackets() {
        assert_eq!(host_only("[::1]:8181"), "[::1]");
        assert_eq!(host_only("[::1]"), "[::1]");
        assert_eq!(host_only("localhost:8181"), "localhost");
    }

    async fn status_for_host(router: Router, host: &str) -> StatusCode {
        let req = Request::builder()
            .uri("/health")
            .header(HOST, host)
            .body(Body::empty())
            .unwrap();
        router.oneshot(req).await.unwrap().status()
    }

    #[tokio::test]
    async fn ipv6_loopback_host_header_is_allowed_only_when_configured() {
        let (router, _dir) = test_router_with_hosts(&["localhost", "127.0.0.1", "[::1]"]);
        assert_eq!(
            status_for_host(router.clone(), "[::1]:8181").await,
            StatusCode::OK
        );
        assert_eq!(
            status_for_host(router.clone(), "[::2]:8181").await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status_for_host(router.clone(), "evil.example:8181").await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(status_for_host(router, "::1").await, StatusCode::FORBIDDEN);

        let (v4_only, _dir) = test_router();
        assert_eq!(
            status_for_host(v4_only, "[::1]:8181").await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn ipv6_literal_binds_through_bare_host() {
        // Hosts without an IPv6 loopback can't exercise this; skip rather than fail.
        let Ok(listener) = tokio::net::TcpListener::bind((bare_host("[::1]"), 0)).await else {
            return;
        };
        assert!(listener.local_addr().unwrap().is_ipv6());
    }

    mod limits {
        use super::*;
        use axum::body::Bytes;
        use axum::routing::post;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpStream;

        fn tight() -> HttpLimits {
            HttpLimits {
                max_connections: 64,
                max_in_flight: 2,
                header_timeout: Duration::from_millis(200),
                body_idle_timeout: Duration::from_millis(200),
            }
        }

        /// Serve `router` through the real accept loop and return its port.
        async fn serve(router: Router, limits: HttpLimits) -> u16 {
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(serve_router(
                listener,
                with_request_limits(router, limits),
                limits,
                std::future::pending(),
            ));
            port
        }

        /// `/mcp` answers once the test adds a permit to `gate`; `started`
        /// counts the requests that reached the handler.
        fn gated_router(gate: Arc<Semaphore>, started: Arc<AtomicUsize>) -> Router {
            Router::new()
                .route(
                    "/mcp",
                    post(move |body: Bytes| {
                        let gate = gate.clone();
                        let started = started.clone();
                        async move {
                            started.fetch_add(1, Ordering::SeqCst);
                            gate.acquire().await.unwrap().forget();
                            format!("read {}", body.len())
                        }
                    }),
                )
                .route("/health", get(|| async { "ok" }))
        }

        async fn health_within(port: u16, limit: Duration) -> StatusCode {
            let url = format!("http://127.0.0.1:{port}/health");
            let resp = tokio::time::timeout(limit, reqwest::get(url))
                .await
                .expect("/health did not answer in time")
                .unwrap();
            StatusCode::from_u16(resp.status().as_u16()).unwrap()
        }

        async fn wait_for(started: &AtomicUsize, n: usize) {
            for _ in 0..200 {
                if started.load(Ordering::SeqCst) >= n {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!(
                "only {} requests reached the handler",
                started.load(Ordering::SeqCst)
            );
        }

        async fn post_status(port: u16) -> u16 {
            reqwest::Client::new()
                .post(format!("http://127.0.0.1:{port}/mcp"))
                .body("x")
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }

        #[tokio::test]
        async fn requests_past_the_in_flight_cap_get_503_and_health_still_answers() {
            let gate = Arc::new(Semaphore::new(0));
            let started = Arc::new(AtomicUsize::new(0));
            let port = serve(gated_router(gate.clone(), started.clone()), tight()).await;

            let held: Vec<_> = (0..2).map(|_| tokio::spawn(post_status(port))).collect();
            wait_for(&started, 2).await;

            let over_cap = tokio::time::timeout(Duration::from_secs(2), post_status(port))
                .await
                .expect("the over-cap request was queued instead of rejected");
            assert_eq!(over_cap, 503);
            assert_eq!(
                health_within(port, Duration::from_secs(1)).await,
                StatusCode::OK
            );

            gate.add_permits(3);
            for h in held {
                assert_eq!(h.await.unwrap(), 200);
            }
            assert_eq!(post_status(port).await, 200, "slots are released");
        }

        #[tokio::test]
        async fn a_client_that_trickles_its_headers_is_disconnected() {
            let port = serve(
                gated_router(Arc::new(Semaphore::new(0)), Arc::new(AtomicUsize::new(0))),
                tight(),
            )
            .await;
            let mut slow = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            slow.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n")
                .await
                .unwrap();

            assert_eq!(
                health_within(port, Duration::from_secs(1)).await,
                StatusCode::OK
            );
            let mut rest = Vec::new();
            tokio::time::timeout(Duration::from_secs(3), slow.read_to_end(&mut rest))
                .await
                .expect("the server kept a half-sent request open")
                .ok();
        }

        #[tokio::test]
        async fn a_silent_or_half_preface_client_is_disconnected() {
            let port = serve(
                gated_router(Arc::new(Semaphore::new(0)), Arc::new(AtomicUsize::new(0))),
                tight(),
            )
            .await;
            let mut silent = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let mut half = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            half.write_all(b"PRI * HTTP/2.0\r\n").await.unwrap();

            for client in [&mut silent, &mut half] {
                let mut rest = Vec::new();
                tokio::time::timeout(Duration::from_secs(3), client.read_to_end(&mut rest))
                    .await
                    .expect("the server kept a connection that never chose a protocol")
                    .ok();
            }
            assert_eq!(
                health_within(port, Duration::from_secs(1)).await,
                StatusCode::OK
            );
        }

        #[tokio::test]
        async fn a_stalled_request_body_is_cut_off_and_frees_its_slot() {
            let gate = Arc::new(Semaphore::new(100));
            let started = Arc::new(AtomicUsize::new(0));
            let limits = HttpLimits {
                max_in_flight: 1,
                ..tight()
            };
            let port = serve(gated_router(gate, started), limits).await;

            let mut slow = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            slow.write_all(
                b"POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 100\r\n\r\nabcde",
            )
            .await
            .unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(
                post_status(port).await,
                503,
                "the stalled body holds the slot"
            );

            let mut reply = Vec::new();
            tokio::time::timeout(Duration::from_secs(3), async {
                let mut buf = [0u8; 256];
                loop {
                    match slow.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            reply.extend_from_slice(&buf[..n]);
                            if reply.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                    }
                }
            })
            .await
            .expect("the stalled body was never cut off");
            assert!(
                !reply.starts_with(b"HTTP/1.1 200"),
                "{}",
                String::from_utf8_lossy(&reply)
            );
            assert_eq!(post_status(port).await, 200);
        }

        #[tokio::test]
        async fn connections_past_the_cap_are_closed() {
            let limits = HttpLimits {
                max_connections: 2,
                header_timeout: Duration::from_secs(30),
                ..tight()
            };
            let port = serve(
                gated_router(Arc::new(Semaphore::new(0)), Arc::new(AtomicUsize::new(0))),
                limits,
            )
            .await;
            let mut open = Vec::new();
            for _ in 0..2 {
                open.push(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let mut extra = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let mut buf = [0u8; 8];
            let n = tokio::time::timeout(Duration::from_secs(2), extra.read(&mut buf))
                .await
                .expect("the over-cap connection was kept open");
            assert!(matches!(n, Ok(0) | Err(_)));

            drop(open);
            for _ in 0..50 {
                if let Ok(Ok(resp)) = tokio::time::timeout(
                    Duration::from_millis(500),
                    reqwest::get(format!("http://127.0.0.1:{port}/health")),
                )
                .await
                    && resp.status().is_success()
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("connection slots were not released");
        }
    }
}
