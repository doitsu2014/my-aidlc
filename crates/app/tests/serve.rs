//! Spawn tests for `dtech-aidlc-app`. Every spawn sets `DTECH_AIDLC_HOME` to its own temp dir.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_dtech-aidlc-app");
const TIMEOUT: Duration = Duration::from_secs(10);

fn tmp() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let p = std::env::temp_dir().join(format!(
        "dtech-aidlc-serve-{}-{}-{nanos}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&p).unwrap();
    p.canonicalize().unwrap()
}

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port()
}

fn app(home: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(BIN);
    c.args(args).env("DTECH_AIDLC_HOME", home);
    // A serve started by a test can never reach a real `claude` or `gh`.
    c.env("DTECH_AIDLC_CLAUDE", home.join("missing-claude")).env("DTECH_AIDLC_GH", home.join("missing-gh"));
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
    let child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut g = Guard(child);
    let start = Instant::now();
    while g.0.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < TIMEOUT, "process did not exit in time");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut out = Output { status: g.0.wait().unwrap(), stdout: vec![], stderr: vec![] };
    g.0.stdout.take().unwrap().read_to_end(&mut out.stdout).unwrap();
    g.0.stderr.take().unwrap().read_to_end(&mut out.stderr).unwrap();
    out
}

/// Spawns a long-running child; its stderr lines arrive on the channel.
fn spawn_lines(mut c: Command) -> (Guard, Receiver<String>) {
    let mut child = c.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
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
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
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
fn token_show_and_rotate() {
    let home = tmp().join("home");
    let show = || {
        let o = app(&home, &["token", "show"]).output().unwrap();
        assert!(o.status.success());
        String::from_utf8(o.stdout).unwrap().trim().to_owned()
    };
    let t1 = show();
    assert!(is_hex32(&t1), "{t1}");
    assert_eq!(show(), t1);
    let o = app(&home, &["token", "rotate"]).output().unwrap();
    assert!(o.status.success());
    let t2 = String::from_utf8(o.stdout).unwrap().trim().to_owned();
    assert!(is_hex32(&t2) && t2 != t1);
    assert_eq!(show(), t2);
}

#[test]
fn busy_port_is_an_error() {
    let held = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let p = held.local_addr().unwrap().port();
    let out = run_bounded(app(&tmp().join("home"), &["serve", "--port", &p.to_string()]));
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(&format!("127.0.0.1:{p}")) && err.contains("--port"), "{err}");
}

#[test]
fn startup_prints_token_once_and_hint() {
    let t = tmp();
    let (home, cwd) = (t.join("home"), t.join("work"));
    std::fs::create_dir_all(cwd.join(".dtech-aidlc")).unwrap();
    let p = free_port();
    let mut c = app(&home, &["serve", "--port", &p.to_string()]);
    c.current_dir(&cwd);
    let (mut g, rx) = spawn_lines(c);
    let mut lines = vec![next_line(&rx), next_line(&rx)];
    let prefix = format!("monitor: http://127.0.0.1:{p}/monitor#token=");
    let starts: Vec<&String> = lines.iter().filter(|l| l.starts_with(&prefix)).collect();
    assert_eq!(starts.len(), 1, "{lines:?}");
    let token = starts[0][prefix.len()..].split(' ').next().unwrap().to_owned();
    assert!(is_hex32(&token), "{token}");
    assert_eq!(starts[0].as_str(), format!("{prefix}{token}  (Ctrl+C to stop)"));
    let hints: Vec<&String> = lines.iter().filter(|l| l.contains("dtech-aidlc install")).collect();
    assert_eq!(hints.len(), 1, "{lines:?}");
    assert!(!hints[0].contains(&token));
    for path in ["/monitor", "/settings", "/"] {
        let r = http_get(p, path);
        assert!(r.starts_with("HTTP/1.1 200 "), "{path}: {}", r.lines().next().unwrap_or(""));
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
        let out = run_bounded(app(&home, &["serve"]));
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
        std::fs::write(d.join(".dtech-aidlc/config.json"), format!("{{\"name\": \"Hub {n}\", \"description\": \"\"}}")).unwrap();
        rows.push(format!("{{\"path\": {:?}, \"name\": \"{n}\", \"kind\": \"hub\"}}", d.to_string_lossy()));
    }
    std::fs::write(home.join("registry.json"), format!("{{\"roots\": [{}]}}", rows.join(","))).unwrap();
    home
}

