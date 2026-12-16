//! Tools call `Kernel::dispatch_json`. The presented token is checked first.
//! Layer 1 may then use a token it minted itself. The caller does not pick that token.

use std::sync::{Arc, Mutex};

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, ErrorData as McpError};
use rmcp::{tool, tool_handler, tool_router, ServerHandler};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::kernel::{Kernel, Layer};
use crate::mcp::audit::AuditLog;
use crate::mcp::capability::CallerContext;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct QueryStateParams {
    pub key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScheduleTaskParams {
    pub id: String,
    pub title: String,
    pub due_ms: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InnerWriteParams {
    pub key: String,
    pub value_json: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ComputeParams {
    pub id: String,
    pub a: Vec<i64>,
    pub b: Vec<i64>,
    /// Value the device returned for dot([1, 1], [1, 1]). Absent means the device missed.
    pub device_probe: Option<i64>,
}

#[derive(Clone)]
pub struct MainframeMcpServer {
    kernel: Arc<Mutex<Kernel>>,
    caller: CallerContext,
    audit: Arc<AuditLog>,
}

#[tool_router]
impl MainframeMcpServer {
    pub fn bind(kernel: Arc<Mutex<Kernel>>, caller: CallerContext, audit: Arc<AuditLog>) -> Self {
        Self {
            kernel,
            caller,
            audit,
        }
    }

    pub fn audit(&self) -> Arc<AuditLog> {
        Arc::clone(&self.audit)
    }

    #[tool(
        description = "Read one Layer 1 state record. Requires the read scope on the presented token."
    )]
    pub fn query_state(
        &self,
        Parameters(params): Parameters<QueryStateParams>,
    ) -> Result<CallToolResult, McpError> {
        self.gated(
            "query_state",
            "read",
            json!({"key": params.key}),
            "state.get",
        )
    }

    #[tool(description = "Schedule a task on the supplied due_ms. The kernel has no clock.")]
    pub fn schedule_task(
        &self,
        Parameters(params): Parameters<ScheduleTaskParams>,
    ) -> Result<CallToolResult, McpError> {
        self.gated(
            "schedule_task",
            "schedule",
            json!({"id": params.id, "label": params.title, "due_ms": params.due_ms}),
            "task.schedule",
        )
    }

    #[tool(
        description = "[INNER LOCK] Write one Layer 1 state record. Hidden from the outer door."
    )]
    pub fn inner_write_state(
        &self,
        Parameters(params): Parameters<InnerWriteParams>,
    ) -> Result<CallToolResult, McpError> {
        if !is_inner_origin(self.caller.origin) {
            let reason = format!(
                "SECURITY_DENIED: origin {} cannot call inner_write_state",
                self.caller.origin
            );
            self.audit.record(
                &self.caller.session_id,
                self.caller.origin,
                "inner_write_state",
                "SECURITY_DENIED",
                &reason,
            );
            return Ok(CallToolResult::error(vec![ContentBlock::text(reason)]));
        }
        let value: Value = match serde_json::from_str(&params.value_json) {
            Ok(value) => value,
            Err(err) => {
                let detail = format!("value_json: {err}");
                self.audit.record(
                    &self.caller.session_id,
                    self.caller.origin,
                    "inner_write_state",
                    "ERROR",
                    &detail,
                );
                return Ok(CallToolResult::error(vec![ContentBlock::text(detail)]));
            }
        };
        self.gated(
            "inner_write_state",
            "write",
            json!({"key": params.key, "value": value}),
            "state.put",
        )
    }

    #[tool(description = "[INNER LOCK] Synthetic handshake, or the host reroute.")]
    pub fn inner_execute_compute(
        &self,
        Parameters(params): Parameters<ComputeParams>,
    ) -> Result<CallToolResult, McpError> {
        if !is_inner_origin(self.caller.origin) {
            let reason = format!(
                "SECURITY_DENIED: origin {} cannot call inner_execute_compute",
                self.caller.origin
            );
            self.audit.record(
                &self.caller.session_id,
                self.caller.origin,
                "inner_execute_compute",
                "SECURITY_DENIED",
                &reason,
            );
            return Ok(CallToolResult::error(vec![ContentBlock::text(reason)]));
        }
        self.execute_compute(Parameters(params))
    }

    pub fn list_tool_names(&self) -> Vec<&'static str> {
        let mut names = vec!["query_state", "schedule_task"];
        if is_inner_origin(self.caller.origin) {
            names.push("inner_write_state");
            names.push("inner_execute_compute");
        }
        names
    }

    /// `inner_door` is false for every FFI and outer caller, even if the token is the operator's.
    pub fn dispatch_jsonrpc(&self, raw: &str, inner_door: bool) -> Result<String, String> {
        let value: Value = serde_json::from_str(raw).map_err(|err| format!("parse: {err}"))?;
        let id = value.get("id").cloned().unwrap_or(Value::Null);
        let method = value.get("method").and_then(Value::as_str).unwrap_or("");
        if method == "initialize" {
            return Ok(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "layer1-mcp", "version": "0.1.0"}
                }
            })
            .to_string());
        }
        if method == "tools/list" {
            let names: Vec<&str> = self
                .list_tool_names()
                .into_iter()
                .filter(|name| inner_door || !name.starts_with("inner_"))
                .collect();
            let tools: Vec<Value> = names
                .into_iter()
                .map(|name| json!({"name": name}))
                .collect();
            return Ok(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"tools": tools}
            })
            .to_string());
        }
        if method != "tools/call" {
            return Ok(rpc_error(id, -32601, "method not found"));
        }
        let name = value
            .pointer("/params/name")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !inner_door && (name.starts_with("inner_") || name == "execute_compute") {
            let reason = format!(
                "SECURITY_DENIED: origin {} cannot call {name}",
                self.caller.origin
            );
            self.audit.record(
                &self.caller.session_id,
                self.caller.origin,
                name,
                "SECURITY_DENIED",
                &reason,
            );
            return Ok(rpc_result(id, true, &reason));
        }
        let arguments = value
            .pointer("/params/arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let result = self.call_named(name, &arguments);
        match result {
            Ok(call) => {
                let text = call_text(&call);
                let is_error = call.is_error.unwrap_or(false);
                Ok(rpc_result(id, is_error, &text))
            }
            Err(err) => Ok(rpc_error(id, -32603, &err.to_string())),
        }
    }

    fn call_named(&self, name: &str, arguments: &Value) -> Result<CallToolResult, McpError> {
        match name {
            "query_state" => {
                let key = arguments.get("key").and_then(Value::as_str).unwrap_or("");
                self.query_state(Parameters(QueryStateParams {
                    key: key.to_string(),
                }))
            }
            "schedule_task" => {
                let id = arguments.get("id").and_then(Value::as_str).unwrap_or("");
                let title = arguments.get("title").and_then(Value::as_str).unwrap_or("");
                let due_ms = arguments.get("due_ms").and_then(Value::as_i64).unwrap_or(0);
                self.schedule_task(Parameters(ScheduleTaskParams {
                    id: id.to_string(),
                    title: title.to_string(),
                    due_ms,
                }))
            }
            "inner_write_state" => {
                let key = arguments.get("key").and_then(Value::as_str).unwrap_or("");
                let value_json = arguments
                    .get("value_json")
                    .and_then(Value::as_str)
                    .unwrap_or("{}");
                self.inner_write_state(Parameters(InnerWriteParams {
                    key: key.to_string(),
                    value_json: value_json.to_string(),
                }))
            }
            "inner_execute_compute" | "execute_compute" => {
                let id = arguments.get("id").and_then(Value::as_str).unwrap_or("");
                let a = i64_list(arguments.get("a"));
                let b = i64_list(arguments.get("b"));
                let device_probe = arguments.get("device_probe").and_then(Value::as_i64);
                let params = ComputeParams {
                    id: id.to_string(),
                    a,
                    b,
                    device_probe,
                };
                if name.starts_with("inner_") {
                    self.inner_execute_compute(Parameters(params))
                } else {
                    self.execute_compute(Parameters(params))
                }
            }
            _ => Ok(CallToolResult::error(vec![ContentBlock::text(
                "unknown tool".to_string(),
            )])),
        }
    }

    #[tool(description = "Run dot after the synthetic handshake, or the host reroute.")]
    pub fn execute_compute(
        &self,
        Parameters(params): Parameters<ComputeParams>,
    ) -> Result<CallToolResult, McpError> {
        if let Err(reason) = self.require("compute.submit") {
            self.audit.record(
                &self.caller.session_id,
                self.caller.origin,
                "execute_compute",
                "SECURITY_DENIED",
                &reason,
            );
            return Ok(CallToolResult::error(vec![ContentBlock::text(reason)]));
        }
        let mut kernel = self.kernel.lock().expect("kernel lock");
        let host = kernel.token(Layer::Host).expect("host token").to_string();
        let probe = params.device_probe.unwrap_or(-1);
        let first = dispatch(
            &mut kernel,
            &host,
            "host",
            "hs-device",
            "operator.handshake",
            json!({"target": "mobile", "probe": probe}),
        );
        if !first.ok {
            self.audit.record(
                &self.caller.session_id,
                self.caller.origin,
                "execute_compute",
                "SECURITY_DENIED",
                &first.detail,
            );
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                first.detail,
            )]));
        }
        let submit_layer = layer_of_token(&kernel, &self.caller.token);
        let submitted = dispatch(
            &mut kernel,
            &self.caller.token,
            &submit_layer,
            "job",
            "compute.submit",
            json!({"id": params.id, "op": "dot", "input": {"a": params.a, "b": params.b}}),
        );
        if !submitted.ok {
            let decision = if submitted.code == "denied" {
                "SECURITY_DENIED"
            } else {
                "ERROR"
            };
            self.audit.record(
                &self.caller.session_id,
                self.caller.origin,
                "execute_compute",
                decision,
                &submitted.detail,
            );
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                submitted.detail,
            )]));
        }
        let via = submitted.via.clone().unwrap_or_default();
        let (layer, token) = if via == "host" {
            (
                "host",
                kernel.token(Layer::Host).expect("host token").to_string(),
            )
        } else if via == "operator" {
            (
                "operator",
                kernel
                    .token(Layer::Operator)
                    .expect("operator token")
                    .to_string(),
            )
        } else {
            self.audit.record(
                &self.caller.session_id,
                self.caller.origin,
                "execute_compute",
                "ERROR",
                "route is not synthetic or the host reroute",
            );
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "route is not synthetic or the host reroute",
            )]));
        };
        let value = expected_dot(&params.a, &params.b);
        let done = dispatch(
            &mut kernel,
            &token,
            layer,
            "done",
            "compute.complete",
            json!({"id": params.id, "output": {"value": value}}),
        );
        if !done.ok {
            self.audit.record(
                &self.caller.session_id,
                self.caller.origin,
                "execute_compute",
                "ERROR",
                &done.detail,
            );
            return Ok(CallToolResult::error(vec![ContentBlock::text(done.detail)]));
        }
        let body = json!({
            "id": params.id,
            "via": via,
            "value": value,
            "checked_by": "core",
            "state_hash": kernel.state_hash(),
        });
        drop(kernel);
        self.audit.record(
            &self.caller.session_id,
            self.caller.origin,
            "execute_compute",
            "ALLOWED",
            &body.to_string(),
        );
        Ok(CallToolResult::success(vec![ContentBlock::text(
            body.to_string(),
        )]))
    }

    fn require(&self, scope: &str) -> Result<(), String> {
        let kernel = self.kernel.lock().expect("kernel lock");
        if kernel.has_scope(&self.caller.token, scope) {
            Ok(())
        } else {
            Err(format!(
                "SECURITY_DENIED: origin {} lacks scope {scope}",
                self.caller.origin
            ))
        }
    }

    fn gated(
        &self,
        method: &str,
        scope: &str,
        payload: Value,
        op: &str,
    ) -> Result<CallToolResult, McpError> {
        if let Err(reason) = self.require(scope) {
            self.audit.record(
                &self.caller.session_id,
                self.caller.origin,
                method,
                "SECURITY_DENIED",
                &reason,
            );
            return Ok(CallToolResult::error(vec![ContentBlock::text(reason)]));
        }
        let layer = {
            let kernel = self.kernel.lock().expect("kernel lock");
            layer_of_token(&kernel, &self.caller.token)
        };
        let mut kernel = self.kernel.lock().expect("kernel lock");
        let outcome = dispatch(&mut kernel, &self.caller.token, &layer, method, op, payload);
        if !outcome.ok {
            let decision = if outcome.code == "denied" {
                "SECURITY_DENIED"
            } else {
                "ERROR"
            };
            let detail = outcome.detail.clone();
            drop(kernel);
            self.audit.record(
                &self.caller.session_id,
                self.caller.origin,
                method,
                decision,
                &detail,
            );
            return Ok(CallToolResult::error(vec![ContentBlock::text(detail)]));
        }
        let body = outcome.raw.clone();
        let hash = kernel.state_hash();
        drop(kernel);
        let text = json!({"state_hash": hash, "result": body}).to_string();
        self.audit.record(
            &self.caller.session_id,
            self.caller.origin,
            method,
            "ALLOWED",
            &text,
        );
        Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
    }
}

