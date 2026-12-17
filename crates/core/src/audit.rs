//! The settings audit (P3b R6): every settings write records its own changes here, so the CLI
//! and the board audit the same way. Hub settings go to `<hub>/.dtech-aidlc/settings-audit.jsonl`,
//! machine settings (registry, port, token) to `<home>/settings-audit.jsonl`. Values are never
//! secrets: setters pass `"set"`, `"replaced"` or `"removed"` for keys and tokens.

use crate::util;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;

/// `(key, old, new)` of one changed setting.
pub type Change = (String, Value, Value);

/// Which adapter made the change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Via {
    Cli,
    Board,
}

impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Via::Cli => "cli",
            Via::Board => "board",
        }
    }
}

/// Where the audit file lives: a hub root, or the machine home dir.
#[derive(Clone, Copy, Debug)]
pub enum Scope<'a> {
    Hub(&'a Path),
    Machine(&'a Path),
}

/// Appends `{group, key, old, new, actor:"local", via, at}` per change. A failed append is
/// logged without values and does not fail the write it follows, which has already happened.
pub fn record(scope: Scope, group: &str, changes: &[Change], via: Via) {
    if changes.is_empty() {
        return;
    }
    let path = match scope {
        Scope::Hub(hub) => hub.join(".dtech-aidlc").join("settings-audit.jsonl"),
        Scope::Machine(home) => home.join("settings-audit.jsonl"),
    };
    let text: String = changes
        .iter()
        .map(|(key, old, new)| {
            let line = json!({"group": group, "key": key, "old": old, "new": new, "actor": "local", "via": via.as_str(), "at": util::now_iso()});
            format!("{line}\n")
        })
        .collect();
    let appended = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
        .and_then(|mut f| f.write_all(text.as_bytes()));
    if appended.is_err() {
        eprintln!("audit: append failed for {group}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::Keychain;
    use crate::{ai, config, extension, github, home, hub, repos};
    use std::path::PathBuf;

    const AI_KEY: &str = "sk-test-SECRET-5678";
    const PAT: &str = "github_pat_TEST_SECRET_9877";

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("dtech-aidlc-audit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn lines(path: &Path) -> Vec<Value> {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn keys(path: &Path) -> Vec<(String, String)> {
        lines(path)
            .iter()
            .map(|l| {
                (
                    l["group"].as_str().unwrap().to_owned(),
                    l["key"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    /// The hub's settings audit, its extensions audit, the machine audit, and the board token.
    struct Fx {
        hub: PathBuf,
        home: PathBuf,
        kc: Keychain,
        token: String,
    }

    fn fixture(name: &str) -> Fx {
        let t = tmp(name);
        let home = t.join("home");
        hub::init(&home, &t.join("hub"), Some("Hub")).unwrap();
        let token = home::token_or_create(&home).unwrap();
        Fx {
            hub: t.join("hub").canonicalize().unwrap(),
            home,
            kc: Keychain::Fake(t.join("kc")),
            token,
        }
    }

    fn hub_file(fx: &Fx) -> PathBuf {
        fx.hub.join(".dtech-aidlc/settings-audit.jsonl")
    }

    /// Calls every hub setter once with a real change.
    fn write_hub_settings(fx: &Fx, via: Via) {
        let h = &fx.hub;
        hub::set_general(h, "Pay", "", via).unwrap();
        let mut w = hub::workflow(h).unwrap();
        w["max_parallel"] = json!(2);
        hub::set_workflow(h, &w, via).unwrap();
        repos::add_hub(
            h,
            &json!({"name": "app", "github": "acme/app", "description": "App"}),
            via,
        )
        .unwrap();
        repos::edit_hub(
            h,
            "app",
            &json!({"name": "app", "github": "acme/app", "description": "App 2"}),
            via,
        )
        .unwrap();
        repos::delete_hub(h, "app", via).unwrap();
        ai::upsert_profile(h, "corp", &json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"sonnet": "gw-sonnet"}}), via).unwrap();
        ai::set_key(h, &fx.kc, "corp", AI_KEY, via).unwrap();
        ai::set_active(h, "corp", via).unwrap();
        ai::set_active(h, "machine", via).unwrap();
        ai::remove_key(h, &fx.kc, "corp", via).unwrap();
        ai::delete_profile(h, &fx.kc, "corp", via).unwrap();
        github::set_method(h, "B", via).unwrap();
        github::set_token(h, &fx.kc, PAT, via).unwrap();
        github::remove_token(h, &fx.kc, via).unwrap();
        config::set(h, "dtech-aidlc-tester", "haiku", via).unwrap();
        extension::save_hub(
            h,
            "agent",
            "dtech-aidlc-designer",
            "Agent note.\n",
            None,
            false,
            via,
        )
        .unwrap();
    }

    /// P3b AC15: every setter audits itself in core, one line per change, with `via`, in the
    /// right file, and never a secret.
    #[test]
    fn every_setter_audits_once() {
        let fx = fixture("every");
        write_hub_settings(&fx, Via::Cli);
        let gone = fx.home.join("gone");
        std::fs::create_dir_all(&gone).unwrap();
        let root = home::register(&fx.home, &gone, false).unwrap();
        std::fs::remove_dir_all(&gone).unwrap();
        home::remove_missing(&fx.home, &root.name, Via::Cli).unwrap();
        home::set_port(&fx.home, Some(7500), Via::Cli).unwrap();
        let new_token = home::rotate_token(&fx.home, Via::Cli).unwrap();

        let want_hub = [
            ("general", "name"),
            ("workflow", "max_parallel"),
            ("repos", "app"),
            ("repos", "app"),
            ("repos", "app"),
            ("ai", "corp"),
            ("ai", "corp.key"),
            ("ai", "active"),
            ("ai", "active"),
            ("ai", "corp.key"),
            ("ai", "corp"),
            ("github", "method"),
            ("github", "token"),
            ("github", "token"),
            ("agents", "dtech-aidlc-tester.model"),
        ];
        let owned = |w: &[(&str, &str)]| {
            w.iter()
                .map(|(g, k)| ((*g).to_owned(), (*k).to_owned()))
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&hub_file(&fx)), owned(&want_hub));
        let machine = fx.home.join("settings-audit.jsonl");
        assert_eq!(
            keys(&machine),
            owned(&[
                ("registry", root.name.as_str()),
                ("access", "port"),
                ("access", "token")
            ])
        );
        let ext = lines(&fx.hub.join(".dtech-aidlc/extensions-audit.jsonl"));
        assert_eq!(
            (ext.len(), &ext[0]["via"], &ext[0]["actor"]),
            (1, &json!("cli"), &json!("local"))
        );
        for l in lines(&hub_file(&fx)).iter().chain(lines(&machine).iter()) {
            assert_eq!(
                (&l["actor"], &l["via"]),
                (&json!("local"), &json!("cli")),
                "{l}"
            );
        }
        for f in [
            hub_file(&fx),
            machine,
            fx.hub.join(".dtech-aidlc/extensions-audit.jsonl"),
        ] {
            let text = std::fs::read_to_string(&f).unwrap();
            for secret in [AI_KEY, PAT, fx.token.as_str(), new_token.as_str()] {
                assert!(!text.contains(secret), "{} holds a secret", f.display());
            }
        }
    }

    /// A repeated write that changes nothing adds no line.
    #[test]
    fn no_op_write_adds_no_line() {
        let fx = fixture("noop");
        hub::set_general(&fx.hub, "Pay", "", Via::Board).unwrap();
        let before = keys(&hub_file(&fx)).len();
        hub::set_general(&fx.hub, "Pay", "", Via::Board).unwrap();
        repos::add_hub(
            &fx.hub,
            &json!({"name": "app", "github": "acme/app", "description": "App"}),
            Via::Board,
        )
        .unwrap();
        repos::edit_hub(
            &fx.hub,
            "app",
            &json!({"name": "app", "github": "acme/app", "description": "App"}),
            Via::Board,
        )
        .unwrap();
        config::set(&fx.hub, "dtech-aidlc-tester", "default", Via::Board).unwrap();
        home::set_port(&fx.home, None, Via::Board).unwrap();
        assert_eq!(
            keys(&hub_file(&fx)).len(),
            before + 1,
            "only the repo add is a change"
        );
        assert!(!fx.home.join("settings-audit.jsonl").exists());
    }

    /// An append that cannot happen is logged and returns normally.
    #[test]
    fn record_unwritable_returns() {
        let t = tmp("unwritable");
        std::fs::create_dir_all(t.join("settings-audit.jsonl")).unwrap();
        record(
            Scope::Machine(&t),
            "access",
            &[("port".into(), Value::Null, json!(1))],
            Via::Cli,
        );
        record(
            Scope::Hub(&t.join("no-hub")),
            "general",
            &[("name".into(), Value::Null, json!("x"))],
            Via::Board,
        );
    }
}
