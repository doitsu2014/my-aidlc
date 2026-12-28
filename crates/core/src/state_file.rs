//! The only code that writes an intent's `state.json`.
//!
//! One rule holds for every writer: **read and check first, without a lock; then lock, compare,
//! save.** When the file is no longer byte for byte what was read, nothing is saved and the writer
//! starts again from the new state. So the lock is held for milliseconds: git, hooks, network,
//! database and telemetry never run under it.
//!
//! The order of locks is `worktree::lock`, then this one. Code that holds this lock takes no other
//! lock and calls no other writer.

use crate::intent::{current, intent_dir, GateError};
use crate::{config, stages, util, worktree};
use serde_json::{json, Value};
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How often a writer starts again. Each time means that another writer succeeded.
const ROUNDS: usize = 5;
const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(5);

/// Why the state could not be read or saved. Nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StateError {
    /// There is no such intent.
    Missing(String),
    /// Other writers kept changing the state, or one held the lock too long.
    Busy(String),
    Failed(String),
}

impl From<StateError> for String {
    fn from(e: StateError) -> String {
        match e {
            StateError::Missing(m) | StateError::Busy(m) | StateError::Failed(m) => m,
        }
    }
}

impl From<StateError> for GateError {
    fn from(e: StateError) -> GateError {
        let (status, code) = match e {
            StateError::Missing(_) => (404, "no_intent"),
            StateError::Busy(_) => (409, "state_busy"),
            StateError::Failed(_) => (500, "gate_failed"),
        };
        GateError {
            status,
            code,
            message: e.into(),
        }
    }
}

/// What one round of [`change`] decided.
pub(crate) struct Change<T> {
    value: T,
    save: bool,
    same_file: Option<(PathBuf, Option<String>)>,
    rename: Option<(PathBuf, PathBuf)>,
}

impl<T> Change<T> {
    pub fn save(value: T) -> Self {
        Change {
            value,
            save: true,
            same_file: None,
            rename: None,
        }
    }

    /// Leaves the state as it is.
    pub fn nothing(value: T) -> Self {
        Change {
            save: false,
            ..Change::save(value)
        }
    }

    /// Saves only while the file `path` still has the hash the round checked ([`file_hash`]).
    pub fn while_same(mut self, path: PathBuf, hash: Option<String>) -> Self {
        self.same_file = Some((path, hash));
        self
    }

    /// Renames `from` to `to` after the state is written and before the lock is released. A crash
    /// between the two leaves the new version in the state and the old text in the file, so an
    /// approval is refused. The order must not be changed.
    pub fn then_rename(mut self, from: PathBuf, to: PathBuf) -> Self {
        self.rename = Some((from, to));
        self
    }
}

fn state_path(root: &Path, id: &str) -> PathBuf {
    intent_dir(root, id).join("state.json")
}

/// The version of a stage file; none when it cannot be read.
pub(crate) fn file_hash(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| util::fingerprint(&b))
}

fn read_text(root: &Path, id: &str) -> Result<(String, Value), StateError> {
    if !util::valid_id(id) {
        return Err(StateError::Missing(format!("invalid intent id: {id}")));
    }
    let p = state_path(root, id);
    let text = std::fs::read_to_string(&p).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => StateError::Missing(format!(
            "no intent {id}; run `dtech-aidlc status` to list intents"
        )),
        _ => StateError::Failed(format!("cannot read {}: {e}", util::rel(root, &p))),
    })?;
    match serde_json::from_str::<Value>(&text) {
        Ok(v) if v["stages"].is_object() => Ok((text, v)),
        _ => Err(StateError::Failed(format!(
            "{} is not a valid intent state",
            util::rel(root, &p)
        ))),
    }
}

/// The state of an intent. It needs no lock, because the file is replaced in one step.
pub(crate) fn read(root: &Path, id: &str) -> Result<Value, String> {
    Ok(read_state(root, id)?)
}

/// [`read`], with the kind of the failure.
pub(crate) fn read_state(root: &Path, id: &str) -> Result<Value, StateError> {
    Ok(read_text(root, id)?.1)
}