fn is_inner_origin(origin: &str) -> bool {
    origin == "layer1_internal" || origin == "operator"
}

fn i64_list(value: Option<&Value>) -> Vec<i64> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}

fn call_text(call: &CallToolResult) -> String {
    call.content
        .iter()
        .find_map(|block| match block {
            ContentBlock::Text(text) => Some(text.text.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

fn rpc_error(id: Value, code: i64, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message}
    })
    .to_string()
}

fn rpc_result(id: Value, is_error: bool, text: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {"content": [{"type": "text", "text": text}], "isError": is_error}
    })
    .to_string()
}

#[tool_handler]
impl ServerHandler for MainframeMcpServer {}

struct Outcome {
    ok: bool,
    code: String,
    detail: String,
    via: Option<String>,
    raw: Value,
}

fn dispatch(
    kernel: &mut Kernel,
    token: &str,
    layer: &str,
    id: &str,
    op: &str,
    payload: Value,
) -> Outcome {
    let envelope = json!({
        "v": 1,
        "id": id,
        "layer": layer,
        "op": op,
        "capability": token,
        "payload": payload,
    });
    let raw: Value = serde_json::from_str(&kernel.dispatch_json(&envelope.to_string()))
        .unwrap_or_else(
            |err| json!({"ok": false, "error": {"code": "schema", "detail": err.to_string()}}),
        );
    let ok = raw.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let code = raw
        .pointer("/error/code")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let detail = raw
        .pointer("/error/detail")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let via = raw
        .pointer("/result/via")
        .and_then(Value::as_str)
        .map(str::to_string);
    Outcome {
        ok,
        code,
        detail,
        via,
        raw,
    }
}

fn layer_of_token(kernel: &Kernel, token: &str) -> String {
    for layer in [
        Layer::Ui,
        Layer::Adapter,
        Layer::Operator,
        Layer::Bridge,
        Layer::Host,
    ] {
        if kernel.token(layer) == Some(token) {
            return layer.as_str().to_string();
        }
    }
    "ui".to_string()
}

fn expected_dot(a: &[i64], b: &[i64]) -> i64 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}
