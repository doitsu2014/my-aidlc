//! AI profiles (P2c D3): `config.json -> ai` names how `claude -p` reaches a model. No secret is
//! ever in the config; keys live in the keychain seam. A missing `ai` is the `machine` profile
//! (Claude Code's own login on this machine).

use crate::audit::{self, Change, Scope, Via};
use crate::keychain::Keychain;
use crate::{ai_caps, config, db, util};
use rusqlite::OptionalExtension;
use serde_json::{Map, Value};
use std::path::Path;

/// The one env-name table (checked against Claude Code docs `model-config` and
/// `llm-gateway-connect` on 2026-12-17). The only `ANTHROPIC_` names outside test code.
pub const ENV: [(&str, &str); 8] = [
    ("api_key", "ANTHROPIC_API_KEY"),
    ("oauth", "CLAUDE_CODE_OAUTH_TOKEN"),
    ("bearer", "ANTHROPIC_AUTH_TOKEN"),
    ("base_url", "ANTHROPIC_BASE_URL"),
    ("opus", "ANTHROPIC_DEFAULT_OPUS_MODEL"),
    ("sonnet", "ANTHROPIC_DEFAULT_SONNET_MODEL"),
    ("haiku", "ANTHROPIC_DEFAULT_HAIKU_MODEL"),
    ("fable", "ANTHROPIC_DEFAULT_FABLE_MODEL"),
];

/// The aliases a profile may map.
pub const ALIASES: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];

/// The kinds of profile: Claude Code's own login, a Claude login token (`claude setup-token`),
/// an Anthropic API key, a custom endpoint.
pub const KINDS: [&str; 4] = ["machine", "oauth", "apikey", "endpoint"];

/// The wire formats of an endpoint: Anthropic Messages, or OpenAI Chat Completions (through
/// the local `ai_proxy`).
pub const FORMATS: [&str; 2] = ["anthropic", "openai"];

/// The env names that carry a secret.
pub const SECRET_VARS: [&str; 3] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
];

/// The keychain account for AI keys.
pub const ACCOUNT: &str = "dtech-aidlc";

pub fn var(key: &str) -> &'static str {
    ENV.iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| *v)
        .expect("known env key")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: String,
    pub kind: String,
    pub base_url: Option<String>,
    pub auth: Option<String>,
    /// `anthropic` (default) or `openai`, endpoint profiles only.
    pub format: Option<String>,
    pub models: Vec<(String, String)>,
    pub default_model: Option<String>,
    /// The keys of [`ai_caps::KEYS`] that are set, as stored. A missing key means Default.
    pub options: Map<String, Value>,
    /// `{model: {value: "yes"|"no", by, at}}`: what a person said about images.
    pub image_marks: Map<String, Value>,
}

