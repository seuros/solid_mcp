//! SolidMCP: an MCP edge in front of Rails.

pub mod config;
pub mod edge;
pub mod protocol;
pub mod rpc;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use base64::Engine as _;
use mcp_host::registry::tools::ToolBreakerConfig;
use mcp_host::server::Server;
use mcp_host::transport::http::{HttpTransport, HttpTransportConfig};
use mothership_hangar::{Bay, BayConfig, HttpBaySettings};

use crate::config::{BaySpec, Config, Rails};
use crate::edge::{Manifests, RailsAuthenticator, manifest_middleware};
use crate::rpc::{RpcClient, RpcConfig, Target};

const BAY_NAME: &str = "rails";
const DRAIN: Duration = Duration::from_secs(10);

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
    let served = serve_with(&config, RpcConfig::new(target, token)).await;
    if let Some(bay) = bay {
        bay.shutdown(DRAIN).await;
    }
    served
}

async fn serve_with(config: &Config, mut rpc_config: RpcConfig) -> Result<()> {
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

    let authenticator = RailsAuthenticator::new(Arc::clone(&rpc), manifests, config.identity_ttl);
    let transport = HttpTransportConfig {
        bind_addr: config.bind.clone(),
        endpoint: config.endpoint.clone(),
        localhost_only: !config.public,
        allowed_origins: config.allowed_origins.clone(),
        authenticator: Some(Arc::new(authenticator)),
        auth_headers: config.auth_headers.clone(),
        ..Default::default()
    };
    HttpTransport::new(builder.build(), transport).run().await.context("MCP transport")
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
