//! The only door to `gh` (spec D10, D11): an allowlist of subcommands, a clean env and a time
//! limit. Of `pr`, only the read-only `pr list` is allowed (P3b R11); the hub never merges.

use crate::audit::{self, Change, Scope, Via};
use crate::keychain::Keychain;
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// `(subcommand, verb)` pairs `gh` may run.
/// `pr create` is the board's draft PR of a work-in-progress intent (`ship`); never merge or edit.
/// `run view` reads a failed CI job's log for the deploy gate (read-only).
pub const ALLOWED: [(&str, &str); 9] = [
    ("repo", "view"),
    ("auth", "status"),
    ("auth", "switch"),
    ("auth", "logout"),
    ("auth", "login"),
    ("api", "user"),
    ("pr", "list"),
    ("pr", "create"),
    ("run", "view"),
];

const HOST: [&str; 2] = ["--hostname", "github.com"];

fn allowed(args: &[&str]) -> Result<(), String> {
    match args {
        [a, b, ..] if ALLOWED.contains(&(*a, *b)) => Ok(()),
        _ => Err(format!(
            "gh {} is not allowed",
            args.iter().take(2).copied().collect::<Vec<_>>().join(" ")
        )),
    }
}

fn command(bin: &Path, env: &[(String, String)], args: &[&str]) -> Command {
    let mut c = Command::new(bin);
    c.args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)));
    c
}

/// Runs an allowed `gh` command with only `env`, no stdin, output captured, 30 s limit.
pub fn gh(bin: &Path, env: &[(String, String)], args: &[&str]) -> Result<Output, String> {
    run(bin, env, args, Duration::from_secs(30))
}

/// `gh` with a shorter time limit than the default 30 s (the board's PR read).
pub(crate) fn gh_limited(
    bin: &Path,
    env: &[(String, String)],
    args: &[&str],
    limit: Duration,
) -> Result<Output, String> {
    run(bin, env, args, limit)
}

