//! `dtech-aidlc-web`: one telemetry dashboard on
//! 127.0.0.1 for every root in the machine-wide registry, guarded by the fixed token in the
//! home dir (`home::token`). Port: `--port`, else the saved port, else 7420; a busy port is an error.

mod assistant;
mod host;
pub mod http;
#[cfg(unix)]
mod restart;
mod server;
mod update;

use dtech_aidlc_core::spawn::Tools;
use dtech_aidlc_core::toolbox::{SystemRunner, Toolbox};
use dtech_aidlc_core::update::kind::{ComposeValues, Facts};
use dtech_aidlc_core::update::source::{Address, Published};
use dtech_aidlc_core::update::Version;
use dtech_aidlc_core::{home, hub};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

/// The only address the monitor listens on.
pub const BIND: Ipv4Addr = Ipv4Addr::LOCALHOST;

pub use dtech_aidlc_core::home::parse_port;

/// Why the server ends, when no person stopped it.
pub enum Event {
    /// An update has replaced the programs. Its hold is kept until this process has become the
    /// new one.
    #[cfg(unix)]
    Replaced(dtech_aidlc_core::update::hold::Hold),
    /// The new version does not answer.
    Broken(String),
}

/// How [`serve`] ended.
enum Ending {
    Stopped,
    #[cfg(unix)]
    Replaced(dtech_aidlc_core::update::hold::Hold),
}

/// Serves until SIGINT or SIGTERM, or until an update has replaced this program: then the new one
/// takes over the process. Returns the exit code.
#[cfg(unix)]
pub fn run(port: Option<&str>, hub: Option<&str>, no_run: bool) -> Result<u8, String> {
    restart::run(program()?, |program, trial| {
        serve(port, hub, no_run, program, trial)
    })
}

#[cfg(not(unix))]
pub fn run(port: Option<&str>, hub: Option<&str>, no_run: bool) -> Result<u8, String> {
    serve(port, hub, no_run, program()?).map(|_| 0)
}

/// The path of this program, without links. Read at the start: after a replacement Linux gives
/// another one.
fn program() -> Result<PathBuf, String> {
    std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| format!("cannot find the path of this program: {e}"))
}

