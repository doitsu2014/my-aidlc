//! Transcript snapshots plus per-intent usage rows. Only `assistant` rows carry usage.
//! Turns are split by the intent ids the transcript names (slash commands and dtech-aidlc
//! tool calls); subagent files are counted by the ids in their first prompt. Only ids are
//! kept, never transcript text.

use crate::{intent, telemetry, util};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Component, Path, PathBuf};

const MAX_LINE: usize = 4 * 1024 * 1024;
const TOKEN_FIELDS: [&str; 4] = [
    "input_tokens",
    "output_tokens",
    "cache_read_input_tokens",
    "cache_creation_input_tokens",
];
const REASONS: [&str; 10] = [
    "source_unavailable",
    "collection_limit",
    "malformed_transcript",
    "unsupported_transcript",
    "missing_identity",
    "overflow",
    "invalid_usage",
    "missing_fields",
    "no_usage",
    "complete",
];

pub(crate) fn valid_session_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn snapshot(
    session: &str,
    checkpoint: &str,
    count: usize,
    totals: [Option<u64>; 4],
    usable: bool,
    reason: usize,
) -> Value {
    let status = if totals.iter().all(Option::is_some) {
        "available"
    } else if usable {
        "partial"
    } else {
        "unavailable"
    };
    let mut v = json!({"event":"session.usage", "session_id":session, "checkpoint":checkpoint,
        "usage_kind":"snapshot", "usage_source":"claude_code_transcript", "usage_scope":"main_transcript",
        "usage_status":status, "usage_reason":REASONS[reason], "usage_record_count":count});
    for (key, total) in TOKEN_FIELDS.iter().zip(totals) {
        v[*key] = json!(total);
    }
    v
}

/// One row of `usage_turns`. `None` is unknown, never zero.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageRow {
    pub session: String,
    pub source: String,
    pub turn: usize,
    pub owner: String,
    /// Transcript time of the turn; `None` when the transcript gives no usable time.
    pub ts: Option<String>,
    pub counts: [Option<u64>; 4],
    pub status: &'static str,
    pub reason: &'static str,
}

pub const UNATTRIBUTED: &str = "(unattributed)";
pub const SHARED: &str = "(shared)";
const MAX_SUBAGENTS: usize = 256;

fn row_of(
    session: &str,
    source: &str,
    turn: usize,
    owner: &str,
    mut counts: [Option<u64>; 4],
    reason: &'static str,
) -> UsageRow {
    // SQLite integers are i64: a larger count is stored as unknown.
    let big = counts
        .iter()
        .any(|c| c.is_some_and(|n| n > i64::MAX as u64));
    for c in counts.iter_mut() {
        *c = c.filter(|n| *n <= i64::MAX as u64);
    }
    let status = if counts.iter().all(Option::is_some) {
        "available"
    } else if counts.iter().any(Option::is_some) {
        "partial"
    } else {
        "unavailable"
    };
    UsageRow {
        session: session.into(),
        source: source.into(),
        turn,
        owner: owner.into(),
        ts: None,
        counts,
        status,
        reason: if big { "overflow" } else { reason },
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text_of).collect::<Vec<_>>().join("\n"),
        Value::Object(o) => o
            .get("text")
            .or_else(|| o.get("content"))
            .map(text_of)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// Whole-token match against the known ids (`[a-z0-9-]` runs).
fn mentions<'a>(ids: &[String], toks: impl Iterator<Item = &'a str>, out: &mut BTreeSet<String>) {
    for t in toks {
        if ids.iter().any(|i| i == t) {
            out.insert(t.to_owned());
        }
    }
}

fn id_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
        .filter(|t| !t.is_empty())
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let from = text.find(open)? + open.len();
    let len = text[from..].find(close)?;
    Some(&text[from..from + len])
}

/// The id a `start` call created: the `id` field of its result (JSON or `id: <id>` line).
fn started_id(text: &str, ids: &[String]) -> Option<String> {
    let from_json = serde_json::from_str::<Value>(text).ok().and_then(|v| {
        v["id"]
            .as_str()
            .or_else(|| v["structuredContent"]["id"].as_str())
            .map(str::to_owned)
    });
    let id = from_json.or_else(|| {
        text.lines()
            .find_map(|l| l.strip_prefix("id:"))
            .map(|v| v.trim().to_owned())
    })?;
    ids.contains(&id).then_some(id)
}

fn is_cli(tok: &str) -> bool {
    tok == "dtech-aidlc" || tok.ends_with("/dtech-aidlc")
}

fn slot(v: &mut Vec<BTreeSet<String>>, turn: usize) -> &mut BTreeSet<String> {
    if v.len() <= turn {
        v.resize_with(turn + 1, BTreeSet::new);
    }
    &mut v[turn]
}

/// Fixed-width ISO times only (`2026-01-01T00:00:00.000Z`): odd transcript text stays out of the database.
fn valid_ts(s: &str) -> bool {
    (20..=30).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_digit() || b"-:.TZ".contains(&b))
}

/// Keep the smallest valid `timestamp` of a turn (string order is time order for fixed-width ISO).
fn note(stamps: &mut Vec<Option<String>>, turn: usize, row: &Value) {
    let Some(t) = row["timestamp"].as_str().filter(|t| valid_ts(t)) else {
        return;
    };
    if stamps.len() <= turn {
        stamps.resize(turn + 1, None);
    }
    if stamps[turn].as_deref().is_none_or(|old| t < old) {
        stamps[turn] = Some(t.to_owned());
    }
}

