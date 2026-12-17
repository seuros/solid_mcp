//! Caller for the Rails RPC endpoint, over docking links to a shuttlebay bay or over HTTP.
//! No retries: tools have side effects.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use breaker_machines::{AsyncCircuitBreaker, CircuitError, Policy, Recovery, Threshold};
use futures::StreamExt as _;
use mothership_hangar::{Bay, HailBody, HailFrame, LandingBody};
use rama::Service as _;
use rama::error::extra::OpaqueError;
use rama::graceful::WeakScope;
use rama::http::body::CollectOptions;
use rama::http::client::EasyHttpWebClient;
use rama::http::{
    Body, BodyExtractExt as _, HeaderValue, Request as HttpRequest, Response, header,
};
use rama::service::BoxService;
use rama::tls::client::TlsClientConfig;
use tokio::sync::Semaphore;
use tracing::warn;

use crate::protocol::{
    Credentials, Describe, Operation, Outcome, Reply, ReplyError, Request, VERSION,
};

/// Where Rails answers.
#[derive(Debug, Clone)]
pub enum Target {
    /// The bay this edge runs; the rackup mounts the endpoint at its root.
    Bay(Arc<Bay>),
    /// A Rails that runs elsewhere, e.g. `http://127.0.0.1:3000/_solid_mcp/v1`.
    Url(String),
}

#[derive(Clone)]
pub struct RpcConfig {
    pub target: Target,
    pub token: Vec<u8>,
    /// For `describe`, `identify` and `manifest`.
    pub control_deadline: Duration,
    /// For `dispatch`, which runs a tool.
    pub dispatch_deadline: Duration,
    pub max_concurrency: usize,
    pub max_reply_bytes: usize,
    pub failure_threshold: u32,
    pub failure_window: Duration,
    pub half_open_timeout: Duration,
}

impl std::fmt::Debug for RpcConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RpcConfig").field("target", &self.target).finish_non_exhaustive()
    }
}

impl RpcConfig {
    #[must_use]
    pub const fn new(target: Target, token: Vec<u8>) -> Self {
        Self {
            target,
            token,
            control_deadline: Duration::from_secs(1),
            dispatch_deadline: Duration::from_secs(120),
            max_concurrency: 64,
            max_reply_bytes: 8 * 1024 * 1024,
            failure_threshold: 5,
            failure_window: Duration::from_secs(10),
            half_open_timeout: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("rails rpc deadline expired")]
    Deadline,
    #[error("rails rpc circuit is open")]
    CircuitOpen,
    #[error("rails rpc returned HTTP {0}")]
    Http(u16),
    #[error("rails rpc transport failure: {0}")]
    Transport(String),
    #[error("rails rpc returned an invalid reply: {0}")]
    InvalidReply(String),
    #[error("rails rpc configuration is invalid: {0}")]
    Config(&'static str),
}

impl From<ReplyError> for RpcError {
    fn from(error: ReplyError) -> Self {
        Self::InvalidReply(error.to_string())
    }
}

enum Transport {
    Docking(Arc<Bay>),
    Http { url: String, client: BoxService<HttpRequest, Response, OpaqueError> },
}

pub struct RpcClient {
    transport: Transport,
    authorization: HeaderValue,
    control_deadline: Duration,
    dispatch_deadline: Duration,
    max_reply_bytes: usize,
    permits: Arc<Semaphore>,
    breaker: AsyncCircuitBreaker,
}

impl std::fmt::Debug for RpcClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let target = match &self.transport {
            Transport::Docking(_) => "bay",
            Transport::Http { url, .. } => url.as_str(),
        };
        f.debug_struct("RpcClient")
            .field("target", &target)
            .field("circuit_open", &self.breaker.is_open())
            .finish_non_exhaustive()
    }
}

