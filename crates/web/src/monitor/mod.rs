//! `dtech-aidlc-web`: one telemetry dashboard on
//! 127.0.0.1 for every root in the machine-wide registry, guarded by the fixed token in the
//! home dir (`home::token`). Port: `--port`, else the saved port, else 7420; a busy port is an error.

mod assistant;
pub mod http;
mod server;
mod terminal;
#[cfg(unix)]
mod terminal_chat;
#[cfg(unix)]
mod terminal_link;
#[cfg(unix)]
mod terminal_prompts;
#[cfg(unix)]
mod terminal_service;

use dtech_aidlc_core::spawn::Tools;
use dtech_aidlc_core::toolbox::{SystemRunner, Toolbox};
use dtech_aidlc_core::{home, hub};
use std::net::{Ipv4Addr, TcpListener};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The only address the monitor listens on.
pub const BIND: Ipv4Addr = Ipv4Addr::LOCALHOST;

pub use dtech_aidlc_core::home::parse_port;

/// Serves until SIGINT or SIGTERM, then stops the runner (killing its sessions) and returns 0. An
/// unreadable machine database (including an invalid old registry or port file it cannot
/// import), or a `--hub` that names no registered hub, is a startup error.
/// The active hub is resolved once, here. `no_run`: the board serves, the queue does not run.
pub fn run(port: Option<&str>, hub: Option<&str>, no_run: bool) -> Result<u8, String> {
    let flag = port.map(parse_port).transpose()?;
    let home = home::dir()?;
    let roots = home::roots(&home)?;
    let active = home::active_hub(&roots, hub)?;
    let token = home::token_or_create(&home)?;
    let port = home::effective_port(flag, &home)?;
    let listener = TcpListener::bind((BIND, port)).map_err(|_| {
        format!("cannot bind 127.0.0.1:{port} (port in use or not permitted); start with --port <n> to pick another")
    })?;
    // The stop handlers go in before the first line is printed: a SIGTERM right after start
    // (a script, `docker stop`) then stops the app cleanly instead of killing it.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the server runtime: {e}"))?;
    let stop = stop_signal(&rt);
    let env = dtech_aidlc_core::spawn::utf8_env(std::env::vars_os());
    let tools = Tools::from_env(active.as_ref().map_or(&home, |h| &h.path), &env);
    let runner = match &active {
        Some(h) => {
            let name = hub::general(&h.path)
                .ok()
                .and_then(|g| g["name"].as_str().map(str::to_owned))
                .unwrap_or_else(|| h.name.clone());
            eprintln!("monitor: hub \"{name}\" → http://127.0.0.1:{port}/board#token={token}  (Ctrl+C to stop; hubs registered later need a restart)");
            start_runner(h, &home, &tools, &env, no_run)
        }
        None => {
            eprintln!("monitor: http://127.0.0.1:{port}/monitor#token={token}  (Ctrl+C to stop)");
            None
        }
    };
    let hubs: Vec<&str> = roots
        .iter()
        .filter(|r| r.hub)
        .map(|r| r.name.as_str())
        .collect();
    if hubs.len() >= 2 && hub.is_none() {
        eprintln!(
            "monitor: several hubs registered ({}); start with --hub <name> to open a board",
            hubs.join(", ")
        );
    }
    if let Ok(cwd) = std::env::current_dir().and_then(|d| d.canonicalize()) {
        let home_c = home.canonicalize().unwrap_or_else(|_| home.clone());
        if cwd.join(".dtech-aidlc").is_dir()
            && cwd.join(".dtech-aidlc") != home_c
            && !roots.iter().any(|r| r.path == cwd)
        {
            eprintln!(
                "monitor: {} is not registered; run dtech-aidlc install there",
                cwd.display()
            );
        }
    }
    if server::SITE.is_empty() {
        eprintln!("monitor: UI assets not embedded; build with cargo leptos build --release");
    }
    let port = listener.local_addr().map_or(port, |a| a.port());
    if let Some(h) = &active {
        if let Err(e) = dtech_aidlc_core::assistant::interrupt_messages(&h.path) {
            eprintln!("monitor: {}", e.message);
        }
        if let Err(e) = dtech_aidlc_core::assistant::end_lost_deliveries(&h.path) {
            eprintln!("monitor: {}", e.message);
        }
        let now_ms = dtech_aidlc_core::util::now_ms();
        if let Err(e) = dtech_aidlc_core::assistant::end_lost_sessions(&h.path, now_ms) {
            eprintln!("monitor: {}", e.message);
        }
        if let Err(e) = dtech_aidlc_core::images::sweep(&h.path, dtech_aidlc_core::util::now_ms()) {
            eprintln!("monitor: images: {e}");
        }
    }
    #[cfg(unix)]
    std::thread::spawn(dtech_aidlc_core::terminal_link::Folder::delete_left_over);
    #[cfg(unix)]
    let terminal = terminal_service::Service::new(&home);
    #[cfg(unix)]
    if let Some(Err(e)) = active.as_ref().map(|h| terminal.remember(&h.path)) {
        eprintln!("monitor: {}", e.message);
    }
    let ctx = http::Ctx {
        home,
        port,
        hub: active,
        tools,
        base_env: env,
        toolbox: Arc::new(Toolbox::new(Arc::new(SystemRunner))),
        #[cfg(unix)]
        terminal: Arc::clone(&terminal),
        uploads: Arc::new(tokio::sync::Semaphore::new(http::UPLOADS)),
    };
    rt.block_on(server::serve(listener, Arc::new(ctx), stop));
    // First what runs with the person's rights.
    #[cfg(unix)]
    terminal.shutdown();
    if let Some(r) = runner {
        r.stop.store(true, Ordering::SeqCst);
        let _ = r.thread.join();
    }
    // In-flight handlers (an AI Test can take 90 s) are not waited for.
    rt.shutdown_timeout(Duration::from_secs(1));
    eprintln!("monitor: stopped");
    Ok(0)
}