/// Opens the machine database, serves a page on a free port, and ends.
pub fn self_check() -> Result<(), String> {
    let home = home::dir()?;
    home::roots(&home)?;
    home::token_or_create(&home)?;
    let listener = TcpListener::bind((BIND, 0)).map_err(|e| format!("cannot bind a port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("cannot bind a port: {e}"))?
        .port();
    let rt = runtime()?;
    let env = dtech_aidlc_core::spawn::utf8_env(std::env::vars_os());
    let tools = Tools::from_env(&home, &env);
    let (events, _) = tokio::sync::mpsc::unbounded_channel();
    let ctx = context(home, port, None, tools, env, program()?, events);
    let page = rt.spawn_blocking(move || page_answers(port, Duration::from_secs(30)));
    let mut answer = Err("no page was asked for".to_owned());
    let asked = async {
        if let Ok(page) = page.await {
            answer = page;
        }
    };
    rt.block_on(server::serve(listener, Arc::new(ctx), asked))?;
    rt.shutdown_timeout(Duration::from_secs(1));
    answer
}

/// Whether the server on `port` gives a page within `limit`.
fn page_answers(port: u16, limit: Duration) -> Result<(), String> {
    let ask = || {
        let mut stream = TcpStream::connect((BIND, port))?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        write!(
            stream,
            "GET /monitor HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
        )?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer)?;
        Ok(String::from_utf8_lossy(&answer).into_owned())
    };
    let begin = Instant::now();
    loop {
        let why = match ask() {
            Ok(answer) if answer.starts_with("HTTP/1.1 200 ") => return Ok(()),
            Ok(answer) => format!(
                "the page answers \"{}\"",
                answer.lines().next().unwrap_or_default()
            ),
            Err(e) => {
                let e: std::io::Error = e;
                format!("no page answers: {e}")
            }
        };
        if begin.elapsed() >= limit {
            return Err(why);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the server runtime: {e}"))
}

fn context(
    home: PathBuf,
    port: u16,
    hub: Option<home::Root>,
    tools: Tools,
    base_env: Vec<(String, String)>,
    program: PathBuf,
    events: UnboundedSender<Event>,
) -> http::Ctx {
    let updates = update::Updates::new(
        home.clone(),
        Facts::of_this_machine(program),
        Version::running(),
        Arc::new(Published(Address::of_this_build())),
        ComposeValues::from_env(),
        events,
    );
    http::Ctx {
        updates: Arc::new(updates),
        home,
        port,
        hub,
        tools,
        base_env,
        toolbox: Arc::new(Toolbox::new(Arc::new(SystemRunner))),
        #[cfg(unix)]
        replies: Arc::default(),
        // The app sets it. The trial of a new version has none: it must not end running commands.
        #[cfg(unix)]
        host: None,
        uploads: Arc::new(tokio::sync::Semaphore::new(http::UPLOADS)),
    }
}

/// Serves until SIGINT or SIGTERM, then stops the runner (killing its sessions). An
/// unreadable machine database (including an invalid old registry or port file it cannot
/// import), or a `--hub` that names no registered hub, is a startup error.
/// The active hub is resolved once, here. `no_run`: the board serves, the queue does not run.
/// `trial`: this is the first start of a new version, which is proven by a page that it gives.
fn serve(
    port: Option<&str>,
    hub: Option<&str>,
    no_run: bool,
    program: PathBuf,
    #[cfg(unix)] trial: Option<Arc<dtech_aidlc_core::update::journal::Trial>>,
) -> Result<Ending, String> {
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
    let rt = runtime()?;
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
        if let Err(e) = dtech_aidlc_core::images::sweep(&h.path, dtech_aidlc_core::util::now_ms()) {
            eprintln!("monitor: images: {e}");
        }
    }
    #[cfg(unix)]
    let host = active
        .as_ref()
        .map(|h| host::open(&h.path, &home, &env, port));
    let (events, mut happened) = tokio::sync::mpsc::unbounded_channel::<Event>();
    #[cfg_attr(not(unix), expect(unused_mut))]
    let mut ctx = context(home, port, active, tools, env, program, events.clone());
    ctx.updates.watch();
    #[cfg(unix)]
    {
        ctx.host = host.clone();
    }
    #[cfg(unix)]
    let replies = Arc::clone(&ctx.replies);
    #[cfg(unix)]
    if let Some(trial) = trial {
        std::thread::spawn(move || {
            let answered = page_answers(port, Duration::from_secs(60));
            match answered.map(|()| trial.prove()) {
                Ok(Ok(())) => eprintln!("update: this version serves; the update is complete"),
                Ok(Err(e)) => eprintln!("update: {e}"),
                Err(e) => drop(events.send(Event::Broken(e))),
            }
        });
    }
    let mut event = None;
    let ends = async {
        tokio::select! {
            () = stop => {}
            Some(e) = happened.recv() => event = Some(e),
        }
    };
    let served = rt.block_on(server::serve(listener, Arc::new(ctx), ends));
    #[cfg(unix)]
    {
        // First: a stopped hub leaves no process of a command behind.
        host.iter().for_each(|h| h.shutdown());
        replies.shutdown();
    }
    if let Some(r) = runner {
        r.stop.store(true, Ordering::SeqCst);
        let _ = r.thread.join();
    }
    // In-flight handlers (an AI Test can take 90 s) are not waited for.
    rt.shutdown_timeout(Duration::from_secs(1));
    eprintln!("monitor: stopped");
    served?;
    match event {
        None => Ok(Ending::Stopped),
        #[cfg(unix)]
        Some(Event::Replaced(hold)) => Ok(Ending::Replaced(hold)),
        Some(Event::Broken(why)) => Err(why),
    }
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
