//! `dtech-aidlc-web`: one telemetry dashboard on
//! 127.0.0.1 for every root in the machine-wide registry, guarded by the fixed token in the
//! home dir (`home::token`). Port: `--port`, else `app.json`, else 7420; a busy port is an error.

pub mod http;
mod server;

use dtech_aidlc_core::spawn::Tools;
use dtech_aidlc_core::{home, hub};
use std::net::{Ipv4Addr, TcpListener};
use std::path::Path;
use std::sync::Arc;

/// The only address the monitor listens on.
pub const BIND: Ipv4Addr = Ipv4Addr::LOCALHOST;

pub fn parse_port(value: &str) -> Result<u16, String> {
    match value.parse::<u16>() {
        Ok(n) if n != 0 && value.bytes().all(|b| b.is_ascii_digit()) => Ok(n),
        _ => Err("--port needs a whole number from 1 to 65535".into()),
    }
}

/// Serves until the process is stopped. An invalid registry or `app.json`, or a `--hub` that names
/// no registered hub, is a startup error. The active hub is resolved once, here.
pub fn run(port: Option<&str>, hub: Option<&str>) -> Result<u8, String> {
    let flag = port.map(parse_port).transpose()?;
    let home = home::dir()?;
    let roots = home::roots(&home)?;
    let active = home::active_hub(&roots, hub)?;
    let token = home::token_or_create(&home)?;
    let port = home::effective_port(flag, &home)?;
    let listener = TcpListener::bind((BIND, port)).map_err(|_| {
        format!("cannot bind 127.0.0.1:{port} (port in use or not permitted); start with --port <n> to pick another")
    })?;
    let env = dtech_aidlc_core::spawn::utf8_env(std::env::vars_os());
    let tools = Tools::from_env(active.as_ref().map_or(&home, |h| &h.path), &env);
    match &active {
        Some(h) => {
            let name = hub::general(&h.path)
                .ok()
                .and_then(|g| g["name"].as_str().map(str::to_owned))
                .unwrap_or_else(|| h.name.clone());
            eprintln!("monitor: hub \"{name}\" → http://127.0.0.1:{port}/board#token={token}  (Ctrl+C to stop; hubs registered later need a restart)");
            start_runner(h, &home, &tools, &env);
        }
        None => eprintln!("monitor: http://127.0.0.1:{port}/monitor#token={token}  (Ctrl+C to stop)"),
    }
    let hubs: Vec<&str> = roots.iter().filter(|r| r.hub).map(|r| r.name.as_str()).collect();
    if hubs.len() >= 2 && hub.is_none() {
        eprintln!("monitor: several hubs registered ({}); start with --hub <name> to open a board", hubs.join(", "));
    }
    if let Ok(cwd) = std::env::current_dir().and_then(|d| d.canonicalize()) {
        let home_c = home.canonicalize().unwrap_or_else(|_| home.clone());
        if cwd.join(".dtech-aidlc").is_dir() && cwd.join(".dtech-aidlc") != home_c && !roots.iter().any(|r| r.path == cwd) {
            eprintln!("monitor: {} is not registered; run dtech-aidlc install there", cwd.display());
        }
    }
    if server::SITE.is_empty() {
        eprintln!("monitor: UI assets not embedded; build with cargo leptos build --release");
    }
    let port = listener.local_addr().map_or(port, |a| a.port());
    let ctx = http::Ctx { home, port, hub: active, tools, base_env: env };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the server runtime: {e}"))?;
    rt.block_on(server::serve(listener, Arc::new(ctx)))
}

/// Runs the hub's queue on a thread, unless another process holds the hub's runner lock: then
/// the board still serves and that process runs the queue.
#[cfg(unix)]
fn start_runner(h: &home::Root, home: &Path, tools: &Tools, env: &[(String, String)]) {
    use dtech_aidlc_core::runner_loop;
    match runner_loop::lock(&h.path) {
        Ok(l) => {
            eprintln!("{}", runner_loop::banner(&h.path));
            let (hub, home, tools, env) = (h.path.clone(), home.to_path_buf(), tools.clone(), env.to_vec());
            std::thread::spawn(move || runner_loop::run_forever(hub, home, tools, env, l));
        }
        Err(e) => eprintln!("runner: not started here: {e}"),
    }
}

#[cfg(not(unix))]
fn start_runner(_: &home::Root, _: &Path, _: &Tools, _: &[(String, String)]) {
    eprintln!("runner: not supported on this platform");
}
