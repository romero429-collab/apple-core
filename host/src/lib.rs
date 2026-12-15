//! Layer 4 process logic.
//!
//! The client never supplies a capability. This process holds the boot tokens
//! and will not open the inner MCP lock. `compute.complete` is not a client
//! op. After the UI submits `dot`, the linked establishment returns a
//! candidate and the kernel recomputes the product.

use kernel::mcp::{CallerOrigin, McpSystem, OuterMcpGateway};
use kernel::{register_plugin_handshake, Kernel, Layer, DEMO_SEED};
use serde_json::{json, Value};

mod platform;

const ADVISORY: &[&str] = &[
    "vector_dot",
    "cosine_similarity",
    "matmul_q8",
    "stream_step",
];

pub struct Host {
    sys: McpSystem,
    handshake: i64,
    via: String,
    backend: String,
}

impl Host {
    /// `1` registers the synthetic establishment. `0` registers the stub.
    /// Native Mojo (`2`) is not this process.
    pub fn boot(handshake: i64) -> Result<Self, String> {
        match handshake {
            1 => register_plugin_handshake(synthetic_layer2::core_build_plugin_handshake),
            0 => register_plugin_handshake(stub_handshake),
            _ => return Err("handshake must be 0 or 1".to_string()),
        }
        if handshake == 1 {
            synthetic_layer2::core_build_update_device_pressure(0, 2048);
        }
        let sys = McpSystem::boot(DEMO_SEED);
        let host = Self {
            sys,
            handshake,
            via: String::new(),
            backend: String::new(),
        };
        let device = host.dispatch_as(
            "boot-device",
            Layer::Host,
            "operator.handshake",
            &json!({"target": "mobile", "probe": 0}),
        );
        if device["result"]["via"] != "pending" {
            return Err(format!("device probe did not miss: {device}"));
        }
        let plugin = host.dispatch_as(
            "boot-plugin",
            Layer::Host,
            "operator.handshake",
            &json!({"target": "mobile", "probe": 2}),
        );
        if !plugin["ok"].as_bool().unwrap_or(false) {
            return Err(format!("plugin stage failed: {plugin}"));
        }
        Ok(Self {
            via: plugin["result"]["via"].as_str().unwrap_or("").to_string(),
            backend: plugin["result"]["backend"]
                .as_str()
                .unwrap_or("")
                .to_string(),
            ..host
        })
    }

    pub fn boot_line(&self) -> String {
        json!({
            "v": 1,
            "layer": 4,
            "platform": platform::ID,
            "handshake": self.handshake,
            "via": self.via,
            "backend": self.backend,
            "outer_only": true,
            "state_hash": self.state_hash(),
        })
        .to_string()
    }

