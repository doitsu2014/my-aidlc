//! Related git repositories: `.dtech-aidlc/repos.json` → `{"repos": [{"name", "url"}]}`.
//! A missing file is an empty list. Invalid content is an error, never ignored.
//! `url` is stored and listed only; it is never fetched.
//! A hub's `repos.json` holds `{name, github, path?, default_branch?, description}` (`HubRepo`).
//! Its path check reads `.git/config` only: no process, no network.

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
}

impl HubRepo {
    /// The stored shape: optional fields are left out when unset.
    fn to_json(&self) -> Value {
        let mut v = json!({"name": self.name, "github": self.github, "description": self.description});
        if let Some(p) = &self.path {
            v["path"] = json!(p);
        }
        if let Some(b) = &self.default_branch {
            v["default_branch"] = json!(b);
        }
        v
    }
}

/// `owner/repo` from `owner/repo`, `http(s)://github.com/o/r[.git][/]`, `git@github.com:o/r[.git]`
/// or `ssh://git@github.com/o/r[.git]`, as written. Callers compare case-insensitively.
pub fn github_slug(s: &str) -> Option<String> {
    let prefixes = ["https://github.com/", "http://github.com/", "git@github.com:", "ssh://git@github.com/"];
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
        && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let repo_ok = (1..=100).contains(&repo.len())
        && repo != "."
        && repo != ".."
        && repo.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    (owner_ok && repo_ok).then(|| slug.to_owned())
}

/// The `url` of `[remote "origin"]` in `<path>/.git/config`.
pub fn origin_of(path: &Path) -> Result<String, String> {
    // ponytail: ignores include.path and url.insteadOf; switch to git config --get if users report false mismatches
    let p = path.join(".git").join("config");
    let text = std::fs::read_to_string(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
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
        let name = item.get("name").and_then(Value::as_str).filter(|n| crate::util::valid_id(n));
        let Some(name) = name else {
            return Err(format!("repos.json: invalid repo name {}", item.get("name").unwrap_or(&Value::Null)));
        };
        let opt = |k: &str| -> Result<Option<String>, String> {
            match item.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => Err(format!("repos.json: {name}: {k} must be a string")),
            }
        };
        let github = match (opt("github")?, opt("url")?) {
            (Some(g), _) => github_slug(&g).ok_or(format!("repos.json: {name}: invalid github {g}"))?,
            (None, Some(u)) => github_slug(&u)
                .ok_or(format!("repos.json: {name}: url {u} is not a GitHub repository; hubs need owner/repo"))?,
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
        });
    }
    Ok(out)
}

/// `[{name, github, path, default_branch, description, access}]`; access is not checked in P2a.
pub fn list_hub(root: &Path) -> Result<Value, String> {
    let rows = load_hub(root)?
        .into_iter()
        .map(|r| {
            json!({"name": r.name, "github": r.github, "path": r.path, "default_branch": r.default_branch,
                   "description": r.description, "access": "not checked"})
        })
        .collect();
    Ok(Value::Array(rows))
}

/// Validates one repo for a write; `skip` is the entry being edited. Err is `(400, field)`.
fn check(list: &[HubRepo], repo: &Value, skip: Option<&str>) -> Result<HubRepo, (u16, &'static str)> {
    const KEYS: [&str; 5] = ["name", "github", "path", "default_branch", "description"];
    let Some(o) = repo.as_object().filter(|o| o.keys().all(|k| KEYS.contains(&k.as_str()))) else {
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
            && b.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'/' | b'-'));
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
                && origin_of(&full).ok().and_then(|u| github_slug(&u)).is_some_and(|o| o.eq_ignore_ascii_case(&github));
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

/// Adds a repo; returns `(null, new)`.
pub fn add_hub(root: &Path, repo: &Value) -> Result<(Value, Value), (u16, &'static str)> {
    let mut list = load_for_write(root)?;
    let r = check(&list, repo, None)?;
    let new = r.to_json();
    list.push(r);
    write_hub(root, &list)?;
    Ok((Value::Null, new))
}