/// Read one transcript. Returns the snapshot and the per-turn rows (main file), or one row
/// (subagent file, `main == false`, which also counts `isSidechain` rows).
fn scan(
    mut reader: impl BufRead,
    session: &str,
    checkpoint: &str,
    ids: &[String],
    main: bool,
) -> (Value, Vec<UsageRow>) {
    // response id -> (usage, turn of its last row that carries usage)
    let mut responses: HashMap<String, (Option<Value>, usize)> = HashMap::new();
    let mut reason = 9usize;
    let mut incomplete = false;
    let mut starts = 0usize; // user rows that are not tool results
    let mut turn_ids: Vec<BTreeSet<String>> = Vec::new();
    let mut pending_start: HashSet<String> = HashSet::new();
    let mut first_prompt: Option<BTreeSet<String>> = None;
    let mut stamps: Vec<Option<String>> = Vec::new(); // smallest row time per turn
    loop {
        let mut line = Vec::new();
        let read = reader
            .by_ref()
            .take((MAX_LINE + 2) as u64)
            .read_until(b'\n', &mut line);
        match read {
            Ok(0) => break,
            Err(_) => {
                reason = 0;
                incomplete = true;
                break;
            }
            _ => {}
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        if line.len() > MAX_LINE {
            reason = reason.min(1);
            incomplete = true;
            break;
        }
        let row = match serde_json::from_slice::<Value>(&line) {
            Ok(Value::Object(row)) => Value::Object(row),
            _ => {
                reason = reason.min(2);
                incomplete = true;
                continue;
            }
        };
        let sidechain = row["isSidechain"] == true || row["isSubagent"] == true;
        let foreign = row["sessionId"].as_str().is_some_and(|id| id != session);
        let turn = starts.saturating_sub(1);
        if row["type"] == "user" && !(main && sidechain) && !foreign {
            let content = &row["message"]["content"];
            let results: Vec<&Value> = content
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| b["type"] == "tool_result")
                .collect();
            if results.is_empty() {
                starts += 1;
                note(&mut stamps, starts - 1, &row);
                let text = text_of(content);
                let set = slot(&mut turn_ids, starts - 1);
                if first_prompt.is_none() {
                    let mut f = BTreeSet::new();
                    mentions(ids, id_tokens(&text), &mut f);
                    first_prompt = Some(f);
                }
                if let Some(name) = between(&text, "<command-name>", "</command-name>") {
                    if name.starts_with("/dtech-aidlc-") {
                        mentions(
                            ids,
                            id_tokens(
                                between(&text, "<command-args>", "</command-args>").unwrap_or(""),
                            ),
                            set,
                        );
                    }
                }
            } else {
                for b in results {
                    if b["tool_use_id"]
                        .as_str()
                        .is_some_and(|t| pending_start.remove(t))
                    {
                        if let Some(id) = started_id(&text_of(&b["content"]), ids) {
                            slot(&mut turn_ids, turn).insert(id);
                        }
                    }
                }
            }
        }
        // Real transcripts carry many non-usage row types (attachment, api-request, ...).
        // An unknown row type that carries usage is a shape we do not know: totals would be short.
        if row["type"] != "assistant" {
            let known = matches!(row["type"].as_str(), Some("user" | "system" | "progress"));
            if !known && row["message"]["usage"].is_object() {
                reason = reason.min(3);
                incomplete = true;
            }
            continue;
        }
        // Synthetic marker conventions, not guessed real-version aliases.
        if main && sidechain {
            continue;
        }
        if foreign {
            continue;
        }
        if !row["message"].is_object() {
            reason = reason.min(3);
            incomplete = true;
            continue;
        }
        let id = row["message"]["id"].as_str().filter(|s| !s.is_empty());
        if row["sessionId"].as_str() != Some(session) || id.is_none() {
            reason = reason.min(4);
            incomplete = true;
            continue;
        }
        note(&mut stamps, turn, &row);
        let set = slot(&mut turn_ids, turn);
        for b in row["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "tool_use")
        {
            let name = b["name"].as_str().unwrap_or("");
            let mut start = false;
            if name.starts_with("mcp__dtech-aidlc__") {
                if let Some(i) = b["input"]["id"].as_str() {
                    mentions(ids, std::iter::once(i), set);
                }
                start = name.ends_with("__start");
            } else if name == "Bash" {
                let cmd = b["input"]["command"].as_str().unwrap_or("");
                let toks: Vec<&str> = cmd
                    .split(|c: char| c.is_whitespace() || ";|&".contains(c))
                    .filter(|t| !t.is_empty())
                    .collect();
                if toks.iter().any(|t| is_cli(t)) {
                    mentions(ids, toks.iter().copied(), set);
                    start = toks.windows(2).any(|w| is_cli(w[0]) && w[1] == "start");
                }
            }
            if let (true, Some(tid)) = (start, b["id"].as_str()) {
                pending_start.insert(tid.to_owned());
            }
        }
        let entry = responses.entry(id.unwrap().to_owned()).or_default();
        if row["message"]["usage"].is_object() {
            *entry = (Some(row["message"]["usage"].clone()), turn);
        }
    }
    let mut sums = [Some(0u64); 4];
    let mut known = [true; 4];
    let mut usable = false;
    for (usage, _) in responses.values() {
        let Some(usage) = usage else {
            reason = reason.min(7);
            incomplete = true;
            continue;
        };
        for (i, key) in TOKEN_FIELDS.iter().enumerate() {
            match usage.get(*key) {
                None => {
                    reason = reason.min(7);
                    known[i] = false;
                }
                Some(v) => match v.as_u64() {
                    None => {
                        reason = reason.min(6);
                        known[i] = false;
                    }
                    Some(n) => {
                        usable = true;
                        if let Some(sum) = sums[i] {
                            sums[i] = sum.checked_add(n);
                            if sums[i].is_none() {
                                reason = reason.min(5);
                            }
                        }
                    }
                },
            }
        }
    }
    if responses.is_empty() {
        reason = reason.min(8);
        incomplete = true;
    }
    let totals: [Option<u64>; 4] = std::array::from_fn(|i| {
        if incomplete || !known[i] {
            None
        } else {
            sums[i]
        }
    });
    let snap = snapshot(session, checkpoint, responses.len(), totals, usable, reason);
    if !main {
        // Subagent file: one row; the owner comes from the ids in its first prompt.
        let found = first_prompt.unwrap_or_default();
        let owner = match found.len() {
            0 => UNATTRIBUTED,
            1 => found.iter().next().expect("one id"),
            _ => SHARED,
        };
        let mut r = row_of(session, "main", 0, owner, totals, REASONS[reason]);
        r.ts = stamps.iter().flatten().min().cloned();
        return (snap, vec![r]);
    }
    // A turn's usage is the sum of its responses: the delta of the running totals.
    let last_resp = responses.values().map(|(_, t)| *t + 1).max().unwrap_or(0);
    let nturns = starts.max(1).max(last_resp).max(turn_ids.len());
    let mut per = vec![[Some(0u64); 4]; nturns];
    for (usage, t) in responses
        .values()
        .filter_map(|(u, t)| u.as_ref().map(|u| (u, *t)))
    {
        for (i, key) in TOKEN_FIELDS.iter().enumerate() {
            if let Some(n) = usage.get(*key).and_then(Value::as_u64) {
                per[t][i] = per[t][i].and_then(|s| s.checked_add(n));
            }
        }
    }
    let mut last: Option<String> = None;
    let mut rows = Vec::with_capacity(nturns);
    for (t, sum) in per.iter().enumerate() {
        let found = turn_ids.get(t).cloned().unwrap_or_default();
        let owner = match found.len() {
            0 => last.clone().unwrap_or_else(|| UNATTRIBUTED.into()),
            1 => {
                last = found.iter().next().cloned();
                last.clone().expect("one id")
            }
            _ => SHARED.into(),
        };
        let counts = std::array::from_fn(|i| if totals[i].is_none() { None } else { sum[i] });
        let mut r = row_of(session, "main", t, &owner, counts, REASONS[reason]);
        r.ts = stamps.get(t).cloned().flatten();
        rows.push(r);
    }
    (snap, rows)
}

#[cfg(test)]
fn normalize(reader: impl BufRead, session: &str, checkpoint: &str) -> Value {
    scan(reader, session, checkpoint, &[], true).0
}

fn source_path(config: &Path, source: &Path, session: &str) -> Result<PathBuf, String> {
    let bad = || "invalid transcript path".to_owned();
    if !source.is_absolute()
        || source
            .components()
            .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
        || source
            .to_string_lossy()
            .split(['/', '\\'])
            .any(|part| part == "." || part == "..")
    {
        return Err(bad());
    }
    let trusted = config.canonicalize().unwrap_or_else(|_| config.to_owned());
    let relative = source
        .strip_prefix(config)
        .or_else(|_| source.strip_prefix(&trusted))
        .map_err(|_| bad())?;
    let parts: Vec<_> = relative.components().collect();
    if parts.len() != 3
        || parts[0].as_os_str() != "projects"
        || parts[2].as_os_str() != format!("{session}.jsonl").as_str()
        || parts.iter().any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(bad());
    }
    let mut path = trusted.clone();
    for (i, part) in parts.iter().enumerate() {
        path.push(part.as_os_str());
        match std::fs::symlink_metadata(&path) {
            Ok(m) => {
                if m.file_type().is_symlink() || (i < 2 && !m.is_dir()) || (i == 2 && !m.is_file())
                {
                    return Err(bad());
                }
                if !path
                    .canonicalize()
                    .map_err(|_| bad())?
                    .starts_with(&trusted)
                {
                    return Err(bad());
                }
            }
            Err(_) => break, // Safe envelope, but source unavailable; opening is best effort.
        }
    }
    // Keep the full validated path even when an ancestor is missing.
    Ok(trusted.join(relative))
}

