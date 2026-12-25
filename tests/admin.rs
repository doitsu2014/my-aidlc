//! Spawn tests for `dtech-aidlc token|github|ai`. Every spawn sets `DTECH_AIDLC_HOME` to its own temp dir.

mod common;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_dtech-aidlc");
const TIMEOUT: Duration = Duration::from_secs(10);

fn tmp() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let p = std::env::temp_dir().join(format!(
        "dtech-aidlc-admin-{}-{}-{nanos}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&p).unwrap();
    p.canonicalize().unwrap()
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

fn is_hex32(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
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

/// The settings audit of `hub` in `home`'s database, oldest first.
fn hub_audit(home: &Path, hub: &Path) -> Vec<serde_json::Value> {
    let key = dtech_aidlc_core::db::key(hub);
    common::audit_lines(home, &key, "settings")
}

/// The same lines as text, one per line, as the old file held them.
fn hub_audit_text(home: &Path, hub: &Path) -> String {
    hub_audit(home, hub)
        .iter()
        .map(|l| format!("{l}\n"))
        .collect()
}

/// `github status|logout` go through the seam to `DTECH_AIDLC_GH`, and a logout is audited once.
#[cfg(unix)]
#[test]
fn github_cli_against_fake() {
    use std::os::unix::fs::PermissionsExt;
    let t = tmp();
    let home = hubs(&t, &["pay"]);
    let gh = t.join("gh");
    std::fs::write(
        &gh,
        include_str!("fixtures/fake-gh.sh").replace("__DIR__", &t.display().to_string()),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut c = app(&home, &["github", "status", "--json"]);
    c.env("DTECH_AIDLC_GH", &gh);
    let out = run_bounded(c);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    // P3b R9: `--json` is the raw `github::view`; the machine status is its `a`.
    assert_eq!(
        v["a"]["accounts"],
        serde_json::json!([{"login": "alice", "active": true}, {"login": "bob", "active": false}])
    );
    assert_eq!(
        (&v["method"], &v["b"]["set"]),
        (&serde_json::json!("A"), &serde_json::json!(false))
    );
    let mut c = app(&home, &["github", "status"]);
    c.env("DTECH_AIDLC_GH", &gh);
    assert_eq!(
        String::from_utf8(run_bounded(c).stdout).unwrap(),
        "alice (active)\nbob\n"
    );
    let mut c = app(&home, &["github", "logout", "--user", "bob"]);
    c.env("DTECH_AIDLC_GH", &gh);
    let out = run_bounded(c);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let log = std::fs::read_to_string(t.join("gh.log")).unwrap();
    assert!(
        log.lines()
            .any(|l| l == "auth logout --hostname github.com --user bob"),
        "{log}"
    );
    let lines = hub_audit(&home, &t.join("pay"));
    assert_eq!(lines.len(), 1, "{lines:?}");
    let a = &lines[0];
    let audit = hub_audit_text(&home, &t.join("pay"));
    assert_eq!(
        (a["group"].as_str(), a["key"].as_str(), &a["old"], &a["new"]),
        (
            Some("github"),
            Some("account.logout"),
            &serde_json::json!("bob"),
            &serde_json::Value::Null
        )
    );
    assert!(
        !audit.contains("gho_") && !audit.contains("token"),
        "{audit}"
    );
}

/// Runs `c` with `input` on stdin, bounded like `run_bounded`.
fn run_stdin(mut c: Command, input: &str) -> Output {
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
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

/// The fake keychain file of `service`/`account` under `home/keychain`.
fn fake_item(home: &Path, service: &str, account: &str) -> PathBuf {
    let hex: String = format!("{service}\n{account}")
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect();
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
    std::fs::write(
        &claude,
        include_str!("fixtures/fake-claude.sh").replace("__DIR__", &t.display().to_string()),
    )
    .unwrap();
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
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        (&v["active"], &v["keychain"]),
        (
            &serde_json::json!("machine"),
            &serde_json::json!("fake (test)")
        )
    );
    let cfg = t.join("pay/.dtech-aidlc/config.json");
    let corp = serde_json::json!({"name": "Hub pay", "description": "", "ai": {"active": "machine", "profiles": {
        "machine": {"kind": "machine"},
        "corp": {"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"opus": "gw-opus", "sonnet": "gw-sonnet"}}}}});
    std::fs::write(&cfg, corp.to_string()).unwrap();
    let out = run_stdin(ai(&["set-key", "corp"]), "sk-test-SECRET-1234\n");
    check(&out);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let c: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    let hub_id = c["hub_id"].as_str().unwrap().to_owned();
    let item = fake_item(
        &home,
        &format!("dtech-aidlc-hub/{hub_id}/ai/corp"),
        "dtech-aidlc",
    );
    assert_eq!(
        std::fs::read_to_string(&item).unwrap(),
        "sk-test-SECRET-1234"
    );
    let out = run_bounded(ai(&["status", "--json"]));
    check(&out);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let row = v["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "corp")
        .unwrap()
        .clone();
    assert_eq!(row["key"], "****1234");
    let n = hub_audit(&home, &t.join("pay")).len();
    let out = run_bounded(ai(&["use", "corp"]));
    check(&out);
    assert!(out.status.success());
    let new: Vec<serde_json::Value> = hub_audit(&home, &t.join("pay")).split_off(n);
    assert_eq!(new.len(), 1, "{new:?}");
    assert_eq!(
        (
            &new[0]["group"],
            &new[0]["key"],
            &new[0]["old"],
            &new[0]["new"]
        ),
        (
            &serde_json::json!("ai"),
            &serde_json::json!("active"),
            &serde_json::json!("machine"),
            &serde_json::json!("corp")
        )
    );
    for m in ["gw-opus", "gw-sonnet"] {
        std::fs::write(t.join(format!("probe.{m}")), "ok").unwrap();
    }
    let out = run_bounded(ai(&["test", "corp", "--json"]));
    check(&out);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] == "ok"),
        "{v}"
    );
    std::fs::write(t.join("probe.gw-sonnet"), "401").unwrap();
    let out = run_bounded(ai(&["test", "corp", "--json"]));
    check(&out);
    assert_eq!(out.status.code(), Some(1));
    let out = run_bounded(ai(&["remove-key", "corp"]));
    check(&out);
    assert!(out.status.success());
    assert!(!item.exists());
    let audit = hub_audit_text(&home, &t.join("pay"));
    assert!(
        !audit.contains("SECRET") && !all_out.contains("SECRET"),
        "{audit}\n{all_out}"
    );
    assert!(
        audit
            .lines()
            .any(|l| l.contains("\"corp.key\"") && l.contains("\"removed\"")),
        "{audit}"
    );
}

/// P2c AC19: `github method B`, `set-token` (stdin) and `remove-token` against the fake keychain.
#[test]
fn github_b_cli() {
    let t = tmp();
    let home = hubs(&t, &["pay"]);
    let gh = |args: &[&str]| app(&home, &[&["github"], args].concat());
    let mut all_out = String::new();
    let out = run_bounded(gh(&["method", "B"]));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = run_stdin(gh(&["set-token"]), "github_pat_TEST_SECRET_9876\n");
    all_out += &String::from_utf8_lossy(&out.stdout);
    all_out += &String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let cfg: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(t.join("pay/.dtech-aidlc/config.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(cfg["github"]["method"], "B");
    let item = fake_item(
        &home,
        &format!("dtech-aidlc-hub/{}", cfg["hub_id"].as_str().unwrap()),
        "github-pat",
    );
    assert_eq!(
        std::fs::read_to_string(&item).unwrap(),
        "github_pat_TEST_SECRET_9876"
    );
    let out = run_bounded(gh(&["remove-token"]));
    all_out += &String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert!(!item.exists());
    assert_eq!(run_bounded(gh(&["method", "C"])).status.code(), Some(2));
    let keys: Vec<String> = hub_audit(&home, &t.join("pay"))
        .iter()
        .map(|l| l["key"].as_str().unwrap().to_owned())
        .collect();
    let audit = hub_audit_text(&home, &t.join("pay"));
    assert_eq!(keys, ["method", "token", "token"]);
    assert!(
        !audit.contains("TEST_SECRET") && !all_out.contains("TEST_SECRET"),
        "{audit}"
    );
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
    let secrets = [
        "ghp_TESTSECRET0000000000001",
        "sk-TESTSECRET000000000002",
        "bt-TESTSECRET0000000003",
    ];
    github::set_method(&hub, "B", dtech_aidlc_core::audit::Via::Cli).unwrap();
    github::set_token(&hub, &kc, secrets[0], dtech_aidlc_core::audit::Via::Cli).unwrap();
    ai::upsert_profile(
        &hub,
        "apikey",
        &serde_json::json!({"kind": "apikey"}),
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    let ep = serde_json::json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"sonnet": "gw-sonnet"}});
    ai::upsert_profile(&hub, "corpb", &ep, dtech_aidlc_core::audit::Via::Cli).unwrap();
    ai::set_key(
        &hub,
        &kc,
        "apikey",
        secrets[1],
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    ai::set_key(
        &hub,
        &kc,
        "corpb",
        secrets[2],
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    let claude = t.join("fake-claude");
    std::fs::write(
        &claude,
        include_str!("fixtures/fake-claude.sh").replace("__DIR__", &t.display().to_string()),
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(t.join("fake.mode"), "probe-env").unwrap();
    let mut all_out = String::new();
    for p in ["apikey", "corpb"] {
        let mut c = app(&home, &["ai", "test", p, "--json"]);
        c.env("DTECH_AIDLC_CLAUDE", &claude);
        let out = run_bounded(c);
        let (so, se) = (
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        assert!(
            so.contains("GH_TOKEN=…0001"),
            "{p}: the probe printed nothing: {so}{se}"
        );
        all_out += &so;
        all_out += &se;
    }
    for s in secrets {
        assert!(!all_out.contains(s), "{s} in: {all_out}");
    }
    std::fs::remove_dir_all(t).unwrap();
}

/// AC6: the threshold is saved from the terminal, and a wrong one is refused with the range.
#[test]
fn settings_workflow_auto_compact() {
    let t = tmp();
    let (home, hub) = (t.join("home"), t.join("hub"));
    dtech_aidlc_core::hub::init(&home, &hub, Some("Hub")).unwrap();
    let workflow = |flags: &[&str]| {
        let args = [&["settings", "workflow", "--json"], flags].concat();
        let mut c = app(&home, &args);
        c.current_dir(&hub);
        let o = run_bounded(c);
        let shown: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap_or_default();
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        (o.status.success(), shown["auto_compact"].clone(), err)
    };
    assert_eq!(workflow(&[]).1, "auto");
    assert_eq!(workflow(&["--auto-compact", "150000"]).1, 150_000);
    for wrong in ["99999", "1000001", "1.5", "much"] {
        let (ok, _, err) = workflow(&["--auto-compact", wrong]);
        assert!(!ok && err.contains("100000 to 1000000"), "{wrong}: {err}");
    }
    assert_eq!(workflow(&["--max-parallel", "2"]).1, 150_000);
    assert_eq!(workflow(&["--auto-compact", "auto"]).1, "auto");
}