fn run(
    bin: &Path,
    env: &[(String, String)],
    args: &[&str],
    limit: Duration,
) -> Result<Output, String> {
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
    Ok(Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

fn first_err_line(o: &Output) -> String {
    let s = String::from_utf8_lossy(&o.stderr);
    s.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("gh failed")
        .trim()
        .to_owned()
}

/// `(access, default_branch)`: `push`, `read-only` or `not-found`. Other failures are `Err`.
pub fn check_access(
    bin: &Path,
    env: &[(String, String)],
    slug: &str,
) -> Result<(String, Option<String>), String> {
    let o = gh(
        bin,
        env,
        &[
            "repo",
            "view",
            slug,
            "--json",
            "name,defaultBranchRef,viewerPermission",
        ],
    )?;
    if !o.status.success() {
        if String::from_utf8_lossy(&o.stderr).contains("Could not resolve to a Repository") {
            return Ok(("not-found".into(), None));
        }
        return Err(first_err_line(&o));
    }
    let v: Value =
        serde_json::from_slice(&o.stdout).map_err(|e| format!("gh repo view: bad JSON: {e}"))?;
    let access = match v["viewerPermission"].as_str() {
        Some("ADMIN" | "MAINTAIN" | "WRITE") => "push",
        _ => "read-only",
    };
    let branch = v["defaultBranchRef"]["name"]
        .as_str()
        .filter(|b| !b.is_empty())
        .map(str::to_owned);
    Ok((access.into(), branch))
}

/// A GitHub login as `gh` takes it: 1 to 39 ASCII letters, digits or `-`.
pub fn valid_login(s: &str) -> bool {
    (1..=39).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// `{gh: "ok"|"missing", accounts: [{login, active}], logged_in}`. Only the `account <login>` and
/// `Active account:` lines are read, so token lines never reach the result.
pub fn status(bin: &Path, env: &[(String, String)]) -> Value {
    let o = match gh(bin, env, &["auth", "status", HOST[0], HOST[1]]) {
        Ok(o) => o,
        Err(e) if e == "gh not found" => {
            return json!({"gh": "missing", "accounts": [], "logged_in": false})
        }
        Err(_) => return json!({"gh": "ok", "accounts": [], "logged_in": false}),
    };
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let mut accounts: Vec<(String, bool)> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.split_once(" account ").map(|(_, r)| r) {
            if let Some(login) = rest.split_whitespace().next().filter(|l| valid_login(l)) {
                accounts.push((login.to_owned(), false));
            }
        } else if line
            .trim_start_matches([' ', '-'])
            .starts_with("Active account: true")
        {
            if let Some(last) = accounts.last_mut() {
                last.1 = true;
            }
        }
    }
    let list: Vec<Value> = accounts
        .iter()
        .map(|(l, a)| json!({"login": l, "active": a}))
        .collect();
    json!({"gh": "ok", "logged_in": !list.is_empty(), "accounts": list})
}

/// The active login in a `status` value, or null.
pub fn active(status: &Value) -> Value {
    status["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["active"] == true)
        .map_or(Value::Null, |a| a["login"].clone())
}

/// The audit changes of a logout (P2c fix 6): `account.logout` names the logged-out account;
/// `account` is added only when the active login changed.
pub fn logout_changes(before: &Value, after: &Value, login: &str) -> Vec<Change> {
    let mut out = vec![("account.logout".to_owned(), json!(login), Value::Null)];
    let (old, new) = (active(before), active(after));
    if old != new {
        out.push(("account".into(), old, new));
    }
    out
}

// ---- Method B (P2c D6): a fine-grained PAT in the keychain seam, never in a file. ----

/// The keychain account of the hub's PAT.
pub const PAT_ACCOUNT: &str = "github-pat";

pub fn pat_service(hub_id: &str) -> String {
    format!("dtech-aidlc-hub/{hub_id}")
}

/// `config.json -> github.method`, default `A` (the machine gh login).
pub fn method(root: &Path) -> String {
    crate::config::load(root)
        .ok()
        .and_then(|c| c.get("github")?.get("method")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| "A".into())
}

/// The values in `env` that must never reach a stored text.
pub(crate) fn secrets(env: &[(String, String)]) -> Vec<String> {
    env.iter()
        .filter(|(k, _)| k == "GH_TOKEN" || k == "GITHUB_TOKEN")
        .map(|(_, v)| v.clone())
        .collect()
}

/// The starts of a push failure's reason, read by `runner::BlockKind::classify`; the repo's name
/// and `: ` follow.
pub const PUSH_WORKFLOW_LOGIN: &str = "push refused, the GitHub login has no workflow permission: ";
pub const PUSH_WORKFLOW_TOKEN: &str =
    "push refused, the saved GitHub token has no workflow permission: ";
pub const PUSH_FAILED: &str = "push failed: ";

/// GitHub's OAuth and token texts for a push that changes a workflow file without permission.
pub fn is_workflow_refusal(stderr: &str) -> bool {
    stderr.contains("refusing to allow") && stderr.contains("workflow")
}

/// Why `repo`'s push failed under GitHub method `method`, from all of git's stderr. Not masked.
pub fn push_refusal(repo: &str, stderr: &str, method: &str) -> String {
    let stderr = stderr.trim();
    if !is_workflow_refusal(stderr) {
        return format!("{PUSH_FAILED}{repo}: {stderr}");
    }
    let (prefix, fix) = if method == "B" {
        (PUSH_WORKFLOW_TOKEN, "on GitHub, give a fine-grained token Workflows: Read and write (it also needs Contents and Pull requests), or a classic token the workflow scope")
    } else {
        (PUSH_WORKFLOW_LOGIN, "sign in again in Settings, GitHub, or run `gh auth refresh -h github.com -s workflow`; if it is refused again, run `gh auth setup-git`")
    };
    format!("{prefix}{repo}: {stderr}\nFix: {fix}.")
}

const NO_TOKEN: &str =
    "GitHub method B: no token set; set it in Settings -> GitHub or dtech-aidlc github set-token";

/// The stored PAT; `Ok(None)` without one (or without a `hub_id` yet).
pub fn token(root: &Path, kc: &Keychain) -> Result<Option<String>, String> {
    match crate::config::hub_id(root, false)? {
        Some(id) => kc.get(&pat_service(&id), PAT_ACCOUNT),
        None => Ok(None),
    }
}

/// The env every hub `gh` and `git` call adds under the active method. A: nothing (the machine
/// login). B: `GH_TOKEN`, an empty `GH_CONFIG_DIR` (no fallback to the machine login), and a
/// process-only git credential helper that reads `GH_TOKEN` (no file, no argv).
pub fn auth_env(hub: &Path, kc: &Keychain) -> Result<Vec<(String, String)>, String> {
    if method(hub) != "B" {
        return Ok(vec![]);
    }
    let pat = token(hub, kc)
        .map_err(|e| format!("GitHub method B: keychain error: {e}"))?
        .ok_or(NO_TOKEN)?;
    b_env(hub, &pat)
}

/// The method B vars for `pat` (saved or a pasted one under Test).
pub fn b_env(hub: &Path, pat: &str) -> Result<Vec<(String, String)>, String> {
    let dir = hub.join(".dtech-aidlc").join("gh-b");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let key = "credential.https://github.com.helper";
    let helper = r#"!f() { if [ "$1" = get ]; then printf 'username=x-access-token\npassword=%s\n' "$GH_TOKEN"; fi; }; f"#;
    Ok([
        ("GH_TOKEN", pat),
        ("GH_CONFIG_DIR", &dir.display().to_string()),
        ("GIT_CONFIG_COUNT", "2"),
        ("GIT_CONFIG_KEY_0", key),
        ("GIT_CONFIG_VALUE_0", ""),
        ("GIT_CONFIG_KEY_1", key),
        ("GIT_CONFIG_VALUE_1", helper),
    ]
    .iter()
    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
    .collect())
}

#[derive(Clone, Debug, PartialEq)]
pub struct TokenInfo {
    pub login: String,
    pub expires_at: Option<String>,
}

/// `gh api user -i` with `env` (the B env): the login and the token expiry header, if any.
pub fn test_token(bin: &Path, env: &[(String, String)]) -> Result<TokenInfo, String> {
    let o = gh(bin, env, &["api", "user", "-i"])?;
    let out = String::from_utf8_lossy(&o.stdout).replace("\r\n", "\n");
    if !o.status.success() {
        if out.contains("HTTP 401") || String::from_utf8_lossy(&o.stderr).contains("HTTP 401") {
            return Err("token rejected (401)".into());
        }
        return Err(first_err_line(&o));
    }
    let (head, body) = out.split_once("\n\n").unwrap_or(("", &out));
    let expires_at = head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        if !k
            .trim()
            .eq_ignore_ascii_case("github-authentication-token-expiration")
        {
            return None;
        }
        // `2027-01-05 00:00:00 UTC` -> `2027-01-05T00:00:00Z`
        let mut parts = v.split_whitespace();
        Some(format!("{}T{}Z", parts.next()?, parts.next()?))
    });
    let v: Value =
        serde_json::from_str(body.trim()).map_err(|e| format!("gh api user: bad JSON: {e}"))?;
    let login = v["login"]
        .as_str()
        .filter(|l| valid_login(l))
        .ok_or("gh api user: no login")?
        .to_owned();
    Ok(TokenInfo { login, expires_at })
}

/// Whole days from `now_ms` to an ISO `YYYY-MM-DDTHH:MM:SSZ` time (floor); `None` if unparsable.
pub fn expires_in_days(expires_at: &str, now_ms: i64) -> Option<i64> {
    let b = expires_at.as_bytes();
    let num = |r: std::ops::Range<usize>| expires_at.get(r)?.parse::<i64>().ok();
    if b.len() < 19 || b[4] != b'-' || b[10] != b'T' {
        return None;
    }
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let secs = num(11..13)? * 3600 + num(14..16)? * 60 + num(17..19)?;
    // Howard Hinnant's days-from-civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some((days * 86_400_000 + secs * 1000 - now_ms).div_euclid(86_400_000))
}

pub type Error = (u16, String);

fn kc_err(kc: &Keychain, e: String) -> Error {
    match kc {
        Keychain::Missing(_) => (503, "keychain_unavailable".into()),
        _ => (500, e),
    }
}

/// Records the changes of a successful write in the hub audit (group `github`) and passes it on.
fn audited(root: &Path, via: Via, r: Result<Vec<Change>, Error>) -> Result<Vec<Change>, Error> {
    if let Ok(changes) = &r {
        audit::record(Scope::Hub(root), "github", changes, via);
    }
    r
}

pub fn set_token(root: &Path, kc: &Keychain, secret: &str, via: Via) -> Result<Vec<Change>, Error> {
    audited(root, via, set_token_changes(root, kc, secret))
}

fn set_token_changes(root: &Path, kc: &Keychain, secret: &str) -> Result<Vec<Change>, Error> {
    if let Keychain::Missing(_) = kc {
        return Err((503, "keychain_unavailable".into()));
    }
    if !crate::keychain::valid_secret(secret) {
        return Err((400, "token".into()));
    }
    let id = crate::config::hub_id(root, true)
        .map_err(|e| (500, e))?
        .expect("created");
    let had = kc
        .get(&pat_service(&id), PAT_ACCOUNT)
        .map_err(|e| kc_err(kc, e))?
        .is_some();
    kc.set(&pat_service(&id), PAT_ACCOUNT, secret)
        .map_err(|e| kc_err(kc, e))?;
    let (old, new) = if had {
        (Value::from("set"), "replaced")
    } else {
        (Value::Null, "set")
    };
    Ok(vec![("token".into(), old, Value::from(new))])
}

pub fn remove_token(root: &Path, kc: &Keychain, via: Via) -> Result<Vec<Change>, Error> {
    audited(root, via, remove_token_changes(root, kc))
}

fn remove_token_changes(root: &Path, kc: &Keychain) -> Result<Vec<Change>, Error> {
    if let Keychain::Missing(_) = kc {
        return Err((503, "keychain_unavailable".into()));
    }
    if token(root, kc).map_err(|e| kc_err(kc, e))?.is_none() {
        return Ok(vec![]);
    }
    let id = crate::config::hub_id(root, false)
        .map_err(|e| (500, e))?
        .expect("a token has a hub id");
    kc.delete(&pat_service(&id), PAT_ACCOUNT)
        .map_err(|e| kc_err(kc, e))?;
    Ok(vec![(
        "token".into(),
        Value::from("set"),
        Value::from("removed"),
    )])
}

fn write_github(root: &Path, f: impl FnOnce(&mut Value)) -> Result<(), Error> {
    let mut cfg = crate::config::load(root).map_err(|e| (500, e))?;
    let mut g = cfg
        .get("github")
        .cloned()
        .unwrap_or_else(|| json!({"method": "A"}));
    f(&mut g);
    cfg.insert("github".into(), g);
    crate::config::validate(&cfg).map_err(|(f, _)| (400, f))?;
    crate::config::write(root, &cfg).map_err(|e| (500, e))
}

/// `A` or `B`; the audit `new` names the B account when a Test has seen it.
pub fn set_method(root: &Path, m: &str, via: Via) -> Result<Vec<Change>, Error> {
    audited(root, via, set_method_changes(root, m))
}

fn set_method_changes(root: &Path, m: &str) -> Result<Vec<Change>, Error> {
    if !matches!(m, "A" | "B") {
        return Err((400, "method".into()));
    }
    let old = method(root);
    if old == m {
        return Ok(vec![]);
    }
    let mut login = None;
    write_github(root, |g| {
        g["method"] = json!(m);
        login = g["b"]["login"].as_str().map(str::to_owned);
    })?;
    let new = match login.filter(|_| m == "B") {
        Some(l) => format!("B account {l}"),
        None => m.to_owned(),
    };
    Ok(vec![("method".into(), json!(old), json!(new))])
}

/// Stores a saved-token Test result in `github.b` (no audit row in D9).
pub fn save_check(root: &Path, info: &TokenInfo) -> Result<(), Error> {
    write_github(root, |g| {
        g["b"] = json!({"login": info.login, "expires_at": info.expires_at, "checked_at": crate::util::now_iso()});
    })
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
    checked(gh(
        bin,
        env,
        &["auth", "switch", HOST[0], HOST[1], "--user", login],
    )?)
}

/// `gh auth logout --hostname github.com --user <login>`.
pub fn logout(bin: &Path, env: &[(String, String)], login: &str) -> Result<(), String> {
    checked(gh(
        bin,
        env,
        &["auth", "logout", HOST[0], HOST[1], "--user", login],
    )?)
}

/// `gh auth login --web --hostname github.com --scopes workflow` on the caller's terminal (stdio
/// inherited). Without the `workflow` scope GitHub refuses a push that changes a workflow file.
pub fn login_interactive(bin: &Path, env: &[(String, String)]) -> Result<(), String> {
    let args = [
        "auth", "login", "--web", HOST[0], HOST[1], "--scopes", "workflow",
    ];
    allowed(&args)?;
    let s = command(bin, env, &args)
        .status()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "gh not found".to_owned(),
            _ => format!("cannot start gh: {e}"),
        })?;
    if s.success() {
        Ok(())
    } else {
        Err(format!("gh auth login exited {}", s.code().unwrap_or(-1)))
    }
}

