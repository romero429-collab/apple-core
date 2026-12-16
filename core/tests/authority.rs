use kernel::{Kernel, Layer, DEMO_SEED};
use serde_json::{json, Value};

fn boot() -> Kernel {
    Kernel::boot(DEMO_SEED)
}

fn send(kernel: &mut Kernel, id: &str, layer: Layer, op: &str, payload: Value) -> Value {
    let raw = json!({
        "v": 1,
        "id": id,
        "layer": layer.as_str(),
        "op": op,
        "capability": kernel.token(layer).unwrap(),
        "payload": payload,
    });
    serde_json::from_str(&kernel.dispatch_json(&raw.to_string())).unwrap()
}

fn code(body: &Value) -> Option<&str> {
    body.get("error")
        .and_then(|e| e.get("code"))
        .and_then(Value::as_str)
}

#[test]
fn capability_is_bound_to_its_layer() {
    let mut kernel = boot();
    let ui = kernel.token(Layer::Ui).unwrap().to_string();
    let raw = json!({
        "v": 1,
        "id": "bound",
        "layer": "adapter",
        "op": "state.get",
        "capability": ui,
        "payload": { "key": "k" },
    });
    let body: Value = serde_json::from_str(&kernel.dispatch_json(&raw.to_string())).unwrap();
    assert!(!body["ok"].as_bool().unwrap());
    assert_eq!(code(&body), Some("denied"));
    assert!(body["error"]["detail"].as_str().unwrap().contains("bound"));
}

#[test]
fn authorized_write_then_read() {
    let mut kernel = boot();
    let put = send(
        &mut kernel,
        "w",
        Layer::Ui,
        "state.put",
        json!({"key": "k", "value": {"n": 1}}),
    );
    assert!(put["ok"].as_bool().unwrap());
    let get = send(
        &mut kernel,
        "r",
        Layer::Ui,
        "state.get",
        json!({"key": "k"}),
    );
    assert!(get["ok"].as_bool().unwrap());
    assert_eq!(get["result"]["value"]["n"], 1);
}

#[test]
fn compute_result_is_accepted_only_if_it_matches() {
    let mut kernel = boot();
    let submit = send(
        &mut kernel,
        "j",
        Layer::Ui,
        "compute.submit",
        json!({"id": "dot1", "op": "dot", "input": {"a": [1, 2], "b": [3, 4]}}),
    );
    assert!(submit["ok"].as_bool().unwrap());
    let wrong = send(
        &mut kernel,
        "bad",
        Layer::Operator,
        "compute.complete",
        json!({"id": "dot1", "output": {"value": 12}}),
    );
    assert!(!wrong["ok"].as_bool().unwrap());
    assert_eq!(code(&wrong), Some("invariant"));
    let right = send(
        &mut kernel,
        "ok",
        Layer::Operator,
        "compute.complete",
        json!({"id": "dot1", "output": {"value": 11}}),
    );
    assert!(right["ok"].as_bool().unwrap());
    assert_eq!(right["result"]["checked_by"], "core");
    assert_eq!(right["result"]["value"], 11);
}

#[test]
fn core_is_not_a_bus_participant() {
    let mut kernel = boot();
    let raw = json!({
        "v": 1,
        "id": "core",
        "layer": "core",
        "op": "state.get",
        "payload": { "key": "k" },
    });
    let body: Value = serde_json::from_str(&kernel.dispatch_json(&raw.to_string())).unwrap();
    assert!(!body["ok"].as_bool().unwrap());
    assert_eq!(code(&body), Some("denied"));
    assert!(body["error"]["detail"]
        .as_str()
        .unwrap()
        .contains("not a bus participant"));
}

#[test]
fn due_tasks_follow_the_supplied_clock() {
    let mut kernel = boot();
    assert!(send(
        &mut kernel,
        "t1",
        Layer::Ui,
        "task.schedule",
        json!({"id": "early", "due_ms": 1000, "label": "a"})
    )["ok"]
        .as_bool()
        .unwrap());
    assert!(send(
        &mut kernel,
        "t2",
        Layer::Ui,
        "task.schedule",
        json!({"id": "late", "due_ms": 5000, "label": "b"})
    )["ok"]
        .as_bool()
        .unwrap());
    let at_1000 = send(
        &mut kernel,
        "d1",
        Layer::Host,
        "task.due",
        json!({"now_ms": 1000}),
    );
    let ids: Vec<&str> = at_1000["result"]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["early"]);
    let before = send(
        &mut kernel,
        "d2",
        Layer::Host,
        "task.due",
        json!({"now_ms": 4999}),
    );
    let ids: Vec<&str> = before["result"]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["early"]);
    let at_5000 = send(
        &mut kernel,
        "d3",
        Layer::Host,
        "task.due",
        json!({"now_ms": 5000}),
    );
    let ids: Vec<&str> = at_5000["result"]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["early", "late"]);
}

