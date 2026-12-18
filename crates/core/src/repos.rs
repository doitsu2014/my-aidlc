//! Related git repositories: `.dtech-aidlc/repos.json` → `{"repos": [{"name", "url"}]}`.
//! A missing file is an empty list. Invalid content is an error, never ignored.
//! `url` is stored and listed only; it is never fetched.
//! A hub's `repos.json` holds `{name, github, path?, default_branch?, description}` (`HubRepo`).
//! Its path check reads `.git/config` only: no process, no network.

use crate::audit::{self, Scope, Via};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repo {
    pub name: String,
    pub url: String,
}

pub fn path(root: &Path) -> PathBuf {
    root.join(".dtech-aidlc").join("repos.json")
}

/// Declared repos; a missing file is `[]`. Invalid content is an error, never ignored.
pub fn load(root: &Path) -> Result<Vec<Repo>, String> {
    let p = path(root);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read .dtech-aidlc/repos.json: {e}")),
    };
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&text) else {
        return Err(".dtech-aidlc/repos.json is not a JSON object".into());
    };
    let Some(Value::Array(items)) = obj.get("repos") else {
        return Err(".dtech-aidlc/repos.json: \"repos\" must be an array".into());
    };
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(o) = item.as_object() else {
            return Err(".dtech-aidlc/repos.json: each repo must be an object".into());
        };
        let name = o
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| ".dtech-aidlc/repos.json: repo \"name\" must be a string".to_string())?;
        let url = o
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| ".dtech-aidlc/repos.json: repo \"url\" must be a string".to_string())?;
        if name.is_empty() {
            return Err(".dtech-aidlc/repos.json: repo \"name\" must be non-empty".into());
        }
        if url.is_empty() {
            return Err(".dtech-aidlc/repos.json: repo \"url\" must be non-empty".into());
        }
        if !seen.insert(name.to_owned()) {
            return Err(format!(".dtech-aidlc/repos.json: duplicate name {name}"));
        }
        out.push(Repo {
            name: name.to_owned(),
            url: url.to_owned(),
        });
    }
    Ok(out)
}

/// JSON array of `{name, url}`.
pub fn list(root: &Path) -> Result<Value, String> {
    let rows = load(root)?
        .into_iter()
        .map(|r| json!({"name": r.name, "url": r.url}))
        .collect();
    Ok(Value::Array(rows))
}

/// One repo of a hub's `repos.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubRepo {
    pub name: String,
    pub github: String,
    pub path: Option<String>,
    pub default_branch: Option<String>,
    pub description: String,
    /// `push`, `read-only` or `not-found` once Check access ran; `None` is "not-checked".
    pub access: Option<String>,
}

impl HubRepo {
    /// The stored shape: optional fields are left out when unset.
    fn to_json(&self) -> Value {
        let mut v =
            json!({"name": self.name, "github": self.github, "description": self.description});
        if let Some(p) = &self.path {
            v["path"] = json!(p);
        }
        if let Some(b) = &self.default_branch {
            v["default_branch"] = json!(b);
        }
        if let Some(a) = &self.access {
            v["access"] = json!(a);
        }
        v
    }
}

/// `owner/repo` from `owner/repo`, `http(s)://github.com/o/r[.git][/]`, `git@github.com:o/r[.git]`
/// or `ssh://git@github.com/o/r[.git]`, as written. Callers compare case-insensitively.
pub fn github_slug(s: &str) -> Option<String> {
    let prefixes = [
        "https://github.com/",
        "http://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ];
    let slug = match prefixes.iter().find_map(|p| s.strip_prefix(p)) {
        Some(rest) => {
            let rest = rest.strip_suffix('/').unwrap_or(rest);
            rest.strip_suffix(".git").unwrap_or(rest)
        }
        None if !s.contains(':') && !s.contains('@') => s,
        None => return None,
    };
    let (owner, repo) = slug.split_once('/')?;
    let owner_ok = (1..=39).contains(&owner.len())
        && !owner.starts_with('-')
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let repo_ok = (1..=100).contains(&repo.len())
        && repo != "."
        && repo != ".."
        && repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    (owner_ok && repo_ok).then(|| slug.to_owned())
}

/// The `url` of `[remote "origin"]` in `<path>/.git/config`.
pub fn origin_of(path: &Path) -> Result<String, String> {
    // ponytail: ignores include.path and url.insteadOf; switch to git config --get if users report false mismatches
    let p = path.join(".git").join("config");
    let text =
        std::fs::read_to_string(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
    let mut in_origin = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_origin = line == r#"[remote "origin"]"#;
        } else if in_origin {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == "url" {
                    return Ok(v.trim().to_owned());
                }
            }
        }
    }
    Err("no origin remote".into())
}

