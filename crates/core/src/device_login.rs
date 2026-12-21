//! The device-code sign-in for GitHub method A (P2c D7, P3b R8): one `gh auth login --web` flow
//! per process, shared by the board and `dtech-aidlc github login --device`. `LOGIN` is never
//! held across a `gh` call; a waiter thread records the exit, or kills gh at the timeout.

use crate::audit::{self, Scope, Via};
use crate::github;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The flow state, serialised lower-case.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Idle,
    Waiting,
    Done,
    Error,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Waiting => "waiting",
            State::Done => "done",
            State::Error => "error",
        }
    }
}

/// What a client sees: `{state, code, url, message}`.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub state: State,
    pub code: Option<String>,
    pub url: Option<String>,
    pub message: Option<String>,
}

impl View {
    pub fn to_json(&self) -> Value {
        json!({"state": self.state.as_str(), "code": self.code, "url": self.url, "message": self.message})
    }
}

/// Why a start did not begin a flow. `Running` carries the waiting flow's code and URL (none
/// while another start is still talking to gh).
#[derive(Clone, Debug, PartialEq)]
pub enum StartError {
    Running {
        code: Option<String>,
        url: Option<String>,
    },
    Cancelled,
    Gh(String),
}

/// One flow. `child` is `None` once reaped; `done` is the outcome.
struct Flow {
    gen: u64,
    child: Option<std::process::Child>,
    code: String,
    url: String,
    started: Instant,
    done: Option<Result<(), String>>,
    last_err: String,
    lines: std::sync::mpsc::Receiver<String>,
    before: Value,
    audited: bool,
}

static LOGIN: Mutex<Option<Flow>> = Mutex::new(None);
/// The start/cancel generation: each start takes the next value, each cancel bumps it.
static LOGIN_GEN: AtomicU64 = AtomicU64::new(0);
/// Set while a start runs `gh` without the lock.
static LOGIN_STARTING: AtomicBool = AtomicBool::new(false);

/// Clears `LOGIN_STARTING` on every return path of `start`.
struct Starting;
impl Drop for Starting {
    fn drop(&mut self) {
        LOGIN_STARTING.store(false, Ordering::SeqCst);
    }
}

/// The device-code lifetime: 900 s; 3 s in this crate's tests; in debug builds
/// `DTECH_AIDLC_LOGIN_TIMEOUT_MS` overrides it (ignored in release, like the fake keychain).
fn timeout() -> Duration {
    if cfg!(test) {
        return Duration::from_secs(3);
    }
    if cfg!(debug_assertions) {
        if let Some(ms) = std::env::var("DTECH_AIDLC_LOGIN_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            return Duration::from_millis(ms);
        }
    }
    Duration::from_secs(900)
}

fn lock() -> MutexGuard<'static, Option<Flow>> {
    LOGIN.lock().unwrap_or_else(|e| e.into_inner())
}

fn view_of(f: Option<&Flow>) -> View {
    let Some(f) = f else {
        return View {
            state: State::Idle,
            code: None,
            url: None,
            message: None,
        };
    };
    let (state, message) = match &f.done {
        None => (State::Waiting, None),
        Some(Ok(())) => (State::Done, None),
        Some(Err(e)) => (State::Error, Some(e.clone())),
    };
    View {
        state,
        code: Some(f.code.clone()),
        url: Some(f.url.clone()),
        message,
    }
}

