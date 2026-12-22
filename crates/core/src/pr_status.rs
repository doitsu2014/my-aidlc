//! PR and CI per frozen repo (P3b R11), read on demand with one read-only `gh pr list` per repo.
//! Output from `gh` is untrusted: only an `https://github.com/` URL becomes a link.

use crate::{github, repos, util};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// The CI state of a PR's checks, serialised lower-case.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ci {
    None,
    Pending,
    Pass,
    Fail,
}

impl Ci {
    pub fn as_str(self) -> &'static str {
        match self {
            Ci::None => "none",
            Ci::Pending => "pending",
            Ci::Pass => "pass",
            Ci::Fail => "fail",
        }
    }
}

/// `statusCheckRollup` (check runs with `status`/`conclusion`, status contexts with `state`) as
/// one state: any failure fails, else anything unfinished is pending, else pass.
pub fn classify(rollup: &[Value]) -> Ci {
    if rollup.is_empty() {
        return Ci::None;
    }
    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let failed = rollup.iter().any(|c| {
        matches!(
            s(c, "conclusion").as_str(),
            "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
        ) || matches!(s(c, "state").as_str(), "FAILURE" | "ERROR")
    });
    if failed {
        return Ci::Fail;
    }
    let pending = rollup.iter().any(|c| {
        let status = s(c, "status");
        (!status.is_empty() && status != "COMPLETED")
            || matches!(s(c, "state").as_str(), "PENDING" | "EXPECTED")
    });
    if pending {
        Ci::Pending
    } else {
        Ci::Pass
    }
}

/// One check of a rollup: its name and, when it is an `https://` link, its details URL.
fn check_of(c: &Value) -> Value {
    let s = |k: &str| c[k].as_str().unwrap_or_default();
    let name = [s("name"), s("context"), s("workflowName")]
        .into_iter()
        .find(|n| !n.is_empty())
        .unwrap_or("check");
    let url = [s("detailsUrl"), s("targetUrl")]
        .into_iter()
        .find(|u| u.starts_with("https://"));
    json!({"name": name.chars().take(120).collect::<String>(), "url": url})
}

/// The failed and the unfinished checks of a rollup, by the same rules as [`classify`].
pub fn checks(rollup: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let failed = |c: &Value| {
        matches!(
            s(c, "conclusion").as_str(),
            "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
        ) || matches!(s(c, "state").as_str(), "FAILURE" | "ERROR")
    };
    let pending = |c: &Value| {
        let status = s(c, "status");
        (!status.is_empty() && status != "COMPLETED")
            || matches!(s(c, "state").as_str(), "PENDING" | "EXPECTED")
    };
    let f = rollup.iter().filter(|c| failed(c)).map(check_of).collect();
    let p = rollup
        .iter()
        .filter(|c| !failed(c) && pending(c))
        .map(check_of)
        .collect();
    (f, p)
}

/// The CI state of an intent's repos (`detail["repos"]` after [`attach`]): any repo failing
/// fails, else any pending is pending, else any passing passes. Repos without a PR or CI (`ci`
/// null or `none`) do not count.
pub fn rollup(repos: &Value) -> Ci {
    let states: Vec<&str> = repos
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["ci"].as_str())
        .collect();
    if states.contains(&"fail") {
        Ci::Fail
    } else if states.contains(&"pending") {
        Ci::Pending
    } else if states.contains(&"pass") {
        Ci::Pass
    } else {
        Ci::None
    }
}

/// Why approving a deploy is an override (`detail` after [`attach`], with `release_decision`):
/// commits that are not pushed or have no pull request, CI failing or still running, or a
/// `not-ready` release decision. Empty when nothing stands in the way.
pub fn deploy_risks(detail: &Value) -> Vec<&'static str> {
    let mut risks = Vec::new();
    // A repo git could not read may have work: it counts like one with commits.
    let rows: Vec<&Value> = detail["repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["ahead"].as_u64().is_some_and(|n| n > 0) || r["git_error"].is_string())
        .collect();
    if rows.iter().any(|r| r["unpushed"] != 0) {
        risks.push("commits not pushed");
    }
    if rows.iter().any(|r| !r["pr_error"].is_null()) {
        risks.push("pull request status unknown");
    }
    if rows
        .iter()
        .any(|r| r["pr_error"].is_null() && r["pr"].is_null())
    {
        risks.push("no pull request");
    }
    match rollup(&detail["repos"]) {
        Ci::Fail => risks.push("CI failing"),
        Ci::Pending => risks.push("CI pending"),
        _ => {}
    }
    if detail["release_decision"] == "not-ready" {
        risks.push("release decision not-ready");
    }
    risks
}