/// Observe only the explicitly supplied main file. Returns no persistence guarantee.
pub fn collect(root: &Path, input: &Value) -> Result<(Value, Vec<UsageRow>), String> {
    if !telemetry::enabled() {
        return Ok((json!({"disabled":true}), vec![]));
    }
    if !input.is_object() {
        return Err("expected session envelope object".into());
    }
    let checkpoint = match input["hook_event_name"].as_str() {
        Some("Stop") => "turn",
        Some("SessionEnd") => "session_end",
        _ => return Err("unsupported hook event".into()),
    };
    let session = input["session_id"]
        .as_str()
        .filter(|s| valid_session_id(s))
        .ok_or("invalid session id")?;
    let cwd = input["cwd"].as_str().ok_or("invalid project")?;
    // The project root itself, or a folder inside it: hub runner sessions work in the intent
    // folder (Plan, Design) or the intent's worktree (Build on), both under the hub.
    if Path::new(cwd)
        .canonicalize()
        .ok()
        .zip(root.canonicalize().ok())
        .is_none_or(|(a, b)| !a.starts_with(&b))
    {
        return Err("invalid project".into());
    }
    let config = claude_config(
        std::env::var_os("CLAUDE_CONFIG_DIR"),
        std::env::var_os("HOME"),
    )?;
    let source = Path::new(
        input["transcript_path"]
            .as_str()
            .ok_or("invalid transcript path")?,
    );
    let path = source_path(&config, source, session)?;
    let (snap, mut rows) = read_session(root, &path, session, checkpoint);
    // A hub runner session works for one intent: every turn and subagent is that intent's.
    if let Some(owner) = std::env::var("DTECH_AIDLC_INTENT")
        .ok()
        .filter(|i| util::valid_id(i) && intent::intent_dir(root, i).is_dir())
    {
        own(&mut rows, &owner);
    }
    Ok((snap, rows))
}

/// Claude Code's configuration folder: `CLAUDE_CONFIG_DIR`, else `$HOME/.claude`; a relative
/// value is taken from the current folder.
pub fn claude_config(
    config_dir: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> Result<PathBuf, String> {
    let config = config_dir
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|h| PathBuf::from(h).join(".claude")))
        .ok_or("configuration root unavailable")?;
    if config.is_absolute() {
        Ok(config)
    } else {
        Ok(std::env::current_dir()
            .map_err(|_| "configuration root unavailable")?
            .join(config))
    }
}

/// The main transcript at `path` and its subagent files, as the snapshot and usage rows.
fn read_session(
    root: &Path,
    path: &Path,
    session: &str,
    checkpoint: &str,
) -> (Value, Vec<UsageRow>) {
    let known = known_ids(root);
    let (snap, mut rows) = match std::fs::File::open(path) {
        Ok(f) => scan(BufReader::new(f), session, checkpoint, &known, true),
        Err(_) => (
            snapshot(session, checkpoint, 0, [None; 4], false, 0),
            vec![row_of(
                session,
                "main",
                0,
                UNATTRIBUTED,
                [None; 4],
                REASONS[0],
            )],
        ),
    };
    rows.extend(subagent_rows(path, session, checkpoint, &known));
    (snap, rows)
}

