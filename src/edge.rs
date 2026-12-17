//! The MCP side: authenticate through Rails, show each caller their manifest, forward calls.

use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use mcp_host::prelude::*;
use mcp_host::protocol::types::{InputRequest, ToolAnnotations};
use mcp_host::registry::steps::{Answers, Step, asking, drive};
use mcp_host::registry::tools::ToolInfo;
use mcp_host::server::handler::RequestContext;
use mcp_host::server::middleware::MiddlewareFn;
use mcp_host::server::profile::SessionProfile;
use mcp_host::server::session::Session;
use mcp_host::transport::http::{
    HttpAuthFuture, HttpAuthOutcome, HttpAuthRequest, HttpAuthenticator, HttpTransportError,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

use crate::protocol::{Credentials, Manifest, Outcome, Reply};
use crate::rpc::RpcClient;

mod catalog;

pub use catalog::{ProxyPrompt, ProxyResource, ProxyTemplate, RailsCompletions};

const CREDENTIALS_KEY: &str = "solid_mcp.credentials";
const MANIFEST_KEY: &str = "solid_mcp.manifest";
const APPLIED_KEY: &str = "solid_mcp.applied";

const PROTOCOL_VERSION_META: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_CAPABILITIES_META: &str = "io.modelcontextprotocol/clientCapabilities";
const CLIENT_INFO_META: &str = "io.modelcontextprotocol/clientInfo";
/// Rails is always asked statelessly, whichever protocol the client speaks.
const RAILS_PROTOCOL_VERSION: &str = "2026-07-28";

const MAX_CACHED_IDENTITIES: usize = 10_000;
const INVALID_PARAMS: i64 = -32_602;
const MAX_CACHED_MANIFESTS: usize = 256;
const MANIFEST_IDLE: Duration = Duration::from_secs(300);

struct CachedProfile {
    profile: Arc<SessionProfile>,
    used: std::sync::Mutex<Instant>,
}

/// Session profiles by manifest digest.
#[derive(Default)]
pub struct Manifests(DashMap<String, CachedProfile>);

impl Manifests {
    fn get(&self, digest: &str) -> Option<Arc<SessionProfile>> {
        self.0.get(digest).map(|cached| {
            *cached.used.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Instant::now();
            Arc::clone(&cached.profile)
        })
    }

    /// Cache `manifest` under its own digest, which is returned. Past the cap, entries
    /// unused for a while make room; recently used ones stay, so a request between
    /// authentication and the middleware always finds its manifest.
    fn insert(&self, manifest: Manifest, rpc: &Arc<RpcClient>) -> Result<String, String> {
        let mut profile = SessionProfile::new(&manifest.digest);
        for tool in manifest.tools {
            let proxy = ProxyTool::new(Arc::clone(rpc), tool.definition, tool.asks_for_input)?;
            profile.tool_extras.push(Arc::new(proxy));
        }
        for prompt in manifest.prompts {
            profile
                .prompt_extras
                .push(Arc::new(ProxyPrompt::new(Arc::clone(rpc), prompt.definition)?));
        }
        for resource in manifest.resources {
            let proxy = ProxyResource::new(Arc::clone(rpc), resource.definition)?;
            profile.resource_extras.push(Arc::new(proxy));
        }
        for template in manifest.resource_templates {
            let proxy = ProxyTemplate::new(Arc::clone(rpc), template.definition)?;
            profile.resource_template_extras.push(Arc::new(proxy));
        }
        if self.0.len() >= MAX_CACHED_MANIFESTS {
            self.0.retain(|_, cached| {
                let used = *cached.used.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                used.elapsed() < MANIFEST_IDLE
            });
        }
        let cached = CachedProfile {
            profile: Arc::new(profile),
            used: std::sync::Mutex::new(Instant::now()),
        };
        self.0.insert(manifest.digest.clone(), cached);
        Ok(manifest.digest)
    }
}

struct Identity {
    principal: AuthenticatedPrincipal,
    digest: String,
    expires: Instant,
}

/// Rails' Gateway decides who the caller is; answers are cached for `ttl` per credential.
pub struct RailsAuthenticator {
    rpc: Arc<RpcClient>,
    manifests: Arc<Manifests>,
    identities: DashMap<String, Identity>,
    ttl: Duration,
}

impl std::fmt::Debug for RailsAuthenticator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RailsAuthenticator").field("ttl", &self.ttl).finish_non_exhaustive()
    }
}

