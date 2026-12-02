//! Main-transcript snapshots. Only `assistant` rows carry usage; every other row type is skipped.

use crate::telemetry;
use serde_json::{json, Value};
use std::collections::HashMap;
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

fn normalize(mut reader: impl BufRead, session: &str, checkpoint: &str) -> Value {
    let mut responses: HashMap<String, Option<Value>> = HashMap::new();
    let mut reason = 9usize;
    let mut incomplete = false;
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
        if row["isSidechain"] == true || row["isSubagent"] == true {
            continue;
        }
        if row["sessionId"].as_str().is_some_and(|id| id != session) {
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
        let entry = responses.entry(id.unwrap().to_owned()).or_default();
        if row["message"]["usage"].is_object() {
            *entry = Some(row["message"]["usage"].clone());
        }
    }
    let mut sums = [Some(0u64); 4];
    let mut known = [true; 4];
    let mut usable = false;
    for usage in responses.values() {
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
    let totals = std::array::from_fn(|i| {
        if incomplete || !known[i] {
            None
        } else {
            sums[i]
        }
    });
    snapshot(session, checkpoint, responses.len(), totals, usable, reason)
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
pub fn collect(root: &Path, input: &Value) -> Result<Value, String> {
    if !telemetry::enabled() {
        return Ok(json!({"disabled":true}));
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
    if Path::new(cwd)
        .canonicalize()
        .ok()
        .zip(root.canonicalize().ok())
        .is_none_or(|(a, b)| a != b)
    {
        return Err("invalid project".into());
    }
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")))
        .ok_or("configuration root unavailable")?;
    let config = if config.is_absolute() {
        config
    } else {
        std::env::current_dir()
            .map_err(|_| "configuration root unavailable")?
            .join(config)
    };
    let source = Path::new(
        input["transcript_path"]
            .as_str()
            .ok_or("invalid transcript path")?,
    );
    let path = source_path(&config, source, session)?;
    Ok(match std::fs::File::open(path) {
        Ok(f) => normalize(BufReader::new(f), session, checkpoint),
        Err(_) => snapshot(session, checkpoint, 0, [None; 4], false, 0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let mut rows: Vec<Value> = ["attachment", "api-request", "last-prompt", "ai-title", "file-history-snapshot"]
            .iter()
            .map(|t| json!({"type": t}))
            .collect();
        rows.push(json!({"no_type": true}));
        rows.push(response("r1", counts()));
        let v = scan(&rows);
        assert_eq!(v["usage_status"], "available");
        assert_eq!(totals(&v), vec![json!(100), json!(20), json!(300), json!(40)]);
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
        assert!(source_path(
            &config,
            &config.join("projects/custom-name/./A.jsonl"),
            "A"
        )
        .is_err());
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
}
