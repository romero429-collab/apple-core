//! Host-registered Layer 2 probe.
//!
//! The host registers the C handshake after it links the synthetic library.
//! Code `1` is synthetic. Any other code is the host reroute.

use std::sync::Mutex;

pub type PluginHandshake = unsafe extern "C" fn() -> i64;

static PLUGIN: Mutex<Option<PluginHandshake>> = Mutex::new(None);

pub fn register_plugin_handshake(f: PluginHandshake) {
    *PLUGIN.lock().expect("plugin handshake lock") = Some(f);
}

pub fn clear_plugin_handshake() {
    *PLUGIN.lock().expect("plugin handshake lock") = None;
}

pub fn linked_plugin_code() -> Option<i64> {
    let guard = PLUGIN.lock().expect("plugin handshake lock");
    guard.map(|f| unsafe { f() })
}
