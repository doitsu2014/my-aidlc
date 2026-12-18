//! The machine-wide home dir: `$DTECH_AIDLC_HOME`, else `~/.dtech-aidlc`.
//! It holds only `registry.json` (`{"roots": [{"path", "name"}]}`), `token` (32 hex, `0600`)
//! and `app.json` (`{"port": n}` or `{}`). Invalid content is an error, never overwritten.

use crate::audit::{self, Scope, Via};
use crate::util;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const DEFAULT_PORT: u16 = 7420;

/// Pure override rules; `dir()` feeds it the environment.
pub fn dir_from(
    override_: Option<OsString>,
    user_home: Option<OsString>,
) -> Result<PathBuf, String> {
    if let Some(o) = override_.filter(|o| !o.is_empty()) {
        let p = PathBuf::from(o);
        return if p.is_absolute() {
            Ok(p)
        } else {
            Err("DTECH_AIDLC_HOME must be an absolute path".into())
        };
    }
    match user_home.filter(|h| !h.is_empty()) {
        Some(h) => Ok(PathBuf::from(h).join(".dtech-aidlc")),
        None => Err("cannot find a home directory: set HOME or DTECH_AIDLC_HOME".into()),
    }
}

pub fn dir() -> Result<PathBuf, String> {
    let var = std::env::var_os;
    dir_from(
        var("DTECH_AIDLC_HOME"),
        var("HOME").or_else(|| var("USERPROFILE")),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub name: String,
    pub path: PathBuf,
    /// `"kind":"hub"` in `registry.json`; a missing `kind` (P1) is a repo.
    pub hub: bool,
}

pub fn status(r: &Root) -> &'static str {
    if r.path.is_dir() {
        "ok"
    } else {
        "missing"
    }
}

fn registry_path(home: &Path) -> PathBuf {
    home.join("registry.json")
}

/// Registered roots; a missing file is `[]`. Every error names the full path of `registry.json`.
pub fn roots(home: &Path) -> Result<Vec<Root>, String> {
    let p = registry_path(home);
    let f = p.display();
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{f}: cannot read: {e}")),
    };
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&text) else {
        return Err(format!("{f}: not a JSON object"));
    };
    let Some(Value::Array(items)) = obj.get("roots") else {
        return Err(format!("{f}: \"roots\" must be an array"));
    };
    let (mut names, mut paths) = (HashSet::new(), HashSet::new());
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(o) = item.as_object() else {
            return Err(format!("{f}: each root must be an object"));
        };
        let field = |k: &str| {
            o.get(k)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("{f}: root \"{k}\" must be a non-empty string"))
        };
        let (path, name) = (field("path")?, field("name")?);
        if !util::valid_id(name) {
            return Err(format!("{f}: invalid root name {name}"));
        }
        if !names.insert(name.to_owned()) {
            return Err(format!("{f}: duplicate name {name}"));
        }
        if !paths.insert(path.to_owned()) {
            return Err(format!("{f}: duplicate path {path}"));
        }
        let hub = match o.get("kind") {
            None => false,
            Some(Value::String(k)) if k == "repo" => false,
            Some(Value::String(k)) if k == "hub" => true,
            Some(v) => return Err(format!("{f}: invalid kind {v}")),
        };
        out.push(Root {
            name: name.into(),
            path: path.into(),
            hub,
        });
    }
    Ok(out)
}

/// Creates the home dir; `0700` on Unix, also when it already exists.
fn ensure_dir(home: &Path) -> Result<(), String> {
    let err = |e: std::io::Error| format!("cannot create {}: {e}", home.display());
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        b.mode(0o700);
        b.create(home).map_err(err)?;
        std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o700)).map_err(err)?;
    }
    #[cfg(not(unix))]
    b.create(home).map_err(err)?;
    Ok(())
}