#[test]
fn missing_capability_does_not_move_the_hash() {
    let mut kernel = boot();
    let before = kernel.state_hash();
    let raw = json!({
        "v": 1,
        "id": "miss",
        "layer": "ui",
        "op": "state.put",
        "payload": { "key": "k", "value": 1 },
    });
    let body: Value = serde_json::from_str(&kernel.dispatch_json(&raw.to_string())).unwrap();
    assert!(!body["ok"].as_bool().unwrap());
    assert_eq!(code(&body), Some("denied"));
    assert_eq!(kernel.state_hash(), before);
    assert_eq!(body["state_hash"], before);
}

#[test]
fn outer_layer_cannot_grant() {
    let mut kernel = boot();
    let body = send(
        &mut kernel,
        "grant",
        Layer::Ui,
        "cap.issue",
        json!({"layer": "ui", "scope": "peripheral"}),
    );
    assert!(!body["ok"].as_bool().unwrap());
    assert_eq!(code(&body), Some("denied"));
    assert!(body["error"]["detail"]
        .as_str()
        .unwrap()
        .contains("cannot grant"));
}

#[test]
fn object_key_order_is_not_part_of_the_state() {
    let mut left = boot();
    let mut right = boot();
    assert!(send(
        &mut left,
        "p",
        Layer::Ui,
        "state.put",
        json!({"key": "obj", "value": {"b": 1, "a": 2}})
    )["ok"]
        .as_bool()
        .unwrap());
    assert!(send(
        &mut right,
        "p",
        Layer::Ui,
        "state.put",
        json!({"key": "obj", "value": {"a": 2, "b": 1}})
    )["ok"]
        .as_bool()
        .unwrap());
    assert_eq!(left.state_hash(), right.state_hash());
}

#[test]
fn overflow_is_refused_before_a_job_exists() {
    let mut kernel = boot();
    let before = kernel.state_hash();
    let body = send(
        &mut kernel,
        "ov",
        Layer::Ui,
        "compute.submit",
        json!({"id": "boom", "op": "dot", "input": {"a": [9223372036854775807i64], "b": [2]}}),
    );
    assert!(!body["ok"].as_bool().unwrap());
    assert_eq!(code(&body), Some("invariant"));
    assert!(body["error"]["detail"]
        .as_str()
        .unwrap()
        .contains("overflow"));
    assert_eq!(kernel.state_hash(), before);
    let jobs = send(&mut kernel, "list", Layer::Bridge, "job.list", json!({}));
    assert!(jobs["result"]["jobs"].as_array().unwrap().is_empty());
}

#[test]
fn replay_reproduces_the_state_hash() {
    let mut kernel = boot();
    assert!(send(
        &mut kernel,
        "w",
        Layer::Ui,
        "state.put",
        json!({"key": "k", "value": {"n": 7}})
    )["ok"]
        .as_bool()
        .unwrap());
    let body = send(
        &mut kernel,
        "replay",
        Layer::Bridge,
        "log.replay",
        json!({}),
    );
    assert!(body["ok"].as_bool().unwrap());
    assert_eq!(body["result"]["match"], true);
    assert_eq!(body["result"]["replay_hash"], kernel.state_hash());
}

#[test]
fn same_seed_mints_the_same_tokens() {
    let a = boot();
    let b = boot();
    for layer in [
        Layer::Ui,
        Layer::Adapter,
        Layer::Operator,
        Layer::Bridge,
        Layer::Host,
    ] {
        assert_eq!(a.token(layer), b.token(layer));
        assert!(a.token(layer).unwrap().starts_with("cap_"));
    }
    let other = Kernel::boot(b"different-seed");
    assert_ne!(a.token(Layer::Ui), other.token(Layer::Ui));
}

#[test]
fn ui_cannot_open_camera_adapter_can() {
    let mut kernel = boot();
    let before = kernel.state_hash();
    let denied = send(
        &mut kernel,
        "cam-ui",
        Layer::Ui,
        "peripheral.open",
        json!({"device": "camera"}),
    );
    assert!(!denied["ok"].as_bool().unwrap());
    assert_eq!(code(&denied), Some("denied"));
    assert_eq!(kernel.state_hash(), before);
    let opened = send(
        &mut kernel,
        "cam-ad",
        Layer::Adapter,
        "peripheral.open",
        json!({"device": "camera"}),
    );
    assert!(opened["ok"].as_bool().unwrap());
    assert_eq!(opened["result"]["device"], "camera");
    assert_eq!(opened["result"]["layer"], "adapter");
    assert_ne!(kernel.state_hash(), before);
}

#[test]
fn unknown_envelope_field_is_schema() {
    let mut kernel = boot();
    let raw = json!({
        "v": 1,
        "id": "extra",
        "layer": "ui",
        "op": "kernel.inspect",
        "capability": kernel.token(Layer::Ui).unwrap(),
        "payload": {},
        "unexpected": true,
    });
    let body: Value = serde_json::from_str(&kernel.dispatch_json(&raw.to_string())).unwrap();
    assert!(!body["ok"].as_bool().unwrap());
    assert_eq!(code(&body), Some("schema"));
}