impl Profile {
    pub(crate) fn from_json(name: &str, v: &Value) -> Profile {
        let s = |k: &str| v[k].as_str().map(str::to_owned);
        let models = v["models"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        Profile {
            name: name.into(),
            kind: s("kind").unwrap_or_default(),
            base_url: s("base_url"),
            auth: s("auth"),
            format: s("format"),
            models,
            default_model: s("default_model"),
            options: options_of(v),
            image_marks: v["image_marks"].as_object().cloned().unwrap_or_default(),
        }
    }

    /// The model id an alias maps to.
    pub fn mapped(&self, alias: &str) -> Option<&str> {
        self.models
            .iter()
            .find(|(a, _)| a == alias)
            .map(|(_, m)| m.as_str())
    }

    /// Whether the profile lets its models think.
    pub fn thinking(&self) -> bool {
        self.options.get("thinking").is_none_or(|t| t != "off")
    }

    /// Whether this profile reads a key from the keychain.
    pub fn needs_key(&self) -> bool {
        self.kind != "machine"
    }

    /// Whether this endpoint speaks OpenAI Chat Completions (reached through `ai_proxy`).
    pub fn is_openai(&self) -> bool {
        self.kind == "endpoint" && self.format.as_deref() == Some("openai")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ai {
    pub active: Profile,
    pub profiles: Vec<Profile>,
}

fn valid_name(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=40).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// A model id of `A-Z a-z 0-9 . _ : / @ -`, with an optional Claude Code context suffix such as
/// `[1m]` (DeepSeek's documented `deepseek-flash[1m]`).
pub fn valid_model_id(s: &str) -> bool {
    let id = match s.strip_suffix(']').and_then(|r| r.rsplit_once('[')) {
        Some((id, sfx)) if !sfx.is_empty() && sfx.bytes().all(|b| b.is_ascii_alphanumeric()) => id,
        Some(_) => return false,
        None => s,
    };
    (1..=128).contains(&s.len())
        && !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/@-".contains(&b))
}

/// The set keys of [`ai_caps::KEYS`] in a stored profile.
fn options_of(v: &Value) -> Map<String, Value> {
    ai_caps::KEYS
        .iter()
        .filter_map(|k| Some(((*k).to_owned(), v.get(*k)?.clone())))
        .collect()
}

/// Type and range of the keys of [`ai_caps::KEYS`]. Whether a value works on a model is another
/// question: this one also runs on every load. Err is `(key, message)`.
pub fn check_options(o: &Map<String, Value>) -> Result<(), (&'static str, String)> {
    let within =
        |v: &Value, (min, max): (f64, f64)| v.as_f64().is_some_and(|v| (min..=max).contains(&v));
    let thinking = !o.contains_key("thinking");
    for key in ai_caps::KEYS {
        let Some(v) = o.get(key) else { continue };
        let wrong = match key {
            "reasoning" if !v.as_str().is_some_and(|v| ai_caps::LEVELS.contains(&v)) => {
                "must be low, medium, high, xhigh or max"
            }
            "reasoning" if !thinking => "cannot be set while thinking is off",
            "thinking" if v != "off" => "must be off, or missing for Default",
            "max_output_tokens" if !v.is_u64() || !within(v, ai_caps::OUTPUT_TOKENS) => {
                "must be a whole number from 1,000 to 128,000"
            }
            "temperature" if !within(v, ai_caps::TEMPERATURE) => "must be a number from 0 to 2",
            "top_p" if thinking && !within(v, ai_caps::TOP_P_THINKING) => {
                "must be a number from 0.95 to 1.0 while thinking is on"
            }
            "top_p" if !within(v, ai_caps::TOP_P) => "must be a number from 0 to 1",
            _ => continue,
        };
        return Err((key, format!("{key} {wrong}")));
    }
    Ok(())
}

/// An image mark in its stored form.
fn valid_image_mark(model: &str, mark: &Value) -> bool {
    valid_model_id(model)
        && mark.as_object().is_some_and(|m| m.len() == 3)
        && matches!(mark["value"].as_str(), Some("yes" | "no"))
        && mark["by"].is_string()
        && mark["at"].is_string()
}

pub fn valid_base_url(s: &str) -> bool {
    let local = ["http://localhost", "http://127.0.0.1"].iter().any(|p| {
        s.strip_prefix(p)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(':') || rest.starts_with('/'))
    });
    s.len() <= 2048 && !s.chars().any(char::is_whitespace) && (s.starts_with("https://") || local)
}

/// `config.json -> ai`, rule by rule (spec D3). Err is `(field, message)`.
pub fn validate(v: &Value) -> Result<(), (String, String)> {
    let bad = |f: &str, m: &str| Err((f.to_owned(), format!("{f} {m}")));
    let Some(ai) = v.as_object() else {
        return bad("ai", "must be an object");
    };
    if let Some(k) = ai
        .keys()
        .find(|k| !["active", "profiles"].contains(&k.as_str()))
    {
        return bad(&format!("ai.{k}"), "is not a known key");
    }
    let Some(profiles) = ai.get("profiles").and_then(Value::as_object) else {
        return bad("ai.profiles", "must be an object");
    };
    for (name, p) in profiles {
        let f = |k: &str| format!("ai.profiles.{name}.{k}");
        if !valid_name(name) {
            return bad(
                &format!("ai.profiles.{name}"),
                "must be a name of a-z, 0-9 and -, at most 40 characters",
            );
        }
        let Some(o) = p.as_object() else {
            return bad(&format!("ai.profiles.{name}"), "must be an object");
        };
        if let Some(k) = o.keys().find(|k| {
            ![
                "kind",
                "base_url",
                "auth",
                "format",
                "models",
                "default_model",
                "image_marks",
            ]
            .contains(&k.as_str())
                && !ai_caps::KEYS.contains(&k.as_str())
        }) {
            return bad(&f(k), "is not a known key");
        }
        let kind = o.get("kind").and_then(Value::as_str);
        if !kind.is_some_and(|k| KINDS.contains(&k)) {
            return bad(&f("kind"), "must be machine, oauth, apikey or endpoint");
        }
        let endpoint = kind == Some("endpoint");
        match o.get("format") {
            Some(_) if !endpoint => return bad(&f("format"), "is only for an endpoint profile"),
            Some(v) if !v.as_str().is_some_and(|v| FORMATS.contains(&v)) => {
                return bad(&f("format"), "must be anthropic or openai")
            }
            _ => {}
        }
        let openai = o.get("format").and_then(Value::as_str) == Some("openai");
        match o.get("base_url") {
            None if endpoint => return bad(&f("base_url"), "is required for an endpoint profile"),
            Some(_) if !endpoint => return bad(&f("base_url"), "is only for an endpoint profile"),
            Some(u) if !u.as_str().is_some_and(valid_base_url) => return bad(
                &f("base_url"),
                "must start with https://, http://localhost or http://127.0.0.1, with no spaces",
            ),
            _ => {}
        }
        match o.get("auth") {
            None if endpoint && !openai => {
                return bad(&f("auth"), "is required for an endpoint profile")
            }
            Some(_) if !endpoint => return bad(&f("auth"), "is only for an endpoint profile"),
            Some(a) if !matches!(a.as_str(), Some("bearer" | "apikey")) => {
                return bad(&f("auth"), "must be bearer or apikey")
            }
            _ => {}
        }
        if let Some(m) = o.get("models") {
            let Some(m) = m.as_object() else {
                return bad(&f("models"), "must be an object");
            };
            for (alias, id) in m {
                if !ALIASES.contains(&alias.as_str()) {
                    return bad(
                        &f(&format!("models.{alias}")),
                        "is not one of opus, sonnet, haiku, fable",
                    );
                }
                if !id.as_str().is_some_and(valid_model_id) {
                    return bad(
                        &f(&format!("models.{alias}")),
                        "must be a model id of A-Z, a-z, 0-9 and ._:/@-, optionally ending in a suffix such as [1m]",
                    );
                }
            }
        }
        if let Some(d) = o.get("default_model") {
            if !d.as_str().is_some_and(valid_model_id) {
                return bad(&f("default_model"), "must be an alias or a model id");
            }
        }
        if let Err((key, message)) = check_options(o) {
            return Err((f(key), format!("ai.profiles.{name}.{message}")));
        }
        if let Some(marks) = o.get("image_marks") {
            let Some(marks) = marks.as_object() else {
                return bad(&f("image_marks"), "must be an object");
            };
            if let Some((model, _)) = marks.iter().find(|(m, v)| !valid_image_mark(m, v)) {
                return bad(
                    &f(&format!("image_marks.{model}")),
                    "must be a model id with value yes or no, by and at",
                );
            }
        }
    }
    match ai.get("active").and_then(Value::as_str) {
        Some(a) if profiles.contains_key(a) => Ok(()),
        Some(a) => bad(
            "ai.active",
            &format!("names no profile: AI profile {a} does not exist"),
        ),
        None => bad("ai.active", "must name a profile"),
    }
}

/// The `ai` value, or the default `machine` profile when the config has none.
pub fn raw(cfg: &Map<String, Value>) -> Value {
    cfg.get("ai").cloned().unwrap_or_else(
        || serde_json::json!({"active": "machine", "profiles": {"machine": {"kind": "machine"}}}),
    )
}

/// The hub's AI profiles (config validated by `config::load`).
pub fn load(root: &Path) -> Result<Ai, String> {
    let v = raw(&config::load(root)?);
    let profiles: Vec<Profile> = v["profiles"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(n, p)| Profile::from_json(n, p))
        .collect();
    let name = v["active"].as_str().unwrap_or_default();
    let active = profiles
        .iter()
        .find(|p| p.name == name)
        .cloned()
        .ok_or_else(|| format!("AI profile {name} does not exist"))?;
    Ok(Ai { active, profiles })
}

/// The keychain service of a profile's key.
pub fn service(hub_id: &str, profile: &str) -> String {
    format!("dtech-aidlc-hub/{hub_id}/ai/{profile}")
}

/// The profile's key; `Ok(None)` when none is stored (or the hub has no `hub_id` yet).
pub fn key(root: &Path, kc: &Keychain, profile: &str) -> Result<Option<String>, String> {
    match config::hub_id(root, false)? {
        Some(id) => kc.get(&service(&id, profile), ACCOUNT),
        None => Ok(None),
    }
}

/// The session env a profile adds: its key and base url, and one model var per mapped alias.
pub fn spawn_vars(
    root: &Path,
    kc: &Keychain,
    profile_name: &str,
) -> Result<Vec<(String, String)>, String> {
    let ai = load(root)?;
    let p = ai
        .profiles
        .iter()
        .find(|p| p.name == profile_name)
        .ok_or_else(|| format!("AI profile {profile_name} does not exist"))?;
    let mut out = Vec::new();
    if p.needs_key() {
        let k = key(root, kc, &p.name)
            .map_err(|e| format!("AI profile {}: keychain error: {e}", p.name))?
            .ok_or_else(|| format!("AI profile {0}: no key set; set it in Settings -> AI or dtech-aidlc ai set-key {0}", p.name))?;
        if p.is_openai() {
            let (url, token) = crate::ai_proxy::route(root, kc, &p.name)
                .map_err(|e| format!("AI profile {}: {e}", p.name))?;
            out.push((var("base_url").to_owned(), url));
            out.push((var("bearer").to_owned(), token));
        } else {
            if let Some(u) = &p.base_url {
                out.push((var("base_url").to_owned(), u.clone()));
            }
            let name = match (p.kind.as_str(), p.auth.as_deref()) {
                ("oauth", _) => var("oauth"),
                ("endpoint", Some("bearer")) => var("bearer"),
                _ => var("api_key"),
            };
            out.push((name.to_owned(), k));
        }
    }
    for (alias, id) in &p.models {
        out.push((var(alias).to_owned(), id.clone()));
    }
    Ok(out)
}

/// `(--model arg, recorded model, model_source)` for an agent's configured model (spec D3 table).
pub fn resolve_model(p: &Profile, agent_model: &str) -> (Option<String>, String, &'static str) {
    if agent_model == "inherit" {
        return match &p.default_model {
            Some(d) => (
                Some(d.clone()),
                p.mapped(d).unwrap_or(d).to_owned(),
                "default_model",
            ),
            None => (None, "inherit".into(), "inherit"),
        };
    }
    if ALIASES.contains(&agent_model) {
        return match p.mapped(agent_model) {
            Some(id) => (Some(agent_model.into()), id.into(), "mapped"),
            None => (Some(agent_model.into()), agent_model.into(), "alias"),
        };
    }
    (Some(agent_model.into()), agent_model.into(), "id")
}

/// `{active, keychain, profiles: [{name, kind, base_url, auth, models, default_model, key, last_test}]}`
/// for the CLI and the board; keys only as `****abcd`.
pub fn status(root: &Path, kc: &Keychain) -> Result<Value, String> {
    let v = raw(&config::load(root)?);
    let tests = last_tests(root);
    let mut rows = Vec::new();
    for (name, p) in v["profiles"].as_object().into_iter().flatten() {
        let mut row = serde_json::json!({"name": name, "kind": p["kind"], "base_url": p["base_url"], "auth": p["auth"], "format": p["format"],
            "models": p.get("models").cloned().unwrap_or_else(|| serde_json::json!({})), "default_model": p["default_model"],
            "key": Value::Null, "last_test": tests[name]});
        add_options(&mut row, root, name, p, &tests[name])?;
        if p["kind"] != "machine" {
            match key(root, kc, name) {
                Ok(k) => {
                    row["key"] = k
                        .map(|k| Value::from(crate::keychain::last4(&k)))
                        .unwrap_or(Value::Null)
                }
                Err(e) => row["key_error"] = Value::from(e),
            }
        }
        rows.push(row);
    }
    Ok(serde_json::json!({"active": v["active"], "keychain": kc.label(), "profiles": rows}))
}

/// Adds what the profile dialog draws: the set keys, the image mark of each model, what each key
/// may be set to, and the values a Test can try.
fn add_options(
    row: &mut Value,
    root: &Path,
    name: &str,
    stored: &Value,
    tested: &Value,
) -> Result<(), String> {
    let p = Profile::from_json(name, stored);
    let models = profile_models(root, &p)?;
    let tests = ai_caps::Tests::of(&p, tested);
    let images: Vec<Value> = models
        .iter()
        .map(|m| {
            let mut mark = ai_caps::image_mark(&p, m, &tests).to_json();
            mark["model"] = Value::from(m.as_str());
            mark
        })
        .collect();
    row["options"] = Value::Object(p.options.clone());
    row["images"] = Value::from(images);
    row["offers"] = ai_caps::offers(&p, &models, &tests);
    row["deepseek"] = Value::from(matches!(
        ai_caps::Provider::of(&p),
        ai_caps::Provider::DeepSeek | ai_caps::Provider::DeepSeekOpenAi
    ));
    Ok(())
}

/// The resolved models that sessions with `p` can use: its default (`inherit` when it has none),
/// its mapped ones and those of the hub's agents.
pub fn profile_models(root: &Path, p: &Profile) -> Result<Vec<String>, String> {
    let mut out = vec![resolve_model(p, "inherit").1];
    out.extend(p.models.iter().map(|(_, id)| id.clone()));
    for row in config::list(root)?.as_array().into_iter().flatten() {
        out.push(resolve_model(p, row["model"].as_str().unwrap_or("inherit")).1);
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|m| seen.insert(m.clone()));
    Ok(out)
}

/// The recorded Tests that count for `p`.
pub fn tests_of(root: &Path, p: &Profile) -> ai_caps::Tests {
    ai_caps::Tests::of(p, &last_tests(root)[&p.name])
}

/// The stored AI Test result per profile; a store error reads as none (`null` per profile).
fn last_tests(root: &Path) -> Value {
    let rows: Vec<(String, String)> = db::open_default()
        .ok()
        .and_then(|c| {
            let mut st = c
                .prepare("SELECT profile, json FROM ai_tests WHERE hub = ?1")
                .ok()?;
            let rows = st
                .query_map([db::key(root)], |r| Ok((r.get(0)?, r.get(1)?)))
                .ok()?;
            rows.collect::<Result<_, _>>().ok()
        })
        .unwrap_or_default();
    let mut m = Map::new();
    for (profile, text) in rows {
        m.insert(profile, serde_json::from_str(&text).unwrap_or(Value::Null));
    }
    Value::Object(m)
}

/// The model that writes the Assistant's replies, and whether it sees images.
pub fn reply_mark(root: &Path, p: &Profile) -> (String, ai_caps::ImageMark) {
    let (_, model, _) = resolve_model(p, "inherit");
    let mark = ai_caps::image_mark(p, &model, &tests_of(root, p));
    (model, mark)
}

/// Stores `profile`'s AI Test result (`{at, results, pictures, tried}`). `results` replaces the
/// last ones. A picture or a tried value replaces only the one of the same model, address and
/// format (and key, value and thinking state), because each costs a call and stays true. In one transaction, so
/// results of different Tests never overwrite each other.
pub fn record_test(hub: &Path, profile: &str, v: &Value) -> Result<(), String> {
    let fail = |e: rusqlite::Error| format!("cannot store the AI test of {profile}: {e}");
    let mut c = db::open_default()?;
    let tx = c
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(fail)?;
    let ids = rusqlite::params![db::key(hub), profile];
    let old: Option<String> = tx
        .query_row(
            "SELECT json FROM ai_tests WHERE hub = ?1 AND profile = ?2",
            ids,
            |r| r.get(0),
        )
        .optional()
        .map_err(fail)?;
    let old: Value = old
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let mut new = v.clone();
    for (list, same) in [
        ("pictures", &["model", "base_url", "format"][..]),
        (
            "tried",
            &["model", "base_url", "format", "key", "value", "thinking"],
        ),
    ] {
        let fresh = v[list].as_array().cloned().unwrap_or_default();
        let stored = old[list].as_array().into_iter().flatten();
        let mut all: Vec<Value> = stored
            .filter(|o| !fresh.iter().any(|n| same.iter().all(|k| n[k] == o[k])))
            .cloned()
            .collect();
        all.extend(fresh);
        if !all.is_empty() {
            new[list] = Value::from(all);
        }
    }
    tx.execute(
        "INSERT OR REPLACE INTO ai_tests(hub, profile, json) VALUES(?1, ?2, ?3)",
        rusqlite::params![db::key(hub), profile, new.to_string()],
    )
    .map_err(fail)?;
    tx.commit().map_err(fail)
}

/// One audit line for a Test of `profile`: its models with the result of each call, and what was
/// tried. `results` are the probes' JSON; their `detail` stays out, because it is text that a
/// provider wrote.
pub fn audit_test(root: &Path, profile: &str, results: &[Value], tried: Option<&Value>, via: Via) {
    let models: Vec<Value> = results
        .iter()
        .map(|r| {
            serde_json::json!({"model": r["model"], "status": r["status"],
                "picture": r["picture"]["value"], "tried": r["tried"]["value"]})
        })
        .collect();
    let line = serde_json::json!({"models": models, "try": tried});
    let change = (format!("{profile}.test"), Value::Null, line);
    audit::record(Scope::Hub(root), "ai", &[change], via);
}

// ---- Mutations (P2c D3, D9): each returns its audit changes, never a secret. No network. ----

pub type Error = (u16, String);

fn cfg_and_ai(root: &Path) -> Result<(Map<String, Value>, Value), Error> {
    let cfg = config::load(root).map_err(|e| (500, e))?;
    let ai = raw(&cfg);
    Ok((cfg, ai))
}

/// Validates the whole config with the new `ai` and writes it.
fn save(root: &Path, mut cfg: Map<String, Value>, ai: Value) -> Result<(), Error> {
    cfg.insert("ai".into(), ai);
    config::validate(&cfg).map_err(|(f, _)| (400, f))?;
    config::write(root, &cfg).map_err(|e| (500, e))
}

fn profile_of(ai: &Value, p: &str) -> Result<Value, Error> {
    ai["profiles"]
        .get(p)
        .cloned()
        .ok_or((404, "no_profile".to_owned()))
}

fn kc_err(kc: &Keychain, e: String) -> Error {
    match kc {
        Keychain::Missing(_) => (503, "keychain_unavailable".into()),
        _ => (500, e),
    }
}

/// Records the changes of a successful write in the hub audit (group `ai`) and passes it on.
fn audited(root: &Path, via: Via, r: Result<Vec<Change>, Error>) -> Result<Vec<Change>, Error> {
    if let Ok(changes) = &r {
        audit::record(Scope::Hub(root), "ai", changes, via);
    }
    r
}

pub fn set_active(root: &Path, p: &str, via: Via) -> Result<Vec<Change>, Error> {
    audited(root, via, set_active_changes(root, p))
}

fn set_active_changes(root: &Path, p: &str) -> Result<Vec<Change>, Error> {
    let (cfg, mut ai) = cfg_and_ai(root)?;
    profile_of(&ai, p)?;
    let old = ai["active"].clone();
    if old == p {
        return Ok(vec![]);
    }
    ai["active"] = Value::from(p);
    save(root, cfg, ai)?;
    Ok(vec![("active".into(), old, Value::from(p))])
}

/// Adds or replaces profile `name` with `obj` (its fields, no name).
pub fn upsert_profile(
    root: &Path,
    name: &str,
    obj: &Value,
    via: Via,
) -> Result<Vec<Change>, Error> {
    audited(root, via, upsert_profile_changes(root, name, obj))
}

fn upsert_profile_changes(root: &Path, name: &str, obj: &Value) -> Result<Vec<Change>, Error> {
    let (cfg, mut ai) = cfg_and_ai(root)?;
    let old = ai["profiles"].get(name).cloned();
    let mut new = obj.clone();
    let marks = merge_marks(name, old.as_ref(), &mut new)?;
    if let Some(o) = new.as_object() {
        check_options(o).map_err(|(_, m)| (422, m))?;
    }
    ai["profiles"][name] = new.clone();
    let mut checked = cfg.clone();
    checked.insert("ai".into(), ai.clone());
    config::validate(&checked).map_err(|(f, _)| (400, f))?;
    refuse_unknown_values(root, &Profile::from_json(name, &new))?;
    save(root, cfg, ai)?;
    let obj = &new;
    let mut changes = Vec::new();
    let Some(old) = old else {
        changes.push((name.into(), Value::Null, obj["kind"].clone()));
        for (k, v) in options_of(obj) {
            changes.push((format!("{name}.{k}"), Value::Null, v));
        }
        changes.extend(marks);
        return Ok(changes);
    };
    for f in ["kind", "base_url", "auth", "format", "default_model"] {
        if old[f] != obj[f] {
            changes.push((format!("{name}.{f}"), old[f].clone(), obj[f].clone()));
        }
    }
    for a in ALIASES {
        let (o, n) = (old["models"][a].clone(), obj["models"][a].clone());
        if o != n {
            changes.push((format!("{name}.models.{a}"), o, n));
        }
    }
    for k in ai_caps::KEYS {
        if old[k] != obj[k] {
            changes.push((format!("{name}.{k}"), old[k].clone(), obj[k].clone()));
        }
    }
    changes.extend(marks);
    Ok(changes)
}

/// Puts the stored image marks into `new`, changed by the ones it sends: `yes` or `no` (also in
/// the stored form, of which only `value` counts) sets a mark, `null` removes it, and a mark that
/// is not sent stays. Returns the audit lines, each with the whole old and new mark.
fn merge_marks(name: &str, old: Option<&Value>, new: &mut Value) -> Result<Vec<Change>, Error> {
    let Some(new) = new.as_object_mut() else {
        return Ok(vec![]);
    };
    let sent = match new.remove("image_marks") {
        None => Map::new(),
        Some(Value::Object(sent)) => sent,
        Some(_) => return Err((422, "image_marks must be an object".into())),
    };
    let stored = old.and_then(|o| o["image_marks"].as_object());
    let mut marks = stored.cloned().unwrap_or_default();
    let mut changes = Vec::new();
    for (model, mark) in sent {
        let value = if mark.is_object() {
            &mark["value"]
        } else {
            &mark
        };
        let before = marks.get(&model).cloned().unwrap_or(Value::Null);
        let after = match value.as_str() {
            _ if mark.is_null() => Value::Null,
            Some("yes" | "no") if before["value"] == *value => continue,
            Some("yes" | "no") if valid_model_id(&model) => {
                serde_json::json!({"value": value, "by": util::who(), "at": util::now_iso()})
            }
            _ => {
                let m = format!("image_marks.{model} must be a model id with yes, no or null");
                return Err((422, m));
            }
        };
        if after.is_null() {
            marks.remove(&model);
        } else {
            marks.insert(model.clone(), after.clone());
        }
        if before != after {
            changes.push((format!("{name}.image_marks.{model}"), before, after));
        }
    }
    if !marks.is_empty() {
        new.insert("image_marks".into(), Value::Object(marks));
    }
    Ok(changes)
}

/// Refuses a value that is not known to work on every model of the profile, by the same rule the
/// page offers values with. The message names the model and the values that work.
fn refuse_unknown_values(root: &Path, p: &Profile) -> Result<(), Error> {
    if p.options.is_empty() {
        return Ok(());
    }
    let models = profile_models(root, p).map_err(|e| (500, e))?;
    let tests = tests_of(root, p);
    let (provider, thinking) = (ai_caps::Provider::of(p), p.thinking());
    for (key, value) in &p.options {
        let Some(model) = ai_caps::blocking(key, value, provider, &models, thinking, &tests) else {
            continue;
        };
        let state = if thinking {
            "thinking_on"
        } else {
            "thinking_off"
        };
        let offer = &ai_caps::offers(p, &models, &tests)[state][key];
        let shown = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        return Err((
            422,
            format!(
                "{key} {shown} is not known to work with {}. {} Values that work: {}.",
                ai_caps::shown(model),
                ai_caps::why_not(key, provider, model, thinking),
                offered(offer)
            ),
        ));
    }
    Ok(())
}

/// The values of an offer in words; Default always works.
fn offered(offer: &Value) -> String {
    let word = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
    let mut out = vec!["Default".to_owned()];
    out.extend(offer["values"].as_array().into_iter().flatten().map(word));
    let accepted = offer["accepted"].as_array().into_iter().flatten();
    out.extend(accepted.map(|a| word(&a["value"])));
    if let Some([min, max]) = offer["range"].as_array().map(Vec::as_slice) {
        out.push(format!("{min} to {max}"));
    }
    out.join(", ")
}

pub fn delete_profile(root: &Path, kc: &Keychain, p: &str, via: Via) -> Result<Vec<Change>, Error> {
    audited(root, via, delete_profile_changes(root, kc, p))
}

fn delete_profile_changes(root: &Path, kc: &Keychain, p: &str) -> Result<Vec<Change>, Error> {
    let (cfg, mut ai) = cfg_and_ai(root)?;
    let old = profile_of(&ai, p)?;
    if ai["active"] == p {
        return Err((409, "profile_active".into()));
    }
    let id = config::hub_id(root, false).map_err(|e| (500, e))?;
    ai["profiles"].as_object_mut().expect("validated").remove(p);
    // Save first: a failed save keeps the profile and its key. A failed keychain delete after it
    // leaves an orphan item (a later set_key overwrites it), recorded in the changes.
    save(root, cfg, ai)?;
    let mut changes = vec![(p.into(), old["kind"].clone(), Value::Null)];
    if let (true, Some(id)) = (old["kind"] != "machine", id) {
        if kc.delete(&service(&id, p), ACCOUNT).is_err() {
            changes.push((
                format!("{p}.keychain"),
                serde_json::json!("present"),
                serde_json::json!("delete_failed"),
            ));
        }
    }
    Ok(changes)
}

pub fn set_key(
    root: &Path,
    kc: &Keychain,
    p: &str,
    secret: &str,
    via: Via,
) -> Result<Vec<Change>, Error> {
    audited(root, via, set_key_changes(root, kc, p, secret))
}

fn set_key_changes(
    root: &Path,
    kc: &Keychain,
    p: &str,
    secret: &str,
) -> Result<Vec<Change>, Error> {
    let (_, ai) = cfg_and_ai(root)?;
    if profile_of(&ai, p)?["kind"] == "machine" {
        return Err((400, "profile".into()));
    }
    if let Keychain::Missing(_) = kc {
        return Err((503, "keychain_unavailable".into()));
    }
    if !crate::keychain::valid_secret(secret) {
        return Err((400, "value".into()));
    }
    let id = config::hub_id(root, true)
        .map_err(|e| (500, e))?
        .expect("created");
    let svc = service(&id, p);
    let had = kc.get(&svc, ACCOUNT).map_err(|e| kc_err(kc, e))?.is_some();
    kc.set(&svc, ACCOUNT, secret).map_err(|e| kc_err(kc, e))?;
    let (old, new) = if had {
        (Value::from("set"), "replaced")
    } else {
        (Value::Null, "set")
    };
    Ok(vec![(format!("{p}.key"), old, Value::from(new))])
}

pub fn remove_key(root: &Path, kc: &Keychain, p: &str, via: Via) -> Result<Vec<Change>, Error> {
    audited(root, via, remove_key_changes(root, kc, p))
}

fn remove_key_changes(root: &Path, kc: &Keychain, p: &str) -> Result<Vec<Change>, Error> {
    let (_, ai) = cfg_and_ai(root)?;
    profile_of(&ai, p)?;
    if let Keychain::Missing(_) = kc {
        return Err((503, "keychain_unavailable".into()));
    }
    let Some(id) = config::hub_id(root, false).map_err(|e| (500, e))? else {
        return Ok(vec![]);
    };
    let svc = service(&id, p);
    if kc.get(&svc, ACCOUNT).map_err(|e| kc_err(kc, e))?.is_none() {
        return Ok(vec![]);
    }
    kc.delete(&svc, ACCOUNT).map_err(|e| kc_err(kc, e))?;
    Ok(vec![(
        format!("{p}.key"),
        Value::from("set"),
        Value::from("removed"),
    )])
}

/// The board's AI view: `status` (keys masked) plus the active profile's `env_preview`
/// (secrets as `last4`, or `env_error`) and `warn_machine_unverified` (the machine profile
/// without an all-ok AI Test).
pub fn view(
    hub: &Path,
    home: &Path,
    base_env: &[(String, String)],
    kc: &Keychain,
) -> Result<Value, String> {
    let mut v = status(hub, kc)?;
    match crate::spawn::session_env(hub, home, base_env, kc, None) {
        Ok(se) => {
            let rows: Vec<Value> = se
                .vars
                .iter()
                .filter(|(k, _)| ENV.iter().any(|(_, n)| n == k))
                .map(|(k, val)| {
                    serde_json::json!([
                        k,
                        if SECRET_VARS.contains(&k.as_str()) {
                            crate::keychain::last4(val)
                        } else {
                            val.clone()
                        }
                    ])
                })
                .collect();
            v["env_preview"] = serde_json::json!(rows);
        }
        Err(e) => {
            v["env_preview"] = Value::Null;
            v["env_error"] = serde_json::json!(e);
        }
    }
    let active = v["profiles"]
        .as_array()
        .and_then(|ps| ps.iter().find(|p| p["name"] == v["active"]))
        .cloned()
        .unwrap_or_default();
    let all_ok = active["last_test"]["results"]
        .as_array()
        .is_some_and(|r| !r.is_empty() && r.iter().all(|p| p["status"] == "ok"));
    v["warn_machine_unverified"] = serde_json::json!(active["kind"] == "machine" && !all_ok);
    Ok(v)
}

/// `config::list` rows plus the model each resolves to under the active profile.
pub fn agents_view(hub: &Path) -> Result<Value, String> {
    let mut rows = config::list(hub)?;
    let a = load(hub)?;
    for r in rows.as_array_mut().into_iter().flatten() {
        let (_, resolved, source) =
            resolve_model(&a.active, r["model"].as_str().unwrap_or("inherit"));
        r["resolved"] = serde_json::json!(resolved);
        r["resolved_source"] = serde_json::json!(source);
    }
    Ok(serde_json::json!({"profile": a.active.name, "agents": rows}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-ai-{name}-{}", crate::util::uniq()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".dtech-aidlc")).unwrap();
        d
    }

    fn with_ai(root: &Path, ai: Value) {
        std::fs::write(config::path(root), json!({"ai": ai}).to_string()).unwrap();
    }

    fn three() -> Value {
        json!({"active": "corp", "profiles": {
            "machine": {"kind": "machine", "models": {"opus": "m-opus"}},
            "direct": {"kind": "apikey", "models": {"fable": "f-1"}},
            "corp": {"kind": "endpoint", "base_url": "https://gw.example/anthropic", "auth": "bearer",
                     "models": {"opus": "claude-opus-5-5", "sonnet": "anthropic.claude-sonnet-5-5"}, "default_model": "sonnet"},
            "gwkey": {"kind": "endpoint", "base_url": "http://localhost:4000", "auth": "apikey"}}})
    }

    #[test]
    fn model_ids_take_a_context_suffix() {
        for ok in [
            "deepseek-flash[1m]",
            "claude-sonnet-5-5[1m]",
            "deepseek-v4-pro",
            "a.b/c:d@e",
        ] {
            assert!(valid_model_id(ok), "{ok}");
        }
        for bad in ["[1m]", "x[]", "x[1 m]", "x[1m", "x]", "x[a[1m]", "x y", ""] {
            assert!(!valid_model_id(bad), "{bad}");
        }
    }

    #[test]
    fn deepseek_endpoint_validates() {
        let ai = json!({"active": "deepseek", "profiles": {"deepseek": {
            "kind": "endpoint", "base_url": "https://api.deepseek.com/anthropic", "auth": "bearer",
            "models": {"opus": "deepseek-flash[1m]", "sonnet": "deepseek-flash[1m]", "haiku": "deepseek-flash"},
            "default_model": "sonnet"}}});
        assert_eq!(validate(&ai), Ok(()));
    }

    #[test]
    fn image_marks_validate_in_their_stored_form() {
        let ai = |marks: Value| {
            validate(
                &json!({"active": "a", "profiles": {"a": {"kind": "machine", "image_marks": marks}}}),
            )
        };
        assert_eq!(
            ai(json!({"m[1m]": {"value": "yes", "by": "x", "at": "2026-12-28T00:00:00Z"}})),
            Ok(())
        );
        for bad in [
            json!([]),
            json!({"m": "yes"}),
            json!({"m": {"value": "unknown", "by": "x", "at": "y"}}),
            json!({"m": {"value": "no"}}),
            json!({"m": {"value": "no", "by": "x", "at": "y", "z": 1}}),
        ] {
            assert!(ai(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn missing_ai_is_machine() {
        let root = tmp("missing");
        let ai = load(&root).unwrap();
        assert_eq!(
            (
                ai.active.name.as_str(),
                ai.active.kind.as_str(),
                ai.profiles.len()
            ),
            ("machine", "machine", 1)
        );
    }

    #[test]
    fn three_kinds_load() {
        let root = tmp("three");
        with_ai(&root, three());
        let ai = load(&root).unwrap();
        assert_eq!(ai.active.name, "corp");
        assert_eq!(ai.active.auth.as_deref(), Some("bearer"));
        assert_eq!(
            ai.active.mapped("sonnet"),
            Some("anthropic.claude-sonnet-5-5")
        );
        let mut kinds: Vec<&str> = ai.profiles.iter().map(|p| p.kind.as_str()).collect();
        kinds.sort();
        assert_eq!(kinds, ["apikey", "endpoint", "endpoint", "machine"]);
    }

    fn err(ai: Value) -> (String, String) {
        validate(&ai).unwrap_err()
    }

    #[test]
    fn secret_fields_refused() {
        for k in ["key", "token"] {
            let e = err(
                json!({"active": "a", "profiles": {"a": {"kind": "apikey", k: "sk-test-SECRET-1234"}}}),
            );
            assert_eq!(e.0, format!("ai.profiles.a.{k}"));
            assert!(e.1.contains("not a known key"), "{e:?}");
        }
    }

    #[test]
    fn validation_cases() {
        let ep = |url: &str| json!({"active": "e", "profiles": {"e": {"kind": "endpoint", "base_url": url, "auth": "bearer"}}});
        assert_eq!(err(ep("http://gw.example")).0, "ai.profiles.e.base_url");
        assert_eq!(
            err(ep("http://localhost.evil.com")).0,
            "ai.profiles.e.base_url"
        );
        assert_eq!(err(ep("https://gw x")).0, "ai.profiles.e.base_url");
        assert!(validate(&ep("http://127.0.0.1:4000/x")).is_ok());
        assert!(validate(&ep("https://gw")).is_ok());
        assert!(validate(&ep("http://localhost")).is_ok());
        let m = |models: Value| json!({"active": "a", "profiles": {"a": {"kind": "machine", "models": models}}});
        assert_eq!(err(m(json!({"gpt": "x"}))).0, "ai.profiles.a.models.gpt");
        assert_eq!(
            err(m(json!({"opus": "bad id"}))).0,
            "ai.profiles.a.models.opus"
        );
        assert!(validate(&m(json!({"opus": "arn:aws:bedrock:us-east-1:1:x/y@z"}))).is_ok());
        let e = err(json!({"active": "nope", "profiles": {"a": {"kind": "machine"}}}));
        assert_eq!(
            e,
            (
                "ai.active".into(),
                "ai.active names no profile: AI profile nope does not exist".into()
            )
        );
        assert_eq!(
            err(json!({"active": "Bad_Name", "profiles": {"Bad_Name": {"kind": "machine"}}})).0,
            "ai.profiles.Bad_Name"
        );
        assert_eq!(
            err(json!({"active": "a", "profiles": {"a": {"kind": "apikey", "auth": "bearer"}}})).0,
            "ai.profiles.a.auth"
        );
        assert_eq!(
            err(json!({"active": "a", "profiles": {"a": {"kind": "endpoint", "auth": "bearer"}}}))
                .0,
            "ai.profiles.a.base_url"
        );
        assert_eq!(
            err(json!({"active": "a", "profiles": {"a": {"kind": "cloud"}}})).0,
            "ai.profiles.a.kind"
        );
        assert!(validate(&three()).is_ok());
    }

    #[test]
    fn resolve_model_table() {
        let p = Profile::from_json("corp", &three()["profiles"]["corp"]);
        assert_eq!(
            resolve_model(&p, "inherit"),
            (
                Some("sonnet".into()),
                "anthropic.claude-sonnet-5-5".into(),
                "default_model"
            )
        );
        let mut bare = p.clone();
        bare.default_model = None;
        assert_eq!(
            resolve_model(&bare, "inherit"),
            (None, "inherit".into(), "inherit")
        );
        assert_eq!(
            resolve_model(&p, "opus"),
            (Some("opus".into()), "claude-opus-5-5".into(), "mapped")
        );
        assert_eq!(
            resolve_model(&p, "haiku"),
            (Some("haiku".into()), "haiku".into(), "alias")
        );
        assert_eq!(
            resolve_model(&p, "claude-x-1"),
            (Some("claude-x-1".into()), "claude-x-1".into(), "id")
        );
    }

    fn with_hub(root: &Path, a: &str) {
        let mut v = three();
        v["active"] = json!(a);
        with_ai(root, v);
        let mut cfg = config::load(root).unwrap();
        cfg.insert("hub_id".into(), json!("0123456789abcdef"));
        config::write(root, &cfg).unwrap();
    }

    #[test]
    fn spawn_vars_per_kind() {
        let root = tmp("vars");
        let kc = Keychain::Fake(root.join("kc"));
        with_hub(&root, "corp");
        for p in ["direct", "corp", "gwkey"] {
            kc.set(
                &service("0123456789abcdef", p),
                ACCOUNT,
                "sk-test-SECRET-1234",
            )
            .unwrap();
        }
        let v = |p: &str| spawn_vars(&root, &kc, p).unwrap();
        let s = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            v("machine"),
            s(&[("ANTHROPIC_DEFAULT_OPUS_MODEL", "m-opus")])
        );
        assert_eq!(
            v("direct"),
            s(&[
                ("ANTHROPIC_API_KEY", "sk-test-SECRET-1234"),
                ("ANTHROPIC_DEFAULT_FABLE_MODEL", "f-1")
            ])
        );
        assert_eq!(
            v("corp"),
            s(&[
                ("ANTHROPIC_BASE_URL", "https://gw.example/anthropic"),
                ("ANTHROPIC_AUTH_TOKEN", "sk-test-SECRET-1234"),
                ("ANTHROPIC_DEFAULT_OPUS_MODEL", "claude-opus-5-5"),
                (
                    "ANTHROPIC_DEFAULT_SONNET_MODEL",
                    "anthropic.claude-sonnet-5-5"
                ),
            ])
        );
        assert_eq!(
            v("gwkey"),
            s(&[
                ("ANTHROPIC_BASE_URL", "http://localhost:4000"),
                ("ANTHROPIC_API_KEY", "sk-test-SECRET-1234")
            ])
        );
    }

    /// A Claude login token goes in as `CLAUDE_CODE_OAUTH_TOKEN`; an OpenAI endpoint is reached
    /// through the local proxy, so its real key never enters the session env.
    #[test]
    fn spawn_vars_oauth_and_openai() {
        let root = tmp("vars-new");
        let kc = Keychain::Fake(root.join("kc"));
        let mut v = three();
        v["profiles"]["sub"] = json!({"kind": "oauth"});
        v["profiles"]["oai"] = json!({"kind": "endpoint", "format": "openai",
            "base_url": "https://api.openai.com/v1", "models": {"sonnet": "gpt-5"}});
        with_ai(&root, v);
        let id = config::hub_id(&root, true).unwrap().unwrap();
        for (p, k) in [("sub", "sk-ant-oat01-SECRET"), ("oai", "sk-openai-SECRET")] {
            kc.set(&service(&id, p), ACCOUNT, k).unwrap();
        }
        assert_eq!(
            spawn_vars(&root, &kc, "sub").unwrap(),
            [(
                "CLAUDE_CODE_OAUTH_TOKEN".to_owned(),
                "sk-ant-oat01-SECRET".to_owned()
            )]
        );
        let o = spawn_vars(&root, &kc, "oai").unwrap();
        let get = |k: &str| o.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert!(get("ANTHROPIC_BASE_URL")
            .unwrap()
            .starts_with("http://127.0.0.1:"));
        let token = get("ANTHROPIC_AUTH_TOKEN").unwrap();
        assert_eq!(token.len(), 64);
        assert!(!o.iter().any(|(_, v)| v.contains("sk-openai")), "{o:?}");
        assert_eq!(
            get("ANTHROPIC_DEFAULT_SONNET_MODEL").as_deref(),
            Some("gpt-5")
        );
        // Same profile, same route.
        assert_eq!(spawn_vars(&root, &kc, "oai").unwrap(), o);
    }

    #[test]
    fn format_validation() {
        let ep = |extra: Value| {
            let mut p = json!({"kind": "endpoint", "base_url": "https://gw"});
            p.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            json!({"active": "e", "profiles": {"e": p}})
        };
        assert!(
            validate(&ep(json!({"format": "openai"}))).is_ok(),
            "openai needs no auth"
        );
        assert!(validate(&ep(json!({"format": "anthropic", "auth": "apikey"}))).is_ok());
        assert_eq!(
            err(ep(json!({"format": "anthropic"}))).0,
            "ai.profiles.e.auth"
        );
        assert_eq!(
            err(ep(json!({"format": "gemini", "auth": "bearer"}))).0,
            "ai.profiles.e.format"
        );
        assert_eq!(
            err(json!({"active": "a", "profiles": {"a": {"kind": "apikey", "format": "openai"}}}))
                .0,
            "ai.profiles.a.format"
        );
        assert!(validate(&json!({"active": "a", "profiles": {"a": {"kind": "oauth"}}})).is_ok());
    }

    #[test]
    fn spawn_vars_errors() {
        let root = tmp("vars-err");
        let kc = Keychain::Fake(root.join("kc"));
        with_hub(&root, "corp");
        assert_eq!(
            spawn_vars(&root, &kc, "corp").unwrap_err(),
            "AI profile corp: no key set; set it in Settings -> AI or dtech-aidlc ai set-key corp"
        );
        assert_eq!(
            spawn_vars(&root, &kc, "ghost").unwrap_err(),
            "AI profile ghost does not exist"
        );
        let e = spawn_vars(
            &root,
            &Keychain::Missing(crate::keychain::MISSING.into()),
            "corp",
        )
        .unwrap_err();
        assert!(
            e.starts_with("AI profile corp: keychain error: no OS keychain"),
            "{e}"
        );
        #[cfg(unix)]
        {
            let uid = std::process::Command::new("id").arg("-u").output().unwrap();
            if String::from_utf8_lossy(&uid.stdout).trim() != "0" {
                use std::os::unix::fs::PermissionsExt;
                kc.set("x", "y", "sk-test-SECRET-1234").unwrap();
                std::fs::set_permissions(root.join("kc"), std::fs::Permissions::from_mode(0o000))
                    .unwrap();
                let e = spawn_vars(&root, &kc, "corp").unwrap_err();
                std::fs::set_permissions(root.join("kc"), std::fs::Permissions::from_mode(0o700))
                    .unwrap();
                assert!(
                    e.starts_with("AI profile corp: keychain error: fake keychain:"),
                    "{e}"
                );
            }
        }
    }

    #[test]
    fn mutations_and_changes() {
        let root = tmp("mut");
        let kc = Keychain::Fake(root.join("kc"));
        let c = |k: &str, o: Value, n: Value| vec![(k.to_owned(), o, n)];
        let corp = json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"sonnet": "gw-sonnet"}});
        assert_eq!(
            upsert_profile(&root, "corp", &corp, Via::Cli),
            Ok(c("corp", Value::Null, json!("endpoint")))
        );
        let mut corp2 = corp.clone();
        corp2["models"]["sonnet"] = json!("gw-sonnet-2");
        corp2["auth"] = json!("apikey");
        assert_eq!(
            upsert_profile(&root, "corp", &corp2, Via::Cli).unwrap(),
            vec![
                ("corp.auth".into(), json!("bearer"), json!("apikey")),
                (
                    "corp.models.sonnet".into(),
                    json!("gw-sonnet"),
                    json!("gw-sonnet-2")
                )
            ]
        );
        assert_eq!(
            upsert_profile(&root, "corp", &json!({"kind": "endpoint"}), Via::Cli).unwrap_err(),
            (400, "ai.profiles.corp.base_url".into())
        );
        assert_eq!(
            set_active(&root, "corp", Via::Cli),
            Ok(c("active", json!("machine"), json!("corp")))
        );
        assert_eq!(set_active(&root, "ghost", Via::Cli).unwrap_err().0, 404);
        assert_eq!(
            set_key(&root, &kc, "corp", "sk-test-SECRET-1234", Via::Cli),
            Ok(c("corp.key", Value::Null, json!("set")))
        );
        let id = config::hub_id(&root, false).unwrap().unwrap();
        assert_eq!(
            kc.get(&service(&id, "corp"), ACCOUNT),
            Ok(Some("sk-test-SECRET-1234".into()))
        );
        assert_eq!(
            set_key(&root, &kc, "corp", "sk-test-SECRET-5678", Via::Cli),
            Ok(c("corp.key", json!("set"), json!("replaced")))
        );
        assert_eq!(
            set_key(&root, &kc, "corp", "short", Via::Cli).unwrap_err(),
            (400, "value".into())
        );
        assert_eq!(
            set_key(&root, &kc, "machine", "sk-test-SECRET-1234", Via::Cli).unwrap_err(),
            (400, "profile".into())
        );
        let missing = Keychain::Missing(crate::keychain::MISSING.into());
        assert_eq!(
            set_key(&root, &missing, "corp", "sk-test-SECRET-1234", Via::Cli).unwrap_err(),
            (503, "keychain_unavailable".into())
        );
        assert_eq!(
            remove_key(&root, &missing, "corp", Via::Cli).unwrap_err().0,
            503
        );
        assert_eq!(
            delete_profile(&root, &kc, "corp", Via::Cli).unwrap_err(),
            (409, "profile_active".into())
        );
        assert_eq!(
            remove_key(&root, &kc, "corp", Via::Cli),
            Ok(c("corp.key", json!("set"), json!("removed")))
        );
        assert_eq!(kc.get(&service(&id, "corp"), ACCOUNT), Ok(None));
        assert_eq!(remove_key(&root, &kc, "corp", Via::Cli), Ok(vec![]));
        set_key(&root, &kc, "corp", "sk-test-SECRET-1234", Via::Cli).unwrap();
        set_active(&root, "machine", Via::Cli).unwrap();
        assert_eq!(
            delete_profile(&root, &kc, "corp", Via::Cli),
            Ok(c("corp", json!("endpoint"), Value::Null))
        );
        assert_eq!(kc.get(&service(&id, "corp"), ACCOUNT), Ok(None));
        assert!(!std::fs::read_to_string(config::path(&root))
            .unwrap()
            .contains("SECRET"));
    }

    #[cfg(unix)]
    fn is_root() -> bool {
        let uid = std::process::Command::new("id").arg("-u").output().unwrap();
        String::from_utf8_lossy(&uid.stdout).trim() == "0"
    }

    /// A non-active `corp` profile with a key in the fake keychain; the hub id.
    #[cfg(unix)]
    fn corp_with_key(root: &Path, kc: &Keychain) -> String {
        let corp = json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"sonnet": "gw-sonnet"}});
        upsert_profile(root, "corp", &corp, Via::Cli).unwrap();
        set_key(root, kc, "corp", "sk-test-SECRET-1234", Via::Cli).unwrap();
        config::hub_id(root, false).unwrap().unwrap()
    }

