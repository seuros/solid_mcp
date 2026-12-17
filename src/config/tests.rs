use std::collections::HashMap;

use super::*;

fn config(vars: &[(&str, &str)]) -> Result<Config> {
    let vars: HashMap<String, String> =
        vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    Config::from_lookup(|name| vars.get(name).cloned())
}

const REQUIRED: [(&str, &str); 2] = [
    ("SOLID_MCP_RAILS_URL", "http://127.0.0.1:3000/_solid_mcp/v1"),
    ("SOLID_MCP_RPC_TOKEN_BASE64", "c2VjcmV0"),
];

const BAY: [(&str, &str); 2] = [
    ("SOLID_MCP_RACKUP", "/gems/solid_mcp/lib/solid_mcp/edge.ru"),
    ("SOLID_MCP_APP_DIR", "/srv/app"),
];

#[test]
fn defaults_bind_loopback() {
    let config = config(&REQUIRED).unwrap();

    assert_eq!(config.bind, "127.0.0.1:62770");
    assert_eq!(config.endpoint, "/mcp");
    assert!(!config.public);
    assert_eq!(config.rpc_token.as_deref(), Some(&b"secret"[..]));
    assert_eq!(config.identity_ttl, Duration::from_secs(30));
    assert_eq!(config.resource_metadata, None);
}

#[test]
fn lists_split_on_commas() {
    let mut vars = REQUIRED.to_vec();
    vars.push(("SOLID_MCP_AUTH_HEADERS", "X-Api-Key, X-Tenant,"));

    assert_eq!(config(&vars).unwrap().auth_headers, ["X-Api-Key", "X-Tenant"]);
}

#[test]
fn a_token_must_decode_to_visible_ascii() {
    let binary = [REQUIRED[0], ("SOLID_MCP_RPC_TOKEN_BASE64", "AP8=")];

    assert!(config(&binary).unwrap_err().to_string().contains("visible ASCII"));
}

#[test]
fn a_rails_url_needs_a_token() {
    assert!(config(&REQUIRED[..1]).is_err());
    assert!(config(&[REQUIRED[0], ("SOLID_MCP_RPC_TOKEN_BASE64", "not base64!")]).is_err());
}

#[test]
fn without_a_url_the_edge_runs_the_bay() {
    let config = config(&BAY).unwrap();

    let Rails::Bay(bay) = config.rails else { panic!("expected a bay") };
    assert_eq!(bay.app_dir, std::path::PathBuf::from("/srv/app"));
    assert_eq!(bay.command, "bundle");
    assert_eq!(bay.args, ["exec", "shuttlebay", "/gems/solid_mcp/lib/solid_mcp/edge.ru"]);
    assert_eq!((bay.workers, bay.threads), (0, 5));
    assert!(config.rpc_token.is_none(), "generated per run");
}

#[test]
fn a_bay_needs_the_rackup() {
    assert!(config(&BAY[1..]).is_err());
}

#[test]
fn debug_leaves_the_token_out() {
    let rendered = format!("{:?}", config(&REQUIRED).unwrap());

    assert!(!rendered.contains("secret") && !rendered.contains("c2VjcmV0"));
}
