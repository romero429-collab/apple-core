//! Layer 1. The transition is δ : Σ × Command → Σ × Response.
//!
//! Time is not in the domain. A caller may pass now_ms as data; the kernel
//! never reads a clock. Authority is decided inside the transition.
//! Outer layers cannot grant or revoke capabilities.
//! Layer 2 (operator) is a subordinate. Its result is accepted only when it
//! matches the value the core recomputes.

use crate::canonical::canonical_json;
use crate::hashutil::{hex, sha256, unhex};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub const DEMO_SEED: &[u8] = b"layer-1-demo-seed";
const SCHEMA: u32 = 1;
const MAX_LOG: usize = 10_000;
const MAX_ENTRIES: usize = 10_000;
const MAX_VALUE: usize = 4_096;
const MAX_DENIALS: usize = 32;

/// Bus participants. Layer 1 (core) is deliberately not a variant.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layer {
    Operator,
    Bridge,
    Host,
    Ui,
    Adapter,
}

impl Layer {
    pub fn as_str(self) -> &'static str {
        match self {
            Layer::Operator => "operator",
            Layer::Bridge => "bridge",
            Layer::Host => "host",
            Layer::Ui => "ui",
            Layer::Adapter => "adapter",
        }
    }

    pub fn from_code(code: u32) -> Option<Self> {
        match code {
            2 => Some(Layer::Operator),
            3 => Some(Layer::Bridge),
            4 => Some(Layer::Host),
            5 => Some(Layer::Ui),
            6 => Some(Layer::Adapter),
            _ => None,
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "operator" => Some(Layer::Operator),
            "bridge" => Some(Layer::Bridge),
            "host" => Some(Layer::Host),
            "ui" => Some(Layer::Ui),
            "adapter" => Some(Layer::Adapter),
            _ => None,
        }
    }
}

/// Probe product the old device check used. Amazon does not run that check.
const HANDSHAKE_PROBE: &str = r#"{"a":[1,1],"b":[1,1]}"#;

fn handshake_expected() -> i64 {
    let input: Value = serde_json::from_str(HANDSHAKE_PROBE).expect("probe is valid json");
    match dot_product(&input) {
        Ok(value) => value,
        Err(fail) => panic!("probe refused: {}", fail.detail),
    }
}

fn default_via() -> String {
    "operator".to_string()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Scope {
    Read,
    Write,
    Schedule,
    ComputeSubmit,
    ComputeComplete,
    Peripheral,
    Handshake,
}

impl Scope {
    fn as_str(self) -> &'static str {
        match self {
            Scope::Read => "read",
            Scope::Write => "write",
            Scope::Schedule => "schedule",
            Scope::ComputeSubmit => "compute.submit",
            Scope::ComputeComplete => "compute.complete",
            Scope::Peripheral => "peripheral",
            Scope::Handshake => "operator.handshake",
        }
    }
}

