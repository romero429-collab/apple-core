//! One kernel, two doors. Inner is in-process. Outer is FFI, UI, and adapters.
//! A caller cannot mint a capability. Tools present a token Layer 1 already minted.

mod audit;
mod capability;
mod ffi;
mod http_gateway;
mod server;

use std::sync::{Arc, Mutex};

pub use audit::AuditLog;
pub use capability::{CallerContext, CallerOrigin};
pub use http_gateway::{start_opt_in_http_gateway, HttpGatewayConfig};
pub use server::{
    ComputeParams, InnerWriteParams, MainframeMcpServer, QueryStateParams, ScheduleTaskParams,
};

use crate::kernel::{Kernel, Layer};

/// The single engine. Both doors hold this kernel and this frame log.
pub struct McpSystem {
    kernel: Arc<Mutex<Kernel>>,
    audit: Arc<AuditLog>,
}

impl McpSystem {
    pub fn boot(seed: &[u8]) -> Self {
        Self {
            kernel: Arc::new(Mutex::new(Kernel::boot(seed))),
            audit: Arc::new(AuditLog::default()),
        }
    }

    pub fn kernel(&self) -> Arc<Mutex<Kernel>> {
        Arc::clone(&self.kernel)
    }

    /// Private lock. Layer 1 and the operator only. Not reachable from FFI.
    pub fn open_inner_lock(
        &self,
        session_id: impl Into<String>,
        origin: CallerOrigin,
    ) -> Result<InnerMcpHandle, &'static str> {
        if !origin.is_inner() {
            return Err(
                "SECURITY_DENIED: InnerMcpHandle restricted to Layer 1 and Layer 2 origins",
            );
        }
        let token = self.token_for(origin)?;
        let caller = CallerContext::bind(session_id, origin.as_str(), token);
        Ok(InnerMcpHandle {
            server: MainframeMcpServer::bind(
                Arc::clone(&self.kernel),
                caller,
                Arc::clone(&self.audit),
            ),
        })
    }

    /// Semi-public door. Inner origins are rejected so they cannot skip the lock.
    pub fn open_outer_gateway(
        &self,
        session_id: impl Into<String>,
        origin: CallerOrigin,
    ) -> Result<OuterMcpGateway, &'static str> {
        if origin.is_inner() {
            return Err("INVALID_ROUTE: Inner origins must use open_inner_lock()");
        }
        let token = self.token_for(origin)?;
        let caller = CallerContext::bind(session_id, origin.as_str(), token);
        Ok(OuterMcpGateway {
            server: MainframeMcpServer::bind(
                Arc::clone(&self.kernel),
                caller,
                Arc::clone(&self.audit),
            ),
        })
    }

    fn token_for(&self, origin: CallerOrigin) -> Result<String, &'static str> {
        let layer = match origin {
            CallerOrigin::Layer1Internal => Layer::Ui,
            CallerOrigin::Layer2MojoOperator => Layer::Operator,
            CallerOrigin::Layer3Bridge => Layer::Bridge,
            CallerOrigin::Layer5Ui => Layer::Ui,
            CallerOrigin::Layer6Adapter => Layer::Adapter,
            CallerOrigin::Host => Layer::Host,
        };
        self.kernel
            .lock()
            .expect("kernel lock")
            .token(layer)
            .map(str::to_string)
            .ok_or("missing boot token")
    }
}

pub struct InnerMcpHandle {
    server: MainframeMcpServer,
}

impl InnerMcpHandle {
    pub fn dispatch(&self, jsonrpc_request: &str) -> Result<String, String> {
        self.server.dispatch_jsonrpc(jsonrpc_request, true)
    }
}

pub struct OuterMcpGateway {
    server: MainframeMcpServer,
}

impl OuterMcpGateway {
    pub fn dispatch(&self, jsonrpc_request: &str) -> Result<String, String> {
        self.server.dispatch_jsonrpc(jsonrpc_request, false)
    }
}