/// The text to save. The stage that is current gets its gate policy snapshot (spec D7) once,
/// when it opens; a later `gates` change never alters it.
///
/// New in 2.15.0: this reads config.json whenever the intent stays open, so an invalid
/// config.json fails the transition with the config error and writes nothing. In 2.14.0,
/// `approve`, `skip` and agent-review `approve` already failed on it (through `brief()`); the new
/// failures are `start`, `report`, `reject`, `back`, agent-review `reject` and `plan-accept`.
/// `close` and the approve that finishes the last stage take no snapshot and do not read it.
/// Deliberate fail closed (spec D7): a broken config must not drop a human gate.
fn prepare(root: &Path, st: &mut Value) -> Result<String, StateError> {
    let cur = current(st);
    if stages::get(cur).is_some() && st["stages"][cur].get("policy").is_none() {
        if let Some(p) = config::gate_policy(root, cur).map_err(StateError::Failed)? {
            st["stages"][cur]["policy"] = json!(p);
        }
    }
    st["stage"] = json!(cur);
    Ok(serde_json::to_string_pretty(st).expect("json") + "\n")
}

fn save(root: &Path, id: &str, text: &str) -> Result<(), StateError> {
    let p = state_path(root, id);
    util::write_atomic(&p, text)
        .map_err(|e| StateError::Failed(format!("cannot write {}: {e}", util::rel(root, &p))))
}

/// Writes the first state of a new intent, whose folder the caller just created: nobody else can
/// know it yet, so it needs no lock.
pub(crate) fn create(root: &Path, id: &str, st: &mut Value) -> Result<(), String> {
    let text = prepare(root, st)?;
    Ok(save(root, id, &text)?)
}

/// Changes the state of an intent. `f` gets a copy of what was read, checks it and changes it; it
/// may run git and take its time, and it runs again when another writer was faster. Returns the
/// value of the last round and the state as it is saved now.
///
/// A caller that decides on one version must fix it in the first round.
pub(crate) fn change<T, E: From<StateError>>(
    root: &Path,
    id: &str,
    mut f: impl FnMut(&mut Value) -> Result<Change<T>, E>,
) -> Result<(T, Value), E> {
    for _ in 0..ROUNDS {
        let (before, mut st) = read_text(root, id)?;
        let done = f(&mut st)?;
        if !done.save {
            return Ok((done.value, st));
        }
        let text = prepare(root, &mut st)?;
        #[cfg(test)]
        hook::run(hook::Point::BeforeLock);
        let _lock = lock(root, id)?;
        let same_state = std::fs::read(state_path(root, id)).is_ok_and(|b| b == before.as_bytes());
        let same_file = done
            .same_file
            .as_ref()
            .is_none_or(|(path, hash)| file_hash(path) == *hash);
        if !same_state || !same_file {
            continue;
        }
        save(root, id, &text)?;
        #[cfg(test)]
        if hook::run(hook::Point::BeforeRename) {
            return Err(StateError::Failed("crashed".into()).into());
        }
        if let Some((from, to)) = &done.rename {
            if let Err(e) = std::fs::rename(from, to) {
                // Not a crash, so the old state can come back: nothing was saved then.
                save(root, id, &before)?;
                let to = util::rel(root, to);
                return Err(StateError::Failed(format!("cannot write {to}: {e}")).into());
            }
        }
        return Ok((done.value, st));
    }
    Err(busy(id).into())
}

fn busy(id: &str) -> StateError {
    StateError::Busy(format!(
        "{id} is being changed by something else; nothing was saved. Try again"
    ))
}

/// Held while the state is compared and written.
struct StateLock(File);

impl Drop for StateLock {
    /// See `worktree::IntentLock`: a child process can hold a copy of the handle.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// An OS file lock on `.trash/<id>.state.lock`, next to the lock of the worktrees, where git
/// ignores it. An intent id has no dot, so the two names never meet.
fn lock(root: &Path, id: &str) -> Result<StateLock, StateError> {
    let (path, file) =
        worktree::open_lock(root, &format!("{id}.state.lock")).map_err(StateError::Failed)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(StateLock(file)),
            Err(TryLockError::WouldBlock) if start.elapsed() < LOCK_WAIT => {
                std::thread::sleep(LOCK_POLL)
            }
            Err(TryLockError::WouldBlock) => return Err(busy(id)),
            Err(TryLockError::Error(e)) => {
                return Err(StateError::Failed(format!("{}: {e}", path.display())))
            }
        }
    }
}

/// Writes a state as a fixture, without a lock.
#[cfg(test)]
pub(crate) fn put(root: &Path, st: &mut Value) -> Result<(), String> {
    let id = st["id"].as_str().unwrap_or_default().to_owned();
    create(root, &id, st)
}