/// Replaces the repo named `name`; returns `(old, new)`.
pub fn edit_hub(root: &Path, name: &str, repo: &Value) -> Result<(Value, Value), (u16, &'static str)> {
    let mut list = load_for_write(root)?;
    let i = list.iter().position(|r| r.name == name).ok_or((404, "no_repo"))?;
    let r = check(&list, repo, Some(name))?;
    let (old, new) = (list[i].to_json(), r.to_json());
    list[i] = r;
    write_hub(root, &list)?;
    Ok((old, new))
}

/// Removes the repo named `name`; returns `(old, null)`.
pub fn delete_hub(root: &Path, name: &str) -> Result<(Value, Value), (u16, &'static str)> {
    let mut list = load_for_write(root)?;
    let i = list.iter().position(|r| r.name == name).ok_or((404, "no_repo"))?;
    let old = list.remove(i).to_json();
    write_hub(root, &list)?;
    Ok((old, Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-repos-{name}-{}", std::process::id()));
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
            "acme", "-x/y", "a/b/c", "acme/", "/pay", "acme/.", "acme/..", "ac_me/pay", "acme/p ay",
            "https://gitlab.com/x/b", "git@gitlab.com:x/b.git", "file:///x/y", &long_owner, &long_repo,
        ] {
            assert_eq!(github_slug(s), None, "{s}");
        }
    }

    #[test]
    fn load_hub_converts_old_shape() {
        let root = tmp("old");
        std::fs::write(path(&root), r#"{"repos":[{"name":"a","url":"https://github.com/acme/a.git"}]}"#).unwrap();
        let l = load_hub(&root).unwrap();
        assert_eq!((l[0].github.as_str(), l[0].description.as_str()), ("acme/a", ""));
        assert_eq!(list_hub(&root).unwrap()[0]["access"], "not checked");
        std::fs::write(path(&root), r#"{"repos":[{"name":"b","url":"https://gitlab.com/x/b"}]}"#).unwrap();
        let e = load_hub(&root).unwrap_err();
        assert!(e.contains("not a GitHub repository") && e.contains("repos.json: b:"), "{e}");
    }

    #[test]
    fn add_hub_field_table() {
        let root = tmp("add");
        let ok = json!({"name": "pay", "github": "acme/pay", "description": "Payments"});
        assert_eq!(add_hub(&root, &ok), Ok((Value::Null, ok.clone())));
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
            assert_eq!(add_hub(&root, &body), Err((400, field)), "{body}");
        }
        assert_eq!(std::fs::read(path(&root)).unwrap(), before);
        let (old, new) = edit_hub(&root, "pay", &with("default_branch", json!("release/1.x"))).unwrap();
        assert_eq!((old, new["default_branch"].clone()), (ok, json!("release/1.x")));
        assert_eq!(edit_hub(&root, "nope", &with("name", json!("z"))), Err((404, "no_repo")));
        assert_eq!(delete_hub(&root, "nope"), Err((404, "no_repo")));
        assert_eq!(delete_hub(&root, "two").unwrap().1, Value::Null);
        assert_eq!(list_hub(&root).unwrap(), json!([]));
        let text = std::fs::read_to_string(path(&root)).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), json!({"repos": []}));
    }

    #[test]
    fn path_check_reads_git_config() {
        let root = tmp("path");
        let dir = root.join("clone");
        clone_of(&dir, "git@github.com:Acme/Pay.git");
        assert_eq!(origin_of(&dir).as_deref(), Ok("git@github.com:Acme/Pay.git"));
        let body = |gh: &str, name: &str| json!({"name": name, "github": gh, "description": "d", "path": dir.to_str().unwrap()});
        assert_eq!(add_hub(&root, &body("acme/other", "o")), Err((400, "path")));
        let (_, new) = add_hub(&root, &body("acme/pay", "pay")).unwrap();
        assert_eq!(new["path"], dir.to_str().unwrap());
        let wt = root.join("worktree");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), "gitdir: /x\n").unwrap();
        let mut b = body("acme/wt", "wt");
        b["path"] = json!(wt.to_str().unwrap());
        assert_eq!(add_hub(&root, &b), Err((400, "path")));
        let none = root.join("noorigin");
        std::fs::create_dir_all(none.join(".git")).unwrap();
        std::fs::write(none.join(".git").join("config"), "[core]\n\tbare = false\n").unwrap();
        assert!(origin_of(&none).unwrap_err().contains("no origin"));
    }
}