/// The board's results per `(hub, slug@branch)`: at most one `gh` call per repo per `max_age`.
/// In memory only: a file cache could be written by an agent session to forge CI.
type Cache = HashMap<(PathBuf, String), (Instant, Value)>;
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

const GH_LIMIT: Duration = Duration::from_secs(10);

/// Drops the hub's cached PR reads, so the board sees a PR it just opened.
pub fn forget(hub: &Path) {
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(h, _), _| h != hub);
}

/// `{pr, ci, pr_error}` from one `gh pr list` answer.
fn row_of(out: &str) -> Value {
    let none = |e: Option<&str>| json!({"pr": null, "ci": null, "pr_error": e, "failed": [], "pending": []});
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(out) else {
        return none(Some("gh: unexpected pr list output"));
    };
    let Some(pr) = list.first() else {
        return none(None);
    };
    let url = pr["url"].as_str().unwrap_or_default();
    if !url.starts_with("https://github.com/") {
        return none(Some("gh returned a PR URL outside https://github.com/"));
    }
    let state = pr["state"].as_str().unwrap_or_default().to_lowercase();
    if !matches!(state.as_str(), "open" | "merged" | "closed") {
        return none(Some("gh returned an unknown PR state"));
    }
    let rollup = pr["statusCheckRollup"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let (failed, pending) = checks(rollup);
    let head = pr["headRefOid"]
        .as_str()
        .filter(|h| crate::extension::valid_base(h));
    json!({"pr": {"number": pr["number"], "url": url, "state": state, "head": head}, "ci": classify(rollup).as_str(), "pr_error": null,
           "failed": failed, "pending": pending})
}

/// `{pr, ci, pr_error}` for `slug@branch` from `gh` (or the cache when `max_age` allows).
fn read(
    hub: &Path,
    gh: &Path,
    env: &[(String, String)],
    slug: &str,
    branch: &str,
    max_age: Duration,
) -> Value {
    let key = (hub.to_path_buf(), format!("{slug}@{branch}"));
    if !max_age.is_zero() {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, v)) = cache.get(&key).filter(|(at, _)| at.elapsed() < max_age) {
            return v.clone();
        }
    }
    let args = [
        "pr",
        "list",
        "--repo",
        slug,
        "--head",
        branch,
        "--state",
        "all",
        "--limit",
        "1",
        "--json",
        "number,url,state,headRefOid,statusCheckRollup",
    ];
    let secrets: Vec<String> = env
        .iter()
        .filter(|(k, _)| k == "GH_TOKEN" || k == "GITHUB_TOKEN")
        .map(|(_, v)| v.clone())
        .collect();
    let failed = |e: &str| json!({"pr": null, "ci": null, "pr_error": util::mask_secrets(e.lines().next().unwrap_or("gh failed"), &secrets), "failed": [], "pending": []});
    let mut v = match github::gh_limited(gh, env, &args, GH_LIMIT) {
        Ok(o) if o.status.success() => row_of(&String::from_utf8_lossy(&o.stdout)),
        Ok(o) => failed(
            String::from_utf8_lossy(&o.stderr)
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("gh failed")
                .trim(),
        ),
        Err(e) => failed(&e),
    };
    // Stored with the cached value, so a cached answer keeps its real time.
    v["checked_at"] = json!(util::now_iso());
    if !max_age.is_zero() {
        CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, (Instant::now(), v.clone()));
    }
    v
}

/// The fields [`attach`] fills on each repo row.
pub const FIELDS: [&str; 6] = ["pr", "ci", "pr_error", "failed", "pending", "checked_at"];

/// The most characters of a failed job's log a note carries.
const LOG_MAX: usize = 1200;

/// `(run, job)` of a GitHub Actions job URL
/// (`https://github.com/<owner>/<repo>/actions/runs/<run>/job/<job>`), digits only.
pub fn run_job(url: &str) -> Option<(String, Option<String>)> {
    let rest = url.strip_prefix("https://github.com/")?;
    let mut parts = rest.split('/').skip(2);
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if parts.next()? != "actions" || parts.next()? != "runs" {
        return None;
    }
    let run = parts.next().filter(|r| digits(r))?.to_owned();
    let job = match (parts.next(), parts.next()) {
        (Some("job"), Some(j)) if digits(j) => Some(j.to_owned()),
        _ => None,
    };
    Some((run, job))
}

