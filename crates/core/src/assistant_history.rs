//! The history of a chat whose session runs in the terminal. What was said is in Claude Code's
//! transcript. The hub itself holds only messages that are not there yet, and what happened to
//! each of its messages on the way.

use crate::ask::Refused;
use crate::assistant::{self, MessageState, Sent};
use crate::terminal::{self, Delivery, Transcript, UserLine};
use crate::{images, session_live, session_usage, util};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Shown when the transcript should be there and cannot be read.
pub const UNREADABLE: &str = "The history cannot be read.";

/// Claude Code's own rows that look like a message of the person.
const NOT_SAID: [&str; 6] = [
    "<command-name>",
    "<command-message>",
    "<local-command-",
    "<bash-input>",
    "<bash-stdout>",
    "<task-notification>",
];
const INTERRUPTED: &str = "[Request interrupted by user";

/// One message of the transcript.
struct Entry {
    /// The number of its first line, which never changes.
    line: i64,
    at_ms: i64,
    text: String,
    said: Said,
}

enum Said {
    ByPerson {
        /// Claude Code's id of the line.
        id: String,
        prompt: String,
        /// Typed in the terminal.
        typed: bool,
        /// Files that Claude read for this message.
        opened: Vec<String>,
    },
    ByClaude(MessageState),
}

/// The transcript of one session, as far as it was read.
pub struct Log {
    config: PathBuf,
    session: String,
    offset: u64,
    lines: i64,
    entries: Vec<Entry>,
    /// The files of `Read` calls that have no result yet, by the id of the call.
    reads: HashMap<String, String>,
}

impl Log {
    /// `config` is Claude Code's configuration folder.
    pub fn new(config: PathBuf, session: String) -> Log {
        Log {
            config,
            session,
            offset: 0,
            lines: 0,
            entries: Vec::new(),
            reads: HashMap::new(),
        }
    }

    pub fn is_of(&self, config: &Path, session: &str) -> bool {
        self.config == config && self.session == session
    }

    /// Takes in the new full lines. Whether there is a transcript.
    pub fn read(&mut self) -> Result<bool, String> {
        let Some(path) = session_usage::runner_transcript(&self.config, &self.session) else {
            return Ok(false);
        };
        let new = session_live::new_lines(&path, &mut self.offset).map_err(|e| e.to_string())?;
        for line in new.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            self.lines += 1;
            if let Ok(row) = serde_json::from_slice(line) {
                self.take(&row);
            }
        }
        Ok(true)
    }

    fn take(&mut self, row: &Value) {
        let is = |name: &str| row[name] == true;
        if is("isSidechain") || is("isMeta") || is("isCompactSummary") {
            return;
        }
        if is("isVisibleInTranscriptOnly") {
            return;
        }
        match row["type"].as_str() {
            Some("assistant") => self.take_reply(row),
            Some("user") => self.take_user_row(row),
            // What a person typed while Claude worked and Claude got in the same turn.
            Some("attachment") if row["attachment"]["type"] == "queued_command" => {
                let queued = &row["attachment"];
                if queued["commandMode"] == "prompt" {
                    self.take_person(row, &text_of(&queued["prompt"]), &queued["origin"]);
                }
            }
            _ => {}
        }
    }

    fn take_user_row(&mut self, row: &Value) {
        let content = &row["message"]["content"];
        let blocks = content.as_array().into_iter().flatten();
        let results: Vec<&Value> = blocks.filter(|b| b["type"] == "tool_result").collect();
        for result in &results {
            let read = result["tool_use_id"].as_str();
            let file = read.and_then(|id| self.reads.remove(id));
            if let Some(file) = file.filter(|_| result["is_error"] != true) {
                self.opened(file);
            }
        }
        let text = text_of(content);
        if text.starts_with(INTERRUPTED) {
            self.interrupted(row);
        } else if results.is_empty() {
            self.take_person(row, &text, &row["origin"]);
        }
    }

    fn take_person(&mut self, row: &Value, text: &str, origin: &Value) {
        let kind = origin["kind"].as_str().unwrap_or("human");
        let is_local = matches!(row["rowSource"].as_str(), Some("local" | "harness"));
        let is_hidden = is_local || NOT_SAID.iter().any(|start| text.starts_with(start));
        if text.is_empty() || is_hidden || !matches!(kind, "human" | "plugin") {
            return;
        }
        let word = |name: &str| row[name].as_str().unwrap_or_default().to_owned();
        let said = Said::ByPerson {
            id: word("uuid"),
            prompt: word("promptId"),
            typed: kind == "human",
            opened: Vec::new(),
        };
        self.add(row, text.to_owned(), said);
    }

    fn take_reply(&mut self, row: &Value) {
        let content = &row["message"]["content"];
        for block in content.as_array().into_iter().flatten() {
            if block["type"] == "tool_use" && block["name"] == "Read" {
                let (id, file) = (&block["id"], &block["input"]["file_path"]);
                if let (Some(id), Some(file)) = (id.as_str(), file.as_str()) {
                    self.reads.insert(id.to_owned(), file.to_owned());
                }
            }
        }
        let text = text_of(content);
        let state = if row["isApiErrorMessage"] == true {
            MessageState::Failed
        } else if row["isAbortedMidStream"] == true {
            MessageState::Interrupted
        } else {
            MessageState::Done
        };
        if text.trim().is_empty() && state == MessageState::Done {
            return;
        }
        match self.entries.last_mut() {
            Some(Entry {
                text: before,
                said: Said::ByClaude(so_far),
                ..
            }) => {
                if !before.is_empty() && !text.is_empty() {
                    before.push_str("\n\n");
                }
                before.push_str(text.trim());
                *so_far = state;
            }
            _ => self.add(row, text.trim().to_owned(), Said::ByClaude(state)),
        }
    }

    /// Stop or Esc; a reply without any text is shown too.
    fn interrupted(&mut self, row: &Value) {
        match self.entries.last_mut() {
            Some(Entry {
                said: Said::ByClaude(state),
                ..
            }) => *state = MessageState::Interrupted,
            _ => self.add(
                row,
                String::new(),
                Said::ByClaude(MessageState::Interrupted),
            ),
        }
    }

    fn opened(&mut self, file: String) {
        let newest = self
            .entries
            .iter_mut()
            .rev()
            .find_map(|e| match &mut e.said {
                Said::ByPerson { opened, .. } => Some(opened),
                Said::ByClaude(_) => None,
            });
        if let Some(opened) = newest {
            opened.push(file);
        }
    }

    fn add(&mut self, row: &Value, text: String, said: Said) {
        let at_ms = row["timestamp"].as_str().and_then(util::ms_of_iso);
        self.entries.push(Entry {
            line: self.lines,
            at_ms: at_ms.or(self.entries.last().map(|e| e.at_ms)).unwrap_or(0),
            text,
            said,
        });
    }

    /// The place of the message that Claude got with `prompt`.
    fn turn(&self, prompt: &str) -> Option<usize> {
        let is_it = |e: &Entry| matches!(&e.said, Said::ByPerson { prompt: p, .. } if p == prompt);
        self.entries.iter().rposition(is_it)
    }
}