fn write_roots(home: &Path, list: &[Root]) -> Result<(), String> {
    let rows: Vec<Value> = list
        .iter()
        .map(|r| {
            let mut row = json!({"path": r.path.to_string_lossy(), "name": r.name});
            if r.hub {
                row["kind"] = json!("hub");
            }
            row
        })
        .collect();
    let text =
        serde_json::to_string_pretty(&json!({"roots": rows})).map_err(|e| e.to_string())? + "\n";
    ensure_dir(home)?;
    let p = registry_path(home);
    util::write_atomic(&p, &text).map_err(|e| format!("cannot write {}: {e}", p.display()))
}

/// Adds `root` (canonicalized) once; an already registered path is returned unchanged
/// (so `install` in a hub never downgrades it). A hub on a registered repo path is an error.
pub fn register(home: &Path, root: &Path, hub: bool) -> Result<Root, String> {
    let path = root
        .canonicalize()
        .map_err(|e| format!("cannot resolve {}: {e}", root.display()))?;
    let mut list = roots(home)?;
    if let Some(r) = list.iter().find(|r| r.path == path) {
        if hub && !r.hub {
            return Err(format!(
                "{} is registered as a repo; a hub must be its own folder",
                path.display()
            ));
        }
        return Ok(r.clone());
    }
    let base = path
        .file_name()
        .map(|b| util::slug(&b.to_string_lossy()))
        .unwrap_or_else(|| "root".into());
    let mut name = base.clone();
    let mut n = 2;
    while list.iter().any(|r| r.name == name) {
        name = format!("{base}-{n}");
        n += 1;
    }
    let r = Root { name, path, hub };
    list.push(r.clone());
    // ponytail: last-write-wins on concurrent installs; re-run install repairs it; add a lock file only if reported
    write_roots(home, &list)?;
    Ok(r)
}

/// The hub `serve` opens: `pick` names a registered hub; without it, the only hub, if exactly one.
pub fn active_hub(roots: &[Root], pick: Option<&str>) -> Result<Option<Root>, String> {
    match pick {
        Some(n) => match roots.iter().find(|r| r.name == n) {
            None => Err(format!("no registered hub named {n}")),
            Some(r) if !r.hub => Err(format!("{n} is a repo, not a hub")),
            Some(r) => Ok(Some(r.clone())),
        },
        None => {
            let mut hubs = roots.iter().filter(|r| r.hub);
            match (hubs.next(), hubs.next()) {
                (Some(h), None) => Ok(Some(h.clone())),
                _ => Ok(None),
            }
        }
    }
}

/// Drops a root whose path is gone. Errors are `(status, code)` for the HTTP layer.
pub fn remove_missing(home: &Path, name: &str, via: Via) -> Result<Vec<Root>, (u16, &'static str)> {
    let mut list = roots(home).map_err(|_| (503, "registry_unavailable"))?;
    let Some(i) = list.iter().position(|r| r.name == name) else {
        return Err((400, "bad_request"));
    };
    if status(&list[i]) == "ok" {
        return Err((409, "root_present"));
    }
    let gone = list.remove(i);
    write_roots(home, &list).map_err(|_| (503, "registry_unavailable"))?;
    audit::record(
        Scope::Machine(home),
        "registry",
        &[(gone.name, json!(gone.path), Value::Null)],
        via,
    );
    Ok(list)
}

fn token_path(home: &Path) -> PathBuf {
    home.join("token")
}

/// The stored token: exactly 32 lowercase hex characters. Missing or corrupt is an error.
pub fn token(home: &Path) -> Result<String, String> {
    let p = token_path(home);
    let text =
        std::fs::read_to_string(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
    let t = text.strip_suffix('\n').unwrap_or(&text);
    if t.len() == 32
        && t.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(t.to_owned())
    } else {
        Err(format!("{}: not a 32-character hex token", p.display()))
    }
}

/// The stored token, created on first use. A corrupt file is an error, not overwritten.
pub fn token_or_create(home: &Path) -> Result<String, String> {
    if token_path(home).exists() {
        token(home)
    } else {
        new_token(home)
    }
}

