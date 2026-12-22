//! Questions a session asks a person, and the person's answers. A session that needs a human
//! answer or decision runs `dtech-aidlc ask` (or the MCP `ask` tool) and stops without reporting;
//! the runner sees the questions and waits in `needs_input` instead of `blocked`. The board shows
//! them as a survey; the answers go to `<intent>/answers.md`, which the next session reads.
//!
//! `<intent>/questions.json`: `{stage, asked_at, asked_ms, by, context, questions: [{id, text,
//! options, multi, other}], answered_at, answered_by}`. Only the newest set is kept; every answer
//! stays in `answers.md`.

use crate::{intent, util};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const QUESTIONS: &str = "questions.json";
pub const ANSWERS: &str = "answers.md";

const MAX_QUESTIONS: usize = 8;
const MAX_OPTIONS: usize = 8;
const MAX_TEXT: usize = 2000;
const MAX_CONTEXT: usize = 8000;

/// Why an action was refused: HTTP status, code, and a message for the CLI.
#[derive(Debug, PartialEq)]
pub struct Refused {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

pub(crate) fn refuse(status: u16, code: &'static str, message: impl Into<String>) -> Refused {
    Refused {
        status,
        code,
        message: message.into(),
    }
}

fn path(root: &Path, id: &str, file: &str) -> PathBuf {
    intent::intent_dir(root, id).join(file)
}

/// The newest question set, answered or not; `None` when the intent never asked.
pub fn load(root: &Path, id: &str) -> Option<Value> {
    let text = std::fs::read_to_string(path(root, id, QUESTIONS)).ok()?;
    serde_json::from_str(&text).ok()
}

/// The question set still waiting for answers.
pub fn pending(root: &Path, id: &str) -> Option<Value> {
    load(root, id).filter(|q| q["answered_at"].is_null())
}

/// Whether unanswered questions were asked at or after `since_ms` (the session's start).
pub fn asked_since(root: &Path, id: &str, since_ms: i64) -> bool {
    pending(root, id).is_some_and(|q| q["asked_ms"].as_i64().unwrap_or(0) >= since_ms)
}

fn text_of(v: &Value, what: &str, max: usize) -> Result<String, Refused> {
    let s = v
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            refuse(
                400,
                "bad_questions",
                format!("{what} must be a non-empty string"),
            )
        })?;
    if s.chars().count() > max {
        return Err(refuse(
            400,
            "bad_questions",
            format!("{what} is longer than {max} characters"),
        ));
    }
    Ok(s.to_owned())
}

/// Checks and normalizes `{context?, questions: [{id?, text, options?, multi?, other?}]}`.
/// An id defaults to `q<n>`; `other` (a free-text answer next to the options) defaults to true,
/// and is always true without options.
pub fn normalize(input: &Value) -> Result<(String, Vec<Value>), Refused> {
    let bad = |m: &str| refuse(400, "bad_questions", m);
    let obj = input
        .as_object()
        .ok_or_else(|| bad("expected a JSON object"))?;
    if let Some(k) = obj
        .keys()
        .find(|k| !matches!(k.as_str(), "context" | "questions"))
    {
        return Err(bad(&format!("unknown field {k}")));
    }
    let context = match obj.get("context") {
        None | Some(Value::Null) => String::new(),
        Some(v) => text_of(v, "context", MAX_CONTEXT)?,
    };
    let list = obj
        .get("questions")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| bad("questions must be a non-empty array"))?;
    if list.len() > MAX_QUESTIONS {
        return Err(bad(&format!("at most {MAX_QUESTIONS} questions")));
    }
    let mut out: Vec<Value> = Vec::new();
    for (n, q) in list.iter().enumerate() {
        let q = q
            .as_object()
            .ok_or_else(|| bad("each question must be an object"))?;
        if let Some(k) = q
            .keys()
            .find(|k| !matches!(k.as_str(), "id" | "text" | "options" | "multi" | "other"))
        {
            return Err(bad(&format!("unknown question field {k}")));
        }
        let id = match q.get("id") {
            None | Some(Value::Null) => format!("q{}", n + 1),
            Some(v) => v
                .as_str()
                .filter(|s| util::valid_id(s))
                .ok_or_else(|| bad("a question id must be lowercase letters, digits and dashes"))?
                .to_owned(),
        };
        if out.iter().any(|o| o["id"] == id) {
            return Err(bad(&format!("duplicate question id {id}")));
        }
        let text = text_of(
            q.get("text").unwrap_or(&Value::Null),
            "question text",
            MAX_TEXT,
        )?;
        let options: Vec<String> = match q.get("options") {
            None | Some(Value::Null) => vec![],
            Some(Value::Array(a)) => a
                .iter()
                .map(|o| text_of(o, "an option", 200))
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(bad("options must be an array of strings")),
        };
        if options.len() > MAX_OPTIONS {
            return Err(bad(&format!("at most {MAX_OPTIONS} options per question")));
        }
        let flag = |k: &str, default: bool| match q.get(k) {
            None | Some(Value::Null) => Ok(default),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(bad(&format!("{k} must be true or false"))),
        };
        let multi = flag("multi", false)? && !options.is_empty();
        let other = flag("other", true)? || options.is_empty();
        out.push(
            json!({"id": id, "text": text, "options": options, "multi": multi, "other": other}),
        );
    }
    Ok((context, out))
}