/// The text blocks of a message, or its plain text.
fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => {
            let texts: Vec<&str> = blocks.iter().filter_map(|b| b["text"].as_str()).collect();
            texts.join("\n\n")
        }
        _ => String::new(),
    }
}

/// The clock can be set back between the message of the hub and the line of Claude Code.
const CLOCK_STEP_MS: i64 = 60_000;

/// The messages that came from the chat since some time.
struct FromChat<'a> {
    log: &'a Log,
    since_ms: i64,
}

impl Transcript for FromChat<'_> {
    fn user_lines(&self) -> Result<Vec<UserLine>, String> {
        let chat = self.log.entries.iter().filter_map(|e| match &e.said {
            Said::ByPerson {
                id, typed: false, ..
            } if e.at_ms >= self.since_ms => Some(UserLine {
                id: id.clone(),
                text: e.text.clone(),
            }),
            _ => None,
        });
        Ok(chat.collect())
    }
}

/// Looks for the lines of messages that Claude took, and empties the text that the hub kept until
/// now. The line also proves what was never confirmed.
pub fn find_lines(hub: &Path, log: &Log, sent: &mut [Sent]) -> Result<(), String> {
    // First what the times say: an earlier line with the same text belongs to an earlier message.
    find_lines_since(hub, log, sent, 0)?;
    find_lines_since(hub, log, sent, CLOCK_STEP_MS)
}