pub const EMPTY_HUB: &str = "this hub has no repos. Add a repo in Settings → Repos (dtech-aidlc-web, then Settings) before Design: Design needs at least one affected repo.";
pub const REPOS_HINT: &str = "Fix the hub's repo list in Settings → Repos.";

/// `Some(EMPTY_HUB)` for a hub whose repos.json has no repo; `None` in Mode 1, with repos, or
/// on a read error (the warning is advice, never a failure).
pub fn empty_hub_warning(root: &Path) -> Option<&'static str> {
    let hub = crate::config::hub_mode(root) == Ok(true);
    (hub && load_hub(root).is_ok_and(|v| v.is_empty())).then_some(EMPTY_HUB)
}

/// A hub's repos. Old `{name, url}` entries with a GitHub url read as `github` with an empty description.
pub fn load_hub(root: &Path) -> Result<Vec<HubRepo>, String> {
    let text = match std::fs::read_to_string(path(root)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read .dtech-aidlc/repos.json: {e}")),
    };
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&text) else {
        return Err(".dtech-aidlc/repos.json is not a JSON object".into());
    };
    let Some(Value::Array(items)) = obj.get("repos") else {
        return Err(".dtech-aidlc/repos.json: \"repos\" must be an array".into());
    };
    let mut out: Vec<HubRepo> = Vec::with_capacity(items.len());
    for item in items {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| crate::util::valid_id(n));
        let Some(name) = name else {
            return Err(format!(
                "repos.json: invalid repo name {}",
                item.get("name").unwrap_or(&Value::Null)
            ));
        };
        let opt = |k: &str| -> Result<Option<String>, String> {
            match item.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => Err(format!("repos.json: {name}: {k} must be a string")),
            }
        };
        let github = match (opt("github")?, opt("url")?) {
            (Some(g), _) => {
                github_slug(&g).ok_or(format!("repos.json: {name}: invalid github {g}"))?
            }
            (None, Some(u)) => github_slug(&u).ok_or(format!(
                "repos.json: {name}: url {u} is not a GitHub repository; hubs need owner/repo"
            ))?,
            (None, None) => return Err(format!("repos.json: {name}: github is required")),
        };
        if out.iter().any(|r| r.name == name) {
            return Err(format!("repos.json: duplicate name {name}"));
        }
        if out.iter().any(|r| r.github.eq_ignore_ascii_case(&github)) {
            return Err(format!("repos.json: duplicate github {github}"));
        }
        out.push(HubRepo {
            name: name.to_owned(),
            github,
            path: opt("path")?,
            default_branch: opt("default_branch")?,
            description: opt("description")?.unwrap_or_default(),
            access: opt("access")?,
        });
    }
    Ok(out)
}

/// `[{name, github, path, default_branch, description, access}]`; unchecked access is `not-checked`.
pub fn list_hub(root: &Path) -> Result<Value, String> {
    let rows = load_hub(root)?
        .into_iter()
        .map(|r| {
            json!({"name": r.name, "github": r.github, "path": r.path, "default_branch": r.default_branch,
                   "description": r.description, "access": r.access.as_deref().unwrap_or("not-checked")})
        })
        .collect();
    Ok(Value::Array(rows))
}

