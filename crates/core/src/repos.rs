//! Related git repositories: `.dtech-aidlc/repos.json` → `{"repos": [{"name", "url"}]}`.
//! A missing file is an empty list. Invalid content is an error, never ignored.
//! `url` is stored and listed only; it is never fetched.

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
