//! Spawn tests for `dtech-aidlc-web`. Every spawn sets `DTECH_AIDLC_HOME` to its own temp dir.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_dtech-aidlc-web");
const TIMEOUT: Duration = Duration::from_secs(10);

fn tmp() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let p = std::env::temp_dir().join(format!(
        "dtech-aidlc-serve-{}-{}-{nanos}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&p).unwrap();
    p.canonicalize().unwrap()
}

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn app(home: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(BIN);
    c.args(args).env("DTECH_AIDLC_HOME", home);
    // A serve started by a test can never reach a real `claude` or `gh`.
    c.env("DTECH_AIDLC_CLAUDE", home.join("missing-claude"))
        .env("DTECH_AIDLC_GH", home.join("missing-gh"));
    // ... nor the real keychain (P2c R0).
    c.env("DTECH_AIDLC_FAKE_KEYCHAIN", home.join("keychain"));
    c
}

/// Kills and reaps the child on drop, so a failed assert leaves no orphan.
struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs to exit within the timeout (else kills it and fails).
fn run_bounded(mut c: Command) -> Output {
    let child = c
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut g = Guard(child);
    let start = Instant::now();
    while g.0.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < TIMEOUT, "process did not exit in time");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut out = Output {
        status: g.0.wait().unwrap(),
        stdout: vec![],
        stderr: vec![],
    };
    g.0.stdout
        .take()
        .unwrap()
        .read_to_end(&mut out.stdout)
        .unwrap();
    g.0.stderr
        .take()
        .unwrap()
        .read_to_end(&mut out.stderr)
        .unwrap();
    out
}

/// Spawns a long-running child; its stderr lines arrive on the channel.
fn spawn_lines(mut c: Command) -> (Guard, Receiver<String>) {
    let mut child = c
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let err = child.stderr.take().unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for l in BufReader::new(err).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    (Guard(child), rx)
}

fn next_line(rx: &Receiver<String>) -> String {
    rx.recv_timeout(TIMEOUT).expect("no stderr line in time")
}

fn is_hex32(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn http_get(port: u16, path: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(TIMEOUT)).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn busy_port_is_an_error() {
    let held = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let p = held.local_addr().unwrap().port();
    let out = run_bounded(app(&tmp().join("home"), &["--port", &p.to_string()]));
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(&format!("127.0.0.1:{p}")) && err.contains("--port"),
        "{err}"
    );
}

#[test]
fn startup_prints_token_once_and_hint() {
    let t = tmp();
    let (home, cwd) = (t.join("home"), t.join("work"));
    std::fs::create_dir_all(cwd.join(".dtech-aidlc")).unwrap();
    let p = free_port();
    let mut c = app(&home, &["--port", &p.to_string()]);
    c.current_dir(&cwd);
    let (mut g, rx) = spawn_lines(c);
    let mut lines = vec![next_line(&rx), next_line(&rx)];
    let prefix = format!("monitor: http://127.0.0.1:{p}/monitor#token=");
    let starts: Vec<&String> = lines.iter().filter(|l| l.starts_with(&prefix)).collect();
    assert_eq!(starts.len(), 1, "{lines:?}");
    let token = starts[0][prefix.len()..]
        .split(' ')
        .next()
        .unwrap()
        .to_owned();
    assert!(is_hex32(&token), "{token}");
    assert_eq!(
        starts[0].as_str(),
        format!("{prefix}{token}  (Ctrl+C to stop)")
    );
    let hints: Vec<&String> = lines
        .iter()
        .filter(|l| l.contains("dtech-aidlc install"))
        .collect();
    assert_eq!(hints.len(), 1, "{lines:?}");
    assert!(!hints[0].contains(&token));
    for path in ["/monitor", "/settings", "/"] {
        let r = http_get(p, path);
        assert!(
            r.starts_with("HTTP/1.1 200 "),
            "{path}: {}",
            r.lines().next().unwrap_or("")
        );
        assert!(!r.contains(&token), "{path} leaks the token");
    }
    let _ = g.0.kill();
    let _ = g.0.wait();
    while let Ok(l) = rx.recv_timeout(TIMEOUT) {
        lines.push(l);
    }
    assert_eq!(lines.join("\n").matches(&token).count(), 1, "{lines:?}");
}

#[test]
fn invalid_home_files_are_startup_errors() {
    for file in ["registry.json", "app.json"] {
        let home = tmp().join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(file), "garbage").unwrap();
        let out = run_bounded(app(&home, &[]));
        assert!(!out.status.success(), "{file}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(file), "{file}: {err}");
    }
}