/// Validates one repo for a write; `skip` is the entry being edited. Err is `(400, field)`.
fn validated(
    list: &[HubRepo],
    repo: &Value,
    skip: Option<&str>,
) -> Result<HubRepo, (u16, &'static str)> {
    const KEYS: [&str; 5] = ["name", "github", "path", "default_branch", "description"];
    let Some(o) = repo
        .as_object()
        .filter(|o| o.keys().all(|k| KEYS.contains(&k.as_str())))
    else {
        return Err((400, "bad_request"));
    };
    let s = |k: &'static str| o.get(k).and_then(Value::as_str).ok_or((400, k));
    let opt = |k: &'static str| match o.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(v)) => Ok(Some(v.as_str())),
        Some(_) => Err((400, k)),
    };
    let others = || list.iter().filter(|r| Some(r.name.as_str()) != skip);
    let name = s("name")?;
    if !crate::util::valid_id(name) || others().any(|r| r.name == name) {
        return Err((400, "name"));
    }
    let github = github_slug(s("github")?).ok_or((400, "github"))?;
    if others().any(|r| r.github.eq_ignore_ascii_case(&github)) {
        return Err((400, "github"));
    }
    let branch = opt("default_branch")?;
    if let Some(b) = branch {
        let ok = (1..=100).contains(&b.len())
            && !b.contains("..")
            && b.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'/' | b'-'));
        if !ok {
            return Err((400, "default_branch"));
        }
    }
    let description = s("description")?;
    if description.trim().is_empty() || description.chars().count() > 500 {
        return Err((400, "description"));
    }
    let path = match opt("path")? {
        None => None,
        Some(p) => {
            let full = match (p.strip_prefix("~/"), std::env::var_os("HOME")) {
                (Some(rest), Some(h)) => PathBuf::from(h).join(rest),
                _ => PathBuf::from(p),
            };
            // A `.git` file (worktree, submodule) fails here too: point path at the main clone.
            let origin_ok = full.is_absolute()
                && full.join(".git").is_dir()
                && origin_of(&full)
                    .ok()
                    .and_then(|u| github_slug(&u))
                    .is_some_and(|o| o.eq_ignore_ascii_case(&github));
            if !origin_ok {
                return Err((400, "path"));
            }
            Some(full.to_string_lossy().into_owned())
        }
    };
    Ok(HubRepo {
        name: name.to_owned(),
        github,
        path,
        default_branch: branch.map(str::to_owned),
        description: description.to_owned(),
        access: None,
    })
}

fn load_for_write(root: &Path) -> Result<Vec<HubRepo>, (u16, &'static str)> {
    load_hub(root).map_err(|_| (500, "repos_unavailable"))
}

fn write_hub(root: &Path, list: &[HubRepo]) -> Result<(), (u16, &'static str)> {
    let rows: Vec<Value> = list.iter().map(HubRepo::to_json).collect();
    let text = serde_json::to_string_pretty(&json!({"repos": rows})).expect("json") + "\n";
    crate::util::write_atomic(&path(root), &text).map_err(|_| (500, "repos_unavailable"))
}

/// Records `(name, old, new)` in the hub's audit when something changed.
fn audit_row(root: &Path, old: &Value, new: &Value, via: Via) {
    if old != new {
        let key = new
            .get("name")
            .or_else(|| old.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        audit::record(
            Scope::Hub(root),
            "repos",
            &[(key, old.clone(), new.clone())],
            via,
        );
    }
}

/// Adds a repo; returns `(null, new)`.
pub fn add_hub(root: &Path, repo: &Value, via: Via) -> Result<(Value, Value), (u16, &'static str)> {
    let mut list = load_for_write(root)?;
    let r = validated(&list, repo, None)?;
    let new = r.to_json();
    list.push(r);
    write_hub(root, &list)?;
    audit_row(root, &Value::Null, &new, via);
    Ok((Value::Null, new))
}

/// Replaces the repo named `name`; returns `(old, new)`.
pub fn edit_hub(
    root: &Path,
    name: &str,
    repo: &Value,
    via: Via,
) -> Result<(Value, Value), (u16, &'static str)> {
    let mut list = load_for_write(root)?;
    let i = list
        .iter()
        .position(|r| r.name == name)
        .ok_or((404, "no_repo"))?;
    let mut r = validated(&list, repo, Some(name))?;
    if r.github == list[i].github {
        r.access = list[i].access.clone();
    }
    let (old, new) = (list[i].to_json(), r.to_json());
    list[i] = r;
    write_hub(root, &list)?;
    audit_row(root, &old, &new, via);
    Ok((old, new))
}

/// Removes the repo named `name`; returns `(old, null)`.
pub fn delete_hub(
    root: &Path,
    name: &str,
    via: Via,
) -> Result<(Value, Value), (u16, &'static str)> {
    let mut list = load_for_write(root)?;
    let i = list
        .iter()
        .position(|r| r.name == name)
        .ok_or((404, "no_repo"))?;
    let old = list.remove(i).to_json();
    write_hub(root, &list)?;
    audit_row(root, &old, &Value::Null, via);
    Ok((old, Value::Null))
}

/// One row of a spec's `## Affected repos` table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Affected {
    pub name: String,
    pub why: String,
    pub deploy_order: u32,
}