impl RailsAuthenticator {
    #[must_use]
    pub fn new(rpc: Arc<RpcClient>, manifests: Arc<Manifests>, ttl: Duration) -> Self {
        Self { rpc, manifests, identities: DashMap::new(), ttl }
    }

    async fn identify(
        &self,
        credentials: &Credentials,
    ) -> Result<(AuthenticatedPrincipal, String), HttpTransportError> {
        let unavailable = |error: String| HttpTransportError::Internal(format!("rails: {error}"));
        let reply =
            self.rpc.identify(credentials.clone()).await.map_err(|e| unavailable(e.to_string()))?;
        match reply.outcome {
            Outcome::Accepted => {}
            Outcome::Denied => return Err(HttpTransportError::Unauthorized),
            Outcome::Fault => return Err(unavailable(reply.reason.unwrap_or_default())),
        }
        let (Some(principal), Some(mut digest)) = (reply.principal, reply.manifest_digest) else {
            return Err(unavailable("identify reply is incomplete".to_owned()));
        };
        if self.manifests.get(&digest).is_none() {
            let reply = self
                .rpc
                .manifest(credentials.clone())
                .await
                .map_err(|e| unavailable(e.to_string()))?;
            let manifest = accepted_manifest(reply).map_err(unavailable)?;
            // The manifest may have changed since identify: serve the one fetched.
            digest = self.manifests.insert(manifest, &self.rpc).map_err(unavailable)?;
        }
        // One credential per principal: a stateful session never carries two callers' credentials.
        let subject = format!("{}.{}", principal.subject, credential_fingerprint(credentials));
        Ok((AuthenticatedPrincipal::new(principal.source, subject), digest))
    }

    fn remember(&self, key: String, principal: &AuthenticatedPrincipal, digest: &str) {
        if self.identities.len() >= MAX_CACHED_IDENTITIES {
            let now = Instant::now();
            self.identities.retain(|_, identity| identity.expires > now);
        }
        if self.identities.len() < MAX_CACHED_IDENTITIES {
            let identity = Identity {
                principal: principal.clone(),
                digest: digest.to_owned(),
                expires: Instant::now() + self.ttl,
            };
            self.identities.insert(key, identity);
        }
    }
}

impl HttpAuthenticator for RailsAuthenticator {
    fn authenticate<'a>(&'a self, request: HttpAuthRequest<'a>) -> HttpAuthFuture<'a> {
        let credentials = credentials_of(&request);
        Box::pin(async move {
            let key = cache_key(&credentials);
            let cached = self
                .identities
                .get(&key)
                .filter(|identity| identity.expires > Instant::now())
                .map(|identity| (identity.principal.clone(), identity.digest.clone()));
            let (principal, digest) = match cached {
                Some(found) if self.manifests.get(&found.1).is_some() => found,
                _ => {
                    let (principal, digest) = self.identify(&credentials).await?;
                    self.remember(key, &principal, &digest);
                    (principal, digest)
                }
            };
            Ok(HttpAuthOutcome::new(principal)
                .with_state(CREDENTIALS_KEY, json!(credentials))
                .with_state(MANIFEST_KEY, json!(digest)))
        })
    }
}

fn accepted_manifest(reply: Reply) -> Result<Manifest, String> {
    match (reply.outcome, reply.manifest) {
        (Outcome::Accepted, Some(manifest)) => Ok(manifest),
        (outcome, _) => {
            Err(format!("manifest was {outcome:?}: {}", reply.reason.unwrap_or_default()))
        }
    }
}

