#![cfg(unix)]
//! The app runner against a fake `claude` (tests/fixtures/fake-claude.sh): scheduling, timeout
//! kill, one spawn per run, restart, and what a session gets (argv, cwd, env).
mod common;

use common::tmp;
use dtech_aidlc_app::runner::Runner;
use dtech_aidlc_app::spawn::{Tools, ALLOW_ENV};
use dtech_aidlc_core::runner::{self, Run};
use dtech_aidlc_core::{config, home, hub, intent, task, util};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// A temp hub with its own test home, a token, one repo and one task. Dropping it stops every
/// session the test left running.
struct Fx {
    dir: PathBuf,
    hub: PathBuf,
    home: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::write(self.dir.join("stop"), "");
        for (_, r) in runner::all(&self.hub) {
            if let (true, Some(pid)) = (r.state == "running", r.pid) {
                let _ = Command::new("kill").args(["-KILL", "--", &format!("-{pid}")]).status();
            }
        }
    }
}

fn hub_fixture(cfg: &[(&str, Value)]) -> Fx {
    let dir = tmp();
    let (hub, home) = (dir.join("hub"), dir.join("home"));
    hub::init(&home, &hub, Some("Hub")).unwrap();
    let hub = hub.canonicalize().unwrap();
    home::token_or_create(&home).unwrap();
    std::fs::write(
        dtech_aidlc_core::repos::path(&hub),
        r#"{"repos":[{"name":"a","github":"acme/a","description":"Repo A"}]}"#,
    )
    .unwrap();
    let mut c = config::load(&hub).unwrap();
    for (k, v) in cfg {
        c.insert((*k).into(), v.clone());
    }
    config::write(&hub, &c).unwrap();
    task::new(&hub, "T", "", vec![]).unwrap();
    Fx { dir, hub, home }
}

/// A task intent (queued by `add_intent`) with the given `queued_at`.
fn add(fx: &Fx, title: &str, queued_at: i64) -> String {
    let id = task::add_intent(&fx.hub, "cli", "t-0001", title, None).unwrap()["id"].as_str().unwrap().to_owned();
    set(fx, &id, |r| r.queued_at = queued_at);
    id
}

fn set(fx: &Fx, id: &str, f: impl FnOnce(&mut Run)) {
    runner::update(&fx.hub, id, |cur| -> Result<Run, ()> {
        let mut r = cur.unwrap();
        f(&mut r);
        Ok(r)
    })
    .unwrap()
    .unwrap();
}

fn run(fx: &Fx, id: &str) -> Run {
    runner::load(&fx.hub, id).unwrap().unwrap()
}

/// The fake as `<dir>/fakebin/fake-claude` in `mode`. Note 2: every tool path is absolute and
/// inside the test temp dir; `gh` does not exist in step 11.
fn fake(fx: &Fx, mode: &str) -> Tools {
    let bin = fx.dir.join("fakebin");
    std::fs::create_dir_all(&bin).unwrap();
    let claude = bin.join("fake-claude");
    let text = include_str!("fixtures/fake-claude.sh").replace("__DIR__", &fx.dir.display().to_string());
    std::fs::write(&claude, text).unwrap();
    Command::new("chmod").arg("755").arg(&claude).status().unwrap();
    std::fs::write(fx.dir.join("fake.mode"), mode).unwrap();
    let t = Tools { claude, gh: fx.dir.join("missing-gh"), github_url: format!("file://{}/remotes/", fx.dir.display()) };
    checked(fx, t)
}

fn checked(fx: &Fx, t: Tools) -> Tools {
    for p in [&t.claude, &t.gh] {
        assert!(p.is_absolute() && p.starts_with(&fx.dir), "{} is not a test tool", p.display());
    }
    t
}

