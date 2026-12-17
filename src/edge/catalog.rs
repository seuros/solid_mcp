//! Prompts, resources, resource templates and completions, answered by Rails.

use std::sync::Arc;

use mcp_host::managers::completion::{CompletionFuture, CompletionProvider};
use mcp_host::prelude::*;
use mcp_host::protocol::types::{CompletionContext, CompletionValue};
use mcp_host::registry::prompts::{GetPromptResult, PromptArgument, PromptInfo};
use mcp_host::registry::resources::{ResourceInfo, ResourceTemplateInfo};
use mcp_host::server::session::Session;
use serde_json::{Map, Value, json};

use super::{INVALID_PARAMS, caller_credentials, stateless_meta};
use crate::protocol::{Outcome, Reply};
use crate::rpc::RpcClient;

/// What Rails answered a forwarded request with.
#[derive(Debug)]
pub(super) enum Answer {
    Result(Map<String, Value>),
    Error { code: Option<i64>, message: String, data: Option<Value> },
}

/// Sends `method` to Rails as the session's caller; `Err` when Rails never answered it.
async fn forward(
    rpc: &RpcClient,
    session: &Session,
    method: &str,
    mut params: Map<String, Value>,
) -> Result<Answer, String> {
    let credentials = caller_credentials(session).ok_or("caller credentials are missing")?;
    params.insert("_meta".to_owned(), Value::Object(stateless_meta(session)));
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let reply = rpc.dispatch(credentials, message).await.map_err(|error| error.to_string())?;
    answer_of(reply)
}

pub(super) fn answer_of(reply: Reply) -> Result<Answer, String> {
    match reply.outcome {
        Outcome::Accepted => {}
        Outcome::Denied => return Err(format!("denied: {}", reply.reason.unwrap_or_default())),
        Outcome::Fault => return Err(reply.reason.unwrap_or_default()),
    }
    let mut body = reply.response.and_then(|response| response.body).unwrap_or_default();
    if let Some(error) = body.get("error") {
        let message = error.get("message").and_then(Value::as_str).unwrap_or("Rails refused");
        return Ok(Answer::Error {
            code: error.get("code").and_then(Value::as_i64),
            message: message.to_owned(),
            data: error.get("data").cloned(),
        });
    }
    match body.get_mut("result").map(Value::take) {
        Some(Value::Object(result)) => Ok(Answer::Result(result)),
        _ => Err("dispatch reply carries no result".to_owned()),
    }
}

fn definition<T: serde::de::DeserializeOwned>(kind: &str, definition: Value) -> Result<T, String> {
    serde_json::from_value(definition).map_err(|error| format!("manifest {kind}: {error}"))
}

/// A Rails prompt, listed from the manifest and got through `dispatch`.
pub struct ProxyPrompt {
    rpc: Arc<RpcClient>,
    info: PromptInfo,
}

impl ProxyPrompt {
    /// # Errors
    ///
    /// The definition is not a `prompts/list` entry.
    pub fn new(rpc: Arc<RpcClient>, entry: Value) -> Result<Self, String> {
        Ok(Self { rpc, info: definition("prompt", entry)? })
    }
}

impl Prompt for ProxyPrompt {
    fn name(&self) -> &str {
        &self.info.name
    }

    fn title(&self) -> Option<&str> {
        self.info.title.as_deref()
    }

    fn description(&self) -> Option<&str> {
        self.info.description.as_deref()
    }

    fn arguments(&self) -> Option<Vec<PromptArgument>> {
        self.info.arguments.clone()
    }

    fn icons(&self) -> Option<Vec<Icon>> {
        self.info.icons.clone()
    }

    fn meta(&self) -> Option<Map<String, Value>> {
        self.info.meta.clone()
    }

    fn get<'a>(&'a self, ctx: ExecutionContext<'a>) -> PromptFuture<'a> {
        Box::pin(async move {
            let mut params = Map::new();
            params.insert("name".to_owned(), json!(self.info.name));
            params.insert("arguments".to_owned(), ctx.params.clone());
            let answer = forward(&self.rpc, ctx.session, "prompts/get", params)
                .await
                .map_err(PromptError::Execution)?;
            prompt_of(answer)
        })
    }
}