/// Records the questions of the intent's current stage. `via`: `cli` or `mcp`.
pub fn ask(root: &Path, via: &str, id: &str, input: &Value) -> Result<Value, Refused> {
    let st = intent::state(root, id).map_err(|m| refuse(404, "no_intent", m))?;
    let cur = intent::current(&st);
    if matches!(cur, intent::DONE | intent::CLOSED) {
        return Err(refuse(409, "intent_finished", format!("{id} is {cur}")));
    }
    let (context, questions) = normalize(input)?;
    let now = util::now_ms();
    let q = json!({
        "stage": cur, "asked_at": util::iso(now), "asked_ms": now, "by": util::who(), "via": via,
        "context": context, "questions": questions, "answered_at": null, "answered_by": null,
    });
    write(root, id, &q)?;
    Ok(json!({
        "id": id, "stage": cur, "questions": q["questions"].as_array().map_or(0, Vec::len),
        "next": "Stop now without reporting. A person answers on the board; the next session reads answers.md.",
    }))
}

fn write(root: &Path, id: &str, q: &Value) -> Result<(), Refused> {
    let text = serde_json::to_string_pretty(q).unwrap_or_default();
    util::write_atomic(&path(root, id, QUESTIONS), &text).map_err(|e| {
        refuse(
            500,
            "write_failed",
            format!("cannot write {QUESTIONS}: {e}"),
        )
    })
}