fn base_env(fx: &Fx) -> Vec<(String, String)> {
    let cli = PathBuf::from(env!("CARGO_BIN_EXE_dtech-aidlc"));
    let path = format!("{}:{}:/usr/bin:/bin", fx.dir.join("fakebin").display(), cli.parent().unwrap().display());
    vec![
        ("PATH".into(), path),
        ("HOME".into(), fx.dir.join("userhome").display().to_string()),
        ("DTECH_AIDLC_HOME".into(), fx.home.display().to_string()),
    ]
}

fn runner_for(fx: &Fx, tools: Tools, env: Vec<(String, String)>) -> Runner {
    Runner::new(fx.hub.clone(), fx.home.clone(), tools, env)
}

fn calls(fx: &Fx) -> usize {
    std::fs::read_dir(fx.dir.join("calls")).map(|d| d.count()).unwrap_or(0)
}

/// Ticks (with the real clock) until `id` is no longer `running`, for at most 10 s.
fn tick_until_exit(r: &mut Runner, fx: &Fx, id: &str) {
    let t = Instant::now();
    while run(fx, id).state == "running" {
        assert!(t.elapsed() < Duration::from_secs(10), "{id} still running");
        std::thread::sleep(Duration::from_millis(50));
        r.tick(util::now_ms());
    }
}

