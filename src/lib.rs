//! SolidMCP: an MCP edge in front of Rails.

pub mod config;
pub mod edge;
pub mod protocol;
pub mod rpc;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context as _, Result};
use base64::Engine as _;
use mcp_host::registry::tools::ToolBreakerConfig;
use mcp_host::server::Server;
use mcp_host::transport::http::{HttpHealthCheck, HttpTransport, HttpTransportConfig};
use mothership_hangar::{Bay, BayConfig, HttpBaySettings};

use crate::config::{BaySpec, Config, Rails};
use crate::edge::{Manifests, RailsAuthenticator, RailsCompletions, manifest_middleware};
use crate::rpc::{RpcClient, RpcConfig, Target};
use mcp_host::registry::resources::ResourceRetryConfig;

const BAY_NAME: &str = "rails";
const DRAIN: Duration = Duration::from_secs(10);
const PROBE_INTERVAL: Duration = Duration::from_secs(5);

/// Start (or reach) Rails, ask it who it is, then serve MCP until shutdown.
///
/// # Errors
///
/// Rails cannot start or serve this edge, or the transport fails to start.
pub async fn serve(config: Config) -> Result<()> {
    let token = config.rpc_token.clone().unwrap_or_else(random_token);
    let (target, bay) = match &config.rails {
        Rails::Url(url) => (Target::Url(url.clone()), None),
        Rails::Bay(spec) => {
            let bay = Bay::launch(bay_config(spec, &token, config.dispatch_deadline))
                .await
                .context("Rails bay")?;
            tokio::spawn(Arc::clone(&bay).supervise());
            (Target::Bay(Arc::clone(&bay)), Some(bay))
        }
    };
    let served = serve_with(&config, RpcConfig::new(target, token), bay.clone()).await;
    if let Some(bay) = bay {
        bay.shutdown(DRAIN).await;
    }
    served
}

async fn serve_with(
    config: &Config,
    mut rpc_config: RpcConfig,
    bay: Option<Arc<Bay>>,
) -> Result<()> {
    rpc_config.dispatch_deadline = config.dispatch_deadline;
    let rpc = Arc::new(RpcClient::new(&rpc_config)?);
    let describe = rpc.describe().await.context("Rails describe")?;
    tracing::info!(server = %describe.server_info.name, "Rails is ready");

    let manifests = Arc::new(Manifests::default());
    // Long enough for a tool call to queue for a bay thread and then run its whole budget.
    let call_timeout = HttpBaySettings::attached().queue_timeout + config.dispatch_deadline;
    let breaker = ToolBreakerConfig {
        call_timeout_secs: call_timeout.as_secs_f64() + 5.0,
        ..ToolBreakerConfig::default()
    };
    let mut builder = Server::builder(describe.server_info.name, describe.server_info.version)
        .with_tools(false)
        .with_prompts(false)
        .with_resources(false, false)
        .with_resource_templates()
        .with_completion()
        .with_circuit_breaker(breaker)
        .add_middleware(manifest_middleware(Arc::clone(&manifests)));
    if let Some(title) = describe.server_info.title {
        builder = builder.with_title(title);
    }
    if let Some(instructions) = describe.instructions {
        builder = builder.with_instructions(instructions);
    }
    if let Some(key) = config.request_state_key.clone() {
        builder = builder.with_request_state_key(key);
    }

    let health = Arc::new(Readiness { bay, answered: AtomicBool::new(true) });
    // Stops with the transport, whether it returns, fails or is cancelled.
    let _probe = AbortOnDrop(tokio::spawn(probe_rails(Arc::clone(&rpc), Arc::clone(&health))));
    let authenticator = RailsAuthenticator::new(Arc::clone(&rpc), manifests, config.identity_ttl);
    let transport = HttpTransportConfig {
        bind_addr: config.bind.clone(),
        endpoint: config.endpoint.clone(),
        localhost_only: !config.public,
        allowed_origins: config.allowed_origins.clone(),
        authenticator: Some(Arc::new(authenticator)),
        auth_headers: config.auth_headers.clone(),
        resource_metadata: config.resource_metadata.clone(),
        // An endpoint already at one of these keeps it.
        health_paths: ["/up", "/health"]
            .into_iter()
            .filter(|path| *path != config.endpoint)
            .map(str::to_owned)
            .collect(),
        health_check: Some(health),
        ..Default::default()
    };
    let server = builder.build();
    server.completion_manager().set_default_provider(Arc::new(RailsCompletions(Arc::clone(&rpc))));
    // A bay dispatch is retried by Rails' own recovery, never by the reader.
    server.resource_manager().set_retry_config(ResourceRetryConfig {
        max_attempts: 1,
        ..ResourceRetryConfig::default()
    });
    HttpTransport::new(server, transport).run().await.context("MCP transport")
}

/// Ready while Rails answers: its bay (when the edge runs one) has a docked thread, and
/// the last `describe` probe succeeded.
#[derive(Debug)]
struct Readiness {
    bay: Option<Arc<Bay>>,
    answered: AtomicBool,
}

impl HttpHealthCheck for Readiness {
    fn is_ready(&self) -> bool {
        self.bay.as_ref().is_none_or(|bay| bay.is_alive()) && self.answered.load(Ordering::Relaxed)
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Ask Rails `describe` on a timer, independent of client traffic: this is what lets an
/// open breaker close again while a load balancer keeps the edge out of rotation.
async fn probe_rails(rpc: Arc<RpcClient>, readiness: Arc<Readiness>) {
    let mut interval = tokio::time::interval(PROBE_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        readiness.answered.store(rpc.describe().await.is_ok(), Ordering::Relaxed);
    }
}

fn bay_config(spec: &BaySpec, token: &[u8], dispatch_deadline: Duration) -> BayConfig {
    let token = base64::engine::general_purpose::STANDARD.encode(token);
    BayConfig {
        name: BAY_NAME.to_owned(),
        command: spec.command.clone(),
        args: spec.args.clone(),
        env: HashMap::from([("SOLID_MCP_RPC_TOKEN_BASE64".to_owned(), token)]),
        cwd: Some(spec.app_dir.clone()),
        socket_dir: spec.socket_dir.clone(),
        settings: HttpBaySettings {
            workers: spec.workers,
            threads: spec.threads,
            request_timeout: dispatch_deadline,
            ..HttpBaySettings::attached()
        },
        moored: HashMap::new(),
    }
}

/// 32 random bytes as hex: it travels in an `Authorization` header.
fn random_token() -> Vec<u8> {
    let bytes: Vec<u8> =
        [uuid::Uuid::new_v4(), uuid::Uuid::new_v4()].iter().flat_map(|id| *id.as_bytes()).collect();
    hex::encode(bytes).into_bytes()
}
