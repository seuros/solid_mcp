use serde_json::Value;

use super::*;

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/rpc/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn replies_decode_and_validate_as_the_fixtures_say() {
    for case in fixture("replies.json")["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let operation: Operation = serde_json::from_value(case["operation"].clone()).unwrap();
        let mut request = Request::new(operation);
        request.request_id = "r-1".to_owned();

        let verdict = serde_json::from_value::<Reply>(case["reply"].clone())
            .map_err(|error| error.to_string())
            .and_then(|reply| {
                reply.validate_for(&request).map(|()| reply).map_err(|error| error.to_string())
            });

        let expect = &case["expect"];
        assert_eq!(verdict.is_ok(), expect["valid"].as_bool().unwrap(), "{name}: {verdict:?}");
        if let (Ok(reply), Some(outcome)) = (verdict, expect.get("outcome")) {
            assert_eq!(serde_json::json!(reply.outcome), *outcome, "{name}");
        }
    }
}

#[test]
fn requests_name_their_operation_and_omit_what_they_lack() {
    let request = Request::new(Operation::Describe);

    let json = serde_json::to_value(&request).unwrap();

    assert_eq!(json["version"], 1);
    assert_eq!(json["operation"], "describe");
    assert!(json.get("credentials").is_none() && json.get("message").is_none());
}

#[test]
fn every_operation_names_its_path_segment() {
    for operation in
        [Operation::Describe, Operation::Identify, Operation::Manifest, Operation::Dispatch]
    {
        assert_eq!(serde_json::json!(operation), operation.as_str());
    }
}

#[test]
fn the_contract_fixture_pins_what_the_edge_requires() {
    let contract = fixture("contract.json");

    assert_eq!(contract["required_capabilities"], serde_json::json!(REQUIRED_CAPABILITIES));
    for (operation, fields) in contract["accepted_fields"].as_object().unwrap() {
        let operation: Operation = serde_json::from_value(serde_json::json!(operation)).unwrap();
        for field in fields.as_array().unwrap() {
            let field = field.as_str().unwrap();
            let mut reply = serde_json::json!({
                "version": 1, "operation": operation, "request_id": "r-1", "outcome": "accepted",
                "describe": { "supported_versions": [1], "capabilities": [], "ready": true,
                              "server_info": { "name": "n", "version": "v" } },
                "principal": { "source": "s", "subject": "x" },
                "manifest_digest": "d",
                "manifest": { "digest": "d", "tools": [] },
                "response": { "status": 200 }
            });
            reply.as_object_mut().unwrap().remove(field);
            let mut request = Request::new(operation);
            request.request_id = "r-1".to_owned();

            let reply: Reply = serde_json::from_value(reply).unwrap();

            assert!(reply.validate_for(&request).is_err(), "{operation:?} without {field}");
        }
    }
}