/// Whether any non-zombie process is in group `pgid` (an unreaped zombie leader does not count;
/// Linux `kill -0` would still see it).
fn group_alive(pgid: u32) -> bool {
    let out = Command::new("ps").args(["-A", "-o", "pgid=,stat="]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().any(|l| {
        let mut f = l.split_whitespace();
        f.next() == Some(&pgid.to_string()) && !f.next().unwrap_or("Z").starts_with('Z')
    })
}

/// AC4: first come first served, at most `max_parallel` running.
#[test]
fn fcfs_and_max_parallel() {
    let fx = hub_fixture(&[]);
    let (a, b, c) = (add(&fx, "A", 1), add(&fx, "B", 2), add(&fx, "C", 3));
    let mut r = runner_for(&fx, fake(&fx, "sleep"), base_env(&fx));
    r.tick(util::now_ms());
    let states = |fx: &Fx| [&a, &b, &c].map(|id| run(fx, id).state);
    assert_eq!(states(&fx), ["running", "queued", "queued"]);
    std::fs::write(fx.dir.join("stop"), "").unwrap();
    tick_until_exit(&mut r, &fx, &a);
    std::fs::remove_file(fx.dir.join("stop")).unwrap();
    assert_eq!(states(&fx), ["blocked", "running", "queued"]);

    let fx2 = hub_fixture(&[("max_parallel", json!(2))]);
    let ids = [add(&fx2, "A", 1), add(&fx2, "B", 2), add(&fx2, "C", 3)];
    let mut r2 = runner_for(&fx2, fake(&fx2, "sleep"), base_env(&fx2));
    r2.tick(util::now_ms());
    assert_eq!(ids.clone().map(|id| run(&fx2, &id).state), ["running", "running", "queued"]);
}

/// AC5: a session past `stage_timeout` loses its whole process group and is blocked.
#[test]
fn timeout_kills_group() {
    let fx = hub_fixture(&[("stage_timeout", json!("1m"))]);
    let id = add(&fx, "A", 1);
    let mut r = runner_for(&fx, fake(&fx, "hang"), base_env(&fx));
    let t0 = util::now_ms();
    r.tick(t0);
    let started = run(&fx, &id);
    assert_eq!((started.state.as_str(), started.timeout_ms), ("running", Some(60_000)));
    let pid = started.pid.unwrap();
    let log = intent::intent_dir(&fx.hub, &id).join("runs/plan-1.log");
    let t = Instant::now();
    while !std::fs::read_to_string(&log).unwrap_or_default().contains("fake: last line") {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    r.tick(t0 + 30_000);
    assert_eq!(run(&fx, &id).state, "running");
    r.tick(started.started_at.unwrap() + 61_000);
    let after = run(&fx, &id);
    assert_eq!((after.state.as_str(), after.reason.as_deref()), ("blocked", Some("stage_timeout 1m exceeded")));
    assert!(!group_alive(pid), "process group {pid} survived");
    let tail = runner::log_tail(&intent::intent_dir(&fx.hub, &id), &after).unwrap();
    assert!(tail.ends_with("fake: last line"), "{tail}");
}

/// AC6: one session per run; only Retry spawns again.
#[test]
fn one_spawn_per_run() {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let mut r = runner_for(&fx, fake(&fx, "exit1"), base_env(&fx));
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &id);
    let b = run(&fx, &id);
    assert_eq!((calls(&fx), b.state.as_str(), b.reason.as_deref()), (1, "blocked", Some("session exited 1 without reporting")));
    assert_eq!(b.exit, Some(1));
    for _ in 0..3 {
        r.tick(util::now_ms());
    }
    assert_eq!(calls(&fx), 1);
    runner::retry(&fx.hub, &id, util::now_ms()).unwrap();
    r.tick(util::now_ms());
    let again = run(&fx, &id);
    assert_eq!((again.state.as_str(), again.retries, again.spawns), ("running", 1, 2));
    tick_until_exit(&mut r, &fx, &id);
    assert_eq!(calls(&fx), 2);
}

/// AC3: a restart keeps queued, awaiting and blocked entries; a running one is blocked.
#[test]
fn restart_keeps_states() {
    let fx = hub_fixture(&[]);
    let d = add(&fx, "D", 0);
    let mut r1 = runner_for(&fx, fake(&fx, "sleep"), base_env(&fx));
    r1.tick(util::now_ms());
    assert_eq!(run(&fx, &d).state, "running");
    let d_pid = run(&fx, &d).pid.unwrap();
    let (a, b, c, e) = (add(&fx, "A", 1), add(&fx, "B", 2), add(&fx, "C", 3), add(&fx, "E", 4));
    common::write_artifact(&fx.hub, &b, "plan");
    intent::report(&fx.hub, "cli", Some(&b), "plan").unwrap();
    set(&fx, &b, |r| r.state = "awaiting_approval".into());
    set(&fx, &c, |r| {
        r.state = "blocked".into();
        r.reason = Some("x".into());
    });
    r1.tick(util::now_ms());
    assert_eq!(run(&fx, &a).state, "queued", "the slot is taken");
    drop(r1);
    // E was running under the old serve, and its session is gone.
    let mut dead = Command::new("true").spawn().unwrap();
    let dead_pid = dead.id();
    dead.wait().unwrap();
    set(&fx, &e, |r| {
        r.state = "running".into();
        r.pid = Some(dead_pid);
        r.started_at = Some(util::now_ms());
    });

    let mut r2 = runner_for(&fx, fake(&fx, "sleep"), base_env(&fx));
    r2.recover();
    let restart = "app serve restarted while plan was running; the session was stopped. Retry to run it again.";
    for id in [&d, &e] {
        let x = run(&fx, id);
        assert_eq!((x.state.as_str(), x.reason.as_deref()), ("blocked", Some(restart)), "{id}");
    }
    assert!(!group_alive(d_pid), "recover left the session running");
    let keep = |fx: &Fx| [run(fx, &b).state, run(fx, &c).state];
    assert_eq!(run(&fx, &a).state, "queued");
    assert_eq!(keep(&fx), ["awaiting_approval", "blocked"]);
    r2.tick(util::now_ms());
    // The slot D held is free now, so A may start; B and C keep their states.
    let ra = run(&fx, &a);
    assert!(ra.state == "queued" || (ra.state == "running" && ra.spawns == 1), "{ra:?}");
    assert_eq!(keep(&fx), ["awaiting_approval", "blocked"]);
}

/// AC5b: a pid that is not the configured claude is never signalled.
#[test]
fn recover_spares_foreign_pid() {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let mut sleep = Command::new("sleep").arg("30").spawn().unwrap();
    set(&fx, &id, |r| {
        r.state = "running".into();
        r.pid = Some(sleep.id());
        r.started_at = Some(util::now_ms());
    });
    let mut r = runner_for(&fx, fake(&fx, "sleep"), base_env(&fx));
    r.recover();
    assert_eq!(run(&fx, &id).state, "blocked");
    assert!(sleep.try_wait().unwrap().is_none(), "recover signalled a foreign pid");
    sleep.kill().unwrap();
    sleep.wait().unwrap();
}

/// The recorded call `n`: argv (NUL-separated), cwd, env lines.
fn call(fx: &Fx, n: usize) -> (Vec<String>, String, Vec<(String, String)>) {
    let d = fx.dir.join(format!("calls/{n}"));
    let argv = std::fs::read_to_string(d.join("argv")).unwrap();
    let argv = argv.trim_end_matches('\0').split('\0').map(str::to_owned).collect();
    let cwd = std::fs::read_to_string(d.join("cwd")).unwrap().trim_end().to_owned();
    let env = std::fs::read_to_string(d.join("env")).unwrap();
    let env = env.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
    (argv, cwd, env)
}

/// AC9, AC10: the fake gets the session argv, the intent folder as cwd, and only allowlisted env.
#[test]
fn spawn_records_argv_cwd_env() {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let tools = fake(&fx, "");
    let token = home::token(&fx.home).unwrap();
    let mut env = base_env(&fx);
    for (k, v) in [
        ("ANTHROPIC_API_KEY", "sk-x".to_owned()),
        ("CLAUDE_CODE_ENTRYPOINT", "cli".into()),
        ("GH_TOKEN", "ghp_x".into()),
        ("FOO", "bar".into()),
        ("LEAK", token.clone()),
    ] {
        env.push((k.into(), v));
    }
    let mut r = runner_for(&fx, tools.clone(), env);
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &id);
    let (argv, cwd, env) = call(&fx, 1);
    assert_eq!(argv[0], tools.claude.display().to_string());
    assert_eq!(argv[1], "-p");
    assert!(argv.iter().any(|a| a == "--strict-mcp-config"));
    assert_eq!(cwd, intent::intent_dir(&fx.hub, &id).display().to_string());
    // `sh` itself adds PWD, SHLVL, OLDPWD and `_`.
    for (k, v) in &env {
        let ok = ALLOW_ENV.contains(&k.as_str()) || matches!(k.as_str(), "DTECH_AIDLC_ROOT" | "PWD" | "SHLVL" | "OLDPWD" | "_");
        assert!(ok, "{k} leaked into the session env");
        assert!(!v.contains(&token), "{k} holds the token");
    }
    assert!(env.contains(&("DTECH_AIDLC_ROOT".into(), fx.hub.display().to_string())));
    let settings = intent::intent_dir(&fx.hub, &id).join("runs/settings.json");
    assert!(argv.windows(2).any(|w| w[0] == "--settings" && Path::new(&w[1]) == settings));
    assert!(settings.is_file());

    // `claude_bin` from config.json when the env names no claude.
    let fx2 = hub_fixture(&[("claude_bin", json!(tools.claude.display().to_string()))]);
    let id2 = add(&fx2, "A", 1);
    let env2: Vec<(String, String)> = vec![
        ("DTECH_AIDLC_GH".into(), fx2.dir.join("missing-gh").display().to_string()),
        ("DTECH_AIDLC_GITHUB_URL".into(), format!("file://{}/remotes/", fx2.dir.display())),
    ];
    let t2 = Tools::from_env(&fx2.hub, &env2);
    assert_eq!(t2.claude, tools.claude);
    assert!(t2.gh.starts_with(&fx2.dir));
    let before = calls(&fx);
    let mut r2 = runner_for(&fx2, t2, base_env(&fx2));
    r2.tick(util::now_ms());
    tick_until_exit(&mut r2, &fx2, &id2);
    assert_eq!(calls(&fx), before + 1, "the configured claude_bin was not spawned");
}