/// Parses the first table under `## Affected repos` and checks it against the hub's repos.
pub fn affected(spec_text: &str, repos: &[HubRepo]) -> Result<Vec<Affected>, String> {
    let mut lines = spec_text.lines();
    if !lines.by_ref().any(|l| l.trim_end() == "## Affected repos") {
        return Err("missing section Affected repos".into());
    }
    let rows = lines
        .take_while(|l| !l.starts_with("## "))
        .skip_while(|l| !l.trim_start().starts_with('|'))
        .take_while(|l| l.trim_start().starts_with('|'))
        .skip(1) // header
        .filter(|l| !l.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')));
    let mut out: Vec<Affected> = Vec::new();
    for row in rows {
        let cells: Vec<String> = row
            .trim()
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().replace('`', ""))
            .collect();
        let cell = |i: usize| cells.get(i).map(String::as_str).unwrap_or("");
        let name = cell(0);
        let Some(repo) = repos.iter().find(|r| r.name == name) else {
            return Err(format!("unknown repo {name}"));
        };
        if out.iter().any(|a| a.name == name) {
            return Err(format!("duplicate repo {name}"));
        }
        if cell(1).is_empty() {
            return Err(format!("repo {name}: Why is empty"));
        }
        let order = cell(2).parse::<u32>().ok().filter(|n| *n >= 1);
        let Some(deploy_order) = order else {
            return Err(format!("repo {name}: bad Deploy order {}", cell(2)));
        };
        if let Some(a @ ("read-only" | "not-found")) = repo.access.as_deref() {
            return Err(format!(
                "repo {name}: access is {a}; fix access and run Check access, or drop it"
            ));
        }
        out.push(Affected {
            name: name.to_owned(),
            why: cell(1).to_owned(),
            deploy_order,
        });
    }
    if out.is_empty() {
        return Err("at least one repo".into());
    }
    Ok(out)
}

pub use crate::audit::Change;

/// Stores a checked access value and fills an unset default branch. Returns the changes
/// as `(<name>.access | <name>.default_branch, old, new)`; nothing is written when none.
pub fn set_access(
    root: &Path,
    name: &str,
    access: &str,
    default_branch: Option<&str>,
) -> Result<Vec<Change>, (u16, &'static str)> {
    let mut list = load_for_write(root)?;
    let r = list
        .iter_mut()
        .find(|r| r.name == name)
        .ok_or((404, "no_repo"))?;
    let mut changes = Vec::new();
    if r.access.as_deref() != Some(access) {
        changes.push((format!("{name}.access"), json!(r.access), json!(access)));
        r.access = Some(access.to_owned());
    }
    if let (None, Some(b)) = (&r.default_branch, default_branch) {
        changes.push((format!("{name}.default_branch"), Value::Null, json!(b)));
        r.default_branch = Some(b.to_owned());
    }
    if !changes.is_empty() {
        write_hub(root, &list)?;
    }
    Ok(changes)
}