/// Writes and returns a fresh token; audited (group `access`) in the machine file.
pub fn rotate_token(home: &Path, via: Via) -> Result<String, String> {
    let t = new_token(home)?;
    audit::record(
        Scope::Machine(home),
        "access",
        &[("token".into(), Value::Null, json!("token rotated"))],
        via,
    );
    Ok(t)
}

fn new_token(home: &Path) -> Result<String, String> {
    let mut b = [0u8; 16];
    util::os_random(&mut b).map_err(|e| format!("no OS random source: {e}"))?;
    let t = util::hex(&b);
    write_secret(home, &t)?;
    Ok(t)
}

fn write_secret(home: &Path, text: &str) -> Result<(), String> {
    ensure_dir(home)?;
    let (tmp, dst) = (home.join("token.tmp"), token_path(home));
    let err = |e: std::io::Error| format!("cannot write {}: {e}", dst.display());
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(err(e)),
        _ => {}
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&tmp).map_err(err)?;
    f.write_all(format!("{text}\n").as_bytes()).map_err(err)?;
    f.sync_all().map_err(err)?;
    drop(f);
    std::fs::rename(&tmp, &dst).map_err(err)
}

/// `…` plus the last 4 characters.
pub fn masked(token: &str) -> String {
    let tail: String = token
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("…{tail}")
}

fn app_path(home: &Path) -> PathBuf {
    home.join("app.json")
}

/// `app.json` `{"port": 1..=65535}` or `{}`; a missing file is `None`.
pub fn saved_port(home: &Path) -> Result<Option<u16>, String> {
    let p = app_path(home);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", p.display())),
    };
    let bad = || format!("{}: must be {{}} or {{\"port\": 1..65535}}", p.display());
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&text) else {
        return Err(bad());
    };
    if obj.keys().any(|k| k != "port") {
        return Err(bad());
    }
    match obj.get("port") {
        None => Ok(None),
        Some(v) => match v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n > 0)
        {
            Some(n) => Ok(Some(n)),
            None => Err(bad()),
        },
    }
}

pub fn set_port(home: &Path, port: Option<u16>, via: Via) -> Result<(), String> {
    let old = saved_port(home).ok().flatten();
    let mut obj = Map::new();
    if let Some(n) = port {
        obj.insert("port".into(), json!(n));
    }
    ensure_dir(home)?;
    let p = app_path(home);
    util::write_atomic(&p, &(Value::Object(obj).to_string() + "\n"))
        .map_err(|e| format!("cannot write {}: {e}", p.display()))?;
    if old != port {
        audit::record(
            Scope::Machine(home),
            "access",
            &[("port".into(), json!(old), json!(port))],
            via,
        );
    }
    Ok(())
}

/// A port as `--port` and `dtech-aidlc port <n>` take it: a whole number from 1 to 65535.
pub fn parse_port(value: &str) -> Result<u16, String> {
    match value.parse::<u16>() {
        Ok(n) if n != 0 && value.bytes().all(|b| b.is_ascii_digit()) => Ok(n),
        _ => Err("--port needs a whole number from 1 to 65535".into()),
    }
}