/// Polls the flow `gen` every second: records the exit (and reaps it), or kills it at the timeout.
fn waiter(gen: u64) {
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let mut g = lock();
        let Some(f) = g.as_mut().filter(|f| f.gen == gen && f.done.is_none()) else {
            return;
        };
        while let Ok(l) = f.lines.try_recv() {
            if !l.trim().is_empty() {
                f.last_err = l.trim().to_owned();
            }
        }
        let Some(child) = f.child.as_mut() else {
            return;
        };
        match child.try_wait() {
            Ok(Some(st)) if st.success() => f.done = Some(Ok(())),
            Ok(Some(st)) => {
                let msg = if f.last_err.is_empty() {
                    format!("gh exited {}", st.code().unwrap_or(-1))
                } else {
                    f.last_err.clone()
                };
                f.done = Some(Err(msg));
            }
            Ok(None) if f.started.elapsed() >= timeout() => {
                github::stop_login(child);
                f.done = Some(Err("timed out".into()));
            }
            Ok(None) => continue,
            Err(e) => {
                github::stop_login(child);
                f.done = Some(Err(format!("gh: {e}")));
            }
        }
        f.child = None;
        return;
    }
}

/// Starts `gh auth login --web` with the machine `env` (`detach`: its own process group, for a
/// server that outlives the terminal). Refused while a flow is starting or waiting; a `cancel`
/// during the start wins.
pub fn start(gh: &Path, env: &[(String, String)], detach: bool) -> Result<View, StartError> {
    let gen = {
        let g = lock();
        let waiting = g.as_ref().filter(|f| f.done.is_none());
        if waiting.is_some() || LOGIN_STARTING.load(Ordering::SeqCst) {
            return Err(StartError::Running {
                code: waiting.map(|f| f.code.clone()),
                url: waiting.map(|f| f.url.clone()),
            });
        }
        LOGIN_STARTING.store(true, Ordering::SeqCst);
        LOGIN_GEN.fetch_add(1, Ordering::SeqCst) + 1
    };
    let _starting = Starting;
    let before = github::status(gh, env);
    let res = github::login_device(gh, env, detach);
    let mut g = lock();
    if LOGIN_GEN.load(Ordering::SeqCst) != gen {
        drop(g);
        if let Ok(mut d) = res {
            github::stop_login(&mut d.child);
        }
        return Err(StartError::Cancelled);
    }
    let d = res.map_err(StartError::Gh)?;
    let flow = Flow {
        gen,
        child: Some(d.child),
        code: d.code,
        url: d.url,
        started: Instant::now(),
        done: None,
        last_err: String::new(),
        lines: d.lines,
        before,
        audited: false,
    };
    let view = view_of(Some(&flow));
    *g = Some(flow);
    drop(g);
    std::thread::spawn(move || waiter(gen));
    Ok(view)
}

/// The flow state. After the first `Done`, the account change is audited once in `hub` (the
/// `gh` call runs without the lock). The view and the audit choice come from one lock, so a
/// `Done` seen here is always audited before it is returned.
pub fn poll(hub: Option<&Path>, gh: &Path, env: &[(String, String)], via: Via) -> View {
    let (view, before) = {
        let mut g = lock();
        let before = g
            .as_mut()
            .filter(|f| matches!(f.done, Some(Ok(()))) && !f.audited)
            .map(|f| {
                f.audited = true;
                f.before.clone()
            });
        (view_of(g.as_ref()), before)
    };
    if let (Some(before), Some(h)) = (before, hub) {
        let after = github::status(gh, env);
        audit::record(
            Scope::Hub(h),
            "github",
            &[(
                "account".into(),
                github::active(&before),
                github::active(&after),
            )],
            via,
        );
    }
    view
}

