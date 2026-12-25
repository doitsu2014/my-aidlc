//! The readable run log: a runner session writes `--output-format stream-json` events to its
//! stdout; [`pump`] turns each one into readable lines (assistant text and thinking, tool calls,
//! short tool results, the final result) and appends them to `runs/<stage>-<n>.log` as they
//! arrive. The log stays plain text, so `log_tail`, the board's live view and `tail -f` read it
//! as before. Secrets are masked on the way in.

use crate::util;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};

/// The longest assistant text and thinking kept per event; the rest is cut with `…`.
const TEXT_MAX: usize = 4000;
const THINKING_MAX: usize = 2000;
/// The longest one-line tool input or result summary.
const SUMMARY_MAX: usize = 200;
/// Prefix of every line of a subagent's event (one with a `parent_tool_use_id`).
const SUBAGENT: &str = "  │ ";

/// Copies `input` to `out` line by line: a stream-json event becomes its readable lines, any other
/// line (stderr, a plain-text `claude`) is kept as is; empty and unshown events are dropped. Write
/// errors are ignored and reading goes on, so the session never blocks on a full pipe. `observer`
/// gets every line as it was read, before the log does.
pub fn pump(
    input: impl Read,
    mut out: impl Write,
    secrets: &[String],
    mut observer: impl FnMut(&str),
) {
    let mut r = BufReader::new(input);
    let mut buf = Vec::new();
    let mut subagents = Subagents::default();
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buf);
        observer(&line);
        if let Some(text) = subagents.model_line(&line) {
            let _ = out.write_all((util::mask_secrets(&text, secrets) + "\n").as_bytes());
        }
        if let Some(text) = render(line.trim_end_matches(['\n', '\r'])) {
            let _ = out.write_all((util::mask_secrets(&text, secrets) + "\n").as_bytes());
        }
    }
}

/// The subagents seen so far, by the id of the tool call that started them.
#[derive(Default)]
struct Subagents {
    names: HashMap<String, String>,
    models: HashMap<String, String>,
}

impl Subagents {
    /// `· <agent> · model <id>` at a subagent's first answer and whenever its model changes: the
    /// model the API answered with, not the configured one.
    fn model_line(&mut self, line: &str) -> Option<String> {
        let v: Value = serde_json::from_str(line).ok()?;
        if v["type"] != "assistant" {
            return None;
        }
        for b in v["message"]["content"].as_array().into_iter().flatten() {
            if let (Some(id), Some(name)) = (b["id"].as_str(), b["input"]["subagent_type"].as_str())
            {
                self.names.insert(id.to_owned(), name.to_owned());
            }
        }
        let parent = v["parent_tool_use_id"].as_str()?;
        // `<synthetic>` marks a message the CLI wrote itself.
        let model = v["message"]["model"]
            .as_str()
            .filter(|m| !m.starts_with('<'))?;
        if self.models.get(parent).is_some_and(|m| m == model) {
            return None;
        }
        self.models.insert(parent.to_owned(), model.to_owned());
        let name = self.names.get(parent).map_or("subagent", String::as_str);
        Some(format!("{SUBAGENT}· {name} · model {model}"))
    }
}

/// The readable form of one stdout line, without a trailing newline; `None` to drop it.
pub fn render(line: &str) -> Option<String> {
    if line.trim().is_empty() {
        return None;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return Some(line.to_owned());
    };
    let text = match v["type"].as_str()? {
        "system" if v["subtype"] == "init" => {
            format!("· session started · model {}", text_of(&v["model"]))
        }
        "assistant" => blocks(&v["message"]["content"], assistant_block)?,
        "user" => blocks(&v["message"]["content"], tool_result)?,
        "result" => result(&v),
        _ => return None,
    };
    Some(if v["parent_tool_use_id"].is_string() {
        text.lines()
            .map(|l| format!("{SUBAGENT}{l}"))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        text
    })
}

/// The shown blocks of a message's `content`, one or more lines each; `None` when none is shown.
fn blocks(content: &Value, show: fn(&Value) -> Option<String>) -> Option<String> {
    let shown: Vec<String> = content.as_array()?.iter().filter_map(show).collect();
    (!shown.is_empty()).then(|| shown.join("\n"))
}