/// Lets a test act at a fixed point of the next saves of its own thread.
#[cfg(test)]
pub(crate) mod hook {
    use std::cell::RefCell;

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub enum Point {
        /// The state was read and checked, the lock is not taken.
        BeforeLock,
        /// The state is saved, the file is not renamed.
        BeforeRename,
    }

    type Hook = Box<dyn FnMut(Point) -> bool>;

    thread_local!(static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) });

    /// `f` returns true to stop there, as a crash would.
    pub fn set(f: impl FnMut(Point) -> bool + 'static) {
        HOOK.with(|h| *h.borrow_mut() = Some(Box::new(f)));
    }

    pub fn clear() {
        HOOK.with(|h| *h.borrow_mut() = None);
    }

    /// The hook is taken out while it runs, so its own writes do not call it.
    pub fn run(at: Point) -> bool {
        let Some(mut f) = HOOK.with(|h| h.borrow_mut().take()) else {
            return false;
        };
        let stop = f(at);
        HOOK.with(|h| {
            h.borrow_mut().get_or_insert(f);
        });
        stop
    }
}

#[cfg(test)]
mod tests {
    use super::hook::Point;
    use super::*;
    use crate::intent::{self, tests as fixture};

    fn hub(name: &str) -> (PathBuf, String) {
        let root = std::env::temp_dir().join(format!("dtech-aidlc-state-{name}-{}", util::uniq()));
        std::fs::create_dir_all(&root).unwrap();
        let v = intent::start(&root, "cli", "State", None).unwrap();
        (root, v["id"].as_str().unwrap().to_owned())
    }