/// Drops ANSI color sequences (`ESC [ … letter`). `gh` prints ESC as the two characters `^[`,
/// so both forms are dropped.
fn strip_ansi(l: &str) -> String {
    let l = l.replace("^[[", "\u{1b}[");
    let mut out = String::with_capacity(l.len());
    let mut chars = l.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for n in chars.by_ref() {
                    if n.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// The telling lines of a `gh run view --log-failed` output: each line loses its
/// `<job>\t<step>\t<timestamp> ` prefix and its colors; lines that start like a failure, or
/// carry a test runner's `FAILED` or panic (and the next few after a panic), are kept; passing
/// tests (`… ok`, `… ignored`, `0 failed`) never are. Without any, the last 20 lines. At most [`LOG_MAX`] characters, from the start: the first failure tells
/// the most.
pub fn log_excerpt(log: &str) -> String {
    let strip = |l: &str| -> String {
        let l = l.rsplit('\t').next().unwrap_or(l);
        // `2026-12-20T09:59:01.1234567Z message`
        let l = match l.split_once(' ') {
            Some((ts, m)) if ts.len() >= 20 && ts.ends_with('Z') && ts.as_bytes()[4] == b'-' => m,
            _ => l,
        };
        strip_ansi(l)
    };
    let lines: Vec<String> = log.lines().map(strip).collect();
    let passing = |l: &str| {
        let t = l.trim_end();
        t.ends_with("... ok") || t.ends_with("... ignored") || t.contains(" 0 failed")
    };
    // A line tells of a failure by how it starts, or by a test runner's FAILED or panic; a word
    // inside a name (`thiserror`, `assert-json-diff`) or a step script's `::error::` does not.
    let hit = |l: &str| {
        let t = l.trim_start();
        let starts = [
            "error:",
            "error[",
            "Error:",
            "##[error]",
            "FAIL",
            "failures:",
            "---- ",
            "assertion",
            "left:",
            "right:",
            "AssertionError",
            "Caused by:",
        ];
        !passing(l)
            && !l.contains("::error::")
            && (starts.iter().any(|k| t.starts_with(k))
                || l.contains(" FAILED")
                || l.contains("panicked at"))
    };
    let mut keep = Vec::new();
    let mut after: u32 = 0;
    for l in &lines {
        if hit(l) {
            keep.push(l.clone());
            after = if l.contains("panicked") {
                4
            } else {
                after.saturating_sub(1)
            };
        } else if after > 0 && !passing(l) {
            keep.push(l.clone());
            after -= 1;
        }
    }
    if keep.is_empty() {
        keep = lines[lines.len().saturating_sub(20)..].to_vec();
    }
    let out = keep.join("\n");
    if out.chars().count() > LOG_MAX {
        format!("{}…", out.chars().take(LOG_MAX).collect::<String>())
    } else {
        out
    }
}

/// The failed log of one check (`gh run view <run> --repo <slug> [--job <job>] --log-failed`),
/// as [`log_excerpt`]; `None` when the check is not an Actions job or `gh` fails.
pub fn failed_log(gh: &Path, env: &[(String, String)], slug: &str, url: &str) -> Option<String> {
    let (run, job) = run_job(url)?;
    let mut args = vec!["run", "view", run.as_str(), "--repo", slug];
    if let Some(j) = job.as_deref() {
        args.extend(["--job", j]);
    }
    args.push("--log-failed");
    let o = github::gh_limited(gh, env, &args, Duration::from_secs(20)).ok()?;
    if !o.status.success() {
        return None;
    }
    let secrets: Vec<String> = env
        .iter()
        .filter(|(k, _)| k == "GH_TOKEN" || k == "GITHUB_TOKEN")
        .map(|(_, v)| v.clone())
        .collect();
    let text = log_excerpt(&String::from_utf8_lossy(&o.stdout));
    (!text.trim().is_empty()).then(|| util::mask_secrets(&text, &secrets))
}

/// The CI failure of an intent's repos (`detail` after [`attach`]) as
/// `{ci, repos: [{name, pr, failed: [{name, url, log}]}], note}`. `note` is a ready `back` note
/// for Build (at most 2000 characters), null when nothing failed. Reads at most one job log per
/// failed repo.
pub fn ci_failure(
    detail: &Value,
    hub: &Path,
    gh: &Path,
    env: Option<&[(String, String)]>,
) -> Value {
    let hub_repos = repos::load_hub(hub).unwrap_or_default();
    let mut out = Vec::new();
    let mut note =
        String::from("CI failed on the PR. Fix the failing checks, then report Build again.\n");
    for r in detail["repos"].as_array().into_iter().flatten() {
        if r["ci"] != "fail" {
            continue;
        }
        let name = r["name"].as_str().unwrap_or_default();
        let slug = hub_repos
            .iter()
            .find(|h| h.name == name)
            .map(|h| h.github.clone());
        let mut failed = Vec::new();
        let mut logged = false;
        for c in r["failed"].as_array().into_iter().flatten() {
            let url = c["url"].as_str();
            let log = match (logged, env, slug.as_deref(), url) {
                (false, Some(env), Some(slug), Some(url)) => failed_log(gh, env, slug, url),
                _ => None,
            };
            logged |= log.is_some();
            note += &format!(
                "\n- {name}: {} {}",
                c["name"].as_str().unwrap_or("check"),
                url.unwrap_or("")
            );
            if let Some(l) = &log {
                note += &format!("\n```\n{l}\n```");
            }
            failed.push(json!({"name": c["name"], "url": c["url"], "log": log}));
        }
        if let Some(pr) = r["pr"]["url"].as_str() {
            note += &format!("\n  PR: {pr}");
        }
        out.push(json!({"name": name, "pr": r["pr"], "failed": failed}));
    }
    let ci = rollup(&detail["repos"]);
    let note = (ci == Ci::Fail).then(|| {
        if note.chars().count() > 2000 {
            note.chars().take(1999).collect::<String>() + "…"
        } else {
            note
        }
    });
    json!({"ci": ci.as_str(), "repos": out, "note": note})
}

/// Fills [`FIELDS`] (`pr`, `ci`, `pr_error`, the `failed` and `pending` checks) of each `detail["repos"]` row (`name`, `branch`). `env` is the
/// hub's gh env, or its error (method B without a token: `"no token"`, and no `gh` runs).
pub fn attach(
    detail: &mut Value,
    hub: &Path,
    gh: &Path,
    env: Result<&[(String, String)], &str>,
    max_age: Duration,
) {
    let hub_repos = repos::load_hub(hub).unwrap_or_default();
    for row in detail["repos"].as_array_mut().into_iter().flatten() {
        let name = row["name"].as_str().unwrap_or_default();
        let branch = row["branch"].as_str().unwrap_or_default().to_owned();
        let v = match (hub_repos.iter().find(|r| r.name == name), env) {
            (None, _) => {
                json!({"pr": null, "ci": null, "pr_error": "repo not in hub", "checked_at": util::now_iso()})
            }
            (Some(_), Err(_)) => {
                json!({"pr": null, "ci": null, "pr_error": "no token", "checked_at": util::now_iso()})
            }
            (Some(r), Ok(env)) => read(hub, gh, env, &r.github, &branch, max_age),
        };
        for k in FIELDS {
            row[k] = match (k, &v[k]) {
                ("failed" | "pending", Value::Null) => json!([]),
                (_, x) => x.clone(),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_table() {
        let ok = json!({"status": "COMPLETED", "conclusion": "SUCCESS"});
        assert_eq!(classify(&[]), Ci::None);
        assert_eq!(classify(&[ok.clone(), ok.clone()]), Ci::Pass);
        assert_eq!(
            classify(&[
                ok.clone(),
                json!({"status": "IN_PROGRESS", "conclusion": ""})
            ]),
            Ci::Pending
        );
        assert_eq!(
            classify(&[
                ok.clone(),
                json!({"status": "COMPLETED", "conclusion": "FAILURE"}),
                json!({"status": "QUEUED"})
            ]),
            Ci::Fail
        );
        assert_eq!(classify(&[ok.clone(), json!({"state": "ERROR"})]), Ci::Fail);
        assert_eq!(
            classify(&[ok.clone(), json!({"state": "PENDING"})]),
            Ci::Pending
        );
        assert_eq!(classify(&[json!({"state": "SUCCESS"})]), Ci::Pass);
        for c in [
            "TIMED_OUT",
            "CANCELLED",
            "ACTION_REQUIRED",
            "STARTUP_FAILURE",
        ] {
            assert_eq!(
                classify(&[json!({"status": "COMPLETED", "conclusion": c})]),
                Ci::Fail,
                "{c}"
            );
        }
    }

    /// A URL that does not start with `https://github.com/` never becomes a link.
    #[test]
    fn row_rejects_non_github_url() {
        let pr = |url: &str| {
            format!(
                r#"[{{"number": 1, "url": "{url}", "state": "OPEN", "statusCheckRollup": []}}]"#
            )
        };
        for bad in [
            "javascript:alert(1)",
            "http://github.com/a/b/pull/1",
            "https://github.com.evil/a/pull/1",
            "https://evil.example/x",
        ] {
            let v = row_of(&pr(bad));
            assert_eq!(
                (&v["pr"], v["pr_error"].is_string()),
                (&Value::Null, true),
                "{bad}"
            );
        }
        let v = row_of(&pr("https://github.com/acme/a/pull/1"));
        assert_eq!(
            v,
            json!({"pr": {"number": 1, "url": "https://github.com/acme/a/pull/1", "state": "open", "head": null}, "ci": "none", "pr_error": null,
                   "failed": [], "pending": []})
        );
        assert!(row_of("not json")["pr_error"].is_string());
    }

    #[test]
    fn checks_name_failed_and_pending_with_safe_urls() {
        let rollup = [
            json!({"name": "rust", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": "https://github.com/a/b/actions/runs/1/job/2"}),
            json!({"context": "ci/legacy", "state": "ERROR", "targetUrl": "javascript:alert(1)"}),
            json!({"name": "js", "status": "IN_PROGRESS", "conclusion": ""}),
            json!({"name": "ok", "status": "COMPLETED", "conclusion": "SUCCESS"}),
        ];
        let (failed, pending) = checks(&rollup);
        assert_eq!(
            failed,
            [
                json!({"name": "rust", "url": "https://github.com/a/b/actions/runs/1/job/2"}),
                json!({"name": "ci/legacy", "url": null})
            ]
        );
        assert_eq!(pending, [json!({"name": "js", "url": null})]);
    }

    #[test]
    fn rollup_and_deploy_risks() {
        let repos = |cis: &[Value]| json!(cis.iter().map(|c| json!({"ci": c})).collect::<Vec<_>>());
        assert_eq!(rollup(&repos(&[Value::Null, json!("none")])), Ci::None);
        assert_eq!(rollup(&repos(&[json!("pass"), Value::Null])), Ci::Pass);
        assert_eq!(
            rollup(&repos(&[json!("pass"), json!("pending")])),
            Ci::Pending
        );
        assert_eq!(rollup(&repos(&[json!("pending"), json!("fail")])), Ci::Fail);
        assert_eq!(
            deploy_risks(
                &json!({"repos": repos(&[json!("fail")]), "release_decision": "not-ready"})
            ),
            ["CI failing", "release decision not-ready"]
        );
        assert_eq!(
            deploy_risks(
                &json!({"repos": repos(&[json!("pending")]), "release_decision": "ready"})
            ),
            ["CI pending"]
        );
        assert!(deploy_risks(&json!({"repos": [], "release_decision": null})).is_empty());
        let row = |unpushed: Value, pr: Value, error: Value| json!({"repos": [{"ahead": 2, "unpushed": unpushed, "pr": pr, "pr_error": error}]});
        let pr = json!({"state": "open"});
        assert!(deploy_risks(&row(json!(0), pr.clone(), Value::Null)).is_empty());
        assert_eq!(
            deploy_risks(&row(json!(1), Value::Null, Value::Null)),
            ["commits not pushed", "no pull request"]
        );
        assert_eq!(
            deploy_risks(&row(json!(0), Value::Null, json!("gh failed"))),
            ["pull request status unknown"]
        );
        // Nothing of its own: no PR is expected.
        let mut empty = row(json!(0), Value::Null, Value::Null);
        empty["repos"][0]["ahead"] = json!(0);
        assert!(deploy_risks(&empty).is_empty());
    }

    #[test]
    fn run_job_reads_actions_urls_only() {
        assert_eq!(
            run_job("https://github.com/acme/a/actions/runs/123/job/456"),
            Some(("123".into(), Some("456".into())))
        );
        assert_eq!(
            run_job("https://github.com/acme/a/actions/runs/123"),
            Some(("123".into(), None))
        );
        for bad in [
            "https://github.com/acme/a/runs/156094457467",
            "https://github.com/acme/a/actions/runs/12;rm/job/4",
            "https://dashboard.gitguardian.com",
            "http://github.com/acme/a/actions/runs/1/job/2",
        ] {
            assert_eq!(run_job(bad), None, "{bad}");
        }
        assert_eq!(
            run_job("https://github.com/acme/a/actions/runs/1/job/x"),
            Some(("1".into(), None))
        );
        assert_eq!(run_job("https://github.com/acme/a/actions/runs/1x"), None);
    }

    #[test]
    fn log_excerpt_keeps_failures_without_prefixes() {
        let log = "rust\tTest\t2026-12-20T09:59:01.1234567Z test result: ok. 70 passed; 0 failed\n\
                   rust\tTest\t2026-12-20T09:59:02.1234567Z test edit_post_ignores_unadvertised_fields ... FAILED\n\
                   rust\tTest\t2026-12-20T09:59:03.1234567Z thread 'edit_post' panicked at domain_mcp/tests/protocol.rs:1663:5:\n\
                   rust\tTest\t2026-12-20T09:59:03.1234567Z assertion `left == right` failed\n\
                   rust\tTest\t2026-12-20T09:59:03.1234567Z   left: 1\n\
                   rust\tTest\t2026-12-20T09:59:04.1234567Z unrelated noise\n";
        let e = log_excerpt(log);
        assert!(!e.contains("70 passed"), "{e}");
        assert!(
            e.starts_with("test edit_post_ignores_unadvertised_fields ... FAILED"),
            "{e}"
        );
        assert!(
            e.contains("panicked at domain_mcp/tests/protocol.rs:1663:5:"),
            "{e}"
        );
        assert!(e.contains("  left: 1"), "{e}");
        assert!(!e.contains("2026-12-20T"), "{e}");
        // Nothing telling: the last lines.
        assert_eq!(log_excerpt("a\nb"), "a\nb");
        let long = "error: x\n".repeat(500);
        let e = log_excerpt(&long);
        assert!(
            e.ends_with('…') && e.chars().count() == LOG_MAX + 1,
            "{}",
            e.len()
        );
    }

    /// A real Rust CI log: passing tests whose names say error or failed, colors, and a long
    /// tail. The failing test, its panic and its values survive; the passing tests do not.
    #[test]
    fn log_excerpt_skips_passing_tests_and_colors() {
        let p = "rust (apps/api)\tRun tests\t2026-12-20T09:59:01.1234567Z ";
        let mut log = String::new();
        for i in 0..40 {
            log += &format!(
                "{p}test handlers::storage::tests::error_messages_never_include_key_{i} ... ok\n"
            );
            log += &format!("{p}test handlers::category::tests::modify_testcase_failed_due_to_rowversion_{i} ... ok\n");
        }
        log += &format!("{p}^[[36;1m  printf '::error::install-action: %s\\n' \"$*\"^[[0m\n");
        for c in [
            "thiserror v2.0.18",
            "tracing-error v0.2.1",
            "assert-json-diff v2.0.2",
            "proc-macro-error2 v2.0.1",
        ] {
            log += &format!("{p}^[[1m^[[92m  Downloaded^[[0m {c}\n");
            log += &format!("{p}^[[1m^[[92m   Compiling^[[0m {c}\n");
        }
        log += &format!("{p}test edit_post_ignores_unadvertised_fields ... FAILED\n");
        log += &format!("{p}test slow_case ... ignored\n");
        log += &format!("{p}failures:\n");
        log += &format!("{p}---- edit_post_ignores_unadvertised_fields stdout ----\n");
        log += &format!("{p}thread 'edit_post_ignores_unadvertised_fields' panicked at domain_mcp/tests/protocol.rs:1663:5:\n");
        log += &format!("{p}assertion `left == right` failed\n");
        log += &format!("{p}  left: 2\n");
        log += &format!("{p} right: 1\n");
        log += &format!("{p}test result: FAILED. 35 passed; 1 failed; 0 ignored\n");
        log += &format!("{p}\u{1b}[1m\u{1b}[91merror\u{1b}[0m: 1 target failed:\n");
        log += &format!("{p}##[error]Process completed with exit code 101.\n");
        log += &format!(
            "{p}error: process didn't exit successfully: `cargo test {}` (exit status: 101)\n",
            "-x ".repeat(400)
        );
        let e = log_excerpt(&log);
        assert!(!e.contains("... ok") && !e.contains("slow_case"), "{e}");
        assert!(
            e.starts_with("test edit_post_ignores_unadvertised_fields ... FAILED"),
            "{e}"
        );
        for want in [
            "##[error]Process completed with exit code 101.",
            "panicked at domain_mcp/tests/protocol.rs:1663:5:",
            "  left: 2",
            " right: 1",
            "error: 1 target failed:",
        ] {
            assert!(e.contains(want), "{want}: {e}");
        }
        assert!(!e.contains('\u{1b}') && !e.contains("^["), "{e}");
        for noise in ["Downloaded", "Compiling", "::error::", "thiserror"] {
            assert!(!e.contains(noise), "{noise}: {e}");
        }
    }

    #[cfg(unix)]
    mod with_gh {
        use super::super::*;

        /// `(dir, gh, hub, detail)`: a hub with repos `a` (acme/a) and `b` (acme/b) and a detail
        /// whose frozen repos are `a`, `b` and `gone`.
        fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf, Value) {
            let (d, gh) = github::fake_gh(&format!("pr-{name}"));
            crate::hub::init(&d.join("home"), &d.join("hub"), Some("Hub")).unwrap();
            let hub = d.join("hub").canonicalize().unwrap();
            for n in ["a", "b"] {
                repos::add_hub(
                    &hub,
                    &json!({"name": n, "github": format!("acme/{n}"), "description": n}),
                    crate::audit::Via::Cli,
                )
                .unwrap();
            }
            let detail = json!({"repos": [{"name": "a", "branch": "aidlc/x"}, {"name": "b", "branch": "aidlc/x"}, {"name": "gone", "branch": "aidlc/x"}]});
            (d, gh, hub, detail)
        }

        fn env() -> Vec<(String, String)> {
            vec![("PATH".into(), "/usr/bin:/bin".into())]
        }

        fn pr_lists(d: &Path) -> usize {
            std::fs::read_to_string(d.join("gh.log"))
                .unwrap_or_default()
                .lines()
                .filter(|l| l.starts_with("pr list"))
                .count()
        }

        #[test]
        fn attach_no_pr_is_null() {
            let (d, gh, hub, mut detail) = setup("none");
            let pr = r#"[{"number": 12, "url": "https://github.com/acme/a/pull/12", "state": "OPEN", "statusCheckRollup": [{"status": "COMPLETED", "conclusion": "SUCCESS"}]}]"#;
            std::fs::write(d.join("gh.pr.acme-a"), pr).unwrap();
            attach(&mut detail, &hub, &gh, Ok(&env()), Duration::ZERO);
            let rows = detail["repos"].as_array().unwrap();
            assert_eq!(
                (
                    &rows[0]["pr"]["number"],
                    &rows[0]["pr"]["state"],
                    &rows[0]["ci"]
                ),
                (&json!(12), &json!("open"), &json!("pass"))
            );
            assert_eq!(
                (&rows[1]["pr"], &rows[1]["ci"], &rows[1]["pr_error"]),
                (&Value::Null, &Value::Null, &Value::Null)
            );
            assert_eq!(rows[2]["pr_error"], "repo not in hub");
            let log = std::fs::read_to_string(d.join("gh.log")).unwrap();
            assert!(log.contains("pr list --repo acme/a --head aidlc/x --state all --limit 1 --json number,url,state,headRefOid,statusCheckRollup"), "{log}");
        }

        #[test]
        fn attach_rejects_non_github_url() {
            let (d, gh, hub, mut detail) = setup("url");
            std::fs::write(d.join("gh.pr.acme-a"), r#"[{"number": 1, "url": "javascript:alert(1)", "state": "OPEN", "statusCheckRollup": []}]"#).unwrap();
            attach(&mut detail, &hub, &gh, Ok(&env()), Duration::ZERO);
            assert_eq!(detail["repos"][0]["pr"], Value::Null);
            assert!(detail["repos"][0]["pr_error"]
                .as_str()
                .unwrap()
                .contains("https://github.com/"));
        }

        #[test]
        fn attach_gh_failure_sets_error() {
            let (d, gh, hub, mut detail) = setup("fail");
            std::fs::write(d.join("gh.pr.fail"), "").unwrap();
            attach(&mut detail, &hub, &gh, Ok(&env()), Duration::ZERO);
            assert_eq!(
                (&detail["repos"][0]["pr"], &detail["repos"][0]["pr_error"]),
                (&Value::Null, &json!("fake: pr list failed"))
            );
        }

        #[test]
        fn attach_cache_respects_max_age() {
            let (d, gh, hub, detail) = setup("cache");
            for _ in 0..3 {
                attach(
                    &mut detail.clone(),
                    &hub,
                    &gh,
                    Ok(&env()),
                    Duration::from_secs(60),
                );
            }
            assert_eq!(pr_lists(&d), 2, "one gh call per repo within max_age");
            for _ in 0..2 {
                attach(&mut detail.clone(), &hub, &gh, Ok(&env()), Duration::ZERO);
            }
            assert_eq!(pr_lists(&d), 6, "max_age 0 always calls gh");
        }

        #[test]
        fn attach_lists_failed_checks_and_ci_failure_reads_one_log() {
            let (d, gh, hub, mut detail) = setup("cifail");
            let pr = r#"[{"number": 82, "url": "https://github.com/acme/a/pull/82", "state": "MERGED", "statusCheckRollup": [
                {"name": "rust", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": "https://github.com/acme/a/actions/runs/77/job/88"},
                {"name": "lint", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": "https://github.com/acme/a/actions/runs/77/job/89"},
                {"name": "js", "status": "COMPLETED", "conclusion": "SUCCESS"}]}]"#;
            std::fs::write(d.join("gh.pr.acme-a"), pr).unwrap();
            std::fs::write(
                d.join("gh.runlog"),
                "rust\tTest\t2026-12-20T09:59:02.1234567Z test edit_post ... FAILED\n",
            )
            .unwrap();
            attach(&mut detail, &hub, &gh, Ok(&env()), Duration::ZERO);
            let a = &detail["repos"][0];
            assert_eq!(
                (&a["ci"], &a["pr"]["state"]),
                (&json!("fail"), &json!("merged"))
            );
            assert_eq!(a["failed"].as_array().unwrap().len(), 2);
            assert_eq!(detail["repos"][1]["failed"], json!([]));
            let f = ci_failure(&detail, &hub, &gh, Some(&env()));
            assert_eq!(f["ci"], "fail");
            let note = f["note"].as_str().unwrap();
            assert!(
                note.contains("- a: rust https://github.com/acme/a/actions/runs/77/job/88"),
                "{note}"
            );
            assert!(note.contains("test edit_post ... FAILED"), "{note}");
            assert!(note.contains("- a: lint"), "{note}");
            assert!(
                note.contains("PR: https://github.com/acme/a/pull/82"),
                "{note}"
            );
            assert!(note.chars().count() <= 2000);
            let log = std::fs::read_to_string(d.join("gh.log")).unwrap();
            let views: Vec<&str> = log.lines().filter(|l| l.starts_with("run view")).collect();
            assert_eq!(
                views,
                ["run view 77 --repo acme/a --job 88 --log-failed"],
                "one log per repo"
            );
            // No failure: no note.
            std::fs::remove_file(d.join("gh.pr.acme-a")).unwrap();
            let mut clean = json!({"repos": [{"name": "a", "branch": "aidlc/x"}]});
            attach(&mut clean, &hub, &gh, Ok(&env()), Duration::ZERO);
            assert_eq!(
                ci_failure(&clean, &hub, &gh, Some(&env()))["note"],
                Value::Null
            );
        }

        #[test]
        fn attach_no_token_runs_no_gh() {
            let (d, gh, hub, mut detail) = setup("notoken");
            attach(
                &mut detail,
                &hub,
                &gh,
                Err("GitHub method B: no token"),
                Duration::ZERO,
            );
            assert_eq!(
                (
                    &detail["repos"][0]["pr_error"],
                    &detail["repos"][1]["pr_error"]
                ),
                (&json!("no token"), &json!("no token"))
            );
            assert!(!d.join("gh.log").exists(), "gh ran without a token");
        }
    }
}