struct Capability {
    layer: Layer,
    scopes: Vec<Scope>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Task {
    id: String,
    due_ms: i64,
    label: String,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Job {
    id: String,
    op: String,
    input: Value,
    status: String,
    output: Option<Value>,
    route: String,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Lease {
    id: String,
    device: String,
    layer: String,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Logged {
    id: String,
    layer: String,
    op: String,
    payload: Value,
}

struct Denial {
    id: String,
    code: String,
    detail: String,
}

struct Fail {
    code: &'static str,
    detail: String,
}

impl Fail {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    v: u32,
    id: String,
    layer: String,
    op: String,
    payload: Value,
    #[serde(default)]
    capability: Option<String>,
}

pub struct Kernel {
    seed: Vec<u8>,
    schema: u32,
    token_counter: u64,
    kv: BTreeMap<String, Value>,
    tasks: BTreeMap<String, Task>,
    jobs: BTreeMap<String, Job>,
    leases: BTreeMap<String, Lease>,
    caps: BTreeMap<String, Capability>,
    log: Vec<Logged>,
    denials: Vec<Denial>,
    tokens: BTreeMap<&'static str, String>,
    target: String,
    device: String,
    plugin: String,
    via: String,
}

impl Kernel {
    pub fn boot(seed: &[u8]) -> Self {
        let mut kernel = Self {
            seed: seed.to_vec(),
            schema: SCHEMA,
            token_counter: 0,
            kv: BTreeMap::new(),
            tasks: BTreeMap::new(),
            jobs: BTreeMap::new(),
            leases: BTreeMap::new(),
            caps: BTreeMap::new(),
            log: Vec::new(),
            denials: Vec::new(),
            tokens: BTreeMap::new(),
            target: "unset".to_string(),
            device: "pending".to_string(),
            plugin: "pending".to_string(),
            via: default_via(),
        };
        kernel.mint(
            Layer::Ui,
            &[
                Scope::Read,
                Scope::Write,
                Scope::Schedule,
                Scope::ComputeSubmit,
            ],
        );
        kernel.mint(Layer::Adapter, &[Scope::Read, Scope::Peripheral]);
        kernel.mint(Layer::Operator, &[Scope::Read, Scope::ComputeComplete]);
        kernel.mint(Layer::Bridge, &[Scope::Read]);
        kernel.mint(
            Layer::Host,
            &[Scope::Read, Scope::Schedule, Scope::Handshake],
        );
        kernel
    }

    pub fn token(&self, layer: Layer) -> Option<&str> {
        self.tokens.get(layer.as_str()).map(String::as_str)
    }

    pub fn has_scope(&self, capability: &str, scope: &str) -> bool {
        self.caps
            .get(capability)
            .map(|cap| cap.scopes.iter().any(|item| item.as_str() == scope))
            .unwrap_or(false)
    }

    pub fn state_hash(&self) -> String {
        hex(&sha256(self.canonical_state().as_bytes()))
    }

    pub fn dispatch_json(&mut self, input: &str) -> String {
        let envelope: Envelope = match serde_json::from_str(input) {
            Ok(envelope) => envelope,
            Err(err) => {
                return self
                    .failure("", "schema", format!("envelope: {err}"))
                    .to_string()
            }
        };
        self.dispatch_envelope(envelope).to_string()
    }

    pub fn export_snapshot(&self) -> String {
        json!({
            "schema": self.schema,
            "seed_hex": hex(&self.seed),
            "token_counter": self.token_counter,
            "log": self.log,
            "state_hash": self.state_hash(),
        })
        .to_string()
    }

    pub fn import_snapshot(raw: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(raw).map_err(|err| format!("snapshot: {err}"))?;
        let obj = value
            .as_object()
            .ok_or_else(|| "snapshot: expected object".to_string())?;
        let schema = obj
            .get("schema")
            .and_then(Value::as_u64)
            .ok_or_else(|| "snapshot: schema".to_string())?;
        if schema > SCHEMA as u64 {
            return Err(format!("snapshot: schema {schema} is newer than {SCHEMA}"));
        }
        let seed_hex = obj
            .get("seed_hex")
            .and_then(Value::as_str)
            .ok_or_else(|| "snapshot: seed_hex".to_string())?;
        let seed = unhex(seed_hex).ok_or_else(|| "snapshot: seed_hex".to_string())?;
        if seed.is_empty() {
            return Err("snapshot: empty seed".to_string());
        }
        let log: Vec<Logged> = serde_json::from_value(
            obj.get("log")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new())),
        )
        .map_err(|err| format!("snapshot: log: {err}"))?;
        let mut kernel = Kernel::boot(&seed);
        for entry in &log {
            kernel
                .apply_logged(entry)
                .map_err(|fail| format!("replay {}: {}", fail.code, fail.detail))?;
        }
        if schema == 0 {
            kernel.schema = SCHEMA;
        }
        if let Some(expected) = obj.get("state_hash").and_then(Value::as_str) {
            let actual = kernel.state_hash();
            if actual != expected {
                return Err(format!("snapshot: state_hash mismatch (replay {actual})"));
            }
        }
        Ok(kernel)
    }

    pub fn boot_record(&self) -> String {
        json!({
            "v": 1,
            "schema": self.schema,
            "state_hash": self.state_hash(),
            "tokens": {
                "operator": self.token(Layer::Operator),
                "bridge": self.token(Layer::Bridge),
                "host": self.token(Layer::Host),
                "ui": self.token(Layer::Ui),
                "adapter": self.token(Layer::Adapter),
            }
        })
        .to_string()
    }

    fn mint(&mut self, layer: Layer, scopes: &[Scope]) {
        self.token_counter += 1;
        let material = format!(
            "cap|{}|{}|{}",
            hex(&self.seed),
            layer.as_str(),
            self.token_counter
        );
        let token = format!("cap_{}", &hex(&sha256(material.as_bytes()))[..32]);
        self.caps.insert(
            token.clone(),
            Capability {
                layer,
                scopes: scopes.to_vec(),
            },
        );
        self.tokens.insert(layer.as_str(), token);
    }

    fn derive(&mut self, kind: &str, material: &str) -> String {
        self.token_counter += 1;
        let full = format!("{kind}|{material}|{}", self.token_counter);
        format!("{kind}_{}", &hex(&sha256(full.as_bytes()))[..24])
    }

    fn canonical_state(&self) -> String {
        let mut lines = String::new();
        lines.push_str(&format!("schema {}\n", self.schema));
        lines.push_str(&format!("counter {}\n", self.token_counter));
        lines.push_str(&format!(
            "route {} {} {} {}\n",
            self.target, self.device, self.plugin, self.via
        ));
        for (key, value) in &self.kv {
            lines.push_str(&format!("kv {key} {}\n", canonical_json(value)));
        }
        for task in self.tasks.values() {
            lines.push_str(&format!(
                "task {} {} {}\n",
                task.id,
                task.due_ms,
                canonical_json(&Value::String(task.label.clone()))
            ));
        }
        for job in self.jobs.values() {
            let output = job.output.clone().unwrap_or(Value::Null);
            lines.push_str(&format!(
                "job {} {} {} {} {} {}\n",
                job.id,
                job.status,
                job.route,
                job.op,
                canonical_json(&job.input),
                canonical_json(&output)
            ));
        }
        for lease in self.leases.values() {
            lines.push_str(&format!(
                "lease {} {} {}\n",
                lease.id, lease.device, lease.layer
            ));
        }
        for entry in &self.log {
            lines.push_str(&format!(
                "log {} {} {} {}\n",
                entry.id,
                entry.layer,
                entry.op,
                canonical_json(&entry.payload)
            ));
        }
        lines
    }

    fn dispatch_envelope(&mut self, env: Envelope) -> Value {
        if let Err(fail) = precheck(&env) {
            return self.failure(&env.id, fail.code, fail.detail);
        }
        if let Err(fail) = self.authorize(&env) {
            return self.failure(&env.id, fail.code, fail.detail);
        }
        match self.transition(&env.op, &env.payload, &env.layer) {
            Ok(result) => {
                if is_mutation(&env.op) {
                    self.log.push(Logged {
                        id: env.id.clone(),
                        layer: env.layer,
                        op: env.op,
                        payload: env.payload,
                    });
                }
                self.success(&env.id, result)
            }
            Err(fail) => self.failure(&env.id, fail.code, fail.detail),
        }
    }

    fn apply_logged(&mut self, entry: &Logged) -> Result<(), Fail> {
        self.transition(&entry.op, &entry.payload, &entry.layer)?;
        if !is_mutation(&entry.op) {
            return Err(Fail::new("invariant", "log contains a non-transition"));
        }
        self.log.push(entry.clone());
        Ok(())
    }

    fn authorize(&self, env: &Envelope) -> Result<(), Fail> {
        if env.op == "cap.issue" || env.op == "cap.revoke" {
            return Err(Fail::new("denied", "outer layers cannot grant permissions"));
        }
        let token = env
            .capability
            .as_deref()
            .ok_or_else(|| Fail::new("denied", "missing capability"))?;
        let cap = self
            .caps
            .get(token)
            .ok_or_else(|| Fail::new("denied", "unknown capability"))?;
        if cap.layer.as_str() != env.layer {
            return Err(Fail::new(
                "denied",
                format!(
                    "capability is bound to layer '{}', not '{}'",
                    cap.layer.as_str(),
                    env.layer
                ),
            ));
        }
        if env.op == "compute.complete" {
            return self.authorize_completion(env);
        }
        let scope = scope_for(&env.op).expect("op was prechecked");
        if !cap.scopes.contains(&scope) {
            return Err(Fail::new(
                "denied",
                format!("layer '{}' lacks scope '{}'", env.layer, scope.as_str()),
            ));
        }
        Ok(())
    }

    fn authorize_completion(&self, env: &Envelope) -> Result<(), Fail> {
        let id = env.payload.get("id").and_then(Value::as_str).unwrap_or("");
        let route = match self.jobs.get(id).map(|job| job.route.as_str()) {
            Some(route) => route,
            None => return Err(Fail::new("not_found", format!("no job '{id}'"))),
        };
        match (env.layer.as_str(), route) {
            ("operator", "operator") => Ok(()),
            ("host", "host") => Ok(()),
            ("operator", "host") => Err(Fail::new("denied", "job was rerouted to the host")),
            ("host", _) => Err(Fail::new(
                "denied",
                "layer 4 rerouter is not the route for this job",
            )),
            _ => Err(Fail::new(
                "denied",
                format!(
                    "layer '{}' cannot complete a job routed via '{route}'",
                    env.layer
                ),
            )),
        }
    }

    fn handshake(&mut self, payload: &Value) -> Result<Value, Fail> {
        let target = payload
            .get("target")
            .and_then(Value::as_str)
            .ok_or_else(|| Fail::new("schema", "target must be mobile"))?;
        if target != "mobile" {
            return Err(Fail::new("schema", "target must be mobile"));
        }
        if self.target != "unset" {
            return Err(Fail::new("invariant", "handshake sequence is finished"));
        }
        self.target = "mobile".to_string();
        self.device = "skipped".to_string();
        let code = crate::compute::linked_plugin_code();
        let (handshake, backend) = if code == Some(1) {
            self.plugin = "pass".to_string();
            self.via = "operator".to_string();
            ("pass", "synthetic")
        } else {
            self.plugin = "fail".to_string();
            self.via = "host".to_string();
            ("fail", "host")
        };
        Ok(json!({
            "target": self.target,
            "stage": "plugin",
            "handshake": handshake,
            "device": self.device,
            "plugin": self.plugin,
            "via": self.via,
            "backend": backend,
            "probe_expected": handshake_expected(),
            "plugin_path": "operator/synthetic_mobile",
        }))
    }

    fn transition(&mut self, op: &str, payload: &Value, layer: &str) -> Result<Value, Fail> {
        if is_mutation(op) && self.log.len() >= MAX_LOG {
            return Err(Fail::new("invariant", "state capacity exceeded"));
        }
        match op {
            "state.put" => self.put_state(payload),
            "state.delete" => self.delete_state(payload),
            "state.get" => self.get_state(payload),
            "state.list" => Ok(json!({ "keys": self.kv.keys().cloned().collect::<Vec<_>>() })),
            "task.schedule" => self.schedule(payload),
            "task.list" => Ok(json!({ "tasks": self.tasks.values().cloned().collect::<Vec<_>>() })),
            "task.due" => self.due(payload),
            "compute.submit" => self.submit_job(payload),
            "compute.complete" => self.complete_job(payload),
            "job.list" => Ok(json!({ "jobs": self.jobs.values().cloned().collect::<Vec<_>>() })),
            "operator.status" => Ok(operator_status_of(
                &self.target,
                &self.device,
                &self.plugin,
                &self.via,
            )),
            "operator.handshake" => self.handshake(payload),
            "peripheral.open" => self.open_peripheral(payload, layer),
            "kernel.inspect" => Ok(self.inspect()),
            "log.export" => Ok(json!({ "log": self.log })),
            "log.replay" => self.replay(),
            _ => Err(Fail::new("schema", format!("unknown op '{op}'"))),
        }
    }

    fn put_state(&mut self, payload: &Value) -> Result<Value, Fail> {
        let key = require_id(payload, "key", 128)?;
        let value = payload
            .get("value")
            .cloned()
            .ok_or_else(|| Fail::new("schema", "state.put requires value"))?;
        if canonical_json(&value).len() > MAX_VALUE {
            return Err(Fail::new("invariant", "value exceeds 4096 bytes canonical"));
        }
        self.kv.insert(key.clone(), value);
        Ok(json!({ "key": key }))
    }

    fn delete_state(&mut self, payload: &Value) -> Result<Value, Fail> {
        let key = require_id(payload, "key", 128)?;
        if self.kv.remove(&key).is_none() {
            return Err(Fail::new("not_found", format!("no key '{key}'")));
        }
        Ok(json!({ "key": key }))
    }

    fn get_state(&self, payload: &Value) -> Result<Value, Fail> {
        let key = require_id(payload, "key", 128)?;
        match self.kv.get(&key) {
            Some(value) => Ok(json!({ "found": true, "key": key, "value": value })),
            None => Err(Fail::new("not_found", format!("no key '{key}'"))),
        }
    }

    fn schedule(&mut self, payload: &Value) -> Result<Value, Fail> {
        let id = require_id(payload, "id", 64)?;
        if self.tasks.contains_key(&id) {
            return Err(Fail::new("invariant", format!("task '{id}' exists")));
        }
        let due_ms = require_i64(payload, "due_ms")?;
        let label = require_label(payload)?;
        self.tasks.insert(
            id.clone(),
            Task {
                id: id.clone(),
                due_ms,
                label,
            },
        );
        Ok(json!({ "id": id, "due_ms": due_ms }))
    }

    fn due(&self, payload: &Value) -> Result<Value, Fail> {
        let now_ms = require_i64(payload, "now_ms")?;
        let mut tasks: Vec<&Task> = self.tasks.values().filter(|t| t.due_ms <= now_ms).collect();
        tasks.sort_by(|a, b| a.due_ms.cmp(&b.due_ms).then(a.id.cmp(&b.id)));
        Ok(json!({ "now_ms": now_ms, "tasks": tasks }))
    }

    fn submit_job(&mut self, payload: &Value) -> Result<Value, Fail> {
        let id = require_id(payload, "id", 64)?;
        if self.jobs.contains_key(&id) {
            return Err(Fail::new("invariant", format!("job '{id}' exists")));
        }
        let op = require_id(payload, "op", 64)?;
        if op != "dot" {
            return Err(Fail::new("schema", "only compute op 'dot' is admitted"));
        }
        let input = payload
            .get("input")
            .cloned()
            .ok_or_else(|| Fail::new("schema", "compute.submit requires input"))?;
        // Refuse overflow before a job exists. The operator is not consulted.
        let _ = dot_product(&input)?;
        if self.via == "pending" {
            return Err(Fail::new("invariant", "handshake sequence is not finished"));
        }
        let route = self.via.clone();
        self.jobs.insert(
            id.clone(),
            Job {
                id: id.clone(),
                op,
                input,
                status: "pending".to_string(),
                output: None,
                route: route.clone(),
            },
        );
        Ok(json!({
            "id": id,
            "status": "pending",
            "via": route,
        }))
    }

    fn complete_job(&mut self, payload: &Value) -> Result<Value, Fail> {
        let id = require_id(payload, "id", 64)?;
        let expected = {
            let job = self
                .jobs
                .get(&id)
                .ok_or_else(|| Fail::new("not_found", format!("no job '{id}'")))?;
            if job.status != "pending" {
                return Err(Fail::new("invariant", format!("job '{id}' is not pending")));
            }
            if job.op != "dot" {
                return Err(Fail::new("invariant", "unknown job op"));
            }
            dot_product(&job.input)?
        };
        let output = payload
            .get("output")
            .cloned()
            .ok_or_else(|| Fail::new("schema", "compute.complete requires output"))?;
        let got = output
            .get("value")
            .and_then(Value::as_i64)
            .ok_or_else(|| Fail::new("schema", "output.value must be an i64"))?;
        if got != expected {
            return Err(Fail::new(
                "invariant",
                format!("dot product {got} != acceptance {expected}"),
            ));
        }
        let job = self.jobs.get_mut(&id).expect("job exists");
        let route = job.route.clone();
        job.status = "complete".to_string();
        job.output = Some(output);
        Ok(json!({
            "id": id,
            "status": "complete",
            "value": expected,
            "via": route,
            "checked_by": "core",
        }))
    }

    fn open_peripheral(&mut self, payload: &Value, layer: &str) -> Result<Value, Fail> {
        let device = require_id(payload, "device", 32)?;
        match device.as_str() {
            "camera" | "mic" | "files" | "notifications" | "calendar" | "haptics" => {}
            _ => return Err(Fail::new("schema", format!("unknown device '{device}'"))),
        }
        if self.leases.len() >= MAX_ENTRIES {
            return Err(Fail::new("invariant", "lease capacity exceeded"));
        }
        let seed_hex = hex(&self.seed);
        let id = self.derive("lease", &format!("{seed_hex}|{device}|{layer}"));
        self.leases.insert(
            id.clone(),
            Lease {
                id: id.clone(),
                device: device.clone(),
                layer: layer.to_string(),
            },
        );
        Ok(json!({ "lease": id, "device": device, "layer": layer }))
    }

    fn inspect(&self) -> Value {
        let denials: Vec<Value> = self
            .denials
            .iter()
            .rev()
            .take(8)
            .map(|d| json!({ "id": d.id, "code": d.code, "detail": d.detail }))
            .collect();
        json!({
            "schema": self.schema,
            "hash": self.state_hash(),
            "counts": {
                "kv": self.kv.len(),
                "tasks": self.tasks.len(),
                "jobs": self.jobs.len(),
                "leases": self.leases.len(),
                "log": self.log.len(),
                "denials": self.denials.len(),
            },
            "layers": ["operator", "bridge", "host", "ui", "adapter"],
            "denials": denials,
        })
    }

    fn replay(&self) -> Result<Value, Fail> {
        let mut fresh = Kernel::boot(&self.seed);
        for entry in &self.log {
            fresh.apply_logged(entry).map_err(|fail| {
                Fail::new(
                    "invariant",
                    format!("replay stopped on {}: {}", entry.id, fail.detail),
                )
            })?;
        }
        let replay_hash = fresh.state_hash();
        let state_hash = self.state_hash();
        if replay_hash != state_hash {
            return Err(Fail::new(
                "invariant",
                format!("replay hash {replay_hash} != state hash {state_hash}"),
            ));
        }
        Ok(json!({
            "match": true,
            "replay_hash": replay_hash,
            "commands": self.log.len(),
        }))
    }

    fn success(&self, id: &str, result: Value) -> Value {
        json!({
            "v": 1,
            "id": id,
            "ok": true,
            "error": null,
            "state_hash": self.state_hash(),
            "result": result,
        })
    }

    fn failure(&mut self, id: &str, code: &str, detail: impl Into<String>) -> Value {
        let detail = detail.into();
        self.denials.push(Denial {
            id: id.to_string(),
            code: code.to_string(),
            detail: detail.clone(),
        });
        if self.denials.len() > MAX_DENIALS {
            self.denials.remove(0);
        }
        json!({
            "v": 1,
            "id": id,
            "ok": false,
            "error": { "code": code, "detail": detail },
            "state_hash": self.state_hash(),
            "result": {},
        })
    }
}

fn operator_status_of(target: &str, device: &str, plugin: &str, via: &str) -> Value {
    json!({
        "target": target,
        "device": device,
        "plugin": plugin,
        "via": via,
        "acceptance": "core",
        "plugin_path": "operator/synthetic_mobile",
    })
}

fn is_mutation(op: &str) -> bool {
    matches!(
        op,
        "state.put"
            | "state.delete"
            | "task.schedule"
            | "compute.submit"
            | "compute.complete"
            | "peripheral.open"
            | "operator.handshake"
    )
}

fn scope_for(op: &str) -> Option<Scope> {
    match op {
        "state.get" | "state.list" | "task.list" | "task.due" | "job.list" | "kernel.inspect"
        | "log.export" | "log.replay" | "operator.status" => Some(Scope::Read),
        "operator.handshake" => Some(Scope::Handshake),
        "state.put" | "state.delete" => Some(Scope::Write),
        "task.schedule" => Some(Scope::Schedule),
        "compute.submit" => Some(Scope::ComputeSubmit),
        "compute.complete" => Some(Scope::ComputeComplete),
        "peripheral.open" => Some(Scope::Peripheral),
        "cap.issue" | "cap.revoke" => None,
        _ => None,
    }
}

fn precheck(env: &Envelope) -> Result<(), Fail> {
    if env.v != 1 {
        return Err(Fail::new("schema", "envelope v must be 1"));
    }
    if !valid_token(&env.id, 64) {
        return Err(Fail::new("schema", "id must match [A-Za-z0-9_.:-]{1,64}"));
    }
    if env.layer == "core" {
        return Err(Fail::new("denied", "core is not a bus participant"));
    }
    if Layer::parse(&env.layer).is_none() {
        return Err(Fail::new(
            "schema",
            format!("unknown layer '{}'", env.layer),
        ));
    }
    if !known_op(&env.op) {
        return Err(Fail::new("schema", format!("unknown op '{}'", env.op)));
    }
    if !env.payload.is_object() {
        return Err(Fail::new("schema", "payload must be an object"));
    }
    Ok(())
}

fn known_op(op: &str) -> bool {
    matches!(
        op,
        "state.put"
            | "state.delete"
            | "state.get"
            | "state.list"
            | "task.schedule"
            | "task.list"
            | "task.due"
            | "compute.submit"
            | "compute.complete"
            | "job.list"
            | "operator.status"
            | "operator.handshake"
            | "peripheral.open"
            | "kernel.inspect"
            | "log.export"
            | "log.replay"
            | "cap.issue"
            | "cap.revoke"
    )
}

fn valid_token(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.bytes().all(
            |b| matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b':' | b'-'),
        )
}

fn object(payload: &Value) -> Result<&Map<String, Value>, Fail> {
    payload
        .as_object()
        .ok_or_else(|| Fail::new("schema", "payload must be an object"))
}

fn require_id(payload: &Value, field: &str, max: usize) -> Result<String, Fail> {
    let raw = object(payload)?
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| Fail::new("schema", format!("{field} must be a string")))?;
    if !valid_token(raw, max) {
        return Err(Fail::new(
            "schema",
            format!("{field} must match [A-Za-z0-9_.:-]{{1,{max}}}"),
        ));
    }
    Ok(raw.to_string())
}