/// Lines can be older than their message by `slack_ms`.
fn find_lines_since(hub: &Path, log: &Log, sent: &mut [Sent], slack_ms: i64) -> Result<(), String> {
    let mut taken: Vec<String> = sent.iter().filter_map(|s| s.line.clone()).collect();
    for message in sent.iter_mut().rev().filter(|s| s.line.is_none()) {
        let may_be_there = matches!(
            message.delivery,
            Some(
                Delivery::Delivered
                    | Delivery::DeliveredAfterStop
                    | Delivery::NotConfirmed
                    | Delivery::NotTaken
            )
        );
        if !may_be_there {
            continue;
        }
        let lines = FromChat {
            log,
            since_ms: message.at_ms - slack_ms,
        };
        let Some(line) = terminal::line_of(&lines, &message.text, &taken)? else {
            continue;
        };
        let delivery = match message.delivery {
            Some(Delivery::DeliveredAfterStop) => Delivery::DeliveredAfterStop,
            _ => Delivery::Delivered,
        };
        assistant::save_line(hub, message.id, &line, delivery).map_err(|e| e.message)?;
        taken.push(line.clone());
        (message.line, message.delivery) = (Some(line), Some(delivery));
    }
    Ok(())
}

/// The reply that Claude writes now, or wrote last.
#[derive(Clone, Debug, Default)]
pub struct Live {
    /// Claude Code's id of the prompt that it answers.
    pub prompt: String,
    pub at_ms: i64,
    /// Whether Claude still works on it.
    pub works: bool,
    /// The texts so far, each with the id of its message.
    texts: Vec<(String, String)>,
}

impl Live {
    pub fn new(prompt: &str, at_ms: i64) -> Live {
        Live {
            prompt: prompt.to_owned(),
            at_ms,
            ..Live::default()
        }
    }

    /// Takes in a `MessageDisplay` hook.
    pub fn hear(&mut self, message: &str, more: &str) {
        match self.texts.iter_mut().find(|(id, _)| id == message) {
            Some((_, text)) => text.push_str(more),
            None => self.texts.push((message.to_owned(), more.to_owned())),
        }
    }

    fn text(&self) -> String {
        let texts = self.texts.iter().map(|(_, t)| t.trim());
        let said: Vec<&str> = texts.filter(|t| !t.is_empty()).collect();
        said.join("\n\n")
    }
}

/// The messages from `after` on of a chat from before Terminal view, which the hub holds itself.
pub fn old_messages(hub: &Path, chat: &str, after: i64) -> Result<Value, Refused> {
    let mut all = assistant::messages(hub, chat, after)?;
    for row in all.as_array_mut().into_iter().flatten() {
        let new = message(0, "", "", "", 0);
        for (name, value) in new.as_object().into_iter().flatten() {
            if row[name].is_null() {
                row[name] = value.clone();
            }
        }
    }
    Ok(all)
}

/// The whole history of a chat, oldest first, as the page gets it: every known secret is masked.
pub fn messages(hub: &Path, log: &Log, sent: &[Sent], live: &Live, secrets: &[String]) -> Value {
    let mut all: Vec<(i64, Value)> = Vec::new();
    let turn = log.turn(&live.prompt);
    for (place, entry) in log.entries.iter().enumerate() {
        let is_now = turn.is_some_and(|t| place > t);
        // The live text is newer.
        if matches!(entry.said, Said::ByClaude(_)) && is_now && live.works {
            continue;
        }
        let in_work = live.works && turn.is_some_and(|t| place >= t);
        all.push((entry.at_ms, shown(hub, entry, sent, in_work)));
    }
    let is_written = turn.is_some_and(|t| t + 1 < log.entries.len());
    let text = match live.text() {
        text if text.is_empty() && live.works => written(log, turn),
        text => text,
    };
    if !text.is_empty() && (live.works || !is_written) {
        let state = if live.works { "writing" } else { "done" };
        // After every message that Claude has already.
        let mut reply = message(0, "assistant", state, &text, live.at_ms);
        reply["at_ms"] = json!(live.at_ms);
        all.push((i64::MAX, reply));
    }
    for held in sent.iter().filter(|s| !is_shown(log, s)) {
        let is_open = held.delivery.is_some_and(Delivery::is_open);
        let place = if is_open {
            all.len()
        } else {
            let later = all.iter().position(|(at_ms, _)| *at_ms > held.at_ms);
            later.unwrap_or(all.len())
        };
        let at_ms = if is_open { i64::MAX } else { held.at_ms };
        let mut row = message(held.id, "person", "done", &held.text, held.at_ms);
        add_way(hub, &mut row, held, None);
        all.insert(place, (at_ms, row));
    }
    all.into_iter()
        .map(|(_, row)| masked(row, secrets))
        .collect()
}

/// What the transcript has of the reply to the message at `turn`.
fn written(log: &Log, turn: Option<usize>) -> String {
    let later = log.entries.iter().skip(turn.map_or(usize::MAX, |t| t + 1));
    let texts: Vec<&str> = later
        .filter(|e| matches!(e.said, Said::ByClaude(_)))
        .map(|e| e.text.as_str())
        .collect();
    texts.join("\n\n")
}