// ---- Device-code sign-in for method A (P2c D7) ----

/// How long `login_device` waits for gh to print the code.
const DEVICE_WAIT: Duration = if cfg!(test) {
    Duration::from_secs(3)
} else {
    Duration::from_secs(15)
};

pub const DEVICE_URL: &str = "https://github.com/login/device";

/// A running `gh auth login --web`: its code, the URL to open, and the rest of its output lines.
pub struct DeviceLogin {
    pub child: Child,
    pub code: String,
    pub url: String,
    pub lines: Receiver<String>,
}

fn valid_code(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 9
        && b[4] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// Kills the login's process group and reaps it.
pub fn stop_login(child: &mut Child) {
    #[cfg(unix)]
    crate::util::signal_group(child.id(), crate::util::SIGKILL);
    let _ = child.kill();
    let _ = child.wait();
}

/// Starts `gh auth login --web` (in its own process group when `detach`) and waits for the
/// one-time code.
pub fn login_device(
    bin: &Path,
    env: &[(String, String)],
    detach: bool,
) -> Result<DeviceLogin, String> {
    use std::io::BufRead;
    let args = [
        "auth",
        "login",
        "--web",
        HOST[0],
        HOST[1],
        "--git-protocol",
        "https",
        "--skip-ssh-key",
        "--scopes",
        "workflow",
    ];
    allowed(&args)?;
    let mut c = command(bin, env, &args);
    #[cfg(unix)]
    if detach {
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
    }
    #[cfg(not(unix))]
    let _ = detach;
    let mut child = c
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "gh not found".to_owned(),
            _ => format!("cannot start gh: {e}"),
        })?;
    let (tx, rx) = channel();
    let out: Box<dyn Read + Send> = Box::new(child.stdout.take().expect("piped"));
    let err: Box<dyn Read + Send> = Box::new(child.stderr.take().expect("piped"));
    for r in [out, err] {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for l in std::io::BufReader::new(r).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
    }
    let (start, mut code, mut url) = (Instant::now(), None, None);
    while code.is_none() {
        let Some(left) = DEVICE_WAIT.checked_sub(start.elapsed()) else {
            break;
        };
        let Ok(line) = rx.recv_timeout(left) else {
            break;
        };
        if url.is_none() && line.contains(DEVICE_URL) {
            url = Some(DEVICE_URL.to_owned());
        }
        if let Some((_, rest)) = line.split_once("one-time code:") {
            code = rest
                .split_whitespace()
                .next()
                .filter(|c| valid_code(c))
                .map(str::to_owned);
        }
    }
    let Some(code) = code else {
        stop_login(&mut child);
        return Err("gh did not print a device code".into());
    };
    // The URL line may follow the code line.
    while url.is_none() {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(l) if l.contains(DEVICE_URL) => url = Some(DEVICE_URL.to_owned()),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(DeviceLogin {
        child,
        code,
        url: url.unwrap_or_else(|| DEVICE_URL.into()),
        lines: rx,
    })
}

