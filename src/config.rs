//! Configuration from `SOLID_MCP_*` environment variables; secrets come only from here.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

/// Where Rails runs: a bay this edge spawns (the default), or an app elsewhere over HTTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rails {
    Bay(BaySpec),
    Url(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaySpec {
    pub app_dir: PathBuf,
    pub command: String,
    pub args: Vec<String>,
    pub workers: u16,
    pub threads: u16,
    pub socket_dir: PathBuf,
}

pub struct Config {
    pub bind: String,
    pub endpoint: String,
    /// Bind beyond loopback; mcp-host then requires the Rails authenticator, which is always set.
    pub public: bool,
    pub allowed_origins: Vec<String>,
    /// RFC 9728 protected-resource metadata URL, named in every 401.
    pub resource_metadata: Option<String>,
    pub rails: Rails,
    /// Generated per run when the edge runs the bay itself.
    pub rpc_token: Option<Vec<u8>>,
    /// Headers besides `Authorization` the Gateway reads.
    pub auth_headers: Vec<String>,
    /// Shared by every edge instance behind one endpoint, so a stateless retry may land anywhere.
    pub request_state_key: Option<Vec<u8>>,
    pub identity_ttl: Duration,
    pub dispatch_deadline: Duration,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("bind", &self.bind)
            .field("endpoint", &self.endpoint)
            .field("rails", &self.rails)
            .field("auth_headers", &self.auth_headers)
            .finish_non_exhaustive()
    }
}

impl Config {
    /// # Errors
    ///
    /// A required variable is missing or a value does not parse.
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// # Errors
    ///
    /// See [`Self::from_env`].
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let var = |name: &str| lookup(name).filter(|value| !value.is_empty());
        let list = |name: &str| {
            var(name)
                .map(|value| {
                    value
                        .split(',')
                        .map(|item| item.trim().to_owned())
                        .filter(|item| !item.is_empty())
                        .collect()
                })
                .unwrap_or_default()
        };
        let base64 = |name: &str| -> Result<Option<Vec<u8>>> {
            var(name)
                .map(|value| {
                    STANDARD.decode(value.trim()).with_context(|| format!("{name} is not base64"))
                })
                .transpose()
        };
        let number = |name: &str, default: u64| -> Result<u64> {
            var(name).map_or(Ok(default), |value| {
                value.parse().with_context(|| format!("{name} is not a number"))
            })
        };

        let rpc_token = base64("SOLID_MCP_RPC_TOKEN_BASE64")?;
        if rpc_token.as_ref().is_some_and(|token| {
            token.is_empty() || !token.iter().all(|byte| (0x21..=0x7e).contains(byte))
        }) {
            bail!(
                "SOLID_MCP_RPC_TOKEN_BASE64 must decode to visible ASCII text: it travels in an Authorization header"
            );
        }
        let rails = if let Some(url) = var("SOLID_MCP_RAILS_URL") {
            if rpc_token.is_none() {
                bail!("SOLID_MCP_RPC_TOKEN_BASE64 is required with SOLID_MCP_RAILS_URL");
            }
            Rails::Url(url)
        } else {
            let Some(rackup) = var("SOLID_MCP_RACKUP") else {
                bail!("SOLID_MCP_RACKUP (the gem's edge.ru) or SOLID_MCP_RAILS_URL is required");
            };
            let app_dir = match var("SOLID_MCP_APP_DIR") {
                Some(dir) => PathBuf::from(dir),
                None => std::env::current_dir()?,
            };
            let user = var("USER").unwrap_or_default();
            let socket_dir = var("SOLID_MCP_SOCKET_DIR").map_or_else(
                || std::env::temp_dir().join(format!("solid_mcp-{user}")),
                PathBuf::from,
            );
            Rails::Bay(BaySpec {
                app_dir,
                command: var("SOLID_MCP_BAY_COMMAND").unwrap_or_else(|| "bundle".to_owned()),
                args: vec!["exec".to_owned(), "shuttlebay".to_owned(), rackup],
                workers: u16::try_from(number("SOLID_MCP_WORKERS", 0)?)
                    .context("SOLID_MCP_WORKERS is too large")?,
                threads: u16::try_from(number("SOLID_MCP_THREADS", 5)?)
                    .context("SOLID_MCP_THREADS is too large")?,
                socket_dir,
            })
        };
        Ok(Self {
            bind: var("SOLID_MCP_BIND").unwrap_or_else(|| "127.0.0.1:62770".to_owned()),
            endpoint: var("SOLID_MCP_ENDPOINT").unwrap_or_else(|| "/mcp".to_owned()),
            public: var("SOLID_MCP_PUBLIC").is_some_and(|value| value == "1" || value == "true"),
            allowed_origins: list("SOLID_MCP_ALLOWED_ORIGINS"),
            resource_metadata: var("SOLID_MCP_RESOURCE_METADATA"),
            rails,
            rpc_token,
            auth_headers: list("SOLID_MCP_AUTH_HEADERS"),
            request_state_key: base64("SOLID_MCP_REQUEST_STATE_KEY_BASE64")?,
            identity_ttl: Duration::from_secs(number("SOLID_MCP_IDENTITY_TTL", 30)?),
            dispatch_deadline: Duration::from_secs(number("SOLID_MCP_DISPATCH_TIMEOUT", 120)?),
        })
    }
}

#[cfg(test)]
mod tests;
