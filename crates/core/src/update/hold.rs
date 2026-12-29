//! The hold of an update: while it is set, no session, reply or host action starts. Whoever
//! starts one reads the hold and records its start in one IMMEDIATE transaction of the machine
//! database, and the update looks for running work in the transaction that sets the hold. So
//! either the update sees the work, or the work sees the hold, in every process of this machine.

use super::{app_value, set_app_value};
use crate::ask::{refuse, Refused};
use crate::runner::{Run, Session};
use crate::{assistant, db, home, intent};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::json;
use std::path::{Path, PathBuf};

/// The row of table `app` with the hold.
const KEY: &str = "update_hold";
/// A hold ends by itself after this time, so an update that died blocks nothing for long.
const LASTS_MS: i64 = 15 * 60 * 1000;
/// What waits says this.
pub const WAITS: &str = "An update of the hub is being installed. Try again when it has ended.";

/// Whether an update holds new work at `now_ms`. Ask in the transaction that records the start.
pub fn is_held(c: &Connection, now_ms: i64) -> Result<bool, String> {
    let until = app_value(c, KEY)?.and_then(|v| v["until_ms"].as_i64());
    // An end further away than a hold lasts comes from a clock that was set back since.
    Ok(until.is_some_and(|until| now_ms < until && until - now_ms <= LASTS_MS))
}

/// Refuses the start of a reply or a host action while an update holds it.
pub fn refuse_if_held(c: &Connection, now_ms: i64) -> Result<(), Refused> {
    if is_held(c, now_ms).map_err(unavailable)? {
        return Err(refuse(409, "update_running", WAITS));
    }
    Ok(())
}

/// Removes the hold, whoever set it: for a program that has ended or undone an update.
pub(super) fn remove(home: &Path) -> Result<(), String> {
    db::open(home)?
        .execute("DELETE FROM app WHERE key = ?1", [KEY])
        .map(drop)
        .map_err(db::s)
}

/// The right to update, held by one process at a time. Dropping it removes the hold.
pub struct Hold {
    home: PathBuf,
    _lock: Lock,
    is_handed_over: bool,
}

impl Hold {
    /// Locks `<home>/update.lock` and sets the hold, unless work is running in a registered hub.
    pub fn take(home: &Path, now_ms: i64) -> Result<Hold, Refused> {
        let hold = Hold {
            home: home.to_owned(),
            _lock: Lock::take(home)?,
            is_handed_over: false,
        };
        hold.look(now_ms)?;
        Ok(hold)
    }

    /// Looks for running work and lets the hold last its full time from `now_ms` on. Called
    /// again right before the programs are replaced: the first hold may have ended during a slow
    /// download, and an older program does not know the hold.
    pub fn look(&self, now_ms: i64) -> Result<(), Refused> {
        let mut c = db::open(&self.home).map_err(unavailable)?;
        let tx = db::immediate(&mut c).map_err(unavailable)?;
        let runs = runs(&tx)?;
        let live: Vec<&Known> = runs.iter().filter(|k| k.run.is_live()).collect();
        if !live.is_empty() {
            let names = live.iter().map(|k| k.name()).collect::<Vec<_>>().join(", ");
            let (what, them) = match live.len() {
                1 => ("A session is running", "it"),
                _ => ("Sessions are running", "them"),
            };
            let message = format!("{what}: {names}. Wait until the work ends or pause {them}, then press Update again.");
            return Err(refuse(409, "session_running", message));
        }
        reply_running(&tx, now_ms)?;
        host_action_running(&tx)?;
        set_app_value(&tx, KEY, &json!({"until_ms": now_ms + LASTS_MS})).map_err(unavailable)?;
        tx.commit().map_err(unavailable)?;
        // After the commit, because the system may answer slowly: no session starts any more, so
        // what is left can only end.
        runs.iter().try_for_each(Known::has_ended)
    }

    /// Keeps the hold for the new program, which removes it when it serves.
    pub fn hand_over(&mut self) {
        self.is_handed_over = true;
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        if !self.is_handed_over {
            if let Err(e) = remove(&self.home) {
                eprintln!("update: the hold stays for up to 15 minutes: {e}");
            }
        }
    }
}

/// The lock `<home>/update.lock`: one process at a time updates, or proves a new version. It is
/// released at the end of this value, of the process, and at `exec`.
pub(super) struct Lock(std::fs::File);

impl Lock {
    pub(super) fn take(home: &Path) -> Result<Lock, Refused> {
        home::ensure_dir(home).map_err(unavailable)?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(home.join("update.lock"))
            .map_err(unavailable)?;
        match file.try_lock() {
            Ok(()) => Ok(Lock(file)),
            Err(std::fs::TryLockError::WouldBlock) => Err(refuse(
                409,
                "update_running",
                "An update is already being installed.",
            )),
            Err(std::fs::TryLockError::Error(e)) => Err(unavailable(e)),
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing is not enough: a process that starts right now has the open file until its
        // `exec`, and would keep the lock.
        let _ = self.0.unlock();
    }
}

fn unavailable(e: impl std::fmt::Display) -> Refused {
    refuse(
        500,
        "update_failed",
        format!("The update cannot start: {e}"),
    )
}

/// The run of an intent in a registered hub.
struct Known {
    hub: PathBuf,
    intent: String,
    run: Run,
}

impl Known {
    /// `"<title>" (<stage>)`, as a person knows it.
    fn name(&self) -> String {
        let title = intent::state(&self.hub, &self.intent)
            .ok()
            .and_then(|st| st["title"].as_str().map(str::to_owned))
            .unwrap_or_else(|| self.intent.clone());
        format!("\"{title}\" ({})", self.run.stage)
    }