/// The machine (method A) env for `gh`: the session allowlist, minus any value holding the
/// board token. Account switch, sign out, sign in and the A status always use it.
pub fn machine_env(home: &Path, base_env: &[(String, String)]) -> Vec<(String, String)> {
    crate::spawn::child_env(base_env, &crate::home::token(home).unwrap_or_default(), &[])
}

/// The env for hub `gh` calls under the active method (P2c R22), built from `auth_env` (not
/// `session_env`, so an AI key problem never blocks them). Method B without a usable token is
/// an error, and no gh should run.
pub fn hub_env(
    hub: &Path,
    home: &Path,
    base_env: &[(String, String)],
    kc: &Keychain,
) -> Result<Vec<(String, String)>, String> {
    let extra = auth_env(hub, kc)?;
    let refs: Vec<(&str, String)> = extra.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    Ok(crate::spawn::child_env(
        base_env,
        &crate::home::token(home).unwrap_or_default(),
        &refs,
    ))
}

/// `{method, keychain, a: <machine gh status>, b: {set, last4, login, expires_at,
/// expires_in_days, warn}}`; `warn` is 7 days or fewer before the PAT expires (at `now_ms`).
pub fn view(
    hub: &Path,
    home: &Path,
    base_env: &[(String, String)],
    kc: &Keychain,
    gh: &Path,
    now_ms: i64,
) -> Value {
    let pat = token(hub, kc).ok().flatten();
    let b = crate::config::load(hub)
        .ok()
        .and_then(|c| c.get("github").map(|g| g["b"].clone()))
        .unwrap_or_default();
    let exp = b["expires_at"].as_str().map(str::to_owned);
    let days = exp.as_deref().and_then(|e| expires_in_days(e, now_ms));
    json!({
        "method": method(hub), "keychain": kc.label(),
        "a": status(gh, &machine_env(home, base_env)),
        "b": {"set": pat.is_some(), "last4": pat.as_deref().map(crate::keychain::last4), "login": b["login"], "expires_at": exp,
              "expires_in_days": days, "warn": days.is_some_and(|d| d <= 7)},
    })
}