/// Resolves on Ctrl+C (SIGINT) or, on unix, SIGTERM. On unix both handlers are installed now,
/// in `rt`, not when the future is first polled, so a signal that comes before the server runs
/// still stops it. A handler that cannot be installed never resolves, so it cannot stop the
/// server by mistake.
#[cfg(unix)]
fn stop_signal(rt: &tokio::runtime::Runtime) -> impl std::future::Future<Output = ()> {
    use tokio::signal::unix::{signal, Signal, SignalKind};
    async fn recv(s: Option<Signal>) {
        match s {
            Some(mut s) => {
                s.recv().await;
            }
            None => std::future::pending().await,
        }
    }
    let _in_rt = rt.enter();
    let (int, term) = (
        signal(SignalKind::interrupt()).ok(),
        signal(SignalKind::terminate()).ok(),
    );
    async move {
        tokio::select! {
            () = recv(int) => {}
            () = recv(term) => {}
        }
    }
}

#[cfg(not(unix))]
fn stop_signal(_: &tokio::runtime::Runtime) -> impl std::future::Future<Output = ()> {
    async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await
        }
    }
}

/// The runner thread and its stop flag.
struct RunnerHandle {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

/// Runs the hub's queue on a thread, unless `no_run` (no lock, no recover, no spawn) or another
/// process holds the hub's runner lock: then the board still serves and that process runs it.
#[cfg(unix)]
fn start_runner(
    h: &home::Root,
    home: &Path,
    tools: &Tools,
    env: &[(String, String)],
    no_run: bool,
) -> Option<RunnerHandle> {
    use dtech_aidlc_core::runner_loop;
    if no_run {
        eprintln!("runner: not started (--no-run)");
        return None;
    }
    match runner_loop::lock(&h.path) {
        Ok(l) => {
            eprintln!("{}", runner_loop::banner(&h.path));
            let (hub, home, tools, env) = (
                h.path.clone(),
                home.to_path_buf(),
                tools.clone(),
                env.to_vec(),
            );
            let stop = Arc::new(AtomicBool::new(false));
            let flag = stop.clone();
            let thread =
                std::thread::spawn(move || runner_loop::run_until(hub, home, tools, env, l, &flag));
            Some(RunnerHandle { stop, thread })
        }
        Err(e) => {
            eprintln!("runner: not started here: {e}");
            None
        }
    }
}

#[cfg(not(unix))]
fn start_runner(
    _: &home::Root,
    _: &Path,
    _: &Tools,
    _: &[(String, String)],
    _no_run: bool,
) -> Option<RunnerHandle> {
    eprintln!("runner: not supported on this platform");
    None
}