/// Whether the transcript has the line of this message.
fn is_shown(log: &Log, sent: &Sent) -> bool {
    let Some(line) = &sent.line else {
        return false;
    };
    let is_it = |e: &Entry| matches!(&e.said, Said::ByPerson { id, .. } if id == line);
    log.entries.iter().any(is_it)
}

fn message(id: i64, role: &str, state: &str, text: &str, at_ms: i64) -> Value {
    json!({"id": id, "role": role, "state": state, "text": text, "at_ms": at_ms, "images": [],
        "delivery": null, "reason": null, "late_stop": false, "image_opened": null,
        "from_terminal": false, "masked": false})
}

fn shown(hub: &Path, entry: &Entry, sent: &[Sent], in_work: bool) -> Value {
    let row = |role: &str, state: MessageState| {
        // The ids of the hub's own rows are positive.
        message(-entry.line, role, state.as_str(), &entry.text, entry.at_ms)
    };
    match &entry.said {
        Said::ByClaude(state) => row("assistant", *state),
        Said::ByPerson {
            id, typed, opened, ..
        } => {
            let mut row = row("person", MessageState::Done);
            row["from_terminal"] = json!(typed);
            if let Some(sent) = sent.iter().find(|s| s.line.as_ref() == Some(id)) {
                row["id"] = json!(sent.id);
                add_way(hub, &mut row, sent, Some((opened, in_work)));
            }
            row
        }
    }
}

/// Adds the images, and what happened to the message on its way to Claude. `opened` are the files
/// that Claude read for it, and whether it still works on it.
fn add_way(hub: &Path, row: &mut Value, sent: &Sent, opened: Option<(&[String], bool)>) {
    row["images"] = sent.images.iter().map(images::Image::to_json).collect();
    if let Some(delivery) = sent.delivery {
        row["delivery"] = json!(delivery.name());
        row["reason"] = delivery.reason().map_or(
            Value::Null,
            |(code, message)| json!({"code": code, "message": message}),
        );
        row["late_stop"] = json!(delivery == Delivery::DeliveredAfterStop);
    }
    if let (Some((opened, in_work)), false) = (opened, sent.images.is_empty()) {
        let is_open = |image: &images::Image| {
            let path = image.path(hub).map(|p| p.display().to_string());
            path.is_ok_and(|p| opened.contains(&p))
        };
        let all_open = sent.images.iter().all(is_open);
        if all_open || !in_work {
            row["image_opened"] = json!(all_open);
        }
    }
}