pub(super) fn prompt_of(answer: Answer) -> Result<GetPromptResult, PromptError> {
    match answer {
        Answer::Error { code: Some(INVALID_PARAMS), message, .. } => {
            Err(PromptError::InvalidArguments(message))
        }
        Answer::Error { message, .. } => Err(PromptError::Execution(message)),
        Answer::Result(result) => serde_json::from_value(Value::Object(result))
            .map_err(|error| PromptError::Internal(format!("prompt: {error}"))),
    }
}

/// A resource Rails lists, read through `dispatch`.
pub struct ProxyResource {
    rpc: Arc<RpcClient>,
    info: ResourceInfo,
}

impl ProxyResource {
    /// # Errors
    ///
    /// The definition is not a `resources/list` entry.
    pub fn new(rpc: Arc<RpcClient>, entry: Value) -> Result<Self, String> {
        Ok(Self { rpc, info: definition("resource", entry)? })
    }
}

impl Resource for ProxyResource {
    fn uri(&self) -> &str {
        &self.info.uri
    }

    fn name(&self) -> &str {
        &self.info.name
    }

    fn title(&self) -> Option<&str> {
        self.info.title.as_deref()
    }

    fn description(&self) -> Option<&str> {
        self.info.description.as_deref()
    }

    fn mime_type(&self) -> Option<&str> {
        self.info.mime_type.as_deref()
    }

    fn icons(&self) -> Option<Vec<Icon>> {
        self.info.icons.clone()
    }

    fn annotations(&self) -> Option<Annotations> {
        self.info.annotations.clone()
    }

    fn size(&self) -> Option<u64> {
        self.info.size
    }

    fn meta(&self) -> Option<Map<String, Value>> {
        self.info.meta.clone()
    }

    fn read<'a>(&'a self, ctx: ExecutionContext<'a>) -> ResourceReadFuture<'a> {
        Box::pin(read(&self.rpc, ctx.session, &self.info.uri))
    }
}

/// A Rails resource template; Rails resolves the URI the client read.
pub struct ProxyTemplate {
    rpc: Arc<RpcClient>,
    info: ResourceTemplateInfo,
}

impl ProxyTemplate {
    /// # Errors
    ///
    /// The definition is not a `resources/templates/list` entry.
    pub fn new(rpc: Arc<RpcClient>, entry: Value) -> Result<Self, String> {
        Ok(Self { rpc, info: definition("resource template", entry)? })
    }
}

impl ResourceTemplate for ProxyTemplate {
    fn uri_template(&self) -> &str {
        &self.info.uri_template
    }

    fn name(&self) -> &str {
        &self.info.name
    }

    fn title(&self) -> Option<&str> {
        self.info.title.as_deref()
    }

    fn description(&self) -> Option<&str> {
        self.info.description.as_deref()
    }

    fn mime_type(&self) -> Option<&str> {
        self.info.mime_type.as_deref()
    }

    fn icons(&self) -> Option<Vec<Icon>> {
        self.info.icons.clone()
    }

    fn annotations(&self) -> Option<Annotations> {
        self.info.annotations.clone()
    }

    fn meta(&self) -> Option<Map<String, Value>> {
        self.info.meta.clone()
    }

    fn read<'a>(&'a self, ctx: ExecutionContext<'a>) -> ResourceReadFuture<'a> {
        Box::pin(async move {
            let uri = ctx
                .resource_uri()
                .ok_or_else(|| ResourceError::Internal("read without a URI".to_owned()))?;
            read(&self.rpc, ctx.session, uri).await
        })
    }
}

async fn read(
    rpc: &RpcClient,
    session: &Session,
    uri: &str,
) -> Result<Vec<ResourceContent>, ResourceError> {
    let mut params = Map::new();
    params.insert("uri".to_owned(), json!(uri));
    let answer =
        forward(rpc, session, "resources/read", params).await.map_err(ResourceError::Read)?;
    contents_of(uri, answer)
}