fn assistant_block(b: &Value) -> Option<String> {
    match b["type"].as_str()? {
        "text" => non_empty(b["text"].as_str()?).map(|t| cut(t, TEXT_MAX)),
        "thinking" => non_empty(b["thinking"].as_str()?)
            .map(|t| format!("thinking: {}", cut(t, THINKING_MAX))),
        "tool_use" => Some(format!(
            "→ {}: {}",
            text_of(&b["name"]),
            tool_input(&b["input"])
        )),
        _ => None,
    }
}

/// The input field a person recognizes the call by, else the compact JSON, on one line.
fn tool_input(input: &Value) -> String {
    const KEYS: [&str; 8] = [
        "command",
        "file_path",
        "pattern",
        "description",
        "url",
        "query",
        "prompt",
        "path",
    ];
    let s = KEYS
        .iter()
        .find_map(|k| input[*k].as_str())
        .map_or_else(|| input.to_string(), str::to_owned);
    one_line(&s)
}

fn tool_result(b: &Value) -> Option<String> {
    if b["type"] != "tool_result" {
        return None;
    }
    let body = match &b["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    let lines: Vec<&str> = body.lines().filter(|l| !l.trim().is_empty()).collect();
    let first = lines
        .first()
        .map_or("(no output)".to_owned(), |l| one_line(l));
    let more = match lines.len() {
        0 | 1 => String::new(),
        n => format!(" (+{} lines)", n - 1),
    };
    let error = if b["is_error"] == true { "error: " } else { "" };
    Some(format!("← {error}{first}{more}"))
}

/// `✓ result: success · 12 turns · 5m 12s · $0.42`, or `✗ …` with the error text.
fn result(v: &Value) -> String {
    let failed = v["is_error"] == true;
    let mut parts = vec![format!(
        "{} result: {}",
        if failed { "✗" } else { "✓" },
        text_of(&v["subtype"])
    )];
    if let Some(n) = v["num_turns"].as_u64() {
        parts.push(format!("{n} turns"));
    }
    if let Some(ms) = v["duration_ms"].as_u64() {
        let s = ms / 1000;
        parts.push(if s < 60 {
            format!("{s}s")
        } else {
            format!("{}m {}s", s / 60, s % 60)
        });
    }
    if let Some(usd) = v["total_cost_usd"].as_f64() {
        parts.push(format!("${usd:.2}"));
    }
    let mut out = parts.join(" · ");
    if failed {
        if let Some(r) = v["result"].as_str().and_then(non_empty) {
            out = format!("{out}\n{}", cut(r, TEXT_MAX));
        }
    }
    out
}

fn text_of(v: &Value) -> &str {
    v.as_str().unwrap_or("?")
}

fn non_empty(s: &str) -> Option<&str> {
    let t = s.trim();
    (!t.is_empty()).then_some(t)
}

/// At most `max` chars, `…` marking a cut.
fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_owned(),
    }
}