/// Cancels: a start in flight (new generation), or kills and reaps gh and clears the flow.
pub fn cancel() -> View {
    let mut g = lock();
    LOGIN_GEN.fetch_add(1, Ordering::SeqCst);
    if let Some(mut f) = g.take() {
        if let Some(c) = f.child.as_mut() {
            github::stop_login(c);
        }
    }
    view_of(None)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// The flow is process-global: these tests run one at a time.
    static TEST: Mutex<()> = Mutex::new(());

    fn env() -> Vec<(String, String)> {
        vec![("PATH".into(), "/usr/bin:/bin".into())]
    }

    /// `(dir, gh, hub)` with the flow reset.
    fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        cancel();
        let (d, gh) = github::fake_gh(&format!("login-{name}"));
        crate::hub::init(&d.join("home"), &d.join("hub"), Some("Hub")).unwrap();
        let hub = d.join("hub").canonicalize().unwrap();
        (d, gh, hub)
    }

    fn wait_for(hub: &Path, gh: &Path, state: State) -> View {
        let t = Instant::now();
        loop {
            let v = poll(Some(hub), gh, &env(), Via::Cli);
            if v.state == state {
                return v;
            }
            assert!(t.elapsed() < Duration::from_secs(10), "still {v:?}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Whether the fake gh of this flow still runs (a zombie does not count).
    fn gh_alive(dir: &Path) -> bool {
        let pid = std::fs::read_to_string(dir.join("gh.login.pid"))
            .unwrap()
            .trim()
            .to_owned();
        let o = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid])
            .output()
            .unwrap();
        let stat = String::from_utf8_lossy(&o.stdout).trim().to_owned();
        !stat.is_empty() && !stat.starts_with('Z')
    }

    fn account_lines(hub: &Path) -> Vec<String> {
        crate::audit::tail(crate::audit::Scope::Hub(hub), "settings", 1000)
            .iter()
            .map(|l| l.to_string())
            .filter(|l| l.contains(r#""key":"account""#))
            .collect()
    }

    #[test]
    fn device_login_success_audits_once() {
        let _g = TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (d, gh, hub) = setup("ok");
        let v = start(&gh, &env(), true).unwrap();
        assert_eq!(
            (v.state, v.code.as_deref(), v.url.as_deref()),
            (
                State::Waiting,
                Some("AB12-CD34"),
                Some("https://github.com/login/device")
            )
        );
        wait_for(&hub, &gh, State::Done);
        wait_for(&hub, &gh, State::Done);
        let lines = account_lines(&hub);
        assert_eq!(lines.len(), 1);
        let line = &lines[0];
        assert!(
            line.contains(r#""old":"alice","new":"bob""#) && line.contains(r#""via":"cli""#),
            "{line}"
        );
        assert!(!gh_alive(&d));
    }

    #[test]
    fn device_login_gh_failure_is_error() {
        let _g = TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (d, gh, hub) = setup("fail");
        std::fs::write(d.join("gh.login.exit"), "1").unwrap();
        start(&gh, &env(), true).unwrap();
        let v = wait_for(&hub, &gh, State::Error);
        assert_eq!(v.message.as_deref(), Some("fake: login failed"));
        assert!(account_lines(&hub).is_empty());
        assert!(!gh_alive(&d));
    }

    #[test]
    fn device_login_timeout_kills_gh() {
        let _g = TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (d, gh, hub) = setup("timeout");
        std::fs::write(d.join("gh.login.delay"), "10").unwrap();
        start(&gh, &env(), true).unwrap();
        assert!(gh_alive(&d));
        let v = wait_for(&hub, &gh, State::Error);
        assert_eq!(v.message.as_deref(), Some("timed out"));
        assert!(!gh_alive(&d), "gh survived the timeout");
    }

    #[test]
    fn device_login_cancel_reaps() {
        let _g = TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (d, gh, hub) = setup("cancel");
        std::fs::write(d.join("gh.login.delay"), "10").unwrap();
        start(&gh, &env(), true).unwrap();
        assert!(gh_alive(&d));
        assert_eq!(cancel().state, State::Idle);
        assert!(!gh_alive(&d), "gh survived the cancel");
        assert_eq!(poll(Some(&hub), &gh, &env(), Via::Cli).state, State::Idle);
    }

    #[test]
    fn device_login_second_start_is_running() {
        let _g = TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (d, gh, _) = setup("twice");
        std::fs::write(d.join("gh.login.delay"), "10").unwrap();
        start(&gh, &env(), true).unwrap();
        let e = start(&gh, &env(), true).unwrap_err();
        assert_eq!(
            e,
            StartError::Running {
                code: Some("AB12-CD34".into()),
                url: Some("https://github.com/login/device".into())
            }
        );
        cancel();
        assert!(!gh_alive(&d));
    }
}