/// `gh auth switch` to `login` with the machine `env`; with a hub, the account change is
/// audited there. `(400, "")` for an invalid login, `(502, gh's message)` on failure.
pub fn switch_account(
    hub: Option<&Path>,
    gh: &Path,
    env: &[(String, String)],
    login: &str,
    via: Via,
) -> Result<Vec<Change>, Error> {
    account_change(hub, gh, env, login, via, true)
}

/// `gh auth logout` of `login`, as `switch_account`.
pub fn logout_account(
    hub: Option<&Path>,
    gh: &Path,
    env: &[(String, String)],
    login: &str,
    via: Via,
) -> Result<Vec<Change>, Error> {
    account_change(hub, gh, env, login, via, false)
}

fn account_change(
    hub: Option<&Path>,
    gh: &Path,
    env: &[(String, String)],
    login: &str,
    via: Via,
    switch_to: bool,
) -> Result<Vec<Change>, Error> {
    if !valid_login(login) {
        return Err((400, String::new()));
    }
    let before = status(gh, env);
    let done = if switch_to {
        switch(gh, env, login)
    } else {
        logout(gh, env, login)
    };
    done.map_err(|e| (502, e))?;
    let changes = if switch_to {
        vec![("account".into(), active(&before), json!(login))]
    } else {
        logout_changes(&before, &status(gh, env), login)
    };
    if let Some(h) = hub {
        audit::record(Scope::Hub(h), "github", &changes, via);
    }
    Ok(changes)
}

/// Tests a PAT with `gh api user -i` under its method B env: the `pasted` one (nothing stored),
/// or else the saved one (the result is stored in `github.b`). Errors: `(409, message)` with no
/// saved token, `(503, message)` when settings cannot be read or written, `(502, gh's message)`.
/// An empty message means the status says it all.
pub fn test(
    hub: &Path,
    home: &Path,
    base_env: &[(String, String)],
    kc: &Keychain,
    gh: &Path,
    pasted: Option<&str>,
) -> Result<TokenInfo, Error> {
    let (pat, saved) = match pasted {
        Some(t) => (t.to_owned(), false),
        None => match token(hub, kc) {
            Ok(Some(t)) => (t, true),
            Ok(None) => return Err((409, String::new())),
            Err(e) => return Err((409, e)),
        },
    };
    let extra = b_env(hub, &pat).map_err(|e| (503, e))?;
    let refs: Vec<(&str, String)> = extra.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let env = crate::spawn::child_env(
        base_env,
        &crate::home::token(home).unwrap_or_default(),
        &refs,
    );
    let info = test_token(gh, &env).map_err(|e| (502, e))?;
    if saved && save_check(hub, &info).is_err() {
        return Err((503, String::new()));
    }
    Ok(info)
}

