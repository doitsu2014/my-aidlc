//! AC17: the session of each stage has the arguments, environment names and settings that
//! `f72d230` gave it. The file was written by that version and is not written again.

mod common;

use common::tmp;
use dtech_aidlc_core::audit::Via;
use dtech_aidlc_core::keychain::Keychain;
use dtech_aidlc_core::{spawn, stages, terminal};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Names a hub can have that a session must not get, beside those it may get.
const NOT_FOR_SESSIONS: [&str; 6] = [
    "ANTHROPIC_API_KEY",
    "CLAUDECODE",
    "CLAUDE_CONFIG_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "DTECH_AIDLC_CLAUDE",
    "DTECH_AIDLC_INTENT",
];

/// A new home with a hub that has no settings.
struct Places {
    home: PathBuf,
    hub: PathBuf,
}

impl Places {
    fn new() -> Places {
        let root = tmp();
        let (home, hub) = (root.join("home"), root.join("hub"));
        for folder in [&home, &hub.join(".dtech-aidlc")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        Places { home, hub }
    }

    /// The text with the same names for the two folders on every machine and system.
    fn neutral(&self, text: &str) -> String {
        let named = text
            .replace(&self.hub.display().to_string(), "{HUB}")
            .replace(&self.home.display().to_string(), "{HOME}");
        if named == text {
            named
        } else {
            named.replace('\\', "/")
        }
    }

    fn all_neutral(&self, value: &Value) -> Value {
        match value {
            Value::String(text) => json!(self.neutral(text)),
            Value::Array(items) => items.iter().map(|v| self.all_neutral(v)).collect(),
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(k, v)| (k.clone(), self.all_neutral(v)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
}

/// The arguments as text. The agents are named only: their text is no part of this baseline.
fn arguments(args: &[OsString]) -> Vec<String> {
    let mut out: Vec<String> = args
        .iter()
        .map(|a| a.to_str().unwrap().to_owned())
        .collect();
    let agents = out.iter().position(|a| a == "--agents").unwrap() + 1;
    let named: Value = serde_json::from_str(&out[agents]).unwrap();
    let names: Vec<&str> = named
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    out[agents] = names.join(" ");
    out
}

fn session(places: &Places, stage: &str) -> Value {
    let Places { home, hub } = places;
    let base: Vec<(String, String)> = spawn::ALLOW_ENV
        .iter()
        .chain(&NOT_FOR_SESSIONS)
        .map(|name| ((*name).to_owned(), "value".to_owned()))
        .collect();
    let env = spawn::session_env(hub, home, &base, &Keychain::Fake(home.join("kc")), None).unwrap();
    let mut names: Vec<&String> = env.vars.iter().map(|(name, _)| name).collect();
    names.sort();
    let tools = spawn::Tools::from_env(hub, &[]);
    let clone = hub.join("clone");
    let args = spawn::argv(
        &tools,
        hub,
        "sample",
        stage,
        Some("opus"),
        std::slice::from_ref(&clone),
        Path::new("settings.json"),
        &spawn::agents_json(hub).unwrap(),
        Some("session"),
    );
    places.all_neutral(&json!({
        "arguments": arguments(&args),
        "environment": names,
        "settings": spawn::settings_json(home, hub, stage, &[clone]),
    }))
}

fn sessions(places: &Places) -> Value {
    let all = stages::STAGES
        .iter()
        .map(|s| (s.id.to_owned(), session(places, s.id)));
    Value::Object(all.collect())
}

fn baseline() -> Value {
    serde_json::from_str(include_str!("fixtures/stage-f72d230.json")).unwrap()
}

#[test]
fn stage_session_at_any_time_equals_the_baseline() {
    let now = sessions(&Places::new());

    assert!(now == baseline(), "{now:#}");
}

#[test]
fn stage_session_with_permission_prompts_skipped_for_the_assistant_equals_the_baseline() {
    let places = Places::new();
    terminal::set_skip(&places.home, true, Via::Cli).unwrap();

    let now = sessions(&places);

    assert!(now == baseline(), "{now:#}");
}