impl RpcClient {
    /// # Errors
    ///
    /// [`RpcError::Config`] for an unusable URL, token, deadline or limit.
    pub fn new(config: &RpcConfig) -> Result<Self, RpcError> {
        let transport = match &config.target {
            Target::Bay(bay) => Transport::Docking(Arc::clone(bay)),
            Target::Url(url) => {
                let url = url.trim_end_matches('/').to_owned();
                if !(url.starts_with("https://") || is_loopback_http(&url)) {
                    return Err(RpcError::Config(
                        "rails url must be https, or http on loopback: it carries credentials",
                    ));
                }
                Transport::Http { url, client: http_client() }
            }
        };
        if config.token.is_empty() {
            return Err(RpcError::Config("rpc token must not be empty"));
        }
        if config.control_deadline.is_zero() || config.dispatch_deadline.is_zero() {
            return Err(RpcError::Config("rpc deadlines must be non-zero"));
        }
        if config.max_concurrency == 0 {
            return Err(RpcError::Config("rpc max_concurrency must be at least 1"));
        }
        let mut authorization =
            HeaderValue::from_bytes(&[b"Bearer ", config.token.as_slice()].concat())
                .map_err(|_| RpcError::Config("rpc token is not a valid header value"))?;
        authorization.set_sensitive(true);

        Ok(Self {
            transport,
            authorization,
            control_deadline: config.control_deadline,
            dispatch_deadline: config.dispatch_deadline,
            max_reply_bytes: config.max_reply_bytes.max(1),
            permits: Arc::new(Semaphore::new(config.max_concurrency)),
            breaker: AsyncCircuitBreaker::new("solid_mcp.rails_rpc", circuit_policy(config)?),
        })
    }

    #[must_use]
    pub fn is_circuit_open(&self) -> bool {
        self.breaker.is_open()
    }

    /// The endpoint's `describe`, checked against what this edge needs.
    ///
    /// # Errors
    ///
    /// The call's failure, or [`RpcError::InvalidReply`] when Rails answered but cannot serve this edge.
    pub async fn describe(&self) -> Result<Describe, RpcError> {
        let reply = self.call(Request::new(Operation::Describe)).await?;
        if reply.outcome != Outcome::Accepted {
            return Err(RpcError::InvalidReply(format!("describe was {:?}", reply.outcome)));
        }
        let describe = reply.describe.ok_or(ReplyError::Missing("describe", "describe"))?;
        if !describe.supported_versions.contains(&VERSION) {
            return Err(RpcError::InvalidReply(format!("rails does not speak rpc v{VERSION}")));
        }
        if let Some(missing) = crate::protocol::REQUIRED_CAPABILITIES
            .iter()
            .find(|capability| !describe.capabilities.iter().any(|served| served == *capability))
        {
            return Err(RpcError::InvalidReply(format!("rails does not serve {missing}")));
        }
        Ok(describe)
    }

    /// # Errors
    ///
    /// See [`Self::call`].
    pub async fn identify(&self, credentials: Credentials) -> Result<Reply, RpcError> {
        self.call(Request::new(Operation::Identify).with_credentials(credentials)).await
    }

    /// # Errors
    ///
    /// See [`Self::call`].
    pub async fn manifest(&self, credentials: Credentials) -> Result<Reply, RpcError> {
        self.call(Request::new(Operation::Manifest).with_credentials(credentials)).await
    }

    /// # Errors
    ///
    /// See [`Self::call`].
    pub async fn dispatch(
        &self,
        credentials: Credentials,
        message: serde_json::Value,
    ) -> Result<Reply, RpcError> {
        self.call(
            Request::new(Operation::Dispatch).with_credentials(credentials).with_message(message),
        )
        .await
    }