/// `(dir, gh)`: a fresh temp dir with the fake `gh` (tests/fixtures/fake-gh.sh) in it. Shared
/// by the core tests that need `gh`.
#[cfg(all(test, unix))]
pub(crate) fn fake_gh(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let d = std::env::temp_dir().join(format!("dtech-aidlc-github-{name}-{}", crate::util::uniq()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let d = d.canonicalize().unwrap();
    let gh = d.join("gh");
    let text = include_str!("../../../tests/fixtures/fake-gh.sh")
        .replace("__DIR__", &d.display().to_string());
    std::fs::write(&gh, text).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    (d, gh)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn env() -> Vec<(String, String)> {
        vec![("PATH".into(), "/usr/bin:/bin".into())]
    }

    #[test]
    fn refuses_outside_allowlist() {
        let (d, gh) = fake_gh("refuse");
        let e = super::gh(&gh, &env(), &["pr", "merge", "1"]).unwrap_err();
        assert_eq!(e, "gh pr merge is not allowed");
        assert!(super::gh(&gh, &env(), &["auth"]).is_err());
        assert!(!d.join("gh.log").exists());
    }

    #[test]
    fn allowed_pr_is_list_and_create_only() {
        assert_eq!(
            ALLOWED
                .iter()
                .filter(|(a, _)| *a == "pr")
                .collect::<Vec<_>>(),
            [&("pr", "list"), &("pr", "create")]
        );
        for args in [
            &["pr", "merge", "1"][..],
            &["pr", "edit", "1"],
            &["pr", "close", "1"],
        ] {
            assert!(allowed(args).is_err(), "{args:?}");
        }
        assert!(allowed(&["pr", "list", "--repo", "acme/a"]).is_ok());
    }

    #[test]
    fn check_access_table() {
        let (_d, gh) = fake_gh("access");
        assert_eq!(
            check_access(&gh, &env(), "acme/a").unwrap(),
            ("push".into(), Some("main".into()))
        );
        assert_eq!(check_access(&gh, &env(), "acme/b").unwrap().0, "read-only");
        assert_eq!(
            check_access(&gh, &env(), "acme/c").unwrap(),
            ("not-found".into(), None)
        );
        assert!(check_access(&gh, &env(), "acme/d")
            .unwrap_err()
            .contains("not logged in"));
    }

    #[test]
    fn status_parses_accounts() {
        let (_d, gh) = fake_gh("status");
        let s = status(&gh, &env());
        assert_eq!(s["gh"], "ok");
        assert_eq!(s["logged_in"], true);
        assert_eq!(
            s["accounts"],
            json!([{"login": "alice", "active": true}, {"login": "bob", "active": false}])
        );
        assert!(!s.to_string().contains("gho_"));
        let missing = status(&gh.with_file_name("nope"), &env());
        assert_eq!(missing["gh"], "missing");
    }

    #[test]
    fn logout_changes_table() {
        let st = |active: &str, logins: &[&str]| json!({"accounts": logins.iter().map(|l| json!({"login": l, "active": *l == active})).collect::<Vec<_>>()});
        let before = st("alice", &["alice", "bob"]);
        assert_eq!(
            logout_changes(&before, &st("alice", &["alice"]), "bob"),
            vec![("account.logout".to_owned(), json!("bob"), Value::Null)]
        );
        assert_eq!(
            logout_changes(&before, &st("bob", &["bob"]), "alice"),
            vec![
                ("account.logout".to_owned(), json!("alice"), Value::Null),
                ("account".to_owned(), json!("alice"), json!("bob"))
            ]
        );
    }

    #[test]
    fn timeout_kills() {
        let (d, _) = fake_gh("timeout");
        let slow = d.join("slow");
        std::fs::write(&slow, "#!/bin/sh\nexec sleep 5\n").unwrap();
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let e = run(
            &slow,
            &env(),
            &["auth", "status"],
            Duration::from_millis(300),
        )
        .unwrap_err();
        assert!(e.contains("timed out"), "{e}");
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn auth_env_a_and_b() {
        let (d, _) = fake_gh("auth-env");
        let hub = d.join("hub");
        std::fs::create_dir_all(hub.join(".dtech-aidlc")).unwrap();
        let kc = Keychain::Fake(d.join("kc"));
        assert_eq!(auth_env(&hub, &kc), Ok(vec![]));
        set_method(&hub, "B", Via::Cli).unwrap();
        assert_eq!(auth_env(&hub, &kc).unwrap_err(), NO_TOKEN);
        set_token(&hub, &kc, "github_pat_TEST_SECRET_9876", Via::Cli).unwrap();
        let env = auth_env(&hub, &kc).unwrap();
        let names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            names,
            [
                "GH_TOKEN",
                "GH_CONFIG_DIR",
                "GIT_CONFIG_COUNT",
                "GIT_CONFIG_KEY_0",
                "GIT_CONFIG_VALUE_0",
                "GIT_CONFIG_KEY_1",
                "GIT_CONFIG_VALUE_1"
            ]
        );
        assert_eq!(env[0].1, "github_pat_TEST_SECRET_9876");
        assert_eq!(
            env[1].1,
            hub.join(".dtech-aidlc/gh-b").display().to_string()
        );
        assert!(hub.join(".dtech-aidlc/gh-b").is_dir());
        assert_eq!(
            env[6].1,
            r#"!f() { if [ "$1" = get ]; then printf 'username=x-access-token\npassword=%s\n' "$GH_TOKEN"; fi; }; f"#
        );
        assert!(
            !std::fs::read_to_string(hub.join(".dtech-aidlc/config.json"))
                .unwrap()
                .contains("TEST_SECRET")
        );
    }

    #[test]
    fn test_token_headers() {
        let (d, gh) = fake_gh("token");
        std::fs::write(d.join("gh.token"), "github_pat_TEST_SECRET_9876").unwrap();
        let env = |t: &str| {
            vec![
                ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
                ("GH_TOKEN".to_owned(), t.to_owned()),
            ]
        };
        assert_eq!(
            test_token(&gh, &env("github_pat_TEST_SECRET_9876")),
            Ok(TokenInfo {
                login: "botuser".into(),
                expires_at: None
            })
        );
        std::fs::write(d.join("gh.expiry"), "2027-01-05 00:00:00 UTC").unwrap();
        assert_eq!(
            test_token(&gh, &env("github_pat_TEST_SECRET_9876"))
                .unwrap()
                .expires_at
                .as_deref(),
            Some("2027-01-05T00:00:00Z")
        );
        assert_eq!(
            test_token(&gh, &env("wrong")).unwrap_err(),
            "token rejected (401)"
        );
        let log = std::fs::read_to_string(d.join("gh.env.log")).unwrap();
        assert!(
            log.lines()
                .all(|l| l.starts_with("GH_TOKEN-set:yes GH_CONFIG_DIR:"))
                && !log.contains("TEST_SECRET"),
            "{log}"
        );
    }

    #[test]
    fn expires_in_days_math() {
        let now = 1_798_761_600_000; // 2027-01-01T00:00:00Z
        assert_eq!(expires_in_days("2027-01-06T00:00:01Z", now), Some(5));
        assert_eq!(expires_in_days("2027-01-01T00:00:00Z", now), Some(0));
        assert_eq!(expires_in_days("2026-12-31T23:00:00Z", now), Some(-1));
        assert_eq!(expires_in_days("soon", now), None);
    }

    #[test]
    fn token_changes_table() {
        let (d, _) = fake_gh("token-changes");
        let hub = d.join("hub");
        std::fs::create_dir_all(hub.join(".dtech-aidlc")).unwrap();
        let kc = Keychain::Fake(d.join("kc"));
        let c = |k: &str, o: Value, n: Value| vec![(k.to_owned(), o, n)];
        assert_eq!(
            set_method(&hub, "B", Via::Cli),
            Ok(c("method", json!("A"), json!("B")))
        );
        assert_eq!(set_method(&hub, "B", Via::Cli), Ok(vec![]));
        assert_eq!(
            set_method(&hub, "C", Via::Cli).unwrap_err(),
            (400, "method".into())
        );
        assert_eq!(
            set_token(&hub, &kc, "github_pat_TEST_SECRET_9876", Via::Cli),
            Ok(c("token", Value::Null, json!("set")))
        );
        assert_eq!(
            set_token(&hub, &kc, "github_pat_TEST_SECRET_9877", Via::Cli),
            Ok(c("token", json!("set"), json!("replaced")))
        );
        assert_eq!(
            set_token(&hub, &kc, "bad token", Via::Cli).unwrap_err(),
            (400, "token".into())
        );
        assert_eq!(
            remove_token(&hub, &kc, Via::Cli),
            Ok(c("token", json!("set"), json!("removed")))
        );
        assert_eq!(remove_token(&hub, &kc, Via::Cli), Ok(vec![]));
        let missing = Keychain::Missing(crate::keychain::MISSING.into());
        assert_eq!(
            set_token(&hub, &missing, "github_pat_TEST_SECRET_9876", Via::Cli)
                .unwrap_err()
                .0,
            503
        );
        save_check(
            &hub,
            &TokenInfo {
                login: "botuser".into(),
                expires_at: None,
            },
        )
        .unwrap();
        assert_eq!(
            set_method(&hub, "A", Via::Cli),
            Ok(c("method", json!("B"), json!("A")))
        );
        assert_eq!(
            set_method(&hub, "B", Via::Cli),
            Ok(c("method", json!("A"), json!("B account botuser")))
        );
    }

    fn gone(pid: u32) -> bool {
        let o = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let st = String::from_utf8_lossy(&o.stdout);
        st.trim().is_empty() || st.trim().starts_with('Z')
    }

    #[test]
    fn login_device_parses_code() {
        let (d, gh) = fake_gh("device");
        let mut l = login_device(&gh, &env(), true).unwrap();
        assert_eq!((l.code.as_str(), l.url.as_str()), ("AB12-CD34", DEVICE_URL));
        assert!(l.child.wait().unwrap().success());
        assert_eq!(
            std::fs::read_to_string(d.join("gh.active")).unwrap().trim(),
            "bob"
        );
        assert!(std::fs::read_to_string(d.join("gh.log")).unwrap().contains(
            "auth login --web --hostname github.com --git-protocol https --skip-ssh-key --scopes workflow"
        ));
    }

    #[test]
    fn login_interactive_asks_for_workflow_scope() {
        let (d, gh) = fake_gh("interactive");
        std::fs::write(d.join("gh.login.delay"), "0").unwrap();
        login_interactive(&gh, &env()).unwrap();
        let log = std::fs::read_to_string(d.join("gh.log")).unwrap();
        assert!(
            log.contains("auth login --web --hostname github.com --scopes workflow"),
            "{log}"
        );
    }

    const OAUTH: &str = "To https://github.com/acme/a.git\n ! [remote rejected] HEAD -> aidlc/x (refusing to allow an OAuth App to create or update workflow `.github/workflows/ci.yml` without `workflow` scope)\nerror: failed to push some refs";

    #[test]
    fn push_refusal_oauth_names_the_login_fix() {
        let r = push_refusal("api", OAUTH, "A");
        assert!(r.starts_with(PUSH_WORKFLOW_LOGIN), "{r}");
        assert!(r.contains("api: ") && r.contains("gh auth refresh"), "{r}");
        assert!(!r.contains("Read and write"), "{r}");
    }

    #[test]
    fn push_refusal_token_names_the_token_fix() {
        let pat = "remote: refusing to allow a Personal Access Token to create or update workflow `.github/workflows/ci.yml` without `workflow` scope";
        let r = push_refusal("api", pat, "B");
        assert!(r.starts_with(PUSH_WORKFLOW_TOKEN), "{r}");
        assert!(r.contains("Workflows: Read and write"), "{r}");
        assert!(!r.contains("gh auth refresh"), "{r}");
    }

    #[test]
    fn push_refusal_other_is_push_failed_with_every_line() {
        let r = push_refusal("api", "remote: first\nfatal: repository not found", "A");
        assert_eq!(
            r,
            format!("{PUSH_FAILED}api: remote: first\nfatal: repository not found")
        );
        // One of the two words alone is no workflow refusal.
        assert!(!is_workflow_refusal("the workflow hook failed"));
    }

    #[test]
    fn login_device_no_code_kills() {
        let (d, _) = fake_gh("device-none");
        let silent = d.join("silent");
        std::fs::write(&silent, "#!/bin/sh\nsleep 30\n").unwrap();
        std::fs::set_permissions(&silent, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let e = login_device(&silent, &env(), true).err().unwrap();
        assert_eq!(e, "gh did not print a device code");
        assert!(start.elapsed() < Duration::from_secs(6));
        let o = Command::new("pgrep")
            .args(["-f", &silent.display().to_string()])
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .all(|p| gone(p.trim().parse().unwrap())),
            "the login was left running"
        );
    }

    /// A temp hub (registered in its own home, with a board token) next to the fake gh.
    fn hub_in(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        let home = dir.join("home");
        crate::hub::init(&home, &dir.join("hub"), Some("Hub")).unwrap();
        crate::home::token_or_create(&home).unwrap();
        (dir.join("hub").canonicalize().unwrap(), home)
    }

    /// P3b AC17: a base env value holding the board token never reaches gh.
    #[test]
    fn hub_env_scrubs_board_token() {
        let (d, _) = fake_gh("hubenv");
        let (hub, home) = hub_in(&d);
        let token = crate::home::token(&home).unwrap();
        let base = vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("HOME".into(), format!("/x/{token}")),
        ];
        let kc = Keychain::Fake(d.join("kc"));
        for env in [
            hub_env(&hub, &home, &base, &kc).unwrap(),
            machine_env(&home, &base),
        ] {
            assert_eq!(env, vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())]);
        }
        set_method(&hub, "B", Via::Cli).unwrap();
        assert!(
            hub_env(&hub, &home, &base, &kc).is_err(),
            "method B without a token"
        );
        set_token(&hub, &kc, "github_pat_TEST_SECRET_9877", Via::Cli).unwrap();
        let env = hub_env(&hub, &home, &base, &kc).unwrap();
        assert!(
            env.iter().any(|(k, _)| k == "GH_TOKEN")
                && !env.iter().any(|(_, v)| v.contains(&token)),
            "{env:?}"
        );
    }

    /// P3b AC17: `b.warn` is on at 7 days before expiry, off at 8.
    #[test]
    fn github_view_warns_at_seven_days() {
        let (d, gh) = fake_gh("view");
        let (hub, home) = hub_in(&d);
        let kc = Keychain::Fake(d.join("kc"));
        let now = expires_in_days("2030-01-01T00:00:00Z", 0).unwrap() * 86_400_000;
        for (exp, days, warn) in [
            ("2030-01-08T00:00:00Z", 7, true),
            ("2030-01-09T00:00:00Z", 8, false),
        ] {
            save_check(
                &hub,
                &TokenInfo {
                    login: "botuser".into(),
                    expires_at: Some(exp.into()),
                },
            )
            .unwrap();
            let v = view(&hub, &home, &env(), &kc, &gh, now);
            assert_eq!(
                (
                    &v["b"]["expires_in_days"],
                    &v["b"]["warn"],
                    &v["b"]["login"]
                ),
                (&json!(days), &json!(warn), &json!("botuser"))
            );
            assert_eq!(
                (&v["method"], &v["a"]["logged_in"]),
                (&json!("A"), &json!(true))
            );
        }
    }

    #[test]
    fn valid_login_table() {
        for bad in ["", "a b", &"x".repeat(40), "bob_1", "bob/1"] {
            assert!(!valid_login(bad), "{bad}");
        }
        for good in ["bob-1", "a", &"x".repeat(39)] {
            assert!(valid_login(good), "{good}");
        }
    }

    /// P3b AC17: a switch runs gh once and audits the account change in the hub.
    #[test]
    fn switch_account_audits() {
        let (d, gh) = fake_gh("switch");
        let (hub, _) = hub_in(&d);
        let changes = switch_account(Some(&hub), &gh, &env(), "bob", Via::Cli).unwrap();
        assert_eq!(
            changes,
            vec![("account".to_owned(), json!("alice"), json!("bob"))]
        );
        let lines = crate::audit::tail(crate::audit::Scope::Hub(&hub), "settings", 1000);
        assert_eq!(lines.len(), 1);
        assert_eq!(
            (&lines[0]["group"], &lines[0]["key"], &lines[0]["via"]),
            (&json!("github"), &json!("account"), &json!("cli"))
        );
        assert!(std::fs::read_to_string(d.join("gh.log"))
            .unwrap()
            .lines()
            .any(|l| l.starts_with("auth switch")));
    }

    #[test]
    fn switch_account_invalid_login_400() {
        let (d, gh) = fake_gh("switchbad");
        let (hub, _) = hub_in(&d);
        assert_eq!(
            switch_account(Some(&hub), &gh, &env(), "a b", Via::Cli),
            Err((400, String::new()))
        );
        assert_eq!(
            logout_account(None, &gh, &env(), "", Via::Cli),
            Err((400, String::new()))
        );
        assert!(!d.join("gh.log").exists(), "gh ran");
        assert!(crate::audit::tail(crate::audit::Scope::Hub(&hub), "settings", 1).is_empty());
    }

    /// P3b AC17: Test of the saved token stores the check; a pasted token stores nothing.
    #[test]
    fn github_test_saves_check_only_for_saved_token() {
        let pat = "github_pat_TEST_SECRET_9877";
        let (d, gh) = fake_gh("test");
        std::fs::write(d.join("gh.token"), pat).unwrap();
        let (hub, home) = hub_in(&d);
        let kc = Keychain::Fake(d.join("kc"));
        let stored = |hub: &Path| {
            crate::config::load(hub)
                .unwrap()
                .get("github")
                .map(|g| g["b"]["login"].clone())
        };
        assert_eq!(
            test(&hub, &home, &env(), &kc, &gh, None).unwrap_err().0,
            409
        );
        let info = test(&hub, &home, &env(), &kc, &gh, Some(pat)).unwrap();
        assert_eq!(info.login, "botuser");
        assert_eq!(stored(&hub), None, "a pasted token stored its check");
        set_token(&hub, &kc, pat, Via::Cli).unwrap();
        test(&hub, &home, &env(), &kc, &gh, None).unwrap();
        assert_eq!(stored(&hub), Some(json!("botuser")));
        assert_eq!(
            test(&hub, &home, &env(), &kc, &gh, Some("github_pat_WRONG_0000"))
                .unwrap_err()
                .0,
            502
        );
    }
}