#[test]
fn hub_startup_line() {
    let t = tmp();
    let home = hubs(&t, &["pay"]);
    let p = free_port();
    let mut c = app(&home, &["serve", "--port", &p.to_string()]);
    c.current_dir(&t);
    let (mut g, rx) = spawn_lines(c);
    let first = next_line(&rx);
    let prefix = format!("monitor: hub \"Hub pay\" → http://127.0.0.1:{p}/board#token=");
    assert!(first.starts_with("monitor: ") && first.contains("http://127.0.0.1:") && first.starts_with(&prefix), "{first}");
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

/// The runner thread starts with serve: its line comes second, and a missing claude fails closed.
#[test]
fn hub_startup_runner_line() {
    use dtech_aidlc_core::{intent, runner, util};
    let t = tmp();
    let home = hubs(&t, &["pay"]);
    let hub = t.join("pay");
    let id = intent::start(&hub, "cli", "Queued", None).unwrap()["id"].as_str().unwrap().to_owned();
    runner::run(&hub, &id, util::now_ms()).unwrap();
    let p = free_port();
    let mut c = app(&home, &["serve", "--port", &p.to_string()]);
    c.current_dir(&t);
    let (_g, rx) = spawn_lines(c);
    assert!(next_line(&rx).starts_with("monitor: hub \"Hub pay\""));
    assert_eq!(next_line(&rx), "runner: 1 queued, max_parallel 1");
    let start = Instant::now();
    loop {
        let r = runner::load(&hub, &id).unwrap().unwrap();
        if r.state == "blocked" {
            assert!(r.reason.as_deref().unwrap().starts_with("cannot start"), "{r:?}");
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
    let mut c = app(&home, &["serve", "--port", &p.to_string()]);
    c.current_dir(&t);
    let (mut g, rx) = spawn_lines(c);
    let lines = [next_line(&rx), next_line(&rx)];
    let _ = g.0.kill();
    let _ = g.0.wait();
    assert!(lines[0].starts_with(&format!("monitor: http://127.0.0.1:{p}/monitor#token=")), "{lines:?}");
    assert!(lines[1].contains("several hubs registered (a, b)"), "{lines:?}");
    let out = run_bounded(app(&home, &["serve", "--port", &p.to_string(), "--hub", "nope"]));
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no registered hub named nope"));
    // `--hub` picks one of the two; flags in either order.
    let (mut g, rx) = spawn_lines(app(&home, &["serve", "--hub", "b", "--port", &p.to_string()]));
    let first = next_line(&rx);
    let _ = g.0.kill();
    let _ = g.0.wait();
    assert!(first.starts_with(&format!("monitor: hub \"Hub b\" → http://127.0.0.1:{p}/board#token=")), "{first}");
}

/// `github status|logout` go through the seam to `DTECH_AIDLC_GH`, and a logout is audited once.
#[cfg(unix)]
#[test]
fn github_cli_against_fake() {
    use std::os::unix::fs::PermissionsExt;
    let t = tmp();
    let home = hubs(&t, &["pay"]);
    let gh = t.join("gh");
    std::fs::write(&gh, include_str!("../../../tests/fixtures/fake-gh.sh").replace("__DIR__", &t.display().to_string())).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut c = app(&home, &["github", "status", "--json"]);
    c.env("DTECH_AIDLC_GH", &gh);
    let out = run_bounded(c);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["accounts"], serde_json::json!([{"login": "alice", "active": true}, {"login": "bob", "active": false}]));
    let mut c = app(&home, &["github", "status"]);
    c.env("DTECH_AIDLC_GH", &gh);
    assert_eq!(String::from_utf8(run_bounded(c).stdout).unwrap(), "alice (active)\nbob\n");
    let mut c = app(&home, &["github", "logout", "--user", "bob"]);
    c.env("DTECH_AIDLC_GH", &gh);
    let out = run_bounded(c);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let log = std::fs::read_to_string(t.join("gh.log")).unwrap();
    assert!(log.lines().any(|l| l == "auth logout --hostname github.com --user bob"), "{log}");
    let audit = std::fs::read_to_string(t.join("pay/.dtech-aidlc/settings-audit.jsonl")).unwrap();
    let lines: Vec<&str> = audit.lines().collect();
    assert_eq!(lines.len(), 1, "{audit}");
    let a: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!((a["group"].as_str(), a["key"].as_str(), &a["old"], &a["new"]), (Some("github"), Some("account.logout"), &serde_json::json!("bob"), &serde_json::Value::Null));
    assert!(!audit.contains("gho_") && !audit.contains("token"), "{audit}");
}

/// Runs `c` with `input` on stdin, bounded like `run_bounded`.
fn run_stdin(mut c: Command, input: &str) -> Output {
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let mut g = Guard(child);
    let start = Instant::now();
    while g.0.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < TIMEOUT, "process did not exit in time");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut out = Output { status: g.0.wait().unwrap(), stdout: vec![], stderr: vec![] };
    g.0.stdout.take().unwrap().read_to_end(&mut out.stdout).unwrap();
    g.0.stderr.take().unwrap().read_to_end(&mut out.stderr).unwrap();
    out
}

/// The fake keychain file of `service`/`account` under `home/keychain`.
fn fake_item(home: &Path, service: &str, account: &str) -> PathBuf {
    let hex: String = format!("{service}\n{account}").bytes().map(|b| format!("{b:02x}")).collect();
    home.join("keychain").join(hex)
}

/// P2c AC17, AC10, AC18: `ai status|set-key|use|test|remove-key` against the fakes.
#[cfg(unix)]
#[test]
fn ai_cli_against_fakes() {
    use std::os::unix::fs::PermissionsExt;
    let t = tmp();
    let home = hubs(&t, &["pay"]);
    let claude = t.join("fake-claude");
    std::fs::write(&claude, include_str!("../../../tests/fixtures/fake-claude.sh").replace("__DIR__", &t.display().to_string())).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(t.join("fake.mode"), "probe").unwrap();
    let ai = |args: &[&str]| {
        let mut c = app(&home, &[&["ai"], args].concat());
        c.env("DTECH_AIDLC_CLAUDE", &claude);
        c
    };
    let mut all_out = String::new();
    let mut check = |o: &Output| {
        all_out += &String::from_utf8_lossy(&o.stdout);
        all_out += &String::from_utf8_lossy(&o.stderr);
    };
    let out = run_bounded(ai(&["status", "--json"]));
    check(&out);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((&v["active"], &v["keychain"]), (&serde_json::json!("machine"), &serde_json::json!("fake (test)")));
    let cfg = t.join("pay/.dtech-aidlc/config.json");
    let corp = serde_json::json!({"name": "Hub pay", "description": "", "ai": {"active": "machine", "profiles": {
        "machine": {"kind": "machine"},
        "corp": {"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"opus": "gw-opus", "sonnet": "gw-sonnet"}}}}});
    std::fs::write(&cfg, corp.to_string()).unwrap();
    let out = run_stdin(ai(&["set-key", "corp"]), "sk-test-SECRET-1234\n");
    check(&out);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let c: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    let hub_id = c["hub_id"].as_str().unwrap().to_owned();
    let item = fake_item(&home, &format!("dtech-aidlc-hub/{hub_id}/ai/corp"), "dtech-aidlc");
    assert_eq!(std::fs::read_to_string(&item).unwrap(), "sk-test-SECRET-1234");
    let out = run_bounded(ai(&["status", "--json"]));
    check(&out);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let row = v["profiles"].as_array().unwrap().iter().find(|r| r["name"] == "corp").unwrap().clone();
    assert_eq!(row["key"], "****1234");
    let audit_file = t.join("pay/.dtech-aidlc/settings-audit.jsonl");
    let n = std::fs::read_to_string(&audit_file).unwrap().lines().count();
    let out = run_bounded(ai(&["use", "corp"]));
    check(&out);
    assert!(out.status.success());
    let audit = std::fs::read_to_string(&audit_file).unwrap();
    let new: Vec<serde_json::Value> = audit.lines().skip(n).map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(new.len(), 1, "{audit}");
    assert_eq!((&new[0]["group"], &new[0]["key"], &new[0]["old"], &new[0]["new"]), (&serde_json::json!("ai"), &serde_json::json!("active"), &serde_json::json!("machine"), &serde_json::json!("corp")));
    for m in ["gw-opus", "gw-sonnet"] {
        std::fs::write(t.join(format!("probe.{m}")), "ok").unwrap();
    }
    let out = run_bounded(ai(&["test", "corp", "--json"]));
    check(&out);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["results"].as_array().unwrap().iter().all(|r| r["status"] == "ok"), "{v}");
    std::fs::write(t.join("probe.gw-sonnet"), "401").unwrap();
    let out = run_bounded(ai(&["test", "corp", "--json"]));
    check(&out);
    assert_eq!(out.status.code(), Some(1));
    let out = run_bounded(ai(&["remove-key", "corp"]));
    check(&out);
    assert!(out.status.success());
    assert!(!item.exists());
    let audit = std::fs::read_to_string(&audit_file).unwrap();
    assert!(!audit.contains("SECRET") && !all_out.contains("SECRET"), "{audit}\n{all_out}");
    assert!(audit.lines().any(|l| l.contains("\"corp.key\"") && l.contains("\"removed\"")), "{audit}");
}

/// P2c AC19: `github method B`, `set-token` (stdin) and `remove-token` against the fake keychain.
#[test]
fn github_b_cli() {
    let t = tmp();
    let home = hubs(&t, &["pay"]);
    let gh = |args: &[&str]| app(&home, &[&["github"], args].concat());
    let mut all_out = String::new();
    let out = run_bounded(gh(&["method", "B"]));
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = run_stdin(gh(&["set-token"]), "github_pat_TEST_SECRET_9876\n");
    all_out += &String::from_utf8_lossy(&out.stdout);
    all_out += &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(t.join("pay/.dtech-aidlc/config.json")).unwrap()).unwrap();
    assert_eq!(cfg["github"]["method"], "B");
    let item = fake_item(&home, &format!("dtech-aidlc-hub/{}", cfg["hub_id"].as_str().unwrap()), "github-pat");
    assert_eq!(std::fs::read_to_string(&item).unwrap(), "github_pat_TEST_SECRET_9876");
    let out = run_bounded(gh(&["remove-token"]));
    all_out += &String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert!(!item.exists());
    assert_eq!(run_bounded(gh(&["method", "C"])).status.code(), Some(2));
    let audit = std::fs::read_to_string(t.join("pay/.dtech-aidlc/settings-audit.jsonl")).unwrap();
    let keys: Vec<String> = audit.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["key"].as_str().unwrap().to_owned()).collect();
    assert_eq!(keys, ["method", "token", "token"]);
    assert!(!audit.contains("TEST_SECRET") && !all_out.contains("TEST_SECRET"), "{audit}");
}

/// P2d AC1: `ai test <p> --json` under method B with a PAT, an apikey key and a bearer key, and
/// a fake claude that prints its env: no raw secret in stdout or stderr of either run.
#[cfg(unix)]
#[test]
fn ai_test_cli_masks() {
    use dtech_aidlc_core::{ai, github, keychain::Keychain};
    use std::os::unix::fs::PermissionsExt;
    let t = tmp();
    let home = hubs(&t, &["pay"]);
    let hub = t.join("pay");
    let kc = Keychain::Fake(home.join("keychain"));
    let secrets = ["ghp_TESTSECRET0000000000001", "sk-TESTSECRET000000000002", "bt-TESTSECRET0000000003"];
    github::set_method(&hub, "B").unwrap();
    github::set_token(&hub, &kc, secrets[0]).unwrap();
    ai::upsert_profile(&hub, "apikey", &serde_json::json!({"kind": "apikey"})).unwrap();
    let ep = serde_json::json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"sonnet": "gw-sonnet"}});
    ai::upsert_profile(&hub, "corpb", &ep).unwrap();
    ai::set_key(&hub, &kc, "apikey", secrets[1]).unwrap();
    ai::set_key(&hub, &kc, "corpb", secrets[2]).unwrap();
    let claude = t.join("fake-claude");
    std::fs::write(&claude, include_str!("../../../tests/fixtures/fake-claude.sh").replace("__DIR__", &t.display().to_string())).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(t.join("fake.mode"), "probe-env").unwrap();
    let mut all_out = String::new();
    for p in ["apikey", "corpb"] {
        let mut c = app(&home, &["ai", "test", p, "--json"]);
        c.env("DTECH_AIDLC_CLAUDE", &claude);
        let out = run_bounded(c);
        let (so, se) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(so.contains("GH_TOKEN=…0001"), "{p}: the probe printed nothing: {so}{se}");
        all_out += &so;
        all_out += &se;
    }
    for s in secrets {
        assert!(!all_out.contains(s), "{s} in: {all_out}");
    }
    std::fs::remove_dir_all(t).unwrap();
}
