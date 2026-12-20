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
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(out) else {
        return json!({"pr": null, "ci": null, "pr_error": "gh: unexpected pr list output"});
    };
    let Some(pr) = list.first() else {
        return json!({"pr": null, "ci": null, "pr_error": null});
    };
    let url = pr["url"].as_str().unwrap_or_default();
    if !url.starts_with("https://github.com/") {
        return json!({"pr": null, "ci": null, "pr_error": "gh returned a PR URL outside https://github.com/"});
    }
    let state = pr["state"].as_str().unwrap_or_default().to_lowercase();
    if !matches!(state.as_str(), "open" | "merged" | "closed") {
        return json!({"pr": null, "ci": null, "pr_error": "gh returned an unknown PR state"});
    }
    let rollup = pr["statusCheckRollup"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    json!({"pr": {"number": pr["number"], "url": url, "state": state}, "ci": classify(rollup).as_str(), "pr_error": null})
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
        "number,url,state,statusCheckRollup",
    ];
    let secrets: Vec<String> = env
        .iter()
        .filter(|(k, _)| k == "GH_TOKEN" || k == "GITHUB_TOKEN")
        .map(|(_, v)| v.clone())
        .collect();
    let failed = |e: &str| json!({"pr": null, "ci": null, "pr_error": util::mask_secrets(e.lines().next().unwrap_or("gh failed"), &secrets)});
    let v = match github::gh_limited(gh, env, &args, GH_LIMIT) {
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
    if !max_age.is_zero() {
        CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, (Instant::now(), v.clone()));
    }
    v
}

/// Fills `pr`, `ci` and `pr_error` of each `detail["repos"]` row (`name`, `branch`). `env` is the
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
            (None, _) => json!({"pr": null, "ci": null, "pr_error": "repo not in hub"}),
            (Some(_), Err(_)) => json!({"pr": null, "ci": null, "pr_error": "no token"}),
            (Some(r), Ok(env)) => read(hub, gh, env, &r.github, &branch, max_age),
        };
        for k in ["pr", "ci", "pr_error"] {
            row[k] = v[k].clone();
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
            json!({"pr": {"number": 1, "url": "https://github.com/acme/a/pull/1", "state": "open"}, "ci": "none", "pr_error": null})
        );
        assert!(row_of("not json")["pr_error"].is_string());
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
            assert!(log.contains("pr list --repo acme/a --head aidlc/x --state all --limit 1 --json number,url,state,statusCheckRollup"), "{log}");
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