/// Whitespace runs (newlines included) as one space, at most `SUMMARY_MAX` chars.
fn one_line(s: &str) -> String {
    cut(
        &s.split_whitespace().collect::<Vec<_>>().join(" "),
        SUMMARY_MAX,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const INIT: &str = r#"{"type":"system","subtype":"init","model":"claude-opus-5-5","session_id":"s","tools":["Bash"]}"#;
    const THINKING: &str = r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"Read the brief first.","signature":"x"},{"type":"text","text":"I'll check the status."}]},"parent_tool_use_id":null}"#;
    const TOOL_USE: &str = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"dtech-aidlc next i-1\n  --json","description":"Next step"}}]},"parent_tool_use_id":null}"#;
    const TOOL_RESULT: &str = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"{\n  \"stage\": \"plan\"\n}","is_error":false}]},"parent_tool_use_id":null}"#;
    const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":312400,"num_turns":14,"result":"Done.","total_cost_usd":0.4213}"#;

    #[test]
    fn render_events_as_readable_lines() {
        assert_eq!(
            render(INIT).unwrap(),
            "· session started · model claude-opus-5-5"
        );
        assert_eq!(
            render(THINKING).unwrap(),
            "thinking: Read the brief first.\nI'll check the status."
        );
        assert_eq!(
            render(TOOL_USE).unwrap(),
            "→ Bash: dtech-aidlc next i-1 --json"
        );
        assert_eq!(render(TOOL_RESULT).unwrap(), "← { (+2 lines)");
        assert_eq!(
            render(RESULT).unwrap(),
            "✓ result: success · 14 turns · 5m 12s · $0.42"
        );
    }

    #[test]
    fn render_error_result_and_tool_error_show_the_error() {
        let r = r#"{"type":"result","subtype":"error_max_turns","is_error":true,"num_turns":3,"result":"Reached max turns"}"#;
        assert_eq!(
            render(r).unwrap(),
            "✗ result: error_max_turns · 3 turns\nReached max turns"
        );
        let t = r#"{"type":"user","message":{"content":[{"type":"tool_result","content":[{"type":"text","text":"Permission denied"}],"is_error":true}]}}"#;
        assert_eq!(render(t).unwrap(), "← error: Permission denied");
    }

    #[test]
    fn pump_names_each_subagents_model_once_and_on_change() {
        let call = r#"{"type":"assistant","message":{"model":"s","content":[{"type":"tool_use","id":"t9","name":"Agent","input":{"description":"Write spec","subagent_type":"designer"}}]},"parent_tool_use_id":null}"#;
        let say = |parent: &str, model: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"model":"{model}","content":[{{"type":"text","text":"hi"}}]}},"parent_tool_use_id":"{parent}"}}"#
            )
        };
        let input = [
            call.to_owned(),
            say("t9", "opus-x"),
            say("t9", "opus-x"),
            say("t9", "<synthetic>"),
            say("t9", "sonnet-x"),
            say("t8", "opus-x"),
        ]
        .join("\n");
        let mut out = Vec::new();
        pump(input.as_bytes(), &mut out, &[], |_| {});
        let out = String::from_utf8(out).unwrap();
        let models: Vec<&str> = out.lines().filter(|l| l.contains("· model")).collect();
        assert_eq!(
            models,
            [
                "  │ · designer · model opus-x",
                "  │ · designer · model sonnet-x",
                "  │ · subagent · model opus-x"
            ]
        );
    }

    #[test]
    fn render_subagent_event_is_indented() {
        let sub = THINKING.replace(
            r#""parent_tool_use_id":null"#,
            r#""parent_tool_use_id":"t9""#,
        );
        assert_eq!(
            render(&sub).unwrap(),
            "  │ thinking: Read the brief first.\n  │ I'll check the status."
        );
    }

    #[test]
    fn render_malformed_line_kept_unknown_event_and_blank_dropped() {
        assert_eq!(
            render("Error: not logged in {").as_deref(),
            Some("Error: not logged in {")
        );
        assert_eq!(render(r#"{"type":"rate_limit_event"}"#), None);
        assert_eq!(
            render(r#"{"type":"system","subtype":"hook_response"}"#),
            None
        );
        assert_eq!(render(r#"{"no_type":1}"#), None);
        assert_eq!(render("   "), None);
        let empty =
            r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":""}]}}"#;
        assert_eq!(render(empty), None);
    }

    #[test]
    fn render_long_text_and_input_are_cut() {
        let long = "x".repeat(TEXT_MAX + 10);
        let ev = serde_json::json!({"type":"assistant","message":{"content":[{"type":"text","text": long},{"type":"tool_use","name":"Write","input":{"content": "y".repeat(500)}}]}});
        let out = render(&ev.to_string()).unwrap();
        let (text, tool) = out.split_once('\n').unwrap();
        assert_eq!(text.chars().count(), TEXT_MAX + 1);
        assert!(text.ends_with('…'));
        assert!(tool.starts_with("→ Write: {\"content\":\"yyy"), "{tool}");
        assert_eq!(
            tool.chars().count(),
            "→ Write: ".chars().count() + SUMMARY_MAX + 1
        );
    }

    #[test]
    fn pump_renders_each_line_and_masks_secrets() {
        let input = format!("{INIT}\nsk-ant-SECRET-123456789 on stderr\n\n{RESULT}\npartial");
        let mut out = Vec::new();
        pump(
            input.as_bytes(),
            &mut out,
            &["sk-ant-SECRET-123456789".to_owned()],
            |_| {},
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "· session started · model claude-opus-5-5\n…6789 on stderr\n✓ result: success · 14 turns · 5m 12s · $0.42\npartial\n"
        );
    }
}
