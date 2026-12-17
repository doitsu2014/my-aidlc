//! The only door to `gh` (spec D10, D11): an allowlist of subcommands, a clean env and a time
//! limit. The hub never merges, so `pr` is not on the list.

use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// `(subcommand, verb)` pairs `gh` may run.
pub const ALLOWED: [(&str, &str); 6] =
    [("repo", "view"), ("auth", "status"), ("auth", "switch"), ("auth", "logout"), ("auth", "login"), ("api", "user")];

const HOST: [&str; 2] = ["--hostname", "github.com"];

fn allowed(args: &[&str]) -> Result<(), String> {
    match args {
        [a, b, ..] if ALLOWED.contains(&(*a, *b)) => Ok(()),
        _ => Err(format!("gh {} is not allowed", args.iter().take(2).copied().collect::<Vec<_>>().join(" "))),
    }
}

fn command(bin: &Path, env: &[(String, String)], args: &[&str]) -> Command {
    let mut c = Command::new(bin);
    c.args(args).env_clear().envs(env.iter().map(|(k, v)| (k, v)));
    c
}

/// Runs an allowed `gh` command with only `env`, no stdin, output captured, 30 s limit.
pub fn gh(bin: &Path, env: &[(String, String)], args: &[&str]) -> Result<Output, String> {
    run(bin, env, args, Duration::from_secs(30))
}

fn run(bin: &Path, env: &[(String, String)], args: &[&str], limit: Duration) -> Result<Output, String> {
    allowed(args)?;
    let mut child = command(bin, env, args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "gh not found".to_owned(),
            _ => format!("cannot start gh: {e}"),
        })?;
    // Readers on threads so a full pipe never stalls the child.
    let reader = |mut r: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = r.read_to_end(&mut b);
            b
        })
    };
    let out = reader(Box::new(child.stdout.take().expect("piped")));
    let err = reader(Box::new(child.stderr.take().expect("piped")));
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| format!("gh: {e}"))? {
            break s;
        }
        if start.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("gh timed out after {} ms", limit.as_millis()));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Ok(Output { status, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() })
}

fn first_err_line(o: &Output) -> String {
    let s = String::from_utf8_lossy(&o.stderr);
    s.lines().find(|l| !l.trim().is_empty()).unwrap_or("gh failed").trim().to_owned()
}

/// `(access, default_branch)`: `push`, `read-only` or `not-found`. Other failures are `Err`.
pub fn check_access(bin: &Path, env: &[(String, String)], slug: &str) -> Result<(String, Option<String>), String> {
    let o = gh(bin, env, &["repo", "view", slug, "--json", "name,defaultBranchRef,viewerPermission"])?;
    if !o.status.success() {
        if String::from_utf8_lossy(&o.stderr).contains("Could not resolve to a Repository") {
            return Ok(("not-found".into(), None));
        }
        return Err(first_err_line(&o));
    }
    let v: Value = serde_json::from_slice(&o.stdout).map_err(|e| format!("gh repo view: bad JSON: {e}"))?;
    let access = match v["viewerPermission"].as_str() {
        Some("ADMIN" | "MAINTAIN" | "WRITE") => "push",
        _ => "read-only",
    };
    let branch = v["defaultBranchRef"]["name"].as_str().filter(|b| !b.is_empty()).map(str::to_owned);
    Ok((access.into(), branch))
}

fn valid_login(s: &str) -> bool {
    (1..=39).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// `{gh: "ok"|"missing", accounts: [{login, active}], logged_in}`. Only the `account <login>` and
/// `Active account:` lines are read, so token lines never reach the result.
pub fn status(bin: &Path, env: &[(String, String)]) -> Value {
    let o = match gh(bin, env, &["auth", "status", HOST[0], HOST[1]]) {
        Ok(o) => o,
        Err(e) if e == "gh not found" => return json!({"gh": "missing", "accounts": [], "logged_in": false}),
        Err(_) => return json!({"gh": "ok", "accounts": [], "logged_in": false}),
    };
    let text = format!("{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let mut accounts: Vec<(String, bool)> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.split_once(" account ").map(|(_, r)| r) {
            if let Some(login) = rest.split_whitespace().next().filter(|l| valid_login(l)) {
                accounts.push((login.to_owned(), false));
            }
        } else if line.trim_start_matches([' ', '-']).starts_with("Active account: true") {
            if let Some(last) = accounts.last_mut() {
                last.1 = true;
            }
        }
    }
    let list: Vec<Value> = accounts.iter().map(|(l, a)| json!({"login": l, "active": a})).collect();
    json!({"gh": "ok", "logged_in": !list.is_empty(), "accounts": list})
}

/// The active login in a `status` value, or null.
pub fn active(status: &Value) -> Value {
    status["accounts"].as_array().into_iter().flatten().find(|a| a["active"] == true).map_or(Value::Null, |a| a["login"].clone())
}