    pub fn handle(&self, line: &str) -> String {
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(_) => return fail("schema", "line must be a JSON object"),
        };
        if !value.is_object() {
            return fail("schema", "line must be a JSON object");
        }
        if value.get("capability").is_some() || value.get("layer").is_some() || value.get("token").is_some()
        {
            return fail("denied", "the client cannot present a capability");
        }
        let door = value.get("door").and_then(Value::as_str).unwrap_or("");
        match door {
            "mcp" => self.mcp(&value),
            "pressure" => self.pressure(&value),
            "operator" => self.advisory(&value),
            "ui" | "adapter" | "host" => self.client_op(door, &value),
            _ => fail("schema", "door must be ui, adapter, host, operator, pressure, or mcp"),
        }
    }

    fn client_op(&self, door: &str, value: &Value) -> String {
        let op = value.get("op").and_then(Value::as_str).unwrap_or("");
        let id = value.get("id").and_then(Value::as_str).unwrap_or("");
        if op.is_empty() || id.is_empty() {
            return fail("schema", "op and id are required");
        }
        if op == "compute.complete" || op == "cap.issue" || op == "cap.revoke" {
            return fail("denied", "that op is not a client op");
        }
        if op == "snapshot.export" || op == "snapshot.import" {
            if door != "host" {
                return fail("denied", "snapshot is a host door op");
            }
            let payload = value.get("payload").cloned().unwrap_or_else(|| json!({}));
            return if op == "snapshot.export" {
                self.export_public()
            } else {
                self.import_public(&payload)
            };
        }
        let payload = value.get("payload").cloned().unwrap_or_else(|| json!({}));
        let layer = match door {
            "ui" => Layer::Ui,
            "adapter" => Layer::Adapter,
            "host" => Layer::Host,
            _ => unreachable!(),
        };
        if op == "compute.submit" {
            return self.submit_dot(id, &payload);
        }
        self.dispatch_as(id, layer, op, &payload).to_string()
    }

    fn submit_dot(&self, id: &str, payload: &Value) -> String {
        if payload.get("op").and_then(Value::as_str) != Some("dot") {
            let denied = self.dispatch_as(id, Layer::Ui, "compute.submit", payload);
            return denied.to_string();
        }
        let submitted = self.dispatch_as(id, Layer::Ui, "compute.submit", payload);
        if submitted["ok"] != true {
            return submitted.to_string();
        }
        if self.via != "operator" {
            return json!({
                "ok": true,
                "submit": submitted["result"],
                "complete": null,
                "detail": "plugin missed; the job stays pending on the bridge",
            })
            .to_string();
        }
        let input = payload.get("input").cloned().unwrap_or_else(|| json!({}));
        let candidate = match run_candidate("dot", &input.to_string()) {
            Ok(body) => body,
            Err(detail) => {
                return json!({
                    "ok": false,
                    "submit": submitted["result"],
                    "error": {"code": "operator", "detail": detail},
                })
                .to_string();
            }
        };
        let value = candidate.get("value").and_then(Value::as_i64);
        let Some(value) = value else {
            return json!({
                "ok": false,
                "submit": submitted["result"],
                "candidate": candidate,
                "error": {"code": "operator", "detail": "candidate has no i64 value"},
            })
            .to_string();
        };
        let complete = self.dispatch_as(
            &format!("{id}-complete"),
            Layer::Operator,
            "compute.complete",
            &json!({"id": payload.get("id").and_then(Value::as_str).unwrap_or(id), "output": {"value": value}}),
        );
        json!({
            "ok": complete["ok"].as_bool().unwrap_or(false),
            "submit": submitted["result"],
            "complete": complete.get("result").cloned().unwrap_or(Value::Null),
            "error": complete.get("error").cloned(),
        })
        .to_string()
    }

    fn advisory(&self, value: &Value) -> String {
        let op = value.get("op").and_then(Value::as_str).unwrap_or("");
        if !ADVISORY.contains(&op) {
            return fail("schema", "the operator door only runs advisory ops");
        }
        let before = self.state_hash();
        let payload = value.get("payload").cloned().unwrap_or_else(|| json!({}));
        match run_candidate(op, &payload.to_string()) {
            Ok(candidate) => json!({
                "ok": true,
                "committed": false,
                "candidate": candidate,
                "state_hash": self.state_hash(),
                "unchanged": self.state_hash() == before,
            })
            .to_string(),
            Err(detail) => json!({
                "ok": false,
                "committed": false,
                "error": {"code": "operator", "detail": detail},
                "state_hash": self.state_hash(),
                "unchanged": self.state_hash() == before,
            })
            .to_string(),
        }
    }

    fn pressure(&self, value: &Value) -> String {
        let thermal = value.get("thermal").and_then(Value::as_u64).unwrap_or(99);
        let available = value.get("available_mb").and_then(Value::as_u64).unwrap_or(0);
        if thermal > u8::MAX as u64 || available > u32::MAX as u64 {
            return fail("schema", "thermal is u8 and available_mb is u32");
        }
        let before = self.state_hash();
        synthetic_layer2::core_build_update_device_pressure(thermal as u8, available as u32);
        json!({
            "ok": true,
            "committed": false,
            "thermal": thermal,
            "available_mb": available,
            "state_hash": self.state_hash(),
            "unchanged": self.state_hash() == before,
        })
        .to_string()
    }

    fn mcp(&self, value: &Value) -> String {
        let origin = match value.get("origin").and_then(Value::as_str).unwrap_or("ui") {
            "ui" => CallerOrigin::Layer5Ui,
            "adapter" => CallerOrigin::Layer6Adapter,
            _ => return fail("denied", "mcp origin must be ui or adapter"),
        };
        let request = match value.get("request") {
            Some(request) if request.is_object() => request.to_string(),
            _ => return fail("schema", "mcp request must be a JSON-RPC object"),
        };
        match self.outer(origin).dispatch(&request) {
            Ok(body) => body,
            Err(detail) => fail("denied", &detail),
        }
    }

    fn outer(&self, origin: CallerOrigin) -> OuterMcpGateway {
        self.sys
            .open_outer_gateway("layer4", origin)
            .expect("outer door")
    }

    fn dispatch_as(&self, id: &str, layer: Layer, op: &str, payload: &Value) -> Value {
        let kernel = self.sys.kernel();
        let mut guard = kernel.lock().expect("kernel lock");
        let token = guard.token(layer).expect("boot token").to_string();
        let raw = json!({
            "v": 1,
            "id": id,
            "layer": layer.as_str(),
            "op": op,
            "capability": token,
            "payload": payload,
        });
        serde_json::from_str(&guard.dispatch_json(&raw.to_string())).expect("kernel JSON")
    }

    fn export_public(&self) -> String {
        json!({
            "ok": true,
            "seed": false,
            "image": self.public_image(),
        })
        .to_string()
    }

    fn import_public(&self, payload: &Value) -> String {
        let Some(image) = payload.get("image").filter(|v| v.is_object()).cloned() else {
            return fail("schema", "snapshot.import requires image");
        };
        if image.get("seed_hex").is_some() || image.get("seed").is_some() {
            return fail("denied", "the image cannot carry a seed");
        }
        if image.get("state_hash").and_then(Value::as_str).is_none()
            || !image.get("log").map(Value::is_array).unwrap_or(false)
            || image.get("schema").is_none()
        {
            return fail("schema", "image requires schema, log, and state_hash");
        }
        let kernel = self.sys.kernel();
        let mut guard = kernel.lock().expect("kernel lock");
        let current: Value = serde_json::from_str(&guard.export_snapshot()).expect("snapshot");
        let Some(seed_hex) = current.get("seed_hex").cloned() else {
            return fail("invariant", "process seed missing");
        };
        let mut full = image;
        full.as_object_mut()
            .expect("image")
            .insert("seed_hex".to_string(), seed_hex);
        match Kernel::import_snapshot(&full.to_string()) {
            Ok(restored) => {
                *guard = restored;
                json!({"ok": true, "state_hash": guard.state_hash()}).to_string()
            }
            Err(detail) => fail("invariant", &detail),
        }
    }

    fn public_image(&self) -> Value {
        let kernel = self.sys.kernel();
        let guard = kernel.lock().expect("kernel lock");
        let mut image: Value = serde_json::from_str(&guard.export_snapshot()).expect("snapshot");
        image.as_object_mut().expect("snapshot").remove("seed_hex");
        image
    }

    fn state_hash(&self) -> String {
        self.sys.kernel().lock().expect("kernel lock").state_hash()
    }
}