/// `--port` flag, else `app.json`, else 7420. `app.json` is read only without a flag.
pub fn effective_port(flag: Option<u16>, home: &Path) -> Result<u16, String> {
    match flag {
        Some(p) => Ok(p),
        None => Ok(saved_port(home)?.unwrap_or(DEFAULT_PORT)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("dtech-aidlc-home-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn dir_from_rules() {
        let abs = std::env::temp_dir().join("x");
        assert_eq!(dir_from(Some(abs.clone().into()), None), Ok(abs));
        assert!(dir_from(Some("rel/x".into()), Some("/h".into())).is_err());
        let h = PathBuf::from("/h").join(".dtech-aidlc");
        assert_eq!(dir_from(Some("".into()), Some("/h".into())), Ok(h.clone()));
        assert_eq!(dir_from(None, Some("/h".into())), Ok(h));
        assert!(dir_from(None, None).is_err());
    }

    #[test]
    fn names_are_unique_and_stable() {
        let t = tmp("names");
        let home = t.join("home");
        let (a, b) = (t.join("x").join("My_Repo"), t.join("y").join("my-repo"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let ra = register(&home, &a, false).unwrap();
        let rb = register(&home, &b, false).unwrap();
        assert_eq!(
            (ra.name.as_str(), rb.name.as_str()),
            ("my-repo", "my-repo-2")
        );
        assert!(util::valid_id(&ra.name) && util::valid_id(&rb.name));
        let before = std::fs::read(home.join("registry.json")).unwrap();
        assert_eq!(register(&home, &a, false).unwrap().name, "my-repo");
        assert_eq!(std::fs::read(home.join("registry.json")).unwrap(), before);
        assert_eq!(roots(&home).unwrap().len(), 2);
    }

    #[test]
    fn invalid_registry_is_an_error_and_untouched() {
        let t = tmp("invalid");
        let home = t.join("home");
        let repo = t.join("repo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        let dup = r#"{"roots":[{"path":"/a","name":"a"},{"path":"/b","name":"a"}]}"#;
        let bad = r#"{"roots":[{"path":"/a","name":"Bad Name"}]}"#;
        for text in [r#"{"roots":5}"#, "not json", dup, bad] {
            let p = home.join("registry.json");
            std::fs::write(&p, text).unwrap();
            let e = roots(&home).unwrap_err();
            assert!(e.contains("registry.json"), "{e}");
            let e = register(&home, &repo, false).unwrap_err();
            assert!(e.contains("registry.json"), "{e}");
            assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
        }
    }

    #[test]
    fn remove_missing_rules() {
        let t = tmp("remove");
        let home = t.join("home");
        let (a, m) = (t.join("a"), t.join("m"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&m).unwrap();
        register(&home, &a, false).unwrap();
        register(&home, &m, false).unwrap();
        std::fs::remove_dir_all(&m).unwrap();
        assert_eq!(
            remove_missing(&home, "nope", Via::Cli),
            Err((400, "bad_request"))
        );
        assert_eq!(
            remove_missing(&home, "a", Via::Cli),
            Err((409, "root_present"))
        );
        let left = remove_missing(&home, "m", Via::Cli).unwrap();
        assert_eq!(
            left.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["a"]
        );
        assert_eq!(roots(&home).unwrap(), left);
    }

    #[test]
    fn p1_registry_loads_as_repos_and_round_trips() {
        let home = tmp("p1").join("home");
        let list = vec![
            Root {
                name: "a".into(),
                path: "/x/a".into(),
                hub: false,
            },
            Root {
                name: "b".into(),
                path: "/x/b".into(),
                hub: false,
            },
        ];
        write_roots(&home, &list).unwrap();
        let p = home.join("registry.json");
        let before = std::fs::read(&p).unwrap();
        assert!(!String::from_utf8_lossy(&before).contains("kind"));
        let loaded = roots(&home).unwrap();
        assert!(loaded.iter().all(|r| !r.hub));
        write_roots(&home, &loaded).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), before);
        std::fs::write(&p, r#"{"roots":[{"path":"/a","name":"a","kind":"repo"}]}"#).unwrap();
        assert!(!roots(&home).unwrap()[0].hub);
    }

    #[test]
    fn bad_kind_is_an_error() {
        let home = tmp("kind").join("home");
        std::fs::create_dir_all(&home).unwrap();
        for k in [r#""other""#, "5"] {
            std::fs::write(
                home.join("registry.json"),
                format!(r#"{{"roots":[{{"path":"/a","name":"a","kind":{k}}}]}}"#),
            )
            .unwrap();
            let e = roots(&home).unwrap_err();
            assert!(
                e.contains("registry.json") && e.contains("invalid kind"),
                "{e}"
            );
        }
    }

    #[test]
    fn hub_on_a_repo_path_fails() {
        let t = tmp("hubrepo");
        let home = t.join("home");
        let (repo, hub) = (t.join("repo"), t.join("hub"));
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&hub).unwrap();
        register(&home, &repo, false).unwrap();
        let before = std::fs::read(home.join("registry.json")).unwrap();
        let e = register(&home, &repo, true).unwrap_err();
        assert!(e.contains("registered as a repo"), "{e}");
        assert_eq!(std::fs::read(home.join("registry.json")).unwrap(), before);
        let h = register(&home, &hub, true).unwrap();
        assert!(h.hub);
        assert_eq!(register(&home, &hub, false).unwrap(), h);
    }

    #[test]
    fn hub_entry_writes_kind() {
        let t = tmp("hubkind");
        let home = t.join("home");
        let hub = t.join("hub");
        std::fs::create_dir_all(&hub).unwrap();
        register(&home, &hub, true).unwrap();
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(home.join("registry.json")).unwrap())
                .unwrap();
        assert_eq!(v["roots"][0]["kind"], "hub");
        assert!(roots(&home).unwrap()[0].hub);
    }

    #[test]
    fn active_hub_table() {
        let r = |n: &str, hub| Root {
            name: n.into(),
            path: format!("/{n}").into(),
            hub,
        };
        assert_eq!(active_hub(&[r("x", false)], None), Ok(None));
        let one = [r("x", false), r("a", true)];
        assert_eq!(active_hub(&one, None), Ok(Some(r("a", true))));
        let two = [r("x", false), r("a", true), r("b", true)];
        assert_eq!(active_hub(&two, None), Ok(None));
        assert_eq!(active_hub(&two, Some("b")), Ok(Some(r("b", true))));
        assert!(active_hub(&two, Some("nope"))
            .unwrap_err()
            .contains("no registered hub named nope"));
        assert!(active_hub(&two, Some("x"))
            .unwrap_err()
            .contains("x is a repo, not a hub"));
    }

    #[test]
    fn token_is_0600_reused_and_rotates() {
        let home = tmp("token").join("home");
        let t1 = token_or_create(&home).unwrap();
        assert_eq!(t1.len(), 32);
        assert!(t1
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert_eq!(token_or_create(&home).unwrap(), t1);
        assert_eq!(token(&home).unwrap(), t1);
        #[cfg(unix)]
        let mode = |p: &Path| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(p).unwrap().permissions().mode() & 0o777
        };
        #[cfg(unix)]
        {
            assert_eq!(mode(&home.join("token")), 0o600);
            assert_eq!(mode(&home), 0o700);
        }
        let t2 = rotate_token(&home, Via::Cli).unwrap();
        assert_ne!(t1, t2);
        assert_eq!(token(&home).unwrap(), t2);
        #[cfg(unix)]
        assert_eq!(mode(&home.join("token")), 0o600);
        assert_eq!(masked(&t2), format!("…{}", &t2[28..]));
        std::fs::write(home.join("token"), "short\n").unwrap();
        assert!(token_or_create(&home).is_err());
        assert_eq!(
            std::fs::read_to_string(home.join("token")).unwrap(),
            "short\n"
        );
    }

    #[test]
    fn port_precedence() {
        let home = tmp("port").join("home");
        assert_eq!(effective_port(None, &home), Ok(DEFAULT_PORT));
        set_port(&home, Some(7500), Via::Cli).unwrap();
        assert_eq!(saved_port(&home), Ok(Some(7500)));
        assert_eq!(effective_port(None, &home), Ok(7500));
        assert_eq!(effective_port(Some(7600), &home), Ok(7600));
        set_port(&home, None, Via::Cli).unwrap();
        assert_eq!(effective_port(None, &home), Ok(DEFAULT_PORT));
        for bad in [
            r#"{"port":"x"}"#,
            r#"{"port":0}"#,
            r#"{"port":70000}"#,
            r#"{"port":1,"x":2}"#,
            "[]",
        ] {
            std::fs::write(home.join("app.json"), bad).unwrap();
            let e = effective_port(None, &home).unwrap_err();
            assert!(e.contains("app.json"), "{e}");
        }
        assert_eq!(effective_port(Some(7600), &home), Ok(7600));
    }
}