/// Check access: asks `gh` (under the hub's method env) for repo `name`'s access, stores it
/// with `set_access` and audits each change. Errors: `(404, "")` no such repo, `(409, message)`
/// method B without a token (no gh runs), `(502, gh's message)`, `(503, "")` settings
/// unavailable. An empty message means the status says it all.
pub fn check(
    hub: &Path,
    home: &Path,
    base_env: &[(String, String)],
    kc: &crate::keychain::Keychain,
    gh: &Path,
    name: &str,
    via: Via,
) -> Result<Vec<Change>, (u16, String)> {
    let list = load_hub(hub).map_err(|_| (503, String::new()))?;
    let repo = list
        .iter()
        .find(|r| r.name == name)
        .ok_or((404, String::new()))?;
    let env = crate::github::hub_env(hub, home, base_env, kc).map_err(|e| (409, e))?;
    let (access, branch) =
        crate::github::check_access(gh, &env, &repo.github).map_err(|e| (502, e))?;
    let changes = set_access(hub, name, &access, branch.as_deref())
        .map_err(|(status, _)| (if status == 404 { 404 } else { 503 }, String::new()))?;
    audit::record(Scope::Hub(hub), "repos", &changes, via);
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("dtech-aidlc-repos-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".dtech-aidlc")).unwrap();
        d.canonicalize().unwrap()
    }

    /// A folder that looks like a clone of `origin`.
    fn clone_of(dir: &Path, origin: &str) {
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        let cfg = format!("[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = git@github.com:x/y.git\n[remote \"origin\"]\n\turl = {origin}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n");
        std::fs::write(dir.join(".git").join("config"), cfg).unwrap();
    }

    #[test]
    fn github_slug_table() {
        for (s, want) in [
            ("acme/pay", "acme/pay"),
            ("https://github.com/Acme/pay.git", "Acme/pay"),
            ("https://github.com/acme/pay/", "acme/pay"),
            ("http://github.com/acme/pay", "acme/pay"),
            ("git@github.com:acme/pay.git", "acme/pay"),
            ("git@github.com:acme/pay", "acme/pay"),
            ("ssh://git@github.com/acme/my.repo_1.git", "acme/my.repo_1"),
        ] {
            assert_eq!(github_slug(s).as_deref(), Some(want), "{s}");
        }
        let long_owner = format!("{}/r", "a".repeat(40));
        let long_repo = format!("o/{}", "r".repeat(101));
        for s in [
            "acme",
            "-x/y",
            "a/b/c",
            "acme/",
            "/pay",
            "acme/.",
            "acme/..",
            "ac_me/pay",
            "acme/p ay",
            "https://gitlab.com/x/b",
            "git@gitlab.com:x/b.git",
            "file:///x/y",
            &long_owner,
            &long_repo,
        ] {
            assert_eq!(github_slug(s), None, "{s}");
        }
    }

    #[test]
    fn load_hub_converts_old_shape() {
        let root = tmp("old");
        std::fs::write(
            path(&root),
            r#"{"repos":[{"name":"a","url":"https://github.com/acme/a.git"}]}"#,
        )
        .unwrap();
        let l = load_hub(&root).unwrap();
        assert_eq!(
            (l[0].github.as_str(), l[0].description.as_str()),
            ("acme/a", "")
        );
        assert_eq!(list_hub(&root).unwrap()[0]["access"], "not-checked");
        std::fs::write(
            path(&root),
            r#"{"repos":[{"name":"b","url":"https://gitlab.com/x/b"}]}"#,
        )
        .unwrap();
        let e = load_hub(&root).unwrap_err();
        assert!(
            e.contains("not a GitHub repository") && e.contains("repos.json: b:"),
            "{e}"
        );
    }

    #[test]
    fn add_hub_field_table() {
        let root = tmp("add");
        let ok = json!({"name": "pay", "github": "acme/pay", "description": "Payments"});
        assert_eq!(add_hub(&root, &ok, Via::Cli), Ok((Value::Null, ok.clone())));
        let with = |k: &str, v: Value| {
            let mut x = json!({"name": "two", "github": "acme/two", "description": "d"});
            x[k] = v;
            x
        };
        let before = std::fs::read(path(&root)).unwrap();
        for (body, field) in [
            (with("github", json!("acme")), "github"),
            (with("github", json!("-x/y")), "github"),
            (with("github", json!("ACME/Pay")), "github"),
            (with("name", json!("pay")), "name"),
            (with("name", json!("Bad Name")), "name"),
            (with("path", json!("/no/such/dir/x")), "path"),
            (with("path", json!("relative/dir")), "path"),
            (with("description", json!("")), "description"),
            (with("description", json!("x".repeat(501))), "description"),
            (with("default_branch", json!("a..b")), "default_branch"),
            (with("default_branch", json!("a b")), "default_branch"),
            (with("extra", json!(1)), "bad_request"),
            (json!([]), "bad_request"),
        ] {
            assert_eq!(add_hub(&root, &body, Via::Cli), Err((400, field)), "{body}");
        }
        assert_eq!(std::fs::read(path(&root)).unwrap(), before);
        let (old, new) = edit_hub(
            &root,
            "pay",
            &with("default_branch", json!("release/1.x")),
            Via::Cli,
        )
        .unwrap();
        assert_eq!(
            (old, new["default_branch"].clone()),
            (ok, json!("release/1.x"))
        );
        assert_eq!(
            edit_hub(&root, "nope", &with("name", json!("z")), Via::Cli),
            Err((404, "no_repo"))
        );
        assert_eq!(delete_hub(&root, "nope", Via::Cli), Err((404, "no_repo")));
        assert_eq!(delete_hub(&root, "two", Via::Cli).unwrap().1, Value::Null);
        assert_eq!(list_hub(&root).unwrap(), json!([]));
        let text = std::fs::read_to_string(path(&root)).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"repos": []})
        );
    }

    #[test]
    fn path_check_reads_git_config() {
        let root = tmp("path");
        let dir = root.join("clone");
        clone_of(&dir, "git@github.com:Acme/Pay.git");
        assert_eq!(
            origin_of(&dir).as_deref(),
            Ok("git@github.com:Acme/Pay.git")
        );
        let body = |gh: &str, name: &str| json!({"name": name, "github": gh, "description": "d", "path": dir.to_str().unwrap()});
        assert_eq!(
            add_hub(&root, &body("acme/other", "o"), Via::Cli),
            Err((400, "path"))
        );
        let (_, new) = add_hub(&root, &body("acme/pay", "pay"), Via::Cli).unwrap();
        assert_eq!(new["path"], dir.to_str().unwrap());
        let wt = root.join("worktree");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), "gitdir: /x\n").unwrap();
        let mut b = body("acme/wt", "wt");
        b["path"] = json!(wt.to_str().unwrap());
        assert_eq!(add_hub(&root, &b, Via::Cli), Err((400, "path")));
        let none = root.join("noorigin");
        std::fs::create_dir_all(none.join(".git")).unwrap();
        std::fs::write(none.join(".git").join("config"), "[core]\n\tbare = false\n").unwrap();
        assert!(origin_of(&none).unwrap_err().contains("no origin"));
    }

    fn hub_repo(name: &str, access: Option<&str>) -> HubRepo {
        HubRepo {
            name: name.into(),
            github: format!("acme/{name}"),
            path: None,
            default_branch: None,
            description: "d".into(),
            access: access.map(str::to_owned),
        }
    }

    #[test]
    fn affected_table() {
        let repos = [
            hub_repo("a", None),
            hub_repo("b", Some("push")),
            hub_repo("ro", Some("read-only")),
            hub_repo("nf", Some("not-found")),
            hub_repo("nc", Some("not-checked")),
        ];
        let spec = |rows: &str| {
            format!(
                "# S\n\n## Why\nx\n\n{}{rows}\n## Next\n| x | y | 1 |\n",
                crate::stages::HUB_SPEC_SECTION
            )
        };
        let err = |text: &str| affected(text, &repos).unwrap_err();
        assert_eq!(err("# S\n## Why\nx\n"), "missing section Affected repos");
        assert_eq!(err(&spec("")), "at least one repo");
        assert_eq!(err(&spec("| ghost | w | 1 |\n")), "unknown repo ghost");
        assert_eq!(
            err(&spec("| a | w | 1 |\n| a | w | 2 |\n")),
            "duplicate repo a"
        );
        assert_eq!(err(&spec("| a |  | 1 |\n")), "repo a: Why is empty");
        assert_eq!(err(&spec("| a | w | x |\n")), "repo a: bad Deploy order x");
        assert_eq!(err(&spec("| a | w | 0 |\n")), "repo a: bad Deploy order 0");
        assert_eq!(
            err(&spec("| ro | w | 1 |\n")),
            "repo ro: access is read-only; fix access and run Check access, or drop it"
        );
        assert_eq!(
            err(&spec("| nf | w | 1 |\n")),
            "repo nf: access is not-found; fix access and run Check access, or drop it"
        );
        let ok = affected(&spec("| `a` | api change | 2 |\n| b | ui | 1 |\n| nc | docs | 1 |\n\nLeft out hinted repo c: not needed.\n"), &repos).unwrap();
        let got: Vec<_> = ok
            .iter()
            .map(|a| (a.name.as_str(), a.why.as_str(), a.deploy_order))
            .collect();
        assert_eq!(
            got,
            [("a", "api change", 2), ("b", "ui", 1), ("nc", "docs", 1)]
        );
    }

    #[test]
    fn access_kept_on_edit_dropped_on_github_change() {
        let root = tmp("access");
        add_hub(
            &root,
            &json!({"name": "a", "github": "acme/a", "description": "d"}),
            Via::Cli,
        )
        .unwrap();
        assert_eq!(set_access(&root, "a", "push", None).unwrap().len(), 1);
        edit_hub(
            &root,
            "a",
            &json!({"name": "a", "github": "acme/a", "description": "d2"}),
            Via::Cli,
        )
        .unwrap();
        assert_eq!(list_hub(&root).unwrap()[0]["access"], "push");
        edit_hub(
            &root,
            "a",
            &json!({"name": "a", "github": "acme/z", "description": "d2"}),
            Via::Cli,
        )
        .unwrap();
        assert_eq!(list_hub(&root).unwrap()[0]["access"], "not-checked");
        let with_access =
            json!({"name": "b", "github": "acme/b", "description": "d", "access": "push"});
        assert_eq!(
            add_hub(&root, &with_access, Via::Cli),
            Err((400, "bad_request"))
        );
    }

    #[test]
    fn set_access_changes_and_fills_branch() {
        let root = tmp("setaccess");
        assert_eq!(set_access(&root, "a", "push", None), Err((404, "no_repo")));
        add_hub(
            &root,
            &json!({"name": "a", "github": "acme/a", "description": "d"}),
            Via::Cli,
        )
        .unwrap();
        let c = set_access(&root, "a", "read-only", Some("main")).unwrap();
        assert_eq!(
            c,
            vec![
                ("a.access".to_owned(), Value::Null, json!("read-only")),
                ("a.default_branch".to_owned(), Value::Null, json!("main")),
            ]
        );
        let before = std::fs::metadata(path(&root)).unwrap().modified().unwrap();
        assert_eq!(
            set_access(&root, "a", "read-only", Some("dev")).unwrap(),
            vec![]
        );
        assert_eq!(
            std::fs::metadata(path(&root)).unwrap().modified().unwrap(),
            before
        );
        let c = set_access(&root, "a", "push", Some("dev")).unwrap();
        assert_eq!(
            c,
            vec![("a.access".to_owned(), json!("read-only"), json!("push"))]
        );
        let r = &load_hub(&root).unwrap()[0];
        assert_eq!(
            (r.access.as_deref(), r.default_branch.as_deref()),
            (Some("push"), Some("main"))
        );
    }

    /// P3b AC17: Check access stores `push` and the default branch and audits each change;
    /// method B without a token is 409 and runs no gh.
    #[cfg(unix)]
    #[test]
    fn repos_check_push_and_no_token() {
        use crate::keychain::Keychain;
        let (d, gh) = crate::github::fake_gh("repos-check");
        let home = d.join("home");
        crate::hub::init(&home, &d.join("hub"), Some("Hub")).unwrap();
        let hub = d.join("hub").canonicalize().unwrap();
        add_hub(
            &hub,
            &json!({"name": "a", "github": "acme/a", "description": "A"}),
            Via::Cli,
        )
        .unwrap();
        let audit = hub.join(".dtech-aidlc/settings-audit.jsonl");
        let before = std::fs::read_to_string(&audit).unwrap().lines().count();
        let kc = Keychain::Fake(d.join("kc"));
        let env = vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())];
        let changes = check(&hub, &home, &env, &kc, &gh, "a", Via::Cli).unwrap();
        assert_eq!(
            changes,
            vec![
                ("a.access".to_owned(), Value::Null, json!("push")),
                ("a.default_branch".to_owned(), Value::Null, json!("main"))
            ]
        );
        let row = &list_hub(&hub).unwrap()[0];
        assert_eq!(
            (&row["access"], &row["default_branch"]),
            (&json!("push"), &json!("main"))
        );
        assert_eq!(
            std::fs::read_to_string(&audit).unwrap().lines().count(),
            before + changes.len()
        );
        assert_eq!(
            check(&hub, &home, &env, &kc, &gh, "nope", Via::Cli),
            Err((404, String::new()))
        );
        std::fs::remove_file(d.join("gh.log")).unwrap();
        crate::github::set_method(&hub, "B", Via::Cli).unwrap();
        let (status, message) = check(&hub, &home, &env, &kc, &gh, "a", Via::Cli).unwrap_err();
        assert_eq!(status, 409, "{message}");
        assert!(!d.join("gh.log").exists(), "gh ran without a token");
    }
}