/// The audit changes of a logout (P2c fix 6): `account.logout` names the logged-out account;
/// `account` is added only when the active login changed.
pub fn logout_changes(before: &Value, after: &Value, login: &str) -> Vec<crate::hub::Change> {
    let mut out = vec![("account.logout".to_owned(), json!(login), Value::Null)];
    let (old, new) = (active(before), active(after));
    if old != new {
        out.push(("account".into(), old, new));
    }
    out
}

fn checked(o: Output) -> Result<(), String> {
    if o.status.success() {
        Ok(())
    } else {
        Err(first_err_line(&o))
    }
}

/// `gh auth switch --hostname github.com --user <login>`.
pub fn switch(bin: &Path, env: &[(String, String)], login: &str) -> Result<(), String> {
    checked(gh(bin, env, &["auth", "switch", HOST[0], HOST[1], "--user", login])?)
}

/// `gh auth logout --hostname github.com --user <login>`.
pub fn logout(bin: &Path, env: &[(String, String)], login: &str) -> Result<(), String> {
    checked(gh(bin, env, &["auth", "logout", HOST[0], HOST[1], "--user", login])?)
}

/// `gh auth login --web --hostname github.com` on the caller's terminal (stdio inherited).
pub fn login_interactive(bin: &Path, env: &[(String, String)]) -> Result<(), String> {
    let args = ["auth", "login", "--web", HOST[0], HOST[1]];
    allowed(&args)?;
    let s = command(bin, env, &args).status().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "gh not found".to_owned(),
        _ => format!("cannot start gh: {e}"),
    })?;
    if s.success() {
        Ok(())
    } else {
        Err(format!("gh auth login exited {}", s.code().unwrap_or(-1)))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn fake(name: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-github-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        let gh = d.join("gh");
        let text = include_str!("../../../tests/fixtures/fake-gh.sh").replace("__DIR__", &d.display().to_string());
        std::fs::write(&gh, text).unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        (d, gh)
    }

    fn env() -> Vec<(String, String)> {
        vec![("PATH".into(), "/usr/bin:/bin".into())]
    }

    #[test]
    fn refuses_outside_allowlist() {
        let (d, gh) = fake("refuse");
        let e = super::gh(&gh, &env(), &["pr", "merge", "1"]).unwrap_err();
        assert_eq!(e, "gh pr merge is not allowed");
        assert!(super::gh(&gh, &env(), &["auth"]).is_err());
        assert!(!d.join("gh.log").exists());
    }

    #[test]
    fn allowed_has_no_pr() {
        assert!(ALLOWED.iter().all(|(a, _)| *a != "pr"));
    }

    #[test]
    fn check_access_table() {
        let (_d, gh) = fake("access");
        assert_eq!(check_access(&gh, &env(), "acme/a").unwrap(), ("push".into(), Some("main".into())));
        assert_eq!(check_access(&gh, &env(), "acme/b").unwrap().0, "read-only");
        assert_eq!(check_access(&gh, &env(), "acme/c").unwrap(), ("not-found".into(), None));
        assert!(check_access(&gh, &env(), "acme/d").unwrap_err().contains("not logged in"));
    }

    #[test]
    fn status_parses_accounts() {
        let (_d, gh) = fake("status");
        let s = status(&gh, &env());
        assert_eq!(s["gh"], "ok");
        assert_eq!(s["logged_in"], true);
        assert_eq!(s["accounts"], json!([{"login": "alice", "active": true}, {"login": "bob", "active": false}]));
        assert!(!s.to_string().contains("gho_"));
        let missing = status(&gh.with_file_name("nope"), &env());
        assert_eq!(missing["gh"], "missing");
    }

    #[test]
    fn logout_changes_table() {
        let st = |active: &str, logins: &[&str]| json!({"accounts": logins.iter().map(|l| json!({"login": l, "active": *l == active})).collect::<Vec<_>>()});
        let before = st("alice", &["alice", "bob"]);
        assert_eq!(logout_changes(&before, &st("alice", &["alice"]), "bob"), vec![("account.logout".to_owned(), json!("bob"), Value::Null)]);
        assert_eq!(
            logout_changes(&before, &st("bob", &["bob"]), "alice"),
            vec![("account.logout".to_owned(), json!("alice"), Value::Null), ("account".to_owned(), json!("alice"), json!("bob"))]
        );
    }

    #[test]
    fn timeout_kills() {
        let (d, _) = fake("timeout");
        let slow = d.join("slow");
        std::fs::write(&slow, "#!/bin/sh\nexec sleep 5\n").unwrap();
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let e = run(&slow, &env(), &["auth", "status"], Duration::from_millis(300)).unwrap_err();
        assert!(e.contains("timed out"), "{e}");
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