    /// P2d AC4: a failed save keeps the profile and its key; a writable dir removes both.
    #[cfg(unix)]
    #[test]
    fn delete_profile_save_failure_keeps_key() {
        use std::os::unix::fs::PermissionsExt;
        // ponytail: root writes a 0500 folder anyway, so the case cannot fail there; skipped.
        if is_root() {
            return;
        }
        let root = tmp("delsave");
        let kc = Keychain::Fake(root.join("kc"));
        let id = corp_with_key(&root, &kc);
        let dir = root.join(".dtech-aidlc");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let r = delete_profile(&root, &kc, "corp", Via::Cli);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(r.is_err(), "{r:?}");
        assert!(load(&root)
            .unwrap()
            .profiles
            .iter()
            .any(|p| p.name == "corp"));
        assert_eq!(
            kc.get(&service(&id, "corp"), ACCOUNT),
            Ok(Some("sk-test-SECRET-1234".into()))
        );
        assert!(delete_profile(&root, &kc, "corp", Via::Cli).is_ok());
        assert!(!load(&root)
            .unwrap()
            .profiles
            .iter()
            .any(|p| p.name == "corp"));
        assert_eq!(kc.get(&service(&id, "corp"), ACCOUNT), Ok(None));
    }

    /// P2d: a keychain delete failure after the save is `Ok`, with the orphan in the changes.
    #[cfg(unix)]
    #[test]
    fn delete_profile_orphan_audited() {
        use std::os::unix::fs::PermissionsExt;
        if is_root() {
            return;
        }
        let root = tmp("delorphan");
        let kc = Keychain::Fake(root.join("kc"));
        corp_with_key(&root, &kc);
        std::fs::set_permissions(root.join("kc"), std::fs::Permissions::from_mode(0o500)).unwrap();
        let r = delete_profile(&root, &kc, "corp", Via::Cli);
        std::fs::set_permissions(root.join("kc"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let changes = r.unwrap();
        assert!(
            changes.contains(&(
                "corp.keychain".into(),
                json!("present"),
                json!("delete_failed")
            )),
            "{changes:?}"
        );
        assert!(!load(&root)
            .unwrap()
            .profiles
            .iter()
            .any(|p| p.name == "corp"));
    }

    /// P3b AC17: the view masks the key and warns for an unverified machine profile only.
    #[test]
    fn ai_view_masks_and_warns() {
        let root = tmp("view");
        with_hub(&root, "direct");
        let kc = Keychain::Fake(root.join("kc"));
        set_key(&root, &kc, "direct", "sk-test-SECRET-5678", Via::Cli).unwrap();
        let home = root.join("home");
        let v = view(&root, &home, &[], &kc).unwrap();
        let text = v.to_string();
        assert!(!text.contains("sk-test-SECRET-5678"), "{text}");
        assert!(
            v["env_preview"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r[1] == "****5678"),
            "{v}"
        );
        assert_eq!(v["warn_machine_unverified"], false);
        set_active(&root, "machine", Via::Cli).unwrap();
        assert_eq!(
            view(&root, &home, &[], &kc).unwrap()["warn_machine_unverified"],
            true
        );
        let test = json!({"results": [{"model": "default", "status": "ok"}]});
        record_test(&root, "machine", &test).unwrap();
        assert_eq!(
            view(&root, &home, &[], &kc).unwrap()["warn_machine_unverified"],
            false
        );
    }

    /// P3b AC17: an `inherit` agent resolves through the active profile.
    #[test]
    fn agents_view_inherit_resolves() {
        let root = tmp("agents");
        with_hub(&root, "corp");
        let v = agents_view(&root).unwrap();
        assert_eq!(v["profile"], "corp");
        let rows = v["agents"].as_array().unwrap();
        assert!(!rows.is_empty());
        let active = load(&root).unwrap().active;
        for r in rows {
            let (_, want, source) = resolve_model(&active, r["model"].as_str().unwrap());
            assert_eq!(
                (&r["resolved"], &r["resolved_source"]),
                (&json!(want), &json!(source)),
                "{r}"
            );
        }
        let (_, inherit, _) = resolve_model(&active, "inherit");
        assert_eq!(
            json!(inherit),
            json!("anthropic.claude-sonnet-5-5"),
            "inherit takes corp's default model"
        );
    }

    fn deepseek(options: Value) -> Value {
        let mut p = json!({"kind": "endpoint", "base_url": "https://api.deepseek.com/anthropic", "auth": "bearer",
            "models": {"opus": "deepseek-flash"}, "default_model": "deepseek-flash"});
        for (k, v) in options.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    }

    /// AC19, AC20.
    #[test]
    fn save_refuses_values_that_do_not_work_and_names_the_model() {
        let root = tmp("refuse");
        let save = |p: &Value| upsert_profile(&root, "p", p, Via::Cli);
        let claude = |model: Option<&str>, key: &str, value: Value| {
            let mut p = json!({"kind": "apikey", key: value});
            if let Some(m) = model {
                p["default_model"] = json!(m);
            }
            p
        };
        let unset = "the model Claude Code chooses";
        for (p, names) in [
            (deepseek(json!({"reasoning": "medium"})), "deepseek-flash"),
            (deepseek(json!({"temperature": 0.3})), "deepseek-flash"),
            (
                claude(Some("claude-opus-4-6"), "reasoning", json!("xhigh")),
                "claude-opus-4-6",
            ),
            (
                claude(Some("claude-opus-4-5"), "reasoning", json!("max")),
                "claude-opus-4-5",
            ),
            (
                claude(Some("claude-haiku-4-5"), "reasoning", json!("low")),
                "claude-haiku-4-5",
            ),
            (
                claude(Some("claude-opus-4-6"), "temperature", json!(1)),
                "claude-opus-4-6",
            ),
            (claude(None, "thinking", json!("off")), unset),
            (claude(None, "temperature", json!(1)), unset),
            (claude(None, "top_p", json!(0.99)), unset),
            (claude(None, "max_output_tokens", json!(128_001)), "128,000"),
            (
                deepseek(json!({"thinking": "off", "reasoning": "low"})),
                "thinking is off",
            ),
        ] {
            let (code, message) = save(&p).unwrap_err();
            assert!(code == 422 && message.contains(names), "{p}: {message}");
        }
        assert!(save(&deepseek(json!({"reasoning": "medium"})))
            .unwrap_err()
            .1
            .contains("Values that work: Default, low, high, max."));
        assert!(load(&root).unwrap().profiles.iter().all(|p| p.name != "p"));
        for level in ai_caps::LEVELS {
            save(&claude(None, "reasoning", json!(level))).unwrap();
        }
        let changes = save(&deepseek(json!({"thinking": "off", "temperature": 0.3}))).unwrap();
        assert!(changes.contains(&("p.temperature".into(), Value::Null, json!(0.3))));
        assert!(changes.contains(&("p.reasoning".into(), json!("max"), Value::Null)));
        // An agent's model runs through the profile too.
        let mut other = deepseek(json!({"reasoning": "low"}));
        other["models"] = json!({"opus": "my-model"});
        assert!(save(&other).unwrap_err().1.contains("my-model"));
    }

    fn marks(root: &Path) -> Value {
        config::load(root).unwrap()["ai"]["profiles"]["p"]["image_marks"].clone()
    }

    /// AC23: who and when are the server's, also for a new profile.
    #[test]
    fn person_mark_is_audited() {
        let root = tmp("marks");
        let save = |marks: Value| {
            let p = json!({"kind": "machine", "image_marks": marks});
            upsert_profile(&root, "p", &p, Via::Cli)
        };
        let changes = save(json!({"m": "yes", "gone": null})).unwrap();
        assert_eq!(changes.len(), 2, "{changes:?}");
        assert_eq!(changes[0], ("p".into(), Value::Null, json!("machine")));
        let first = marks(&root)["m"].clone();
        assert_eq!(
            changes[1],
            ("p.image_marks.m".into(), Value::Null, first.clone())
        );
        assert_eq!(
            (&first["value"], &first["by"]),
            (&json!("yes"), &json!(util::who()))
        );
        // The same value keeps its old mark, and a sent `by` and `at` count for nothing.
        let sent = json!({"m": {"value": "yes", "by": "eve", "at": "1999"}});
        assert_eq!(save(sent), Ok(vec![]));
        assert_eq!(marks(&root)["m"], first);
        let sent = json!({"m": {"value": "no", "by": "eve", "at": "1999"}});
        let changes = save(sent).unwrap();
        let second = marks(&root)["m"].clone();
        assert_eq!(changes, [("p.image_marks.m".into(), first, second.clone())]);
        assert_eq!(
            (&second["value"], &second["by"]),
            (&json!("no"), &json!(util::who()))
        );
        assert_ne!(second["at"], "1999");
        let changes = save(json!({"m": null})).unwrap();
        assert_eq!(changes, [("p.image_marks.m".into(), second, Value::Null)]);
        assert_eq!(marks(&root), Value::Null);
        for bad in [json!("yes"), json!({"m": "maybe"}), json!({"m m": "yes"})] {
            assert_eq!(save(bad).unwrap_err().0, 422);
        }
    }

    #[test]
    fn save_without_marks_keeps_them() {
        let root = tmp("keep");
        let save = |p: Value| upsert_profile(&root, "p", &p, Via::Cli).unwrap();
        save(json!({"kind": "machine", "default_model": "m", "image_marks": {"m": "no"}}));
        let before = marks(&root);
        save(json!({"kind": "machine"}));
        save(json!({"kind": "machine", "image_marks": {"other": "yes"}}));
        assert_eq!(marks(&root)["m"], before["m"]);
        assert_eq!(marks(&root).as_object().unwrap().len(), 2);
        assert_eq!(
            load(&root).unwrap().profiles.len(),
            2,
            "the stored form loads"
        );
    }

    /// AC40: nothing is added to or asked of an old profile.
    #[test]
    fn profile_of_2_41_0_loads_unchanged() {
        let root = tmp("old");
        with_ai(&root, three());
        let before = std::fs::read(config::path(&root)).unwrap();
        for p in load(&root).unwrap().profiles {
            assert!(p.options.is_empty() && p.image_marks.is_empty() && p.thinking());
        }
        assert_eq!(std::fs::read(config::path(&root)).unwrap(), before);
        let corp = three()["profiles"]["corp"].clone();
        assert_eq!(upsert_profile(&root, "corp", &corp, Via::Cli), Ok(vec![]));
        assert_eq!(
            config::load(&root).unwrap()["ai"],
            three(),
            "a save adds no key"
        );
    }

    /// AC23: a Test counts for the address it was made with, and a later Test keeps it.
    #[test]
    fn result_of_another_address_does_not_count() {
        let root = tmp("address");
        let p = |url: &str| {
            json!({"kind": "endpoint", "base_url": url, "auth": "bearer", "default_model": "m",
            "models": {"opus": "m", "sonnet": "m"}, "reasoning": "high"})
        };
        let test = |list: &str, row: Value| {
            let mut row = row;
            row["model"] = json!("m");
            row["base_url"] = json!("https://a.example");
            row["at"] = json!("2026-12-28T00:00:00Z");
            record_test(&root, "p", &json!({"at": "x", "results": [], list: [row]})).unwrap();
        };
        assert_eq!(
            upsert_profile(&root, "p", &p("https://a.example"), Via::Cli)
                .unwrap_err()
                .0,
            422
        );
        test("pictures", json!({"value": "yes"}));
        test(
            "tried",
            json!({"key": "reasoning", "value": "high", "result": "accepted"}),
        );
        test(
            "tried",
            json!({"key": "reasoning", "value": "low", "result": "refused"}),
        );
        upsert_profile(&root, "p", &p("https://a.example"), Via::Cli).unwrap();
        let mark = |url: &str| {
            let profile = Profile::from_json("p", &p(url));
            ai_caps::image_mark(&profile, "m", &tests_of(&root, &profile)).value
        };
        assert_eq!(mark("https://a.example"), ai_caps::Sees::Yes);
        assert_eq!(mark("https://b.example"), ai_caps::Sees::Unknown);
        assert_eq!(
            upsert_profile(&root, "p", &p("https://b.example"), Via::Cli)
                .unwrap_err()
                .0,
            422
        );
        // A new result replaces only its own old one.
        test("pictures", json!({"value": "no"}));
        let stored = last_tests(&root)["p"].clone();
        assert_eq!(stored["pictures"].as_array().unwrap().len(), 1);
        assert_eq!(stored["tried"].as_array().unwrap().len(), 2);
        assert_eq!(mark("https://a.example"), ai_caps::Sees::No);
    }
}