/// One answer: the chosen options (in the question's order) and free text.
fn answer_of(q: &Value, a: Option<&Value>) -> Result<(Vec<String>, String), Refused> {
    let qid = q["id"].as_str().unwrap_or_default();
    let bad = |m: String| refuse(400, "bad_answers", m);
    let a = a
        .and_then(Value::as_object)
        .ok_or_else(|| bad(format!("question {qid} has no answer")))?;
    let options: Vec<&str> = q["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let picked: Vec<&str> = match a.get("choices") {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(c)) => c
            .iter()
            .map(|c| {
                c.as_str()
                    .ok_or_else(|| bad(format!("{qid}: choices must be strings")))
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(bad(format!("{qid}: choices must be an array"))),
    };
    if let Some(p) = picked.iter().find(|p| !options.contains(p)) {
        return Err(bad(format!("{qid}: {p:?} is not one of its options")));
    }
    if picked.len() > 1 && q["multi"] != true {
        return Err(bad(format!("{qid} takes one choice")));
    }
    let text = match a.get("text") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(_) => return Err(bad(format!("{qid}: text must be a string"))),
    };
    if !text.is_empty() && q["other"] == false {
        return Err(bad(format!("{qid} takes only its options")));
    }
    if text.chars().count() > MAX_TEXT {
        return Err(bad(format!(
            "{qid}: the answer is longer than {MAX_TEXT} characters"
        )));
    }
    if picked.is_empty() && text.is_empty() {
        return Err(bad(format!("question {qid} has no answer")));
    }
    let chosen = options
        .iter()
        .filter(|o| picked.contains(o))
        .map(|o| (*o).to_owned())
        .collect();
    Ok((chosen, text))
}

/// Records a person's answers to the pending questions, and an optional note, in `answers.md`.
/// `{answers?: {<qid>: {choices?, text?}}, note?}`. Without pending questions only a note is
/// taken: a reply to a session that stopped without asking. Returns the appended section.
pub fn answer(root: &Path, via: &str, id: &str, input: &Value) -> Result<String, Refused> {
    let bad = |m: &str| refuse(400, "bad_answers", m);
    let obj = input
        .as_object()
        .ok_or_else(|| bad("expected a JSON object"))?;
    if let Some(k) = obj
        .keys()
        .find(|k| !matches!(k.as_str(), "answers" | "note"))
    {
        return Err(bad(&format!("unknown field {k}")));
    }
    let st = intent::state(root, id).map_err(|m| refuse(404, "no_intent", m))?;
    let note = match obj.get("note") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(_) => return Err(bad("note must be a string")),
    };
    if note.chars().count() > MAX_CONTEXT {
        return Err(bad("the note is too long"));
    }
    let empty = Map::new();
    let given = match obj.get("answers") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(m)) => m,
        Some(_) => return Err(bad("answers must be an object keyed by question id")),
    };
    let pending = pending(root, id);
    let mut lines = Vec::new();
    match &pending {
        Some(q) => {
            let qs = q["questions"].as_array().cloned().unwrap_or_default();
            if let Some(k) = given
                .keys()
                .find(|k| !qs.iter().any(|q| q["id"] == k.as_str()))
            {
                return Err(bad(&format!("no question {k}")));
            }
            for q in &qs {
                let (chosen, text) = answer_of(q, given.get(q["id"].as_str().unwrap_or_default()))?;
                lines.push(format!(
                    "**Q ({}):** {}",
                    q["id"].as_str().unwrap_or(""),
                    q["text"].as_str().unwrap_or("")
                ));
                let mut a = chosen.join("; ");
                if !text.is_empty() {
                    if !a.is_empty() {
                        a.push_str(" — ");
                    }
                    a.push_str(&text);
                }
                lines.push(format!("**A:** {a}"));
                lines.push(String::new());
            }
        }
        None if !given.is_empty() => {
            return Err(refuse(
                409,
                "no_questions",
                "there are no pending questions to answer",
            ))
        }
        None if note.is_empty() => {
            return Err(refuse(
                409,
                "nothing_to_answer",
                "no pending questions: write a note for the next session",
            ))
        }
        None => {}
    }
    if !note.is_empty() {
        lines.push(format!("**Note from a person:** {note}"));
        lines.push(String::new());
    }
    let stage = pending
        .as_ref()
        .and_then(|q| q["stage"].as_str().map(str::to_owned))
        .unwrap_or_else(|| intent::current(&st).to_owned());
    record(root, via, id, &stage, lines.join("\n").trim_end(), pending)
}

/// Closes the pending questions without answering them, with `note` in `answers.md` saying why:
/// a person sent the intent back instead. Nothing without pending questions.
pub(crate) fn dismiss(root: &Path, via: &str, id: &str, note: &str) -> Result<(), Refused> {
    let Some(q) = pending(root, id) else {
        return Ok(());
    };
    let stage = q["stage"].as_str().unwrap_or_default().to_owned();
    record(root, via, id, &stage, note, Some(q)).map(drop)
}

/// Appends one section to `answers.md` and marks the `pending` questions answered.
fn record(
    root: &Path,
    via: &str,
    id: &str,
    stage: &str,
    body: &str,
    pending: Option<Value>,
) -> Result<String, Refused> {
    let now = util::now_ms();
    let who = util::who();
    let section = format!(
        "## {stage} · {} · {who} ({via})\n\n{body}\n",
        util::iso(now)
    );
    let file = path(root, id, ANSWERS);
    let old = std::fs::read_to_string(&file).unwrap_or_else(|_| {
        "# Answers from a person\n\nRead these before you continue: they answer questions an earlier session asked, newest last.\n".into()
    });
    util::write_atomic(&file, &format!("{}\n\n{section}", old.trim_end()))
        .map_err(|e| refuse(500, "write_failed", format!("cannot write {ANSWERS}: {e}")))?;
    if let Some(mut q) = pending {
        q["answered_at"] = json!(util::iso(now));
        q["answered_by"] = json!(who);
        write(root, id, &q)?;
    }
    Ok(section)
}

