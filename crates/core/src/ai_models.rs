//! Fetch models: the model ids an endpoint lists, to fill a profile's alias table. The one
//! network call besides AI Test; the key is the request's (never stored here) or the profile's.

use crate::ai;
use crate::keychain::Keychain;
use serde_json::Value;
use std::path::Path;

/// The Anthropic API, for `apikey` and `oauth` profiles.
const ANTHROPIC_URL: &str = "https://api.anthropic.com";
const ANTHROPIC_VERSION: &str = "2023-06-01";
const OAUTH_BETA: &str = "oauth-2025-04-20";
const TIMEOUT_SECS: u64 = 20;

/// What to list: an endpoint description, with the key that reaches it.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub kind: String,
    pub base_url: Option<String>,
    pub format: String,
    pub auth: String,
    pub key: String,
}

/// `(status, message)`: 400 for a bad or incomplete request, 404 for an unknown profile, 502 for
/// an endpoint that refused or answered something else.
pub type Error = (u16, String);

/// The target of a request `{profile?, kind?, base_url?, format?, auth?, key?}`: each field
/// given wins over the stored profile's; with no `key`, the profile's stored key is used.
pub fn target(root: &Path, kc: &Keychain, req: &Value) -> Result<Target, Error> {
    let s = |k: &str| {
        req[k]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let stored = match s("profile") {
        Some(name) => Some(
            ai::load(root)
                .map_err(|e| (500, e))?
                .profiles
                .into_iter()
                .find(|p| p.name == name)
                .ok_or((404, format!("AI profile {name} does not exist")))?,
        ),
        None => None,
    };
    let from = |k: &str, f: fn(&ai::Profile) -> Option<String>| {
        s(k).or_else(|| stored.as_ref().and_then(f))
    };
    let kind = from("kind", |p| Some(p.kind.clone())).unwrap_or_default();
    let key = match (s("key"), &stored) {
        (Some(k), _) => k,
        (None, Some(p)) if p.needs_key() => ai::key(root, kc, &p.name)
            .map_err(|e| (503, e))?
            .ok_or((400, format!("AI profile {}: no key set", p.name)))?,
        _ => return Err((400, "a key is needed to list models".into())),
    };
    Ok(Target {
        base_url: from("base_url", |p| p.base_url.clone()),
        format: from("format", |p| p.format.clone()).unwrap_or_else(|| "anthropic".into()),
        auth: from("auth", |p| p.auth.clone()).unwrap_or_else(|| "bearer".into()),
        kind,
        key,
    })
}

/// The list URL and request headers of `t`.
fn request(t: &Target) -> Result<(String, Vec<(String, String)>), Error> {
    let h = |k: &str, v: &str| (k.to_owned(), v.to_owned());
    let bearer = h("Authorization", &format!("Bearer {}", t.key));
    let version = h("anthropic-version", ANTHROPIC_VERSION);
    let base = |t: &Target| -> Result<String, Error> {
        let u = t
            .base_url
            .as_deref()
            .ok_or((400, "base_url is required for an endpoint".to_owned()))?;
        if !ai::valid_base_url(u) {
            return Err((
                400,
                "base_url must start with https://, http://localhost or http://127.0.0.1".into(),
            ));
        }
        Ok(u.trim_end_matches('/').to_owned())
    };
    match t.kind.as_str() {
        "apikey" => Ok((
            format!("{ANTHROPIC_URL}/v1/models?limit=1000"),
            vec![h("x-api-key", &t.key), version],
        )),
        "oauth" => Ok((
            format!("{ANTHROPIC_URL}/v1/models?limit=1000"),
            vec![bearer, version, h("anthropic-beta", OAUTH_BETA)],
        )),
        "endpoint" if t.format == "openai" => Ok((format!("{}/models", base(t)?), vec![bearer])),
        "endpoint" => {
            let b = base(t)?;
            let b = b.strip_suffix("/v1").unwrap_or(&b);
            let auth = if t.auth == "apikey" {
                h("x-api-key", &t.key)
            } else {
                bearer
            };
            Ok((format!("{b}/v1/models?limit=1000"), vec![auth, version]))
        }
        k => Err((400, format!("a {k} profile has no model list"))),
    }
}

/// The model ids of a list answer: `data[]` or `models[]`, each `id` or `name`, sorted.
pub fn ids(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = ["data", "models"]
        .iter()
        .filter_map(|k| v[k].as_array())
        .flatten()
        .filter_map(|m| m["id"].as_str().or_else(|| m["name"].as_str()))
        .filter(|id| ai::valid_model_id(id))
        .map(str::to_owned)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The model ids `t` lists. Errors carry the endpoint's own message, the key masked.
pub fn fetch(t: &Target) -> Result<Vec<String>, Error> {
    let (url, headers) = request(t)?;
    let mask = |s: String| crate::util::mask_secrets(&s, std::slice::from_ref(&t.key));
    let (status, body) =
        crate::ai_http::get_json(&url, &headers, TIMEOUT_SECS).map_err(|e| (502, mask(e)))?;
    if !(200..300).contains(&status) {
        let why = body["error"]["message"]
            .as_str()
            .or_else(|| body["error"].as_str())
            .or_else(|| body["message"].as_str())
            .map_or_else(|| body.to_string(), str::to_owned);
        let why: String = why.chars().take(300).collect();
        return Err((502, mask(format!("{url} answered {status}: {why}"))));
    }
    let out = ids(&body);
    if out.is_empty() {
        return Err((502, format!("{url} listed no models")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn t(kind: &str, base: Option<&str>, format: &str, auth: &str) -> Target {
        Target {
            kind: kind.into(),
            base_url: base.map(str::to_owned),
            format: format.into(),
            auth: auth.into(),
            key: "sk-test-SECRET-1234".into(),
        }
    }

    fn header<'a>(h: &'a [(String, String)], k: &str) -> Option<&'a str> {
        h.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }

    #[test]
    fn request_per_kind_and_format() {
        let (u, h) = request(&t("apikey", None, "anthropic", "")).unwrap();
        assert_eq!(u, "https://api.anthropic.com/v1/models?limit=1000");
        assert_eq!(header(&h, "x-api-key"), Some("sk-test-SECRET-1234"));

        let (_, h) = request(&t("oauth", None, "anthropic", "")).unwrap();
        assert_eq!(header(&h, "anthropic-beta"), Some(OAUTH_BETA));
        assert_eq!(
            header(&h, "Authorization"),
            Some("Bearer sk-test-SECRET-1234")
        );

        let (u, h) = request(&t(
            "endpoint",
            Some("https://api.openai.com/v1/"),
            "openai",
            "",
        ))
        .unwrap();
        assert_eq!(u, "https://api.openai.com/v1/models");
        assert_eq!(header(&h, "anthropic-version"), None);

        // An Anthropic base with or without /v1 lists the same path.
        for base in [
            "https://gw.example/anthropic",
            "https://gw.example/anthropic/v1",
        ] {
            let (u, h) = request(&t("endpoint", Some(base), "anthropic", "apikey")).unwrap();
            assert_eq!(u, "https://gw.example/anthropic/v1/models?limit=1000");
            assert_eq!(header(&h, "x-api-key"), Some("sk-test-SECRET-1234"));
        }
    }

    #[test]
    fn request_refuses_bad_targets() {
        assert_eq!(
            request(&t("machine", None, "anthropic", "")).unwrap_err().0,
            400
        );
        assert_eq!(
            request(&t("endpoint", None, "openai", "")).unwrap_err().0,
            400
        );
        let e = request(&t("endpoint", Some("http://10.0.0.1"), "openai", "")).unwrap_err();
        assert!(e.1.contains("https://"), "{e:?}");
    }

    #[test]
    fn ids_from_both_shapes() {
        let v = json!({"data": [{"id": "gpt-5"}, {"id": "claude-opus-5-5"}, {"id": "bad id"}]});
        assert_eq!(ids(&v), ["claude-opus-5-5", "gpt-5"]);
        let v = json!({"models": [{"name": "qwen3:32b"}, {"name": "qwen3:32b"}]});
        assert_eq!(ids(&v), ["qwen3:32b"]);
        assert!(ids(&json!({"object": "list"})).is_empty());
    }
}