fn credentials_of(request: &HttpAuthRequest<'_>) -> Credentials {
    let mut headers: std::collections::BTreeMap<String, String> =
        request.headers.iter().map(|(name, value)| (name.to_owned(), value.to_owned())).collect();
    if let Some(authorization) = request.authorization {
        headers.insert("authorization".to_owned(), authorization.to_owned());
    }
    Credentials { headers, peer: request.peer.map(|peer| peer.to_string()) }
}

/// Everything Rails authenticates on, peer included.
fn credential_fingerprint(credentials: &Credentials) -> String {
    let encoded = serde_json::to_vec(credentials).unwrap_or_default();
    hex::encode(&Sha256::digest(encoded)[..8])
}

fn cache_key(credentials: &Credentials) -> String {
    let encoded = serde_json::to_vec(credentials).unwrap_or_default();
    hex::encode(Sha256::digest(encoded))
}

/// Gives each session the tools, prompts and resources of its caller's manifest, swapping them when the digest changes.
#[must_use]
pub fn manifest_middleware(manifests: Arc<Manifests>) -> MiddlewareFn {
    Arc::new(move |ctx: RequestContext| {
        let session = &ctx.session;
        let Some(Value::String(digest)) = session.get_state(MANIFEST_KEY) else {
            return Ok(ctx);
        };
        if session.get_state(APPLIED_KEY).as_ref().and_then(Value::as_str) == Some(digest.as_str())
        {
            return Ok(ctx);
        }
        let profile = manifests
            .get(&digest)
            .ok_or_else(|| McpError::internal("manifest_unavailable", "manifest is not cached"))?;
        session.clear_customizations();
        session
            .apply_profile(&profile)
            .map_err(|error| McpError::internal("manifest_invalid", error.to_string()))?;
        session.set_state(APPLIED_KEY, Value::String(digest));
        Ok(ctx)
    })
}

/// What the client presented when it authenticated this session.
fn caller_credentials(session: &Session) -> Option<Credentials> {
    session.get_state(CREDENTIALS_KEY).and_then(|value| serde_json::from_value(value).ok())
}

/// Rails is asked statelessly, with the client's own capabilities and info.
fn stateless_meta(session: &Session) -> Map<String, Value> {
    let mut meta = Map::new();
    meta.insert(PROTOCOL_VERSION_META.to_owned(), json!(RAILS_PROTOCOL_VERSION));
    meta.insert(
        CLIENT_CAPABILITIES_META.to_owned(),
        session.capabilities().map_or_else(|| json!({}), |c| json!(c)),
    );
    if let Some(info) = session.client_info() {
        meta.insert(CLIENT_INFO_META.to_owned(), json!(info));
    }
    meta
}

#[derive(Debug, Serialize, Deserialize)]
struct Checkpoint {
    /// Rails' own requestState, opaque here.
    state: Value,
    keys: Vec<String>,
}

/// A Rails tool, listed from the manifest and run through `dispatch`.
pub struct ProxyTool {
    rpc: Arc<RpcClient>,
    info: ToolInfo,
    asks_for_input: bool,
}

impl ProxyTool {
    /// # Errors
    ///
    /// The definition is not a `tools/list` entry.
    pub fn new(
        rpc: Arc<RpcClient>,
        definition: Value,
        asks_for_input: bool,
    ) -> Result<Self, String> {
        let mut info: ToolInfo = serde_json::from_value(definition)
            .map_err(|error| format!("manifest tool: {error}"))?;
        info.execution = None;
        Ok(Self { rpc, info, asks_for_input })
    }

    fn message(
        &self,
        ctx: &ExecutionContext<'_>,
        at: Option<&Checkpoint>,
        answers: &Answers,
    ) -> Value {
        let meta = stateless_meta(ctx.session);
        let mut params = json!({ "name": self.info.name, "arguments": ctx.params, "_meta": meta });
        if let Some(at) = at {
            let responses: Map<String, Value> = at
                .keys
                .iter()
                .filter_map(|key| answers.get(key).map(|answer| (key.clone(), answer.clone())))
                .collect();
            params["requestState"] = at.state.clone();
            params["inputResponses"] = Value::Object(responses);
        }
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params })
    }
}