/// Writes a registry with one hub per name (folders under `t`), each with a hub `config.json`.
fn hubs(t: &Path, names: &[&str]) -> PathBuf {
    let home = t.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut rows = vec![];
    for n in names {
        let d = t.join(n);
        std::fs::create_dir_all(d.join(".dtech-aidlc")).unwrap();
        std::fs::write(
            d.join(".dtech-aidlc/config.json"),
            format!("{{\"name\": \"Hub {n}\", \"description\": \"\"}}"),
        )
        .unwrap();
        rows.push(format!(
            "{{\"path\": {:?}, \"name\": \"{n}\", \"kind\": \"hub\"}}",
            d.to_string_lossy()
        ));
    }
    std::fs::write(
        home.join("registry.json"),
        format!("{{\"roots\": [{}]}}", rows.join(",")),
    )
    .unwrap();
    home
}

#[test]
fn hub_startup_line() {
    let t = tmp();
    let home = hubs(&t, &["pay"]);
    let p = free_port();
    let mut c = app(&home, &["--port", &p.to_string()]);
    c.current_dir(&t);
    let (mut g, rx) = spawn_lines(c);
    let first = next_line(&rx);
    let prefix = format!("monitor: hub \"Hub pay\" → http://127.0.0.1:{p}/board#token=");
    assert!(
        first.starts_with("monitor: ")
            && first.contains("http://127.0.0.1:")
            && first.starts_with(&prefix),
        "{first}"
    );
    let token = first[prefix.len()..].split(' ').next().unwrap().to_owned();
    assert!(is_hex32(&token), "{token}");
    let _ = g.0.kill();
    let _ = g.0.wait();
    let mut lines = vec![first];
    while let Ok(l) = rx.recv_timeout(Duration::from_secs(2)) {
        lines.push(l);
    }
    assert_eq!(lines.join("\n").matches(&token).count(), 1, "{lines:?}");
}

/// Queues `id` in `home`'s database, where the spawned app reads runner state.
#[cfg(unix)]
fn queue(home: &Path, hub: &Path, id: &str) {
    use dtech_aidlc_core::{db, runner, util};
    let v = serde_json::json!({"state": "queued", "stage": "plan", "queued_at": util::now_ms()});
    let run = runner::Run::from_json(&v).unwrap();
    db::open(home)
        .unwrap()
        .execute(
            "INSERT INTO runner(hub, intent, json) VALUES(?1, ?2, ?3)",
            [db::key(hub), id.to_owned(), run.to_json().to_string()],
        )
        .unwrap();
}

/// The runner state of `id` in `home`'s database.
#[cfg(unix)]
fn run_of(home: &Path, hub: &Path, id: &str) -> dtech_aidlc_core::runner::Run {
    use dtech_aidlc_core::{db, runner};
    let text: String = db::open(home)
        .unwrap()
        .query_row(
            "SELECT json FROM runner WHERE hub = ?1 AND intent = ?2",
            [db::key(hub), id.to_owned()],
            |r| r.get(0),
        )
        .unwrap();
    runner::Run::from_json(&serde_json::from_str(&text).unwrap()).unwrap()
}