fn masked(mut row: Value, secrets: &[String]) -> Value {
    let text = row["text"].as_str().unwrap_or_default();
    let shown = util::mask_secrets(text, secrets);
    // Then the page must not send it again as it is.
    row["masked"] = json!(shown != text);
    row["text"] = json!(shown);
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "sk-test-1234567890";

    fn log(rows: &[Value]) -> Log {
        let mut log = Log::new("/c".into(), "s".into());
        for row in rows {
            log.lines += 1;
            log.take(row);
        }
        log
    }

    fn person(id: &str, text: &str, kind: &str) -> Value {
        json!({"type": "user", "uuid": id, "promptId": format!("p-{id}"),
            "timestamp": "2027-01-02T03:04:05.006Z", "origin": {"kind": kind},
            "message": {"role": "user", "content": text}})
    }

    fn claude(text: &str) -> Value {
        json!({"type": "assistant", "timestamp": "2027-01-02T03:04:06.000Z",
            "message": {"content": [{"type": "text", "text": text}]}})
    }

    fn interrupted() -> Value {
        json!({"type": "user", "message": {"content":
            [{"type": "text", "text": "[Request interrupted by user]"}]}})
    }

    fn sent(id: i64, text: &str, delivery: Delivery, line: Option<&str>) -> Sent {
        Sent {
            id,
            delivery: Some(delivery),
            text: text.into(),
            at_ms: util::ms_of_iso("2027-01-02T03:04:05.000Z").unwrap(),
            images: Vec::new(),
            line: line.map(str::to_owned),
        }
    }

    fn view(log: &Log, sent: &[Sent], live: &Live) -> Vec<(i64, String, String)> {
        let all = messages(Path::new("/hub"), log, sent, live, &[KEY.into()]);
        let word = |m: &Value, name: &str| m[name].as_str().unwrap().to_owned();
        let rows = all.as_array().unwrap().iter();
        rows.map(|m| (m["id"].as_i64().unwrap(), word(m, "state"), word(m, "text")))
            .collect()
    }

    fn row(id: i64, state: &str, text: &str) -> (i64, String, String) {
        (id, state.into(), text.into())
    }

    #[test]
    fn rows_that_nobody_said_are_hidden() {
        let hidden = [
            json!({"type": "user", "isMeta": true, "message": {"content": "meta"}}),
            json!({"type": "user", "isCompactSummary": true, "message": {"content": "summary"}}),
            json!({"type": "user", "isSidechain": true, "message": {"content": "subagent"}}),
            json!({"type": "assistant", "isSidechain": true,
                "message": {"content": [{"type": "text", "text": "subagent"}]}}),
            person("x", "<command-name>/clear</command-name>", "human"),
            person(
                "x",
                "<local-command-stdout>x</local-command-stdout>",
                "human",
            ),
            person("x", "<task-notification>x", "task-notification"),
            json!({"type": "attachment", "attachment": {"type": "hook_additional_context",
                "content": ["the note"]}}),
            json!({"type": "a-later-kind", "message": {"content": "later"}}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "content": "x"}]}}),
        ];

        assert_eq!(view(&log(&hidden), &[], &Live::default()), []);
    }

    #[test]
    fn one_reply_has_all_texts_of_its_turn() {
        let log = log(&[
            person("a", "Hi", "human"),
            claude("One"),
            claude("Two"),
            interrupted(),
            person("b", "Again", "human"),
            interrupted(),
        ]);

        assert_eq!(
            view(&log, &[], &Live::default()),
            [
                row(-1, "done", "Hi"),
                row(-2, "interrupted", "One\n\nTwo"),
                row(-5, "done", "Again"),
                row(-6, "interrupted", "")
            ]
        );
    }

    #[test]
    fn held_messages_have_their_place_and_a_found_line_is_shown_once() {
        let log = log(&[person("a", "From the chat", "plugin"), claude("Yes")]);
        let rows = [
            sent(7, "", Delivery::Delivered, Some("a")),
            sent(8, "not yet there", Delivery::Delivered, None),
            sent(9, "waits", Delivery::Waiting, None),
        ];

        let mut live = Live::new("p-b", 1);
        live.works = true;
        live.hear("m", "I wri");
        live.hear("m", "te");

        assert_eq!(
            view(&log, &rows, &live),
            [
                row(8, "done", "not yet there"),
                row(7, "done", "From the chat"),
                row(-2, "done", "Yes"),
                row(0, "writing", "I write"),
                row(9, "done", "waits")
            ]
        );
    }

    #[test]
    fn live_text_goes_on_until_the_transcript_has_the_reply() {
        let asked = person("a", "Hi", "plugin");
        let mut live = Live::new("p-a", 1);
        live.hear("m", "Hello");
        let last = |log: &Log, live: &Live| view(log, &[], live).pop().unwrap();

        live.works = true;
        let both = log(&[asked.clone(), claude("Hello")]);
        assert_eq!(last(&both, &live), row(0, "writing", "Hello"));
        live.works = false;
        assert_eq!(last(&log(&[asked]), &live), row(0, "done", "Hello"));
        assert_eq!(last(&both, &live), row(-2, "done", "Hello"));
        assert_eq!(view(&both, &[], &live).len(), 2);
    }

    #[test]
    fn known_secret_is_masked_in_history_and_live_text() {
        let text = format!("the key is {KEY}");
        let log = log(&[person("a", &text, "human"), claude(&text)]);
        let mut live = Live::new("p-b", 1);
        live.works = true;
        live.hear("m", &text);

        let held = sent(3, &text, Delivery::NotTaken, None);
        let shown = messages(Path::new("/hub"), &log, &[held], &live, &[KEY.into()]);

        assert_eq!(shown.as_array().unwrap().len(), 4);
        assert!(!shown.to_string().contains(KEY), "{shown}");
        // The page must not send such a text again as it is.
        assert!(shown
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["masked"] == true));
    }

    #[test]
    fn line_is_the_newest_from_the_chat_that_no_other_message_has() {
        let log = log(&[
            person("a", "1", "plugin"),
            person("b", "1", "plugin"),
            person("c", "1", "human"),
        ]);
        let lines = |since_ms| FromChat {
            log: &log,
            since_ms,
        };

        let found = |taken: &[String]| terminal::line_of(&lines(0), "1", taken).unwrap();
        assert_eq!(found(&[]).as_deref(), Some("b"));
        assert_eq!(found(&["b".into()]).as_deref(), Some("a"));
        assert_eq!(found(&["a".into(), "b".into()]), None);
        // An earlier message with the same text is not this one.
        assert_eq!(terminal::line_of(&lines(i64::MAX), "1", &[]).unwrap(), None);
    }
}