impl Tool for ProxyTool {
    fn name(&self) -> &str {
        &self.info.name
    }

    fn title(&self) -> Option<&str> {
        self.info.title.as_deref()
    }

    fn description(&self) -> Option<&str> {
        self.info.description.as_deref()
    }

    fn icons(&self) -> Option<Vec<Icon>> {
        self.info.icons.clone()
    }

    fn input_schema(&self) -> Value {
        self.info.input_schema.clone()
    }

    fn output_schema(&self) -> Option<Value> {
        self.info.output_schema.clone()
    }

    fn annotations(&self) -> Option<ToolAnnotations> {
        self.info.annotations.clone()
    }

    fn meta(&self) -> Option<Map<String, Value>> {
        self.info.meta.clone()
    }

    fn asks(&self) -> Option<mcp_host::protocol::capabilities::ClientCapabilities> {
        self.asks_for_input.then(|| asking(true, false, false))
    }

    fn execute<'a>(&'a self, ctx: ExecutionContext<'a>) -> ToolFuture<'a> {
        Box::pin(async move {
            let credentials = caller_credentials(ctx.session)
                .ok_or_else(|| ToolError::Internal("caller credentials are missing".to_owned()))?;
            drive(&ctx, |at: Option<Checkpoint>, answers: Answers| {
                let message = self.message(&ctx, at.as_ref(), &answers);
                let credentials = credentials.clone();
                async move {
                    let reply = self
                        .rpc
                        .dispatch(credentials, message)
                        .await
                        .map_err(|error| ToolError::Execution(error.to_string()))?;
                    interpret(reply)
                }
            })
            .await
        })
    }
}

fn interpret(reply: Reply) -> Result<Step<Checkpoint>, ToolError> {
    match reply.outcome {
        Outcome::Accepted => {}
        Outcome::Denied => {
            return Err(ToolError::Execution(format!(
                "denied: {}",
                reply.reason.unwrap_or_default()
            )));
        }
        Outcome::Fault => return Err(ToolError::Internal(reply.reason.unwrap_or_default())),
    }
    let body = reply.response.and_then(|response| response.body).unwrap_or_default();
    if let Some(error) = body.get("error") {
        let message =
            error.get("message").and_then(Value::as_str).unwrap_or("Rails refused the call");
        return Err(match error.get("code").and_then(Value::as_i64) {
            Some(INVALID_PARAMS) => ToolError::InvalidArguments(message.to_owned()),
            _ => ToolError::Execution(message.to_owned()),
        });
    }
    let Some(Value::Object(mut result)) = body.get("result").cloned() else {
        return Err(ToolError::Internal("dispatch reply carries no result".to_owned()));
    };
    if result.get("resultType").and_then(Value::as_str) == Some("input_required") {
        let requests: std::collections::BTreeMap<String, InputRequest> =
            serde_json::from_value(result.remove("inputRequests").unwrap_or_default())
                .map_err(|error| ToolError::Internal(format!("inputRequests: {error}")))?;
        let keys = requests.keys().cloned().collect();
        let checkpoint =
            Checkpoint { state: result.remove("requestState").unwrap_or_default(), keys };
        return Ok(Step::Ask { checkpoint, requests: requests.into_iter().collect() });
    }
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        return Err(ToolError::Execution(text_of(&result)));
    }
    if let Some(Value::Object(structured)) = result.remove("structuredContent") {
        return Ok(Step::Done(ToolOutput::json(structured)));
    }
    let content = serde_json::from_value(result.remove("content").unwrap_or_else(|| json!([])))
        .map_err(|error| ToolError::Internal(format!("content: {error}")))?;
    Ok(Step::Done(ToolOutput::Content(content)))
}

fn text_of(result: &Map<String, Value>) -> String {
    result
        .get("content")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| block.get("text")?.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