/// Gives every row to `owner`.
fn own(rows: &mut [UsageRow], owner: &str) {
    for r in rows {
        r.owner = owner.to_owned();
    }
}

/// Usage of a hub runner session the runner started with `--session-id <session>`: the
/// transcript `<config>/projects/<any>/<session>.jsonl`, every row owned by intent `owner`.
/// `None` while the transcript does not exist yet (or `session` is not a valid id).
pub fn collect_runner(
    root: &Path,
    config: &Path,
    session: &str,
    owner: &str,
    checkpoint: &str,
) -> Option<(Value, Vec<UsageRow>)> {
    if !util::valid_id(owner) {
        return None;
    }
    let path = runner_transcript(config, session)?;
    let (snap, mut rows) = read_session(root, &path, session, checkpoint);
    own(&mut rows, owner);
    Some((snap, rows))
}

/// The transcript `<config>/projects/<any>/<session>.jsonl`; `None` while there is none, or when
/// its path is not a plain one inside the configuration folder.
pub(crate) fn runner_transcript(config: &Path, session: &str) -> Option<PathBuf> {
    if !valid_session_id(session) {
        return None;
    }
    let projects = config.join("projects");
    let file = format!("{session}.jsonl");
    let path = std::fs::read_dir(&projects)
        .ok()?
        .flatten()
        .map(|e| e.path().join(&file))
        .find(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file()))?;
    // The same envelope rules as the hook's (no `..`, no symlinks, inside the config folder).
    source_path(config, &path, session).ok()
}

/// Deletes everything Claude Code kept of one session: `<config>/session-env/<session>/`,
/// `<config>/projects/*/<session>/` and `<session>.jsonl`, the transcript last, so that a failed call can be repeated; and
/// `<tmp>/claude-*/*/<session>/` in each of `tmps`. The roots themselves may be links. Below them no
/// link is followed: what is behind one stays and is reported, as is every other failure.
pub fn delete_session_files(config: &Path, tmps: &[PathBuf], session: &str) -> Result<(), String> {
    if !valid_session_id(session) {
        return Err(format!("{session} is not a session id"));
    }
    let mut errors = Vec::new();
    if let Some(root) = existing_root(config, &mut errors) {
        delete_plain(&root.join("session-env").join(session), &root, &mut errors);
        for project in folders(&root.join("projects"), &mut errors) {
            delete_plain(&project.join(session), &root, &mut errors);
            delete_plain(
                &project.join(format!("{session}.jsonl")),
                &root,
                &mut errors,
            );
        }
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    for tmp in tmps {
        let Some(root) = existing_root(tmp, &mut errors) else {
            continue;
        };
        if seen.contains(&root) {
            continue;
        }
        for user in folders(&root, &mut errors) {
            let name = user.file_name().unwrap_or_default().to_string_lossy();
            if !name.starts_with("claude-") || !is_own(&user) {
                continue;
            }
            for project in folders(&user, &mut errors) {
                delete_plain(&project.join(session), &root, &mut errors);
            }
        }
        seen.push(root);
    }
    if errors.is_empty() {
        return Ok(());
    }
    Err(errors.join("; "))
}

/// The real path of a root; `None` when there is none. One that cannot be used is an error, so
/// nobody believes that its files are gone.
fn existing_root(root: &Path, errors: &mut Vec<String>) -> Option<PathBuf> {
    let error = match root.canonicalize() {
        Ok(real) if real.is_dir() => return Some(real),
        Ok(_) => "is not a folder".to_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => e.to_string(),
    };
    errors.push(format!("{}: {error}", root.display()));
    None
}

fn folders(folder: &Path, errors: &mut Vec<String>) -> Vec<PathBuf> {
    match std::fs::read_dir(folder) {
        Ok(entries) => entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            errors.push(format!("{}: {e}", folder.display()));
            Vec::new()
        }
    }
}

/// Deletes the file or folder `path` in the real folder `root`, unless a link is on the way.
fn delete_plain(path: &Path, root: &Path, errors: &mut Vec<String>) {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let found = match std::fs::symlink_metadata(path) {
        Ok(found) => found,
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) => return,
        // It may still be there, so the caller must not forget it.
        Err(e) => return errors.push(format!("{}: {e}", path.display())),
    };
    let mut on_the_way = path.ancestors().take_while(|p| *p != root);
    let link = on_the_way
        .find(|p| std::fs::symlink_metadata(p).map_or(true, |m| m.file_type().is_symlink()));
    let deleted = if let Some(link) = link {
        let link = link.display();
        Err(format!("is behind a link ({link}), so it was not deleted"))
    } else if found.is_dir() {
        std::fs::remove_dir_all(path).map_err(|e| e.to_string())
    } else {
        std::fs::remove_file(path).map_err(|e| e.to_string())
    };
    if let Err(e) = deleted {
        errors.push(format!("{}: {e}", path.display()));
    }
}

/// Whether the folder belongs to the user of this process: `/tmp` is shared.
#[cfg(unix)]
fn is_own(folder: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    extern "C" {
        fn geteuid() -> u32;
    }
    // Reads one number of this process and cannot fail.
    let me = unsafe { geteuid() };
    std::fs::metadata(folder).is_ok_and(|m| m.uid() == me)
}

#[cfg(not(unix))]
fn is_own(_: &Path) -> bool {
    true
}

/// Intent ids: the folder names under the intents folder.
fn known_ids(root: &Path) -> Vec<String> {
    std::fs::read_dir(intent::intents_dir(root))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| util::valid_id(n))
        .collect()
}