pub(super) fn contents_of(
    uri: &str,
    answer: Answer,
) -> Result<Vec<ResourceContent>, ResourceError> {
    let mut result = match answer {
        Answer::Error { code: Some(INVALID_PARAMS), data: Some(data), .. }
            if names_missing(&data) =>
        {
            return Err(ResourceError::NotFound(uri.to_owned()));
        }
        Answer::Error { code: Some(INVALID_PARAMS), message, .. } => {
            return Err(ResourceError::InvalidUri(message));
        }
        Answer::Error { message, .. } => return Err(ResourceError::Read(message)),
        Answer::Result(result) => result,
    };
    let Some(Value::Array(contents)) = result.remove("contents") else {
        return Err(ResourceError::Internal("read result carries no contents".to_owned()));
    };
    contents.into_iter().map(content_of).collect()
}

/// Stateless ActionMCP answers an unknown URI with invalid params naming it; its other
/// refusals (consent, missing parameters, resolution) keep their message.
fn names_missing(data: &Value) -> bool {
    data.get("uri").is_some()
        && matches!(
            data.get("error_type").and_then(Value::as_str),
            None | Some("TEMPLATE_NOT_FOUND")
        )
}

fn content_of(content: Value) -> Result<ResourceContent, ResourceError> {
    let Value::Object(mut content) = content else {
        return Err(ResourceError::Internal("resource contents must be objects".to_owned()));
    };
    let string = |content: &mut Map<String, Value>, key: &str| match content.remove(key) {
        Some(Value::String(value)) => Some(value),
        _ => None,
    };
    let uri = string(&mut content, "uri")
        .ok_or_else(|| ResourceError::Internal("resource contents need a uri".to_owned()))?;
    let payload = match (string(&mut content, "text"), string(&mut content, "blob")) {
        (Some(text), None) => ResourcePayload::Text(text),
        (None, Some(blob)) => ResourcePayload::Blob(blob),
        _ => {
            return Err(ResourceError::Internal(
                "resource contents need exactly one of text or blob".to_owned(),
            ));
        }
    };
    let mut resource = ResourceContent::new(uri, payload);
    resource.mime_type = string(&mut content, "mimeType").map(Into::into);
    if let Some(Value::Object(meta)) = content.remove("_meta") {
        resource.meta = Some(meta);
    }
    Ok(resource)
}

/// Asks Rails for argument completions, as the caller.
pub struct RailsCompletions(pub Arc<RpcClient>);

impl RailsCompletions {
    async fn complete(
        &self,
        reference: Value,
        argument: (&str, &str),
        context: Option<&CompletionContext>,
        session: &Session,
    ) -> Vec<CompletionValue> {
        let mut params = Map::new();
        params.insert("ref".to_owned(), reference);
        params.insert("argument".to_owned(), json!({ "name": argument.0, "value": argument.1 }));
        if let Some(arguments) = context.and_then(|context| context.arguments.as_ref()) {
            params.insert("context".to_owned(), json!({ "arguments": arguments }));
        }
        match forward(&self.0, session, "completion/complete", params).await {
            Ok(Answer::Error { message, .. }) => {
                tracing::warn!(error = %message, "Rails refused a completion");
                Vec::new()
            }
            Ok(answer) => values_of(answer),
            Err(error) => {
                tracing::warn!(%error, "completion");
                Vec::new()
            }
        }
    }
}

pub(super) fn values_of(answer: Answer) -> Vec<CompletionValue> {
    let Answer::Result(result) = answer else {
        return Vec::new();
    };
    result
        .get("completion")
        .and_then(|completion| completion.get("values"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(CompletionValue::new)
        .collect()
}

impl CompletionProvider for RailsCompletions {
    fn complete_prompt<'a>(
        &'a self,
        prompt_name: &'a str,
        argument_name: &'a str,
        argument_value: &'a str,
        context: Option<&'a CompletionContext>,
        session: &'a Session,
    ) -> CompletionFuture<'a> {
        Box::pin(self.complete(
            json!({ "type": "ref/prompt", "name": prompt_name }),
            (argument_name, argument_value),
            context,
            session,
        ))
    }

    fn complete_resource<'a>(
        &'a self,
        uri: &'a str,
        argument_name: &'a str,
        argument_value: &'a str,
        context: Option<&'a CompletionContext>,
        session: &'a Session,
    ) -> CompletionFuture<'a> {
        Box::pin(self.complete(
            json!({ "type": "ref/resource", "uri": uri }),
            (argument_name, argument_value),
            context,
            session,
        ))
    }
}

#[cfg(test)]
mod tests;