    /// A validated reply; `denied` and `fault` are `Ok`, they are Rails' answer.
    ///
    /// # Errors
    ///
    /// Transport, deadline, open circuit, non-2xx, or a reply that does not answer `request`.
    pub async fn call(&self, request: Request) -> Result<Reply, RpcError> {
        // Only describe is control traffic; the rest runs the app's Gateway and listings.
        // A docked call is bounded by the bay's queue and request timeouts, which
        // recycle a stuck worker; an outer timer would drop the call before that happens.
        let deadline = match (&self.transport, request.operation) {
            (_, Operation::Describe) => Some(self.control_deadline),
            (Transport::Docking(_), _) => None,
            (Transport::Http { .. }, _) => Some(self.dispatch_deadline),
        };
        let body = serde_json::to_vec(&request)
            .map_err(|error| RpcError::Transport(format!("cannot encode request: {error}")))?;

        let outcome = self
            .breaker
            .call(|| async {
                match deadline {
                    Some(deadline) => tokio::time::timeout(deadline, self.send(body, &request))
                        .await
                        .unwrap_or(Err(RpcError::Deadline)),
                    None => self.send(body, &request).await,
                }
            })
            .await;
        match outcome {
            Ok(reply) => Ok(reply),
            Err(CircuitError::Execution(error)) => {
                warn!(operation = request.operation.as_str(), %error, "Rails RPC failed");
                Err(error)
            }
            Err(_) => Err(RpcError::CircuitOpen),
        }
    }

    async fn send(&self, body: Vec<u8>, request: &Request) -> Result<Reply, RpcError> {
        let operation = request.operation.as_str();
        let text = match &self.transport {
            // The bay queues on its own; on its own task, a call the caller gave up on still
            // reaches the bay's timeout, which recycles a stuck worker.
            Transport::Docking(bay) => {
                let call = dock(
                    Arc::clone(bay),
                    self.authorization.clone(),
                    self.max_reply_bytes,
                    operation,
                    body,
                );
                tokio::spawn(call)
                    .await
                    .map_err(|error| RpcError::Transport(format!("bay call failed: {error}")))??
            }
            Transport::Http { url, client } => {
                let _permit = self.permits.acquire().await.map_err(|_| {
                    RpcError::Transport("rpc concurrency limiter closed".to_owned())
                })?;
                self.post(client, &format!("{url}/{operation}"), body).await?
            }
        };
        let reply: Reply = serde_json::from_slice(&text)
            .map_err(|error| RpcError::InvalidReply(error.to_string()))?;
        reply.validate_for(request)?;
        Ok(reply)
    }

    async fn post(
        &self,
        client: &BoxService<HttpRequest, Response, OpaqueError>,
        url: &str,
        body: Vec<u8>,
    ) -> Result<Vec<u8>, RpcError> {
        let http_request = HttpRequest::post(url)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json")
            .header(header::AUTHORIZATION, self.authorization.clone())
            .body(Body::from(body))
            .map_err(|error| RpcError::Transport(format!("cannot build request: {error}")))?;
        let response = client
            .serve(http_request)
            .await
            .map_err(|error| RpcError::Transport(error.to_string()))?;
        if !response.status().is_success() {
            return Err(RpcError::Http(response.status().as_u16()));
        }
        let text = response
            .into_body()
            .try_into_string_with(CollectOptions::new().with_max_size(self.max_reply_bytes))
            .await
            .map_err(|error| RpcError::Transport(format!("cannot read reply: {error}")))?;
        Ok(text.into_bytes())
    }
}

