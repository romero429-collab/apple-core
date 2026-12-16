//! MCP frame log. It is not a second database.
//! Denied calls are recorded here and do not enter the kernel hash.
//! Accepted mutations are the kernel command log, which replays.

use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEntry {
    pub session_id: String,
    pub origin: String,
    pub method: String,
    pub decision: String,
    pub payload: String,
}

#[derive(Default)]
pub struct AuditLog {
    entries: Mutex<Vec<AuditEntry>>,
}

impl AuditLog {
    pub fn record(
        &self,
        session_id: &str,
        origin: &str,
        method: &str,
        decision: &str,
        payload: &str,
    ) {
        self.entries.lock().expect("audit lock").push(AuditEntry {
            session_id: session_id.to_string(),
            origin: origin.to_string(),
            method: method.to_string(),
            decision: decision.to_string(),
            payload: payload.to_string(),
        });
    }

    pub fn entries(&self) -> Vec<AuditEntry> {
        self.entries.lock().expect("audit lock").clone()
    }
}