unsafe extern "C" fn stub_handshake() -> i64 {
    0
}

fn run_candidate(op: &str, input: &str) -> Result<Value, String> {
    let mut buf = vec![0u8; 1 << 16];
    let op_c = std::ffi::CString::new(op).map_err(|_| "op contains a nul".to_string())?;
    let input_c = std::ffi::CString::new(input).map_err(|_| "input contains a nul".to_string())?;
    let rc = synthetic_layer2::core_build_mojo_execute(
            op_c.as_ptr(),
            input_c.as_ptr(),
            buf.as_mut_ptr() as *mut i8,
        buf.len(),
    );
    if rc != 0 {
        return Err(format!("execute returned {rc}"));
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    let text = String::from_utf8_lossy(&buf[..end]);
    let value: Value = serde_json::from_str(&text).map_err(|_| text.to_string())?;
    if value.get("status").and_then(Value::as_str) == Some("error") {
        let code = value.get("code").and_then(Value::as_str).unwrap_or("operator");
        return Err(code.to_string());
    }
    Ok(value)
}

fn fail(code: &str, detail: &str) -> String {
    json!({"ok": false, "error": {"code": code, "detail": detail}}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static GATE: Mutex<()> = Mutex::new(());

    #[test]
    fn code_one_dot_is_checked_by_the_core() {
        let _hold = GATE.lock().unwrap();
        let host = Host::boot(1).unwrap();
        let line = host.boot_line();
        assert!(line.contains("\"handshake\":1"));
        assert!(line.contains("\"via\":\"operator\""));
        assert!(line.contains("\"outer_only\":true"));
        let body: Value = serde_json::from_str(&host.handle(
            r#"{"door":"ui","id":"dot1","op":"compute.submit","payload":{"id":"dot1","op":"dot","input":{"a":[1,2],"b":[3,4]}}}"#,
        ))
        .unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["complete"]["value"], 11);
        assert_eq!(body["complete"]["checked_by"], "core");
        let replay = host.handle(r#"{"door":"ui","id":"replay","op":"log.replay","payload":{}}"#);
        assert!(replay.contains("\"match\":true"));
    }

    #[test]
    fn advisory_and_pressure_do_not_move_the_hash() {
        let _hold = GATE.lock().unwrap();
        let host = Host::boot(1).unwrap();
        let before = host.state_hash();
        let advisory: Value = serde_json::from_str(&host.handle(
            r#"{"door":"operator","op":"vector_dot","payload":{"a":[1.0,0.0],"b":[0.0,1.0]}}"#,
        ))
        .unwrap();
        assert_eq!(advisory["committed"], false);
        assert_eq!(advisory["unchanged"], true);
        let hot: Value = serde_json::from_str(
            &host.handle(r#"{"door":"pressure","thermal":3,"available_mb":2048}"#),
        )
        .unwrap();
        assert_eq!(hot["unchanged"], true);
        let throttled: Value = serde_json::from_str(&host.handle(
            r#"{"door":"operator","op":"stream_step","payload":{"tokens":[1],"step":0}}"#,
        ))
        .unwrap();
        assert_eq!(throttled["ok"], false);
        assert_eq!(throttled["unchanged"], true);
        assert_eq!(host.state_hash(), before);
    }

    #[test]
    fn the_client_cannot_complete_or_open_the_inner_door() {
        let _hold = GATE.lock().unwrap();
        let host = Host::boot(1).unwrap();
        let before = host.state_hash();
        let complete = host.handle(
            r#"{"door":"ui","id":"x","op":"compute.complete","payload":{"id":"x","output":{"value":11}}}"#,
        );
        assert!(complete.contains("not a client op"));
        let forged = host.handle(r#"{"door":"ui","id":"x","op":"state.get","capability":"nope","payload":{"key":"k"}}"#);
        assert!(forged.contains("cannot present a capability"));
        let listed = host.handle(
            r#"{"door":"mcp","origin":"ui","request":{"jsonrpc":"2.0","id":1,"method":"tools/list"}}"#,
        );
        assert!(!listed.contains("inner_"));
        let denied = host.handle(
            r#"{"door":"mcp","origin":"ui","request":{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"inner_write_state","arguments":{"key":"z","value_json":"1"}}}}"#,
        );
        assert!(denied.contains("SECURITY_DENIED"));
        assert_eq!(host.state_hash(), before);
    }

    #[test]
    fn code_zero_does_not_pretend_the_plugin_passed() {
        let _hold = GATE.lock().unwrap();
        let host = Host::boot(0).unwrap();
        assert!(host.boot_line().contains("\"via\":\"bridge\""));
        let body: Value = serde_json::from_str(&host.handle(
            r#"{"door":"ui","id":"dot1","op":"compute.submit","payload":{"id":"dot1","op":"dot","input":{"a":[1,2],"b":[3,4]}}}"#,
        ))
        .unwrap();
        assert_eq!(body["ok"], true);
        assert!(body["complete"].is_null());
        assert_eq!(body["submit"]["via"], "bridge");
    }

    #[test]
    fn the_ui_door_cannot_open_the_camera() {
        let _hold = GATE.lock().unwrap();
        let host = Host::boot(1).unwrap();
        let before = host.state_hash();
        let denied = host.handle(
            r#"{"door":"ui","id":"cam","op":"peripheral.open","payload":{"device":"camera"}}"#,
        );
        assert!(denied.contains("\"ok\":false"));
        assert_eq!(host.state_hash(), before);
        let opened = host.handle(
            r#"{"door":"adapter","id":"cam","op":"peripheral.open","payload":{"device":"camera"}}"#,
        );
        assert!(opened.contains("\"ok\":true"));
        assert_ne!(host.state_hash(), before);
    }

    #[test]
    fn a_snapshot_round_trips_without_a_seed_on_the_wire() {
        let _hold = GATE.lock().unwrap();
        let host = Host::boot(1).unwrap();
        let _ = host.handle(
            r#"{"door":"ui","id":"dot1","op":"compute.submit","payload":{"id":"dot1","op":"dot","input":{"a":[1,2],"b":[3,4]}}}"#,
        );
        let exported: Value = serde_json::from_str(&host.handle(
            r#"{"door":"host","id":"out","op":"snapshot.export","payload":{}}"#,
        ))
        .unwrap();
        assert_eq!(exported["ok"], true);
        assert_eq!(exported["seed"], false);
        assert!(exported["image"].get("seed_hex").is_none());
        assert!(exported["image"].get("seed").is_none());
        let saved = exported["image"]["state_hash"].as_str().unwrap().to_string();
        let put = host.handle(
            r#"{"door":"ui","id":"put","op":"state.put","payload":{"key":"later","value":"no"}}"#,
        );
        assert!(put.contains("\"ok\":true"));
        assert_ne!(host.state_hash(), saved);
        let leaked = host.handle(
            r#"{"door":"host","id":"bad","op":"snapshot.import","payload":{"image":{"schema":1,"log":[],"state_hash":"x","seed_hex":"aa"}}}"#,
        );
        assert!(leaked.contains("cannot carry a seed"));
        assert_ne!(host.state_hash(), saved);
        let image = exported["image"].to_string();
        let line = format!(
            r#"{{"door":"host","id":"in","op":"snapshot.import","payload":{{"image":{image}}}}}"#
        );
        let restored: Value = serde_json::from_str(&host.handle(&line)).unwrap();
        assert_eq!(restored["ok"], true);
        assert_eq!(restored["state_hash"], saved);
        let missing = host.handle(
            r#"{"door":"ui","id":"get","op":"state.get","payload":{"key":"later"}}"#,
        );
        assert!(missing.contains("not_found"));
        let ui = host.handle(r#"{"door":"ui","id":"no","op":"snapshot.export","payload":{}}"#);
        assert!(ui.contains("host door"));
        let mut tampered = exported["image"].clone();
        tampered["state_hash"] = json!("0000");
        let bad = format!(
            r#"{{"door":"host","id":"tamper","op":"snapshot.import","payload":{{"image":{tampered}}}}}"#
        );
        let refused = host.handle(&bad);
        assert!(refused.contains("state_hash mismatch"));
        assert_eq!(host.state_hash(), saved);
    }

    #[test]
    fn this_fork_is_the_apple_store_model() {
        assert_eq!(platform::ID, "apple");
        assert_eq!(platform::STORE, "app-store");
        assert_eq!(platform::OS, "ios");
        assert_eq!(platform::SHIP_HANDSHAKE, 1);
        assert!(!platform::NATIVE_MOJO);
        assert!(!platform::SIDELOAD);
        assert!(Host::boot(2).is_err());
        assert_eq!(platform::LAYER2, "synthetic");
        assert_eq!(platform::BRIDGE, "swift");
        assert_eq!(platform::UI, "caller");
        let profile = include_str!("../../PROFILE.md");
        assert!(profile.contains("tag `v1`"));
        assert!(profile.contains("Mojo is not"));
        let podspec = include_str!("../../adapters/expo-core-bridge/ios/CoreBuildBridge.podspec");
        assert!(podspec.contains("-force_load"));
    }
}
