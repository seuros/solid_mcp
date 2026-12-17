use anyhow::{Result, bail};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            EnvFilter::try_from_env("SOLID_MCP_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();
    match std::env::args().nth(1).as_deref() {
        None | Some("serve") => solid_mcp::serve(solid_mcp::config::Config::from_env()?).await,
        Some("version") => {
            println!("solid_mcp {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some(other) => bail!("unknown command {other:?}; use `serve` or `version`"),
    }
}