fn require_i64(payload: &Value, field: &str) -> Result<i64, Fail> {
    let value = object(payload)?
        .get(field)
        .ok_or_else(|| Fail::new("schema", format!("{field} is required")))?;
    value
        .as_i64()
        .ok_or_else(|| Fail::new("schema", format!("{field} must be an i64")))
}

fn require_label(payload: &Value) -> Result<String, Fail> {
    let raw = object(payload)?
        .get("label")
        .and_then(Value::as_str)
        .ok_or_else(|| Fail::new("schema", "label must be a string"))?;
    if raw.is_empty() || raw.len() > 128 || raw.chars().any(|c| c.is_control()) {
        return Err(Fail::new(
            "schema",
            "label must be 1..=128 chars with no controls",
        ));
    }
    Ok(raw.to_string())
}

fn dot_product(input: &Value) -> Result<i64, Fail> {
    let obj = input
        .as_object()
        .ok_or_else(|| Fail::new("schema", "dot input must be an object"))?;
    let a = int_list(obj.get("a"))?;
    let b = int_list(obj.get("b"))?;
    if a.is_empty() || a.len() != b.len() || a.len() > 64 {
        return Err(Fail::new(
            "schema",
            "dot vectors must be equal length, 1..=64",
        ));
    }
    let mut acc: i64 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        let product = x
            .checked_mul(*y)
            .ok_or_else(|| Fail::new("invariant", "dot product overflows i64; refused"))?;
        acc = acc
            .checked_add(product)
            .ok_or_else(|| Fail::new("invariant", "dot product overflows i64; refused"))?;
    }
    Ok(acc)
}

fn int_list(value: Option<&Value>) -> Result<Vec<i64>, Fail> {
    let array = value
        .and_then(Value::as_array)
        .ok_or_else(|| Fail::new("schema", "dot vector must be an array of i64"))?;
    let mut out = Vec::with_capacity(array.len());
    for item in array {
        out.push(
            item.as_i64()
                .ok_or_else(|| Fail::new("schema", "dot vector must be an array of i64"))?,
        );
    }
    Ok(out)
}