#[test]
fn snapshot_roundtrip_and_tamper_detection() {
    let mut kernel = boot();
    assert!(send(
        &mut kernel,
        "w",
        Layer::Ui,
        "state.put",
        json!({"key": "k", "value": {"n": 3}})
    )["ok"]
        .as_bool()
        .unwrap());
    let snapshot = kernel.export_snapshot();
    let restored = Kernel::import_snapshot(&snapshot).unwrap();
    assert_eq!(restored.state_hash(), kernel.state_hash());
    let mut tampered = snapshot.clone();
    tampered = tampered.replacen(r#""n":3"#, r#""n":4"#, 1);
    assert!(Kernel::import_snapshot(&tampered).is_err());
}

#[test]
fn synthetic_miss_reroutes_to_the_host() {
    let mut kernel = boot();
    let plugin = send(
        &mut kernel,
        "hs",
        Layer::Host,
        "operator.handshake",
        json!({"target": "mobile"}),
    );
    assert!(plugin["ok"].as_bool().unwrap());
    assert_eq!(plugin["result"]["stage"], "plugin");
    assert_eq!(plugin["result"]["handshake"], "fail");
    assert_eq!(plugin["result"]["via"], "host");
    assert_eq!(plugin["result"]["backend"], "host");

    let submit = send(
        &mut kernel,
        "job",
        Layer::Ui,
        "compute.submit",
        json!({"id": "dot1", "op": "dot", "input": {"a": [1, 2], "b": [3, 4]}}),
    );
    assert!(submit["ok"].as_bool().unwrap());
    assert_eq!(submit["result"]["via"], "host");

    let operator = send(
        &mut kernel,
        "op",
        Layer::Operator,
        "compute.complete",
        json!({"id": "dot1", "output": {"value": 11}}),
    );
    assert!(!operator["ok"].as_bool().unwrap());
    assert_eq!(code(&operator), Some("denied"));

    let hosted = send(
        &mut kernel,
        "host",
        Layer::Host,
        "compute.complete",
        json!({"id": "dot1", "output": {"value": 11}}),
    );
    assert!(hosted["ok"].as_bool().unwrap());
    assert_eq!(hosted["result"]["via"], "host");
    assert_eq!(hosted["result"]["checked_by"], "core");
    assert_eq!(hosted["result"]["value"], 11);

    let replay = send(
        &mut kernel,
        "replay",
        Layer::Bridge,
        "log.replay",
        json!({}),
    );
    assert_eq!(replay["result"]["match"], true);
    assert_eq!(replay["result"]["replay_hash"], kernel.state_hash());
}

#[test]
fn a_second_handshake_is_refused() {
    let mut kernel = boot();
    let plugin = send(
        &mut kernel,
        "hs",
        Layer::Host,
        "operator.handshake",
        json!({"target": "mobile"}),
    );
    assert_eq!(plugin["result"]["handshake"], "fail");
    assert_eq!(plugin["result"]["via"], "host");
    let second = send(
        &mut kernel,
        "again",
        Layer::Host,
        "operator.handshake",
        json!({"target": "mobile", "probe": 2}),
    );
    assert!(!second["ok"].as_bool().unwrap());
    assert_eq!(code(&second), Some("invariant"));
}

#[test]
fn device_probe_is_not_a_handshake() {
    let mut kernel = boot();
    let device = send(
        &mut kernel,
        "hs",
        Layer::Host,
        "operator.handshake",
        json!({"target": "desktop", "probe": 2}),
    );
    assert!(!device["ok"].as_bool().unwrap());
    assert_eq!(code(&device), Some("schema"));
}

#[test]
fn advisory_ops_do_not_enter_the_log() {
    let mut kernel = boot();
    let before = kernel.state_hash();
    for op in [
        "vector_dot",
        "cosine_similarity",
        "matmul_q8",
        "stream_step",
        "int_dot",
    ] {
        let body = send(
            &mut kernel,
            op,
            Layer::Ui,
            "compute.submit",
            json!({"id": op, "op": op, "input": {"a": [1, 2], "b": [3, 4]}}),
        );
        assert!(!body["ok"].as_bool().unwrap(), "{op}");
        assert_eq!(code(&body), Some("schema"), "{op}");
        assert!(
            body["error"]["detail"]
                .as_str()
                .unwrap()
                .contains("only compute op 'dot'"),
            "{op}"
        );
    }
    assert_eq!(kernel.state_hash(), before);
    let jobs = send(&mut kernel, "jobs", Layer::Ui, "job.list", json!({}));
    assert_eq!(jobs["result"]["jobs"].as_array().unwrap().len(), 0);
}
