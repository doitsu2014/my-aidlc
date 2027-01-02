//! dtech-aidlc-core: the AI-native SDLC loop (plan → design → build → test → deploy → maintain).
//! The core library used by `dtech-aidlc` (crates/cli) and `dtech-aidlc-web` (crates/web).

pub mod ai;
pub mod ai_caps;
pub mod ai_http;
pub mod ai_models;
pub mod ai_proxy;
pub mod artifact;
pub mod ask;
pub mod assistant;
pub mod assistant_history;
#[cfg(unix)]
pub mod assistant_run;
pub mod assistant_tools;
pub mod audit;
pub mod changes;
pub mod claude_login;
pub mod config;
pub mod db;
pub mod device_login;
pub mod extension;
pub mod github;
pub mod home;
pub mod host_stats;
pub mod hub;
pub mod images;
pub mod install;
pub mod intent;
pub mod keychain;
pub mod live_log;
mod losses;
pub mod mcp_protocol;
mod migrate;
pub mod mockups;
pub mod parity;
pub mod pr_status;
#[cfg(unix)]
mod process;
pub mod proof;
pub mod removal;
pub mod repos;
pub mod runner;
#[cfg(unix)]
pub mod runner_loop;
pub mod session_live;
pub mod session_usage;
pub mod ship;
pub mod situation;
pub mod spawn;
pub mod stage_edit;
pub mod stages;
mod state_file;
pub mod store;
pub mod task;
pub mod task_deletion;
pub mod telemetry;
pub mod terminal;
#[cfg(unix)]
pub mod terminal_launcher;
#[cfg(unix)]
pub mod terminal_link;
#[cfg(unix)]
pub mod terminal_pty;
pub mod title_suggest;
pub mod toolbox;
pub mod util;
pub mod visible;
pub mod worktree;
