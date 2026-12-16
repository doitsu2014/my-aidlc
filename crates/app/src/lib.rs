//! dtech-aidlc-app: the MCP server and the read-only monitor, built on dtech-aidlc-core.
pub mod mcp;
pub mod monitor;
#[cfg(unix)]
pub mod runner;
pub mod spawn;
