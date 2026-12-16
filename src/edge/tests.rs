use super::*;

fn reply(body: &Value) -> Reply {
    serde_json::from_value(json!({
        "version": 1, "operation": "dispatch", "request_id": "r", "outcome": "accepted",
        "response": { "status": 200, "body": body }
    }))
    .unwrap()
}

#[test]
fn a_result_finishes_the_call() {
    let step =
        interpret(reply(&json!({ "result": { "content": [{ "type": "text", "text": "5.0" }] } })))
            .unwrap();

    assert!(matches!(step, Step::Done(ToolOutput::Content(ref blocks)) if blocks.len() == 1));
}

#[test]
fn structured_content_wins() {
    let body = json!({ "result": { "content": [], "structuredContent": { "sum": 5 } } });

    assert!(
        matches!(interpret(reply(&body)).unwrap(), Step::Done(ToolOutput::Structured(ref map)) if map["sum"] == 5)
    );
}

#[test]
fn input_required_asks_and_keeps_rails_state() {
    let body = json!({ "result": {
        "resultType": "input_required",
        "inputRequests": { "input_0": { "method": "elicitation/create", "params": { "mode": "form", "message": "Where to?", "requestedSchema": { "type": "object" } } } },
        "requestState": "sealed"
    } });

    let Step::Ask { checkpoint, requests } = interpret(reply(&body)).unwrap() else {
        panic!("expected an ask")
    };

    assert_eq!(checkpoint.state, "sealed");
    assert_eq!(checkpoint.keys, ["input_0"]);
    assert_eq!(requests.len(), 1);
}

#[test]
fn an_error_result_is_a_tool_error() {
    let body =
        json!({ "result": { "isError": true, "content": [{ "type": "text", "text": "boom" }] } });

    assert!(
        matches!(interpret(reply(&body)), Err(ToolError::Execution(message)) if message == "boom")
    );
}

#[test]
fn invalid_params_stay_invalid_arguments() {
    let body = json!({ "error": { "code": -32602, "message": "bad arguments" } });

    assert!(
        matches!(interpret(reply(&body)), Err(ToolError::InvalidArguments(message)) if message == "bad arguments")
    );
}

#[test]
fn other_json_rpc_errors_are_tool_errors() {
    let body = json!({ "error": { "code": -32000, "message": "Unauthorized" } });

    assert!(
        matches!(interpret(reply(&body)), Err(ToolError::Execution(message)) if message == "Unauthorized")
    );
}

#[test]
fn credentials_carry_authorization_allowlisted_headers_and_peer() {
    let pairs = vec![("x-api-key".to_owned(), "k".to_owned())];
    let request = HttpAuthRequest::new(Some("Bearer t"), None)
        .with_headers(mcp_host::transport::http::HttpAuthHeaders::new(&pairs))
        .with_peer("10.0.0.7".parse().unwrap());

    let credentials = credentials_of(&request);

    assert_eq!(credentials.headers["authorization"], "Bearer t");
    assert_eq!(credentials.headers["x-api-key"], "k");
    assert_eq!(credentials.peer.as_deref(), Some("10.0.0.7"));
}

#[test]
fn equal_credentials_share_a_cache_key() {
    let one = Credentials {
        headers: [("authorization".to_owned(), "Bearer a".to_owned())].into(),
        peer: None,
    };
    let other = Credentials {
        headers: [("authorization".to_owned(), "Bearer b".to_owned())].into(),
        peer: None,
    };

    assert_eq!(cache_key(&one), cache_key(&one.clone()));
    assert_ne!(cache_key(&one), cache_key(&other));
}

#[test]
fn every_credential_has_its_own_fingerprint_whatever_the_peer() {
    let alice = Credentials {
        headers: [("authorization".to_owned(), "Bearer a".to_owned())].into(),
        peer: None,
    };
    let moved = Credentials { peer: Some("10.0.0.9".to_owned()), ..alice.clone() };
    let scoped = Credentials {
        headers: [("authorization".to_owned(), "Bearer a2".to_owned())].into(),
        peer: None,
    };

    assert_eq!(credential_fingerprint(&alice), credential_fingerprint(&moved));
    assert_ne!(credential_fingerprint(&alice), credential_fingerprint(&scoped));
}

#[test]
fn credentials_debug_without_their_values() {
    let credentials = Credentials {
        headers: [("authorization".to_owned(), "Bearer sentinel".to_owned())].into(),
        peer: None,
    };

    let rendered = format!("{credentials:?}");

    assert!(rendered.contains("authorization") && !rendered.contains("sentinel"), "{rendered}");
}
