//! The settings audit (P3b R6): every settings write records its own changes here, so the CLI
//! and the board audit the same way. Rows live in the machine database (`db`), table `audit`:
//! `scope` is `machine` (registry, port, token) or the hub's `db::key`, `log` is `settings`,
//! `extensions`, `removals` (who deleted an intent's worktrees, alone or with its task, see
//! `removal` and `task_deletion`), `assistant` (the proposals a person confirmed) or `terminal`
//! (machine scope, see `terminal`), `json` is one line. Values are never secrets: setters pass `"set"`, `"replaced"` or `"removed"` for keys
//! and tokens.

use crate::{db, util};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::Path;

/// `(key, old, new)` of one changed setting.
pub type Change = (String, Value, Value);

/// Which adapter made the change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Via {
    Cli,
    Board,
    /// A person confirmed what the Assistant proposed.
    Assistant,
}

impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Via::Cli => "cli",
            Via::Board => "board",
            Via::Assistant => "assistant",
        }
    }
}

/// Whose audit: a hub root, or the machine home dir.
#[derive(Clone, Copy, Debug)]
pub enum Scope<'a> {
    Hub(&'a Path),
    Machine(&'a Path),
}

/// The connection and `scope` column of `scope`: the machine rows live in `home`'s database,
/// a hub's rows in the default home's.
fn open(scope: Scope) -> Result<(Connection, String), String> {
    match scope {
        Scope::Machine(home) => Ok((db::open(home)?, "machine".into())),
        Scope::Hub(hub) => Ok((db::open_default()?, db::key(hub))),
    }
}

/// Appends `{group, key, old, new, actor:"local", via, at}` per change. A failed append is
/// logged without values and does not fail the write it follows, which has already happened.
pub fn record(scope: Scope, group: &str, changes: &[Change], via: Via) {
    if changes.is_empty() {
        return;
    }
    let lines: Vec<Value> = changes
        .iter()
        .map(|(key, old, new)| json!({"group": group, "key": key, "old": old, "new": new, "actor": "local", "via": via.as_str(), "at": util::now_iso()}))
        .collect();
    if append_all(scope, "settings", &lines).is_err() {
        eprintln!("audit: append failed for {group}");
    }
}

/// Appends one line to `log` (`settings`, `extensions`, `removals`, `assistant` or `terminal`).
pub fn append(scope: Scope, log: &str, line: &Value) -> Result<(), String> {
    append_all(scope, log, std::slice::from_ref(line))
}

/// All lines in one IMMEDIATE transaction: either all of them are there or none.
pub(crate) fn append_all(scope: Scope, log: &str, lines: &[Value]) -> Result<(), String> {
    let (mut c, key) = open(scope)?;
    let tx = db::immediate(&mut c).map_err(db::s)?;
    for l in lines {
        append_in(&tx, &key, log, l)?;
    }
    tx.commit().map_err(db::s)
}

/// Adds one line on the given connection, for the scope column `key`: in a transaction it is there
/// only if what it tells about is.
pub(crate) fn append_in(c: &Connection, key: &str, log: &str, line: &Value) -> Result<(), String> {
    c.execute(
        "INSERT INTO audit(scope, log, json) VALUES(?1, ?2, ?3)",
        params![key, log, line.to_string()],
    )
    .map(drop)
    .map_err(db::s)
}

/// The last `n` lines of `log`, newest first; a database error reads as none.
pub fn tail(scope: Scope, log: &str, n: usize) -> Vec<Value> {
    let Ok((c, key)) = open(scope) else {
        return Vec::new();
    };
    let rows = c
        .prepare("SELECT json FROM audit WHERE scope = ?1 AND log = ?2 ORDER BY id DESC LIMIT ?3")
        .and_then(|mut st| {
            st.query_map(params![key, log, n as i64], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default();
    rows.iter()
        .filter_map(|t| serde_json::from_str(t).ok())
        .collect()
}

/// All lines of `log`, oldest first. Unlike [`tail`], a database error is returned: a caller that
/// decides by these lines must not take an unreadable log for an empty one.
pub fn lines(scope: Scope, log: &str) -> Result<Vec<Value>, String> {
    let (c, key) = open(scope)?;
    lines_with(&c, &key, log)
}

/// [`lines`] on the given connection, for the scope column `key`.
pub(crate) fn lines_with(c: &Connection, key: &str, log: &str) -> Result<Vec<Value>, String> {
    let mut st = c
        .prepare("SELECT json FROM audit WHERE scope = ?1 AND log = ?2 ORDER BY id")
        .map_err(db::s)?;
    let rows = st
        .query_map(params![key, log], |r| r.get::<_, String>(0))
        .map_err(db::s)?;
    rows.map(|r| serde_json::from_str(&r.map_err(db::s)?).map_err(db::s))
        .collect()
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
            std::env::temp_dir().join(format!("dtech-aidlc-audit-{name}-{}", crate::util::uniq()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn keys(scope: Scope) -> Vec<(String, String)> {
        lines(scope, "settings")
            .unwrap()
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

    fn hub_scope(fx: &Fx) -> Scope<'_> {
        Scope::Hub(&fx.hub)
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
    /// right scope and log, and never a secret.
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
        assert_eq!(keys(hub_scope(&fx)), owned(&want_hub));
        let machine = Scope::Machine(&fx.home);
        assert_eq!(
            keys(machine),
            owned(&[
                ("registry", root.name.as_str()),
                ("access", "port"),
                ("access", "token")
            ])
        );
        let ext = lines(hub_scope(&fx), "extensions").unwrap();
        assert_eq!(
            (ext.len(), &ext[0]["via"], &ext[0]["actor"]),
            (1, &json!("cli"), &json!("local"))
        );
        let hub_lines = lines(hub_scope(&fx), "settings").unwrap();
        for l in hub_lines
            .iter()
            .chain(lines(machine, "settings").unwrap().iter())
        {
            assert_eq!(
                (&l["actor"], &l["via"]),
                (&json!("local"), &json!("cli")),
                "{l}"
            );
        }
        let secrets = [AI_KEY, PAT, fx.token.as_str(), new_token.as_str()];
        // The hub rows live in the shared test database, which other tests write to: check the
        // rows. The machine rows live in this test's own home: check its bytes.
        for l in hub_lines.iter().chain(ext.iter()) {
            for secret in secrets {
                assert!(!l.to_string().contains(secret), "{l} holds a secret");
            }
        }
        for f in std::fs::read_dir(&fx.home).unwrap().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if name.starts_with(crate::db::FILE) {
                let bytes = std::fs::read(f.path()).unwrap();
                for secret in secrets {
                    assert!(
                        !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                        "{name} holds a secret"
                    );
                }
            }
        }
    }

    /// A repeated write that changes nothing adds no line.
    #[test]
    fn no_op_write_adds_no_line() {
        let fx = fixture("noop");
        hub::set_general(&fx.hub, "Pay", "", Via::Board).unwrap();
        let before = keys(hub_scope(&fx)).len();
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
            keys(hub_scope(&fx)).len(),
            before + 1,
            "only the repo add is a change"
        );
        assert!(keys(Scope::Machine(&fx.home)).is_empty());
    }

    /// Lines come back newest first, at most `n`, per scope and log.
    #[test]
    fn append_and_tail_newest_first() {
        let hub = tmp("tail");
        let scope = Scope::Hub(&hub);
        for i in 1..=3 {
            append(scope, "extensions", &json!({"n": i})).unwrap();
        }
        assert_eq!(
            tail(scope, "extensions", 2),
            [json!({"n": 3}), json!({"n": 2})]
        );
        assert!(tail(scope, "settings", 10).is_empty());
    }

    /// Oldest first; a database that cannot be read is an error, not an empty log.
    #[test]
    fn lines_returns_a_database_error() {
        let home = tmp("lines");
        let scope = Scope::Machine(&home);
        for i in 1..=2 {
            append(scope, "removals", &json!({"n": i})).unwrap();
        }
        assert_eq!(
            lines(scope, "removals").unwrap(),
            [json!({"n": 1}), json!({"n": 2})]
        );
        db::open(&home)
            .unwrap()
            .execute_batch("DROP TABLE audit")
            .unwrap();
        assert!(lines(scope, "removals").unwrap_err().contains("audit"));
        assert!(tail(scope, "removals", 5).is_empty());
    }

    /// An append that cannot happen is logged and returns normally.
    #[test]
    fn record_unwritable_returns() {
        let t = tmp("unwritable");
        std::fs::create_dir_all(t.join(crate::db::FILE)).unwrap();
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