/// The board's view: the newest question set (or null) and the answers file's text (or null).
pub fn view(root: &Path, id: &str) -> Value {
    json!({
        "questions": load(root, id),
        "answers": std::fs::read_to_string(path(root, id, ANSWERS)).ok(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub(name: &str) -> (PathBuf, String) {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-ask-{name}-{}", util::uniq()));
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        let (home, hub) = (d.join("home"), d.join("hub"));
        crate::hub::init(&home, &hub, Some("Hub")).unwrap();
        let id = intent::start(&hub, "cli", "Ask", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        (hub, id)
    }

    #[test]
    fn normalize_defaults_and_refusals() {
        let (ctx, qs) = normalize(&json!({"questions": [
            {"text": "Which way?", "options": ["A", "B"]},
            {"id": "why", "text": "Why?"}
        ]}))
        .unwrap();
        assert_eq!(ctx, "");
        assert_eq!(
            qs[0],
            json!({"id": "q1", "text": "Which way?", "options": ["A", "B"], "multi": false, "other": true})
        );
        assert_eq!(
            qs[1],
            json!({"id": "why", "text": "Why?", "options": [], "multi": false, "other": true})
        );
        for bad in [
            json!({}),
            json!({"questions": []}),
            json!({"questions": [{"text": ""}]}),
            json!({"questions": [{"text": "x", "extra": 1}]}),
            json!({"questions": [{"id": "a", "text": "x"}, {"id": "a", "text": "y"}]}),
            json!({"questions": [{"text": "x"}], "stage": "build"}),
        ] {
            assert_eq!(normalize(&bad).unwrap_err().code, "bad_questions", "{bad}");
        }
    }

    #[test]
    fn ask_then_answer_writes_answers_and_clears_pending() {
        let (h, id) = hub("flow");
        assert!(pending(&h, &id).is_none());
        let before = util::now_ms();
        ask(&h, "cli", &id, &json!({"context": "No C linker.", "questions": [
            {"id": "env", "text": "Install a toolchain?", "options": ["Yes", "No"], "other": false},
            {"text": "Anything else?"}
        ]}))
        .unwrap();
        assert!(asked_since(&h, &id, before));
        assert!(!asked_since(&h, &id, util::now_ms() + 10_000));
        let e = answer(
            &h,
            "board",
            &id,
            &json!({"answers": {"env": {"choices": ["Yes"]}}}),
        )
        .unwrap_err();
        assert_eq!(
            (e.code, e.message.as_str()),
            ("bad_answers", "question q2 has no answer")
        );
        let e = answer(
            &h,
            "board",
            &id,
            &json!({"answers": {"env": {"choices": ["Maybe"]}, "q2": {"text": "x"}}}),
        )
        .unwrap_err();
        assert_eq!(e.code, "bad_answers");
        let e = answer(
            &h,
            "board",
            &id,
            &json!({"answers": {"env": {"text": "own"}, "q2": {"text": "x"}}}),
        )
        .unwrap_err();
        assert_eq!(e.message, "env takes only its options");
        let s = answer(
            &h,
            "board",
            &id,
            &json!({
                "answers": {"env": {"choices": ["Yes"]}, "q2": {"text": "Use CI"}}, "note": "thanks"
            }),
        )
        .unwrap();
        assert!(
            s.contains("**Q (env):** Install a toolchain?\n**A:** Yes"),
            "{s}"
        );
        assert!(
            s.contains("**A:** Use CI") && s.contains("**Note from a person:** thanks"),
            "{s}"
        );
        assert!(pending(&h, &id).is_none());
        assert!(!load(&h, &id).unwrap()["answered_at"].is_null());
        let text = std::fs::read_to_string(path(&h, &id, ANSWERS)).unwrap();
        assert!(text.starts_with("# Answers from a person") && text.contains("Use CI"));
        // No pending questions: only a note is taken.
        assert_eq!(
            answer(&h, "board", &id, &json!({})).unwrap_err().code,
            "nothing_to_answer"
        );
        assert_eq!(
            answer(
                &h,
                "board",
                &id,
                &json!({"answers": {"env": {"choices": ["Yes"]}}})
            )
            .unwrap_err()
            .code,
            "no_questions"
        );
        answer(&h, "board", &id, &json!({"note": "Run it in CI"})).unwrap();
        let text = std::fs::read_to_string(path(&h, &id, ANSWERS)).unwrap();
        assert!(
            text.contains("Use CI") && text.ends_with("**Note from a person:** Run it in CI\n"),
            "{text}"
        );
    }

    #[test]
    fn ask_refuses_a_closed_intent() {
        let (h, id) = hub("closed");
        intent::close(&h, &id, "dropped").unwrap();
        let e = ask(&h, "cli", &id, &json!({"questions": [{"text": "x"}]})).unwrap_err();
        assert_eq!(e.code, "intent_finished");
    }
}