    /// Refused while the recorded process may still run, whatever the state says.
    fn has_ended(&self) -> Result<(), Refused> {
        let now = self.run.session();
        let next = match now {
            Session::Gone => return Ok(()),
            Session::Runs => "Wait until it has stopped, then press Update again.".to_owned(),
            Session::Unknown => self.run.way_out(now).unwrap_or_default(),
        };
        let message = format!("A session still has a process: {}. {next}", self.name());
        Err(refuse(409, "session_running", message))
    }
}

/// The runs of every registered hub, read in `tx`.
fn runs(tx: &Transaction) -> Result<Vec<Known>, Refused> {
    let hubs = home::read_roots(tx).map_err(unavailable)?;
    let mut st = tx
        .prepare("SELECT intent, json FROM runner WHERE hub = ?1 ORDER BY intent")
        .map_err(unavailable)?;
    let mut found = Vec::new();
    for hub in hubs.into_iter().filter(|r| r.hub) {
        let rows = st
            .query_map([db::key(&hub.path)], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(unavailable)?;
        for (intent, text) in rows {
            let run = serde_json::from_str(&text)
                .ok()
                .and_then(|v| Run::from_json(&v).ok());
            if let Some(run) = run {
                found.push(Known {
                    hub: hub.path.clone(),
                    intent,
                    run,
                });
            }
        }
    }
    Ok(found)
}

/// Refused while the Assistant of any hub writes a reply. A row older than a
/// reply can last was left by a hub that crashed.
fn reply_running(tx: &Transaction, now_ms: i64) -> Result<(), Refused> {
    let oldest = now_ms - assistant::REPLY_LIMIT.as_millis() as i64 - 60_000;
    let is_writing: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM assistant_messages m JOIN roots r ON r.path = m.hub
             WHERE m.state = 'writing' AND m.at_ms > ?1)",
            params![oldest],
            |r| r.get(0),
        )
        .map_err(unavailable)?;
    if is_writing {
        let message =
            "The Assistant is writing a reply. Wait for it or stop it, then press Update again.";
        return Err(refuse(409, "assistant_busy", message));
    }
    Ok(())
}

/// Refused while a host command of any hub runs, or may still run because its hub ended without
/// writing its end: that hub ends it when it starts again.
pub(crate) fn host_action_running(tx: &Transaction) -> Result<(), Refused> {
    let hub = tx
        .query_row(
            "SELECT h.hub FROM host_runs h JOIN roots r ON r.path = h.hub
             WHERE h.state = 'running' LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(unavailable)?;
    let Some(hub) = hub else { return Ok(()) };
    let message = format!(
        "A host command is running in the hub {hub}. Wait for it or stop it, then press Update \
         again. If that hub is not running, start it once."
    );
    Err(refuse(409, "host_busy", message))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::update::tests::home;

    pub(crate) fn set(c: &Connection, until_ms: i64) {
        set_app_value(c, KEY, &json!({"until_ms": until_ms})).unwrap();
    }

    #[test]
    fn hold_ends_after_fifteen_minutes() {
        let home = home("hold-ends");
        let hold = Hold::take(&home, 1_000).unwrap();
        let held = |now_ms| is_held(&db::open(&home).unwrap(), now_ms).unwrap();
        assert!(held(1_000));
        assert!(held(1_000 + LASTS_MS - 1));
        assert!(!held(1_000 + LASTS_MS));
        assert!(!held(-LASTS_MS), "the clock was set back");

        hold.look(500_000).unwrap();
        assert!(held(500_000 + LASTS_MS - 1));

        drop(hold);
        assert!(!held(1_000));
    }

    #[test]
    fn hold_is_taken_once() {
        let home = home("hold-once");
        let first = Hold::take(&home, 1_000).unwrap();
        let refused = Hold::take(&home, 1_000).err().unwrap();
        assert_eq!((refused.status, refused.code), (409, "update_running"));
        assert!(is_held(&db::open(&home).unwrap(), 1_000).unwrap());
        drop(first);
        Hold::take(&home, 1_000).unwrap();
    }

    #[test]
    fn hold_that_was_handed_over_stays_until_it_is_removed() {
        let home = home("hold-over");
        let mut hold = Hold::take(&home, 1_000).unwrap();
        hold.hand_over();
        drop(hold);
        assert!(is_held(&db::open(&home).unwrap(), 1_000).unwrap());
        remove(&home).unwrap();
        assert!(!is_held(&db::open(&home).unwrap(), 1_000).unwrap());
    }
}