/// One POST through the bay; a request the app never saw is not retried here either.
async fn dock(
    bay: Arc<Bay>,
    authorization: HeaderValue,
    max_reply_bytes: usize,
    operation: &'static str,
    body: Vec<u8>,
) -> Result<Vec<u8>, RpcError> {
    let len = body.len().to_string();
    let mut hail = HailFrame::default();
    for (name, value) in [
        (&b"REQUEST_METHOD"[..], &b"POST"[..]),
        (b"SCRIPT_NAME", b""),
        (b"PATH_INFO", format!("/{operation}").as_bytes()),
        (b"QUERY_STRING", b""),
        (b"SERVER_NAME", b"localhost"),
        (b"SERVER_PORT", b"80"),
        (b"SERVER_PROTOCOL", b"HTTP/1.1"),
        (b"SERVER_SOFTWARE", concat!("solid_mcp/", env!("CARGO_PKG_VERSION")).as_bytes()),
        (b"REMOTE_ADDR", b"127.0.0.1"),
        (b"CONTENT_TYPE", b"application/json"),
        (b"CONTENT_LENGTH", len.as_bytes()),
        (b"HTTP_ACCEPT", b"application/json"),
        (b"HTTP_AUTHORIZATION", authorization.as_bytes()),
    ] {
        hail.param(name, value);
    }
    let mut body = HailBody::Memory(body.into());
    let landing = bay
        .dispatch(&mut hail, &mut body, false)
        .await
        .map_err(|error| RpcError::Transport(error.to_string()))?;
    if !(200..300).contains(&landing.status) {
        return Err(RpcError::Http(landing.status));
    }
    let mut text = Vec::new();
    match landing.body {
        LandingBody::Empty => {}
        LandingBody::Full(bytes) => text.extend_from_slice(&bytes),
        LandingBody::Stream { first, mut rest } => {
            for chunk in first {
                text.extend_from_slice(&chunk);
            }
            while let Some(chunk) = rest.next().await {
                let chunk = chunk.map_err(|error| RpcError::Transport(error.to_string()))?;
                text.extend_from_slice(&chunk);
                if text.len() > max_reply_bytes {
                    return Err(RpcError::Transport("reply over the size limit".to_owned()));
                }
            }
        }
        LandingBody::File(_) | LandingBody::Tunnel(_) => {
            return Err(RpcError::InvalidReply("reply is not a JSON body".to_owned()));
        }
    }
    if text.len() > max_reply_bytes {
        return Err(RpcError::Transport("reply over the size limit".to_owned()));
    }
    Ok(text)
}

/// `http://` to loopback, with no userinfo: anything else carries credentials in clear.
fn is_loopback_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return false;
    }
    let host = authority.strip_prefix('[').map_or_else(
        || authority.split(':').next().map(str::to_owned),
        |bracketed| bracketed.split(']').next().map(|host| format!("[{host}]")),
    );
    matches!(host.as_deref(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

fn http_client() -> BoxService<HttpRequest, Response, OpaqueError> {
    EasyHttpWebClient::connector_builder(WeakScope::detached())
        .with_default_tcp_connector()
        .with_default_dns_connector()
        .without_proxy_support()
        .with_tls_support_using_rustls(TlsClientConfig::new().with_alpn_http_auto())
        .with_default_http_connector()
        .with_default_connection_pool()
        .without_alt_svc()
        .build_client()
        .boxed()
}

fn circuit_policy(config: &RpcConfig) -> Result<Policy, RpcError> {
    const SHORTEST: Duration = Duration::from_millis(1);
    let count = |value: u32| NonZeroU32::new(value).unwrap_or(NonZeroU32::MIN);
    let recovery = Recovery::new(
        config.half_open_timeout.max(SHORTEST),
        0.0,
        NonZeroU32::new(2).unwrap_or(NonZeroU32::MIN),
        NonZeroU32::MIN,
    );
    Threshold::new(Some(count(config.failure_threshold)), None, 0)
        .zip(recovery)
        .and_then(|(threshold, recovery)| {
            Policy::new(threshold, config.failure_window.max(SHORTEST), recovery, None)
        })
        .ok_or(RpcError::Config("rpc circuit breaker settings are out of range"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_is_for_loopback_only() {
        for url in ["http://127.0.0.1:3000/x", "http://localhost/x", "http://[::1]:80"] {
            assert!(is_loopback_http(url), "{url}");
        }
        for url in [
            "http://10.0.0.5:3000/x",
            "http://localhost.evil.com/x",
            "https://rails",
            "http://evil.com:1@localhost/x",
            "http://localhost@evil.com/x",
            "http://localhost:3000@evil.com/x",
        ] {
            assert!(!is_loopback_http(url), "{url}");
        }
    }
}
