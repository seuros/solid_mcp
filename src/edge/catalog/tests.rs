use super::*;

fn answer(body: &Value) -> Answer {
    let reply: Reply = serde_json::from_value(json!({
        "version": 1, "operation": "dispatch", "request_id": "r", "outcome": "accepted",
        "response": { "status": 200, "body": body }
    }))
    .unwrap();
    answer_of(reply).unwrap()
}

#[test]
fn a_prompt_result_becomes_its_messages() {
    let body = json!({ "result": { "resultType": "complete", "description": "Hi", "messages": [
        { "role": "user", "content": { "type": "text", "text": "Greet Ada" } }
    ] } });

    let prompt = prompt_of(answer(&body)).unwrap();

    assert_eq!(prompt.description.as_deref(), Some("Hi"));
    assert_eq!(prompt.messages.len(), 1);
}

#[test]
fn a_refused_prompt_argument_stays_invalid() {
    let body = json!({ "error": { "code": -32602, "message": "name is required" } });

    assert!(
        matches!(prompt_of(answer(&body)), Err(PromptError::InvalidArguments(message)) if message == "name is required")
    );
}

#[test]
fn read_contents_keep_text_blob_mime_and_meta() {
    let body = json!({ "result": { "contents": [
        { "uri": "notes://1", "mimeType": "text/plain", "text": "hello", "_meta": { "k": 1 } },
        { "uri": "notes://1.png", "blob": "AAAA" }
    ] } });

    let contents = contents_of("notes://1", answer(&body)).unwrap();

    assert!(matches!(&contents[0].payload, ResourcePayload::Text(text) if text == "hello"));
    assert_eq!(contents[0].mime_type.as_deref(), Some("text/plain"));
    assert_eq!(contents[0].meta.as_ref().unwrap()["k"], 1);
    assert!(matches!(&contents[1].payload, ResourcePayload::Blob(blob) if blob == "AAAA"));
}

#[test]
fn an_unknown_uri_is_not_found() {
    let body = json!({ "error": { "code": -32602, "message": "Resource not found", "data": { "uri": "notes://9" } } });

    assert!(
        matches!(contents_of("notes://9", answer(&body)), Err(ResourceError::NotFound(uri)) if uri == "notes://9")
    );
}

#[test]
fn a_consent_refusal_keeps_its_message() {
    let body = json!({ "error": { "code": -32602, "message": "Consent required for resource template 'note'" } });

    assert!(
        matches!(contents_of("notes://1", answer(&body)), Err(ResourceError::InvalidUri(message)) if message.starts_with("Consent required"))
    );
}

#[test]
fn missing_parameters_are_not_a_missing_resource() {
    let body = json!({ "error": { "code": -32602, "message": "Required parameters missing: id",
        "data": { "uri": "notes://", "error_type": "PARAMETER_VALIDATION_FAILED" } } });
    let unmatched = json!({ "error": { "code": -32602, "message": "Resource template not found",
        "data": { "uri": "x://1", "error_type": "TEMPLATE_NOT_FOUND" } } });

    assert!(matches!(contents_of("notes://", answer(&body)), Err(ResourceError::InvalidUri(_))));
    assert!(matches!(contents_of("x://1", answer(&unmatched)), Err(ResourceError::NotFound(_))));
}

#[test]
fn contents_with_both_text_and_blob_are_refused() {
    let body =
        json!({ "result": { "contents": [{ "uri": "x://1", "text": "a", "blob": "AAAA" }] } });

    assert!(matches!(contents_of("x://1", answer(&body)), Err(ResourceError::Internal(_))));
}

#[test]
fn completion_values_are_read_and_errors_are_empty() {
    let body =
        json!({ "result": { "completion": { "values": ["Ada", "Alan"], "hasMore": false } } });
    let refused = json!({ "error": { "code": -32602, "message": "Unknown completion reference" } });

    let values: Vec<String> =
        values_of(answer(&body)).iter().map(|value| value.as_str().to_owned()).collect();

    assert_eq!(values, ["Ada", "Alan"]);
    assert_eq!(values_of(answer(&refused)).len(), 0);
}