/// The runner thread starts with serve: its line comes second, and a missing claude fails closed.
#[cfg(unix)]
#[test]
fn hub_startup_runner_line() {
    use dtech_aidlc_core::intent;
    let t = tmp();
    let home = hubs(&t, &["pay"]);
    let hub = t.join("pay");
    let id = intent::start(&hub, "cli", "Queued", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    queue(&home, &hub, &id);
    let p = free_port();
    let mut c = app(&home, &["--port", &p.to_string()]);
    c.current_dir(&t);
    let (_g, rx) = spawn_lines(c);
    assert!(next_line(&rx).starts_with("monitor: hub \"Hub pay\""));
    assert_eq!(next_line(&rx), "runner: 1 queued, max_parallel 1");
    let start = Instant::now();
    loop {
        let r = run_of(&home, &hub, &id);
        if r.state == "blocked" {
            assert!(
                r.reason.as_deref().unwrap().starts_with("cannot start"),
                "{r:?}"
            );
            assert!(r.reason.unwrap().contains("missing-claude"));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(3), "{r:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn two_hubs_prints_several_line() {
    let t = tmp();
    let home = hubs(&t, &["a", "b"]);
    let p = free_port();
    let mut c = app(&home, &["--port", &p.to_string()]);
    c.current_dir(&t);
    let (mut g, rx) = spawn_lines(c);
    let lines = [next_line(&rx), next_line(&rx)];
    let _ = g.0.kill();
    let _ = g.0.wait();
    assert!(
        lines[0].starts_with(&format!("monitor: http://127.0.0.1:{p}/monitor#token=")),
        "{lines:?}"
    );
    assert!(
        lines[1].contains("several hubs registered (a, b)"),
        "{lines:?}"
    );
    let out = run_bounded(app(&home, &["--port", &p.to_string(), "--hub", "nope"]));
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no registered hub named nope"));
    // `--hub` picks one of the two; flags in either order.
    let (mut g, rx) = spawn_lines(app(&home, &["--hub", "b", "--port", &p.to_string()]));
    let first = next_line(&rx);
    let _ = g.0.kill();
    let _ = g.0.wait();
    assert!(
        first.starts_with(&format!(
            "monitor: hub \"Hub b\" → http://127.0.0.1:{p}/board#token="
        )),
        "{first}"
    );
}

/// R11 (AC14): the installed binary serves the embedded site from any working directory.
#[cfg(site_embedded)]
#[test]
fn site_assets_served_without_source_tree() {
    let t = tmp();
    let (home, cwd) = (t.join("home"), t.join("empty"));
    std::fs::create_dir_all(&cwd).unwrap();
    let p = free_port();
    let mut c = app(&home, &["--port", &p.to_string()]);
    c.current_dir(&cwd);
    let (_g, rx) = spawn_lines(c);
    next_line(&rx);
    let mut s = TcpStream::connect(("127.0.0.1", p)).unwrap();
    s.set_read_timeout(Some(TIMEOUT)).unwrap();
    write!(
        s,
        "GET /pkg/dtech-aidlc-web.wasm HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\n\r\n"
    )
    .unwrap();
    let mut bytes = Vec::new();
    s.read_to_end(&mut bytes).unwrap();
    let r = String::from_utf8_lossy(&bytes);
    assert!(
        r.starts_with("HTTP/1.1 200 ") && r.contains("Content-Type: application/wasm"),
        "{}",
        r.lines().next().unwrap_or("")
    );
    assert!(http_get(p, "/monitor").starts_with("HTTP/1.1 200 "));
}

/// A hub `pay` with one queued intent, and `app` with `fake-claude.sh` (in `mode`) as `claude`.
#[cfg(unix)]
fn queued_hub_with_fake(t: &Path, mode: &str, extra: &[&str]) -> (Command, PathBuf, String) {
    use dtech_aidlc_core::intent;
    use std::os::unix::fs::PermissionsExt;
    let home = hubs(t, &["pay"]);
    let hub = t.join("pay");
    let id = intent::start(&hub, "cli", "Queued", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    queue(&home, &hub, &id);
    let fake = t.join("fake-claude");
    std::fs::write(
        &fake,
        include_str!("../../../tests/fixtures/fake-claude.sh")
            .replace("__DIR__", &t.display().to_string()),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(t.join("fake.mode"), mode).unwrap();
    let p = free_port().to_string();
    let mut args = vec!["--port", p.as_str()];
    args.extend_from_slice(extra);
    let mut c = app(&home, &args);
    c.current_dir(t).env("DTECH_AIDLC_CLAUDE", &fake);
    (c, hub, id)
}

/// Waits up to the timeout for the child to exit; its exit code.
#[cfg(unix)]
fn exit_within(g: &mut Guard, limit: Duration) -> Option<i32> {
    let start = Instant::now();
    loop {
        if let Some(s) = g.0.try_wait().unwrap() {
            return s.code();
        }
        assert!(start.elapsed() < limit, "did not exit within {limit:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// P3b AC13: `--no-run` serves the board but spawns nothing and leaves the queue as it is.
#[cfg(unix)]
#[test]
fn no_run_spawns_nothing() {
    let t = tmp();
    let (c, hub, id) = queued_hub_with_fake(&t, "hang", &["--no-run"]);
    let (mut g, rx) = spawn_lines(c);
    assert!(next_line(&rx).starts_with("monitor: hub \"Hub pay\""));
    assert_eq!(next_line(&rx), "runner: not started (--no-run)");
    std::thread::sleep(Duration::from_millis(200));
    assert!(!t.join("calls").exists(), "a session was spawned");
    assert_eq!(run_of(&t.join("home"), &hub, &id).state, "queued");
    Command::new("kill")
        .args(["-TERM", &g.0.id().to_string()])
        .status()
        .unwrap();
    assert_eq!(exit_within(&mut g, TIMEOUT), Some(0));
}

/// A SIGTERM sent as soon as the first line is out (before the server runs) still stops the
/// app cleanly: the stop handlers are installed before anything is printed.
#[cfg(unix)]
#[test]
fn sigterm_right_after_start_exits_zero() {
    let t = tmp();
    let (c, _, _) = queued_hub_with_fake(&t, "hang", &["--no-run"]);
    let (mut g, rx) = spawn_lines(c);
    assert!(next_line(&rx).starts_with("monitor: hub \"Hub pay\""));
    Command::new("kill")
        .args(["-TERM", &g.0.id().to_string()])
        .status()
        .unwrap();
    assert_eq!(exit_within(&mut g, TIMEOUT), Some(0));
}

/// P3b AC14: SIGTERM or SIGINT stops the app within 10 s, kills the session group and blocks
/// the run.
#[cfg(unix)]
fn stop_kills_sessions(signal: &str) {
    use dtech_aidlc_core::runner_loop;
    let t = tmp();
    let (c, hub, id) = queued_hub_with_fake(&t, "hang", &[]);
    let home = t.join("home");
    let (mut g, rx) = spawn_lines(c);
    assert!(next_line(&rx).starts_with("monitor: hub \"Hub pay\""));
    let start = Instant::now();
    let session = loop {
        let r = run_of(&home, &hub, &id);
        if let (Some(pid), true) = (r.pid, t.join("calls/1/argv").exists()) {
            break pid;
        }
        assert!(start.elapsed() < TIMEOUT, "{r:?}");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(runner_loop::group_alive(session));
    Command::new("kill")
        .args([signal, &g.0.id().to_string()])
        .status()
        .unwrap();
    assert_eq!(exit_within(&mut g, TIMEOUT), Some(0));
    assert!(
        !runner_loop::group_alive(session),
        "session group {session} survived"
    );
    let r = run_of(&home, &hub, &id);
    assert_eq!(
        (r.state.as_str(), r.reason.as_deref()),
        ("blocked", Some("stopped: dtech-aidlc-web exited"))
    );
}

#[cfg(unix)]
#[test]
fn stop_kills_sessions_term() {
    stop_kills_sessions("-TERM");
}

#[cfg(unix)]
#[test]
fn stop_kills_sessions_int() {
    stop_kills_sessions("-INT");
}

/// AC27: without the log of removals the events answer 503. An answer without `removed` would
/// show removed intents as if they were back.
#[test]
fn events_answer_503_without_the_removal_log() {
    let t = tmp();
    let home = hubs(&t, &["pay"]);
    let p = free_port();
    let mut c = app(&home, &["--port", &p.to_string(), "--no-run"]);
    c.current_dir(&t);
    let (_g, rx) = spawn_lines(c);
    let first = next_line(&rx);
    let token = first.split("#token=").nth(1).unwrap();
    let token = token.split(' ').next().unwrap();
    let events = || {
        let mut s = TcpStream::connect(("127.0.0.1", p)).unwrap();
        s.set_read_timeout(Some(TIMEOUT)).unwrap();
        write!(
            s,
            "GET /api/events HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    };
    let good = events();
    assert!(
        good.starts_with("HTTP/1.1 200") && good.contains(r#""removed":[]"#),
        "{good}"
    );
    dtech_aidlc_core::db::open(&home)
        .unwrap()
        .execute_batch("DROP TABLE audit")
        .unwrap();
    let bad = events();
    assert!(
        bad.starts_with("HTTP/1.1 503") && bad.contains("store_unavailable"),
        "{bad}"
    );
}

/// AC13: the hidden tool server lists its nine tools and answers a call over stdio.
#[cfg(unix)]
#[test]
fn assistant_tools_round_trip_over_stdio() {
    let t = tmp();
    let (home, hub) = (t.join("home"), t.join("hub"));
    dtech_aidlc_core::hub::init(&home, &hub, Some("Hub")).unwrap();
    dtech_aidlc_core::home::token_or_create(&home).unwrap();
    let hub = hub.display().to_string();
    let mut child = app(&home, &["assistant-tools", "--hub", &hub, "--run", "1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"hub_overview","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"Bash","arguments":{}}}"#,
    ];
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{}", requests.join("\n")).unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let replies: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies.len(), 4, "{text}");
    assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), 9);
    let overview = &replies[2]["result"]["structuredContent"];
    assert_eq!(overview["tasks"], serde_json::json!([]), "{text}");
    assert!(replies[3]["error"].is_object(), "{text}");

    let not_a_hub = app(&home, &["assistant-tools", "--hub", "/", "--run", "1"]);
    assert_eq!(run_bounded(not_a_hub).status.code(), Some(1));
}

#[test]
fn version_flag_prints_the_cargo_version() {
    let home = tmp();
    let out = run_bounded(app(&home, &["--version"]));
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("dtech-aidlc-web {}\n", env!("CARGO_PKG_VERSION"))
    );
    assert!(std::fs::read_dir(&home).unwrap().next().is_none());
}