/// `<main file dir>/<session>/subagents/agent-*.jsonl`: regular files only, no symlinks.
/// Each comes with its source name `agent-<id>`, sorted by it.
pub(crate) fn subagent_files(main: &Path, session: &str) -> Vec<(String, PathBuf)> {
    let Some(parent) = main.parent() else {
        return vec![];
    };
    let dir = parent.join(session).join("subagents");
    let plain = |p: &Path| {
        std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
    };
    if !plain(&parent.join(session)) || !plain(&dir) {
        return vec![];
    }
    let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let stem = name
                .strip_prefix("agent-")?
                .strip_suffix(".jsonl")?
                .to_owned();
            let ok = std::fs::symlink_metadata(e.path())
                .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink());
            (ok && !stem.is_empty() && valid_session_id(&stem))
                .then(|| (format!("agent-{stem}"), e.path()))
        })
        .collect();
    files.sort();
    files
}

/// One usage row per subagent file.
fn subagent_rows(main: &Path, session: &str, checkpoint: &str, ids: &[String]) -> Vec<UsageRow> {
    let files = subagent_files(main, session);
    let mut rows = vec![];
    for (source, path) in files.iter().take(MAX_SUBAGENTS) {
        let (_, mut r) = match std::fs::File::open(path) {
            Ok(f) => scan(BufReader::new(f), session, checkpoint, ids, false),
            Err(_) => (
                Value::Null,
                vec![row_of(
                    session,
                    "main",
                    0,
                    UNATTRIBUTED,
                    [None; 4],
                    REASONS[0],
                )],
            ),
        };
        r[0].source.clone_from(source);
        rows.extend(r);
    }
    if files.len() > MAX_SUBAGENTS {
        rows.push(row_of(
            session,
            "subagents-overflow",
            0,
            UNATTRIBUTED,
            [None; 4],
            "collection_limit",
        ));
    }
    rows
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The files Claude Code keeps of `session`, all with made-up image bytes.
    #[cfg(unix)]
    pub(crate) fn leave_session_files(config: &Path, tmp: &Path, session: &str) -> [PathBuf; 4] {
        let project = config.join("projects/p");
        let files = [
            project.join(format!("{session}.jsonl")),
            project.join(session).join("subagents/agent-1.jsonl"),
            project.join(session).join("tool-results/1.txt"),
            tmp.join("claude-1000/x").join(session).join("images/1.png"),
        ];
        for f in &files {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "image bytes").unwrap();
        }
        files
    }

    #[cfg(unix)]
    fn session_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-files-{name}-{}", util::uniq()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(unix)]
    #[test]
    fn delete_session_files_removes_a_folder_without_transcript() {
        let d = session_dir("bare");
        let (config, tmp) = (d.join("c"), d.join("t"));
        let gone = leave_session_files(&config, &tmp, "s-1");
        let kept = leave_session_files(&config, &tmp, "s-2");
        std::fs::remove_file(&gone[0]).unwrap();

        delete_session_files(&config, std::slice::from_ref(&tmp), "s-1").unwrap();

        assert!(!config.join("projects/p/s-1").exists());
        assert!(!tmp.join("claude-1000/x/s-1").exists());
        assert!(kept.iter().all(|f| f.is_file()));
        // Again, with nothing left, and with roots that are not there.
        delete_session_files(&config, &[tmp, d.join("none")], "s-1").unwrap();
        for bad in ["", "..", "a/b", "*"] {
            assert!(delete_session_files(&config, &[], bad).is_err(), "{bad}");
        }
    }

    /// Claude Code makes this folder for every session and leaves it empty.
    #[cfg(unix)]
    #[test]
    fn delete_session_files_removes_the_empty_session_env_folder() {
        let d = session_dir("env");
        let env = d.join("session-env");
        for session in ["s-1", "s-2"] {
            std::fs::create_dir_all(env.join(session)).unwrap();
        }

        delete_session_files(&d, &[], "s-1").unwrap();

        assert!(!env.join("s-1").exists());
        assert!(env.join("s-2").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn delete_session_files_behind_a_linked_projects_folder_names_the_link() {
        let d = session_dir("projects-link");
        let (config, away) = (d.join("c"), d.join("away"));
        let files = leave_session_files(&away, &d.join("t"), "s-1");
        std::fs::create_dir_all(&config).unwrap();
        let link = config.canonicalize().unwrap().join("projects");
        std::os::unix::fs::symlink(away.join("projects"), &link).unwrap();

        let e = delete_session_files(&config, &[], "s-1").unwrap_err();

        let named = format!("behind a link ({})", link.display());
        assert!(e.contains(&named), "{e}");
        assert!(files[0].is_file());
    }

    /// A linked root is resolved. Below it a link is not followed, and that is said.
    #[cfg(unix)]
    #[test]
    fn delete_session_files_reports_a_folder_it_cannot_look_into() {
        use std::os::unix::fs::PermissionsExt;
        let d = session_dir("closed");
        let (config, tmp) = (d.join("c"), d.join("t"));
        leave_session_files(&config, &tmp, "s-1");
        let closed = config.join("projects/p");
        let mode = |m| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(m));
        mode(0o000).unwrap();
        // Root may look into every folder.
        let looked = std::fs::symlink_metadata(closed.join("s-1.jsonl")).is_ok();
        let deleted = delete_session_files(&config, &[tmp], "s-1");
        mode(0o700).unwrap();
        assert!(looked || deleted.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn delete_session_files_follows_no_symlink() {
        use std::os::unix::fs::symlink;
        let d = session_dir("links");
        let (config, tmp) = (d.join("c"), d.join("t"));
        let files = leave_session_files(&config, &tmp, "s-1");
        for (real, link) in [(&config, "c-link"), (&tmp, "t-link")] {
            symlink(real, d.join(link)).unwrap();
        }
        delete_session_files(&d.join("c-link"), &[d.join("t-link")], "s-1").unwrap();
        assert!(files.iter().all(|f| !f.exists()));

        let outside = d.join("outside");
        let away = leave_session_files(&outside, &outside, "s-1");
        std::fs::remove_dir_all(config.join("projects/p")).unwrap();
        symlink(outside.join("projects/p"), config.join("projects/p")).unwrap();
        symlink(outside.join("claude-1000/x"), tmp.join("claude-1000/y")).unwrap();
        let e = delete_session_files(&config, &[tmp], "s-1").unwrap_err();
        assert_eq!(e.matches("behind a link").count(), 3, "{e}");
        assert!(away.iter().all(|f| f.is_file()));
    }
    use serde_json::json;
    use std::io::Cursor;

    // Constructed synthetic records, not captured or sanitized real transcripts.
    fn response(id: &str, counts: Value) -> Value {
        json!({"type":"assistant", "sessionId":"A", "message":{"id":id,"usage":counts}})
    }
    fn counts() -> Value {
        json!({"input_tokens":100,"output_tokens":20,"cache_read_input_tokens":300,"cache_creation_input_tokens":40})
    }
    fn scan(rows: &[Value]) -> Value {
        let text = rows.iter().map(|r| format!("{r}\n")).collect::<String>();
        normalize(Cursor::new(text), "A", "turn")
    }
    fn totals(v: &Value) -> Vec<Value> {
        TOKEN_FIELDS.iter().map(|k| v[*k].clone()).collect()
    }

    #[test]
    fn non_assistant_row_types_are_ignored() {
        let mut rows: Vec<Value> = [
            "attachment",
            "api-request",
            "last-prompt",
            "ai-title",
            "file-history-snapshot",
        ]
        .iter()
        .map(|t| json!({"type": t}))
        .collect();
        rows.push(json!({"no_type": true}));
        rows.push(response("r1", counts()));
        let v = scan(&rows);
        assert_eq!(v["usage_status"], "available");
        assert_eq!(
            totals(&v),
            vec![json!(100), json!(20), json!(300), json!(40)]
        );
        // An unknown row type that carries usage must not pass as complete.
        rows.push(json!({"type":"assistant_partial","message":{"id":"r2","usage":counts()}}));
        let v = scan(&rows);
        assert_eq!(v["usage_reason"], "unsupported_transcript");
        assert!(totals(&v).iter().all(Value::is_null));
    }

    #[test]
    fn synthetic_ac1_replacement_and_exclusions() {
        let mut early = counts();
        early["output_tokens"] = json!(5);
        let mut other = response("foreign", counts());
        other["sessionId"] = json!("B");
        let mut side = response("side", counts());
        side["isSidechain"] = json!(true);
        let mut sub = response("sub", counts());
        sub["isSubagent"] = json!(true);
        let first = response("r1", counts());
        let mut second = counts();
        second["input_tokens"] = json!(50);
        second["output_tokens"] = json!(10);
        second["cache_read_input_tokens"] = json!(200);
        second["cache_creation_input_tokens"] = json!(0);
        let v = scan(&[
            response("r1", early),
            first.clone(),
            first,
            response("r2", second),
            other,
            side,
            sub,
            json!({"type":"user","message":{"usage":counts()}}),
            json!({"type":"assistant","sessionId":"A","message":{"id":"r1"}}),
        ]);
        assert_eq!(
            totals(&v),
            vec![json!(150), json!(30), json!(500), json!(40)]
        );
        assert_eq!(v["usage_record_count"], 2);
        assert_eq!(v["usage_status"], "available");
        assert_eq!(v["usage_reason"], "complete");
        assert_eq!(v["usage_scope"], "main_transcript");
        assert_eq!(
            v["input_tokens"].as_u64().unwrap()
                + v["cache_read_input_tokens"].as_u64().unwrap()
                + v["cache_creation_input_tokens"].as_u64().unwrap(),
            690
        );
    }

    #[test]
    fn synthetic_nullable_components_and_full_replacement() {
        for bad in [
            Value::Null,
            json!(-1),
            json!(1.5),
            json!("2"),
            json!(true),
            serde_json::from_str("18446744073709551616").unwrap(),
        ] {
            let mut c = counts();
            c["cache_read_input_tokens"] = bad;
            let v = scan(&[response("r", counts()), response("r", c)]);
            assert!(v["cache_read_input_tokens"].is_null());
            assert_eq!(v["input_tokens"], 100);
            assert_eq!(v["usage_status"], "partial");
            assert_eq!(v["usage_reason"], "invalid_usage");
        }
        let mut c = counts();
        c.as_object_mut().unwrap().remove("cache_read_input_tokens");
        let v = scan(&[response("r", counts()), response("r", c)]);
        assert!(v["cache_read_input_tokens"].is_null());
        assert_eq!(v["usage_reason"], "missing_fields");
        let mut c = counts();
        for k in TOKEN_FIELDS {
            c[k] = json!(0);
        }
        c["cache_creation"] = json!({"ephemeral_5m_input_tokens":999});
        c["thinking_tokens"] = json!(999);
        let v = scan(&[response("r", c)]);
        assert_eq!(totals(&v), vec![json!(0); 4]);
        assert_eq!(v["usage_status"], "available");
    }

    #[test]
    fn synthetic_coverage_and_reason_priority() {
        for (row, reason) in [
            (
                json!({"type":"assistant","sessionId":"A","message":{"usage":counts()}}),
                "missing_identity",
            ),
            (
                json!({"type":"assistant","message":{"id":"x","usage":counts()}}),
                "missing_identity",
            ),
            (
                json!({"type":"assistant","sessionId":"A","message":[]}),
                "unsupported_transcript",
            ),
            (
                json!({"type":"assistant","sessionId":"A","message":{"id":"x"}}),
                "missing_fields",
            ),
        ] {
            let v = scan(&[response("r", counts()), row]);
            assert_eq!(totals(&v), vec![Value::Null; 4]);
            assert_eq!(v["usage_reason"], reason);
            assert_eq!(v["usage_status"], "partial");
        }
        let empty = scan(&[]);
        assert_eq!(empty["usage_status"], "unavailable");
        assert_eq!(empty["usage_reason"], "no_usage");
        let text = format!("{}\n{{broken", response("r", counts()));
        let v = normalize(Cursor::new(text), "A", "turn");
        assert_eq!(totals(&v), vec![Value::Null; 4]);
        assert_eq!(v["usage_reason"], "malformed_transcript");
        let mut c = counts();
        c["input_tokens"] = json!(u64::MAX);
        let v = scan(&[response("a", c), response("b", counts())]);
        assert!(v["input_tokens"].is_null());
        assert_eq!(v["output_tokens"], 40);
        assert_eq!(v["usage_reason"], "overflow");
        let text = format!(
            "{}\n{}\n{{",
            response("a", counts()),
            json!({"type":"assistant","message":[]})
        );
        assert_eq!(
            normalize(Cursor::new(text), "A", "turn")["usage_reason"],
            "malformed_transcript"
        );
    }

    #[test]
    fn combined_failure_priority_is_independent_of_response_iteration_order() {
        let mut huge = counts();
        huge["input_tokens"] = json!(u64::MAX);
        let mut invalid = counts();
        invalid["input_tokens"] = json!(false);
        for _ in 0..30 {
            let v = scan(&[
                response("a", huge.clone()),
                response("b", counts()),
                response("c", invalid.clone()),
            ]);
            assert_eq!(v["usage_reason"], "overflow");
            assert!(v["input_tokens"].is_null());
        }
        let mut missing = counts();
        missing.as_object_mut().unwrap().remove("input_tokens");
        assert_eq!(
            scan(&[response("a", missing), response("b", invalid)])["usage_reason"],
            "invalid_usage"
        );
        let text = format!(
            "{{broken\n{}\n{}\n",
            response("a", counts()),
            " ".repeat(MAX_LINE + 1)
        );
        assert_eq!(
            normalize(Cursor::new(text), "A", "turn")["usage_reason"],
            "collection_limit"
        );
    }

    #[test]
    fn synthetic_bounded_lines() {
        let row = response("r", counts()).to_string();
        let exact = format!("{row}{}\n", " ".repeat(MAX_LINE - row.len()));
        assert_eq!(
            normalize(Cursor::new(exact), "A", "turn")["usage_status"],
            "available"
        );
        let over = format!("{row}{}\n", " ".repeat(MAX_LINE + 1 - row.len()));
        let v = normalize(Cursor::new(over), "A", "turn");
        assert_eq!(v["usage_reason"], "collection_limit");
        assert_eq!(totals(&v), vec![Value::Null; 4]);
    }

    #[test]
    fn source_access_boundary() {
        let root = std::env::temp_dir().join(format!(
            "dtech-usage-boundary-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        let config = root.join("config");
        let file = config.join("projects/custom-name/A.jsonl");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "").unwrap();
        let config = config.canonicalize().unwrap();
        let file = file.canonicalize().unwrap();
        assert_eq!(source_path(&config, &file, "A").unwrap(), file);
        assert!(source_path(&config, &file, "B").is_err());
        for bad in [
            config.join("projects/custom-name/../A.jsonl"),
            config.join("projects/custom-name/subagents/A.jsonl"),
            root.join("A.jsonl"),
        ] {
            assert!(source_path(&config, &bad, "A").is_err(), "{bad:?}");
        }
        #[cfg(unix)]
        assert!(source_path(&config, &config.join("projects/custom-name/./A.jsonl"), "A").is_err());
        assert!(source_path(
            &config,
            &config.join("projects/custom-name/missing.jsonl"),
            "missing"
        )
        .is_ok());
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(source_path(&config, &file, "A").is_err());
        std::fs::remove_dir(&file).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = root.join("external");
            std::fs::create_dir_all(&outside).unwrap();
            for target in [outside.join("sentinel"), outside.join("absent")] {
                symlink(&target, &file).unwrap();
                assert!(source_path(&config, &file, "A").is_err());
                std::fs::remove_file(&file).unwrap();
            }
            let project = config.join("projects/custom-name");
            std::fs::remove_dir(&project).unwrap();
            symlink(&outside, &project).unwrap();
            assert!(source_path(&config, &file, "A").is_err());
            std::fs::remove_file(&project).unwrap();
            let projects = config.join("projects");
            std::fs::remove_dir(&projects).unwrap();
            symlink(&outside, &projects).unwrap();
            assert!(source_path(&config, &file, "A").is_err());
            std::fs::remove_file(&projects).unwrap();
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn session_id_contract() {
        for s in ["A", "a_B-2", &"x".repeat(128)] {
            assert!(valid_session_id(s));
        }
        for s in ["", "a.b", "../a", "é", &"x".repeat(129)] {
            assert!(!valid_session_id(s));
        }
    }

    // ---- per-intent attribution (synthetic rows shaped like the real transcript) ----
    fn user(text: &str) -> Value {
        json!({"type":"user","sessionId":"A","message":{"role":"user","content":text}})
    }
    fn slash(cmd: &str, args: &str) -> Value {
        user(&format!("<command-message>x</command-message>\n<command-name>/{cmd}</command-name>\n<command-args>{args}</command-args>"))
    }
    fn tool_result(id: &str, text: &str) -> Value {
        json!({"type":"user","sessionId":"A","message":{"content":[{"type":"tool_result","tool_use_id":id,"content":text}]}})
    }
    fn mcp(tid: &str, name: &str, input: Value) -> Value {
        json!({"type":"tool_use","id":tid,"name":format!("mcp__dtech-aidlc__{name}"),"input":input})
    }
    fn bash(tid: &str, cmd: &str) -> Value {
        json!({"type":"tool_use","id":tid,"name":"Bash","input":{"command":cmd}})
    }
    fn reply(id: &str, input: u64, uses: Vec<Value>) -> Value {
        let mut r = response(
            id,
            json!({"input_tokens":input,"output_tokens":1,"cache_read_input_tokens":2,"cache_creation_input_tokens":3}),
        );
        r["message"]["content"] = Value::Array(uses);
        r
    }
    fn ids() -> Vec<String> {
        ["alpha", "beta", "gamma"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }
    fn run(rows: &[Value]) -> (Value, Vec<UsageRow>) {
        let text = rows.iter().map(|r| format!("{r}\n")).collect::<String>();
        super::scan(Cursor::new(text), "A", "turn", &ids(), true)
    }
    fn owners(rows: &[UsageRow]) -> Vec<&str> {
        rows.iter().map(|r| r.owner.as_str()).collect()
    }

    #[test]
    fn turn_split_uses_deltas_and_last_intent() {
        let (v, rows) = run(&[
            slash("dtech-aidlc-design", "alpha"),
            reply("r1", 10, vec![]),
            user("more please"),
            reply("r2", 20, vec![]),
            slash("dtech-aidlc-build", "beta"),
            reply("r3", 30, vec![]),
            user("and"),
            reply("r4", 40, vec![]),
        ]);
        assert_eq!(owners(&rows), ["alpha", "alpha", "beta", "beta"]);
        // running totals after each turn: 10, 30, 60, 100; each row is the difference
        let running = [10u64, 30, 60, 100];
        for (k, row) in rows.iter().enumerate() {
            let before = if k == 0 { 0 } else { running[k - 1] };
            assert_eq!(row.counts[0], Some(running[k] - before), "turn {k}");
            assert_eq!(row.turn, k);
            assert_eq!(
                (row.source.as_str(), row.status, row.reason),
                ("main", "available", "complete")
            );
        }
        assert_eq!(v["input_tokens"], 100);
    }

    #[test]
    fn unattributed_and_shared_rows() {
        let (v, rows) = run(&[
            user("no id here, alpha in free text"),
            reply("r1", 1, vec![]),
            slash("dtech-aidlc-plan", "alpha"),
            reply("r2", 2, vec![]),
            slash("dtech-aidlc-plan", "alpha beta"),
            reply("r3", 4, vec![]),
            user("no id again"),
            reply("r4", 8, vec![]),
        ]);
        // shared does not move `last`: turn 4 goes back to alpha
        assert_eq!(
            owners(&rows),
            ["(unattributed)", "alpha", "(shared)", "alpha"]
        );
        // invariant: owner rows add up to the snapshot, difference 0
        for i in 0..4 {
            let sum: u64 = rows.iter().map(|r| r.counts[i].unwrap()).sum();
            assert_eq!(Value::from(sum), v[TOKEN_FIELDS[i]], "{}", TOKEN_FIELDS[i]);
        }
    }

    #[test]
    fn unknown_totals_never_become_zero_rows() {
        let mut bad = counts();
        bad["cache_read_input_tokens"] = Value::Null;
        let (v, rows) = run(&[
            slash("dtech-aidlc-plan", "alpha"),
            response("r1", counts()),
            response("r2", bad),
        ]);
        assert!(v["cache_read_input_tokens"].is_null());
        assert!(rows.iter().all(|r| r.counts[2].is_none()));
        assert!(rows.iter().all(|r| r.counts[0] == Some(200)));
        assert_eq!(rows[0].status, "partial");
        let (_, rows) = run(&[]);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].counts, rows[0].status), ([None; 4], "unavailable"));
        // a count above i64::MAX cannot be stored: unknown with reason overflow
        let mut huge = counts();
        huge["input_tokens"] = json!(u64::MAX - 1);
        let (_, rows) = run(&[response("r1", huge)]);
        assert_eq!((rows[0].counts[0], rows[0].reason), (None, "overflow"));
    }

    #[test]
    fn attribution_reads_commands_and_dtech_tool_calls() {
        let (_, rows) = run(&[
            slash("dtech-aidlc-design", "alpha"),
            reply("r1", 1, vec![]),
            user("go"),
            reply("r2", 1, vec![mcp("t1", "next", json!({"id":"beta"}))]),
            tool_result("t1", "ok"),
            user("go"),
            reply(
                "r3",
                1,
                vec![bash("t2", "cd x && dtech-aidlc report beta design")],
            ),
            tool_result("t2", "ok"),
            user("alpha, please look"),
            reply(
                "r4",
                1,
                vec![bash("t3", "cat .dtech-aidlc/intents/alpha/intent.md")],
            ),
            tool_result("t3", "alpha"),
        ]);
        assert_eq!(owners(&rows), ["alpha", "beta", "beta", "beta"]);
    }

    #[test]
    fn attribution_ignores_other_slash_commands_agent_calls_and_unknown_ids() {
        let agent = json!({"type":"tool_use","id":"t","name":"Agent","input":{"id":"alpha","prompt":"alpha"}});
        let (_, rows) = run(&[
            slash("other-command", "alpha"),
            reply("r1", 1, vec![agent]),
            user("go"),
            reply(
                "r2",
                1,
                vec![
                    mcp("t9", "next", json!({"id":"nope"})),
                    bash("t8", "dtech-aidlc status zeta"),
                ],
            ),
            tool_result("t9", "alpha"),
        ]);
        assert_eq!(owners(&rows), ["(unattributed)", "(unattributed)"]);
    }

    #[test]
    fn start_result_names_the_new_intent() {
        let (_, rows) = run(&[
            slash("dtech-aidlc-plan", "some idea"),
            reply("r1", 1, vec![mcp("s1", "start", json!({"title":"x"}))]),
            tool_result("s1", "{\"id\":\"gamma\",\"stage\":\"plan\"}"),
            user("next"),
            reply("r2", 1, vec![bash("s2", "dtech-aidlc start \"idea\"")]),
            tool_result("s2", "id: beta\nstage: plan\ntitle: alpha"),
        ]);
        assert_eq!(owners(&rows), ["gamma", "beta"]);
    }

    #[test]
    fn subagent_scan_counts_sidechain_rows_and_reads_the_prompt() {
        let sub = |first: Value| {
            let mut r = response("s", counts());
            r["isSidechain"] = json!(true);
            let text = [first, r]
                .iter()
                .map(|r| format!("{r}\n"))
                .collect::<String>();
            super::scan(Cursor::new(text), "A", "turn", &ids(), false)
        };
        let (v, rows) = sub(user("work on alpha now"));
        assert_eq!(
            (rows.len(), owners(&rows)[0], v["input_tokens"].as_u64()),
            (1, "alpha", Some(100))
        );
        assert_eq!(owners(&sub(user("no id")).1), ["(unattributed)"]);
        assert_eq!(owners(&sub(user("alpha and beta")).1), ["(shared)"]);
    }
}
