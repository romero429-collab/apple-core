//! Single-authority kernel. Outer layers speak JSON. They do not hold state.

mod canonical;
mod compute;
mod ffi;
mod hashutil;
mod kernel;
pub mod mcp;

pub use compute::{clear_plugin_handshake, register_plugin_handshake};
pub use hashutil::hash_strings;
pub use kernel::{Kernel, Layer, DEMO_SEED};
