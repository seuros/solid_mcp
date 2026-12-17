//! RPC v1 between the edge and Rails: `POST {rails_url}/{operation}`, JSON both ways.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const VERSION: u32 = 1;

pub const REQUIRED_CAPABILITIES: &[&str] = &["identify", "manifest", "dispatch"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Describe,
    Identify,
    Manifest,
    Dispatch,
}

impl Operation {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Describe => "describe",
            Self::Identify => "identify",
            Self::Manifest => "manifest",
            Self::Dispatch => "dispatch",
        }
    }
}

/// What the client presented; Rails runs its Gateway on exactly this.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Credentials {
    pub headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Header names only: the values are credentials.
        f.debug_struct("Credentials")
            .field("headers", &self.headers.keys().collect::<Vec<_>>())
            .field("peer", &self.peer)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Request {
    pub version: u32,
    pub operation: Operation,
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credentials: Option<Credentials>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<Value>,
}

impl Request {
    #[must_use]
    pub fn new(operation: Operation) -> Self {
        Self {
            version: VERSION,
            operation,
            request_id: uuid::Uuid::new_v4().to_string(),
            credentials: None,
            message: None,
        }
    }

    #[must_use]
    pub fn with_credentials(mut self, credentials: Credentials) -> Self {
        self.credentials = Some(credentials);
        self
    }

    #[must_use]
    pub fn with_message(mut self, message: Value) -> Self {
        self.message = Some(message);
        self
    }
}

/// A missing outcome reads as `fault`, never `accepted`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Accepted,
    Denied,
    #[default]
    Fault,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Reply {
    pub version: u32,
    pub operation: Operation,
    pub request_id: String,
    #[serde(default)]
    pub outcome: Outcome,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub describe: Option<Describe>,
    #[serde(default)]
    pub principal: Option<Principal>,
    #[serde(default)]
    pub manifest_digest: Option<String>,
    #[serde(default)]
    pub manifest: Option<Manifest>,
    #[serde(default)]
    pub response: Option<DispatchResponse>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ReplyError {
    #[error("reply version {0} is not {VERSION}")]
    Version(u32),
    #[error("reply does not answer this request")]
    Uncorrelated,
    #[error("accepted {0} reply is missing {1}")]
    Missing(&'static str, &'static str),
}

impl Reply {
    /// # Errors
    ///
    /// The first way this reply fails to answer `request`.
    pub fn validate_for(&self, request: &Request) -> Result<(), ReplyError> {
        if self.version != VERSION {
            return Err(ReplyError::Version(self.version));
        }
        if self.operation != request.operation || self.request_id != request.request_id {
            return Err(ReplyError::Uncorrelated);
        }
        if self.outcome != Outcome::Accepted {
            return Ok(());
        }
        let missing = |field| Err(ReplyError::Missing(self.operation.as_str(), field));
        match self.operation {
            Operation::Describe if self.describe.is_none() => missing("describe"),
            Operation::Identify if self.principal.is_none() => missing("principal"),
            Operation::Identify if self.manifest_digest.is_none() => missing("manifest_digest"),
            Operation::Manifest if self.manifest.is_none() => missing("manifest"),
            Operation::Dispatch if self.response.is_none() => missing("response"),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Describe {
    pub supported_versions: Vec<u32>,
    pub capabilities: Vec<String>,
    pub ready: bool,
    pub server_info: ServerInfo,
    #[serde(default)]
    pub instructions: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Principal {
    pub source: String,
    pub subject: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub digest: String,
    pub tools: Vec<ManifestTool>,
    #[serde(default)]
    pub prompts: Vec<ManifestEntry>,
    #[serde(default)]
    pub resources: Vec<ManifestEntry>,
    #[serde(default)]
    pub resource_templates: Vec<ManifestEntry>,
}

/// A `prompts/list`, `resources/list` or `resources/templates/list` entry.
#[derive(Debug, Clone, Deserialize)]
pub struct ManifestEntry {
    pub definition: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestTool {
    /// The tool's `tools/list` entry.
    pub definition: Value,
    #[serde(default)]
    pub asks_for_input: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DispatchResponse {
    pub status: u16,
    #[serde(default)]
    pub body: Option<Value>,
}

#[cfg(test)]
mod tests;