    fn report_plan(root: &Path, id: &str) -> String {
        fixture::write_artifact(root, id, "plan");
        intent::report(root, "cli", Some(id), "plan").unwrap()["revision"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// `other` writes once, after the next change of this thread read the state.
    fn once_before_lock(other: impl Fn() + 'static) {
        let mut done = false;
        hook::set(move |at| {
            if at == Point::BeforeLock && !std::mem::replace(&mut done, true) {
                other();
            }
            false
        });
    }

    fn actions(st: &Value) -> Vec<&str> {
        let h = st["history"].as_array().unwrap();
        h.iter().filter_map(|e| e["action"].as_str()).collect()
    }

    #[test]
    fn change_starts_again_after_another_writer() {
        type Write = fn(&Path, &str);
        let writers: [(&str, Write); 3] = [
            ("model", |r, id| {
                intent::set_model(r, "cli", id, "opus").unwrap();
            }),
            ("pushed", |r, id| {
                intent::record_pushed(r, id, &[("a".into(), "f".repeat(40))]).unwrap()
            }),
            ("close", |r, id| {
                intent::close(r, id, "done with it").unwrap();
            }),
        ];
        for (name, write) in writers {
            let (root, id) = hub(name);
            let mut st = read(&root, &id).unwrap();
            st["repos"] = json!([{"name": "a"}]);
            put(&root, &mut st).unwrap();
            let (r, i) = (root.clone(), id.clone());
            once_before_lock(move || intent::record_block(&r, &i, "plan", "stopped").unwrap());

            write(&root, &id);
            hook::clear();

            let st = read(&root, &id).unwrap();
            assert!(actions(&st).contains(&"blocked"), "{name}: {st}");
            match name {
                "model" => assert_eq!(st["model"], "opus"),
                "pushed" => assert_eq!(st["repos"][0]["pushed"], "f".repeat(40)),
                _ => assert_eq!(st["closed"]["reason"], "done with it"),
            }
        }
    }

    #[test]
    fn approve_after_another_version_is_stale() {
        for named in [true, false] {
            let (root, id) = hub("stale");
            let revision = report_plan(&root, &id);
            let (r, i) = (root.clone(), id.clone());
            once_before_lock(move || {
                let p = intent_dir(&r, &i).join("intent.md");
                let text = std::fs::read_to_string(&p).unwrap();
                std::fs::write(&p, text + "\nAnother version.\n").unwrap();
                intent::report(&r, "cli", Some(&i), "plan").unwrap();
            });

            let e = intent::gate(
                &root,
                "cli",
                &id,
                "plan",
                "approve",
                named.then_some(revision.as_str()),
                None,
            )
            .unwrap_err();
            hook::clear();

            assert_eq!((e.status, e.code), (409, "stale_revision"), "{named}");
            assert_eq!(
                read(&root, &id).unwrap()["stages"]["plan"]["status"],
                "ready"
            );
        }
    }

    #[test]
    fn report_of_a_file_that_changed_is_refused() {
        let (root, id) = hub("report");
        fixture::write_artifact(&root, &id, "plan");
        let p = intent_dir(&root, &id).join("intent.md");
        once_before_lock(move || std::fs::write(&p, "no headings\n").unwrap());

        let e = intent::report(&root, "cli", Some(&id), "plan").unwrap_err();
        hook::clear();

        assert!(e.contains("The file changed. Report again."), "{e}");
        assert_eq!(
            read(&root, &id).unwrap()["stages"]["plan"]["status"],
            "pending"
        );
    }

    #[test]
    fn busy_after_five_rounds_changes_nothing() {
        let (root, id) = hub("busy");
        let (r, i) = (root.clone(), id.clone());
        hook::set(move |at| {
            if at == Point::BeforeLock {
                intent::record_block(&r, &i, "plan", "again").unwrap();
            }
            false
        });

        let e = change::<_, StateError>(&root, &id, |st| {
            st["model"] = json!("opus");
            Ok(Change::save(()))
        })
        .unwrap_err();
        hook::clear();

        assert!(matches!(e, StateError::Busy(_)), "{e:?}");
        assert_eq!(GateError::from(e).code, "state_busy");
        let st = read(&root, &id).unwrap();
        assert!(st.get("model").is_none(), "{st}");
        assert_eq!(
            actions(&st).iter().filter(|a| **a == "blocked").count(),
            ROUNDS
        );
    }

    #[test]
    fn lock_held_too_long_is_busy() {
        let (root, id) = hub("held");
        let before = std::fs::read(state_path(&root, &id)).unwrap();
        let held = lock(&root, &id).unwrap();

        let e = intent::set_model(&root, "cli", &id, "opus").unwrap_err();

        assert!(e.contains("nothing was saved"), "{e}");
        assert_eq!(std::fs::read(state_path(&root, &id)).unwrap(), before);
        drop(held);
        intent::set_model(&root, "cli", &id, "opus").unwrap();
    }

    #[test]
    fn lock_creates_trash_with_gitignore() {
        let (root, id) = hub("trash");
        let trash = root.join(".dtech-aidlc/worktrees/.trash");
        assert!(!trash.exists());

        intent::set_model(&root, "cli", &id, "opus").unwrap();

        assert_eq!(
            std::fs::read_to_string(trash.join(".gitignore")).unwrap(),
            "*\n"
        );
        assert!(trash.join(format!("{id}.state.lock")).is_file());
        // The lock of the worktrees is another one.
        let _worktrees = worktree::lock(&root, &id).unwrap();
        intent::set_model(&root, "cli", &id, "sonnet").unwrap();
    }

    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                sources(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    /// Code outside this file may name `state.json` to look at it, but not near a call that
    /// writes, moves or deletes a file.
    #[test]
    fn only_state_file_writes_state_json() {
        const WRITES: [&str; 7] = [
            "write(",
            "write_atomic(",
            "File::create",
            "OpenOptions",
            "rename(",
            "copy(",
            "remove_file(",
        ];
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut files = Vec::new();
        for name in ["core", "cli", "web"] {
            sources(&crates.join(name).join("src"), &mut files);
        }
        assert!(files.len() > 50, "{}", files.len());
        let mut found = Vec::new();
        for file in files.iter().filter(|f| !f.ends_with("state_file.rs")) {
            let text = std::fs::read_to_string(file).unwrap();
            let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
            let code = code
                .split("#[cfg(test)]\npub(crate) mod tests")
                .next()
                .unwrap();
            let lines: Vec<&str> = code.lines().collect();
            for (n, _) in lines
                .iter()
                .enumerate()
                .filter(|(_, l)| l.contains("state.json\"") && !l.trim_start().starts_with("//"))
            {
                let near = &lines[n.saturating_sub(3)..(n + 6).min(lines.len())];
                if near.iter().any(|l| WRITES.iter().any(|w| l.contains(w))) {
                    found.push(format!("{}:{}", file.display(), n + 1));
                }
            }
        }
        assert!(found.is_empty(), "{found:#?}");
    }
}
