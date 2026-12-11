//! dtech-aidlc: the AI-native SDLC loop (plan → design → build → test → deploy → maintain).
//! One library behind the `dtech-aidlc` CLI and the `dtech-aidlc-mcp` server.

pub mod artifact;
pub mod config;
pub mod install;
pub mod intent;
pub mod repos;
pub mod mcp;
pub mod monitor;
pub mod stages;
pub mod store;
pub mod session_usage;
pub mod telemetry;
pub mod util;
