//! One kernel. Layers 2 through 6 are callers. Both MCP doors share that kernel.

use std::sync::Mutex;

use kernel::mcp::{CallerOrigin, McpSystem};
use kernel::{clear_plugin_handshake, register_plugin_handshake, Kernel, Layer, DEMO_SEED};
use serde_json::{json, Value};

static GATE: Mutex<()> = Mutex::new(());

unsafe extern "C" fn synthetic_mobile() -> i64 {
    1
}

fn send(kernel: &mut Kernel, id: &str, layer: Layer, op: &str, payload: Value) -> Value {
    let token = kernel.token(layer).unwrap().to_string();
    let raw = json!({
        "v": 1,
        "id": id,
        "layer": layer.as_str(),
        "op": op,
        "capability": token,
        "payload": payload,
    });
    serde_json::from_str(&kernel.dispatch_json(&raw.to_string())).unwrap()
}

#[test]
fn the_six_layers_share_one_kernel_and_two_doors() {
    let _hold = GATE.lock().unwrap();
    register_plugin_handshake(synthetic_mobile);
    let sys = McpSystem::boot(DEMO_SEED);
    let kernel = sys.kernel();

    {
        let mut guard = kernel.lock().unwrap();
        let plugin = send(
            &mut guard,
            "plugin",
            Layer::Host,
            "operator.handshake",
            json!({"target": "mobile"}),
        );
        assert_eq!(plugin["result"]["backend"], "synthetic");
        assert_eq!(plugin["result"]["via"], "operator");

        let submitted = send(
            &mut guard,
            "submit",
            Layer::Ui,
            "compute.submit",
            json!({"id": "dot1", "op": "dot", "input": {"a": [1, 2], "b": [3, 4]}}),
        );
        assert_eq!(submitted["ok"], true);

        let done = send(
            &mut guard,
            "done",
            Layer::Operator,
            "compute.complete",
            json!({"id": "dot1", "output": {"value": 11}}),
        );
        assert_eq!(done["ok"], true);
        assert_eq!(done["result"]["checked_by"], "core");

        let opened = send(
            &mut guard,
            "cam",
            Layer::Adapter,
            "peripheral.open",
            json!({"device": "camera"}),
        );
        assert_eq!(opened["ok"], true);
        let before = guard.state_hash();
        let denied = send(
            &mut guard,
            "nope",
            Layer::Ui,
            "peripheral.open",
            json!({"device": "camera"}),
        );
        assert_eq!(denied["ok"], false);
        assert_eq!(guard.state_hash(), before);

        let _ = send(
            &mut guard,
            "sched",
            Layer::Host,
            "task.schedule",
            json!({"id": "pay", "label": "pay", "due_ms": 50}),
        );
        let early = send(
            &mut guard,
            "early",
            Layer::Host,
            "task.due",
            json!({"now_ms": 40}),
        );
        assert_eq!(early["result"]["tasks"].as_array().unwrap().len(), 0);
        let due = send(
            &mut guard,
            "due",
            Layer::Host,
            "task.due",
            json!({"now_ms": 50}),
        );
        assert_eq!(due["result"]["tasks"][0]["id"], "pay");

        let token = guard.token(Layer::Bridge).unwrap().to_string();
        let replay: Value = serde_json::from_str(
            &guard.dispatch_json(
                &json!({
                    "v": 1,
                    "id": "replay",
                    "layer": "bridge",
                    "op": "log.replay",
                    "capability": token,
                    "payload": {}
                })
                .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(replay["result"]["match"], true);
    }

    let inner = sys
        .open_inner_lock("layer1", CallerOrigin::Layer1Internal)
        .unwrap();
    let wrote = inner
        .dispatch(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"inner_write_state","arguments":{"key":"k","value_json":"{\"n\":11}"}}}"#,
        )
        .unwrap();
    assert!(!wrote.contains("\"isError\":true"));

    let outer = sys
        .open_outer_gateway("layer5", CallerOrigin::Layer5Ui)
        .unwrap();
    let read = outer
        .dispatch(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"query_state","arguments":{"key":"k"}}}"#,
        )
        .unwrap();
    assert!(read.contains("11"));
    let hidden = outer
        .dispatch(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#)
        .unwrap();
    assert!(!hidden.contains("inner_"));
    let blocked = outer
        .dispatch(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"inner_write_state","arguments":{"key":"z","value_json":"1"}}}"#,
        )
        .unwrap();
    assert!(blocked.contains("SECURITY_DENIED"));

    clear_plugin_handshake();
}
