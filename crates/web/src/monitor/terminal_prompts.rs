//! The permission prompts and questions of Claude Code in the chat. Their hook waits for an answer
//! from here while the prompt is open in the terminal, and the first answer counts. Without one
//! from the hub the prompt stays in the terminal, so nothing is ever allowed by itself.

use super::assistant::PromptAnswer;
use super::terminal_chat::{locked, refuse};
use super::terminal_service::{lock, Inner, Service};
use dtech_aidlc_core::ask::Refused;
use dtech_aidlc_core::terminal::{self, Input, LockReason};
use dtech_aidlc_core::terminal_link::{allow, deny, hook_answer, send_line};
use dtech_aidlc_core::terminal_pty::Shell;
use dtech_aidlc_core::{util, visible};
use serde_json::{json, Value};
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// A little shorter than the time that Claude Code gives the hook.
pub(super) const PROMPT_LIMIT: Duration = Duration::from_secs(590);

const QUESTION: &str = "AskUserQuestion";
const PLAN: &str = "ExitPlanMode";
const IN_TERMINAL: &str = "Answer in Terminal view.";
const TOO_LATE: &str = "This can no longer be answered here. Answer in Terminal view.";
/// The most characters of one more field on a card. The rest is in the terminal.
const FIELD_CHARS: usize = 1_000;
const DENIED: &str = "The person said no to this in the chat.";

/// A prompt that is open in Claude Code.
struct Prompt {
    id: String,
    tool: String,
    input: Value,
    /// The id of the subagent that asks; null for the main conversation.
    agent: Value,
    folder: String,
    at_ms: i64,
    /// Waits for the answer; none when the time is over.
    hook: Option<UnixStream>,
    /// Somebody pressed Stop.
    stopped: bool,
}

struct Answered {
    id: String,
    tool: String,
    text: String,
    answer: &'static str,
    at_ms: i64,
}

/// The open prompts, the oldest first, and the last one that was answered.
#[derive(Default)]
pub(super) struct Prompts {
    open: Vec<Prompt>,
    answered: Option<Answered>,
}

impl Prompt {
    /// The field of the input that says the most.
    fn main_field(&self) -> Option<(&'static str, &str)> {
        let name = match self.tool.as_str() {
            "Bash" => "command",
            "Read" | "Write" | "Edit" => "file_path",
            "NotebookEdit" => "notebook_path",
            _ => return None,
        };
        Some((name, self.input[name].as_str()?))
    }

    /// The command or the file, or all that the tool gets.
    fn text(&self) -> String {
        let question = self.input["questions"][0]["question"].as_str();
        let main = self.main_field().map(|(_, text)| text);
        let all = || serde_json::to_string_pretty(&self.input).unwrap_or_default();
        main.or(question.filter(|_| self.tool == QUESTION))
            .map_or_else(all, str::to_owned)
    }

    /// What `text` leaves out, such as the new content of a file: who allows it must know of it.
    fn more(&self) -> Vec<(&str, String)> {
        let Some((main, _)) = self.main_field() else {
            return Vec::new();
        };
        let fields = self.input.as_object().into_iter().flatten();
        let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
        fields
            .filter(|(name, _)| *name != main)
            .map(|(name, value)| (name.as_str(), text(value)))
            .collect()
    }

    /// Why it cannot be answered in the chat.
    fn refusal(&self) -> Option<&'static str> {
        if self.tool == PLAN || (self.tool == QUESTION && self.questions().is_none()) {
            Some(IN_TERMINAL)
        } else if self.hook.is_none() {
            Some(TOO_LATE)
        } else {
            None
        }
    }

    fn questions(&self) -> Option<Vec<Question<'_>>> {
        let all = self.input["questions"].as_array()?;
        let questions: Option<Vec<_>> = all.iter().map(Question::read).collect();
        questions.filter(|q| !q.is_empty())
    }

    /// What the hook prints for `answer`, and its name; none when it does not fit the prompt.
    fn output(&self, answer: &PromptAnswer) -> Option<(Value, &'static str)> {
        match answer {
            PromptAnswer::Allow if self.tool != QUESTION => Some((allow(None), "allowed")),
            PromptAnswer::Deny if self.tool != QUESTION => Some((deny(DENIED), "denied")),
            PromptAnswer::Options(chosen) if self.tool == QUESTION => {
                let questions = self.questions()?;
                if questions.len() != chosen.len() {
                    return None;
                }
                let answers: Option<serde_json::Map<String, Value>> = questions
                    .iter()
                    .zip(chosen)
                    .map(|(q, chosen)| Some((q.text.to_owned(), json!(q.labels(chosen)?))))
                    .collect();
                let mut input = self.input.clone();
                input["answers"] = Value::Object(answers?);
                Some((allow(Some(input)), "answered"))
            }
            _ => None,
        }
    }
}

struct Question<'a> {
    header: &'a str,
    text: &'a str,
    multi: bool,
    /// Each with its label and its description.
    options: Vec<(&'a str, &'a str)>,
}

impl Question<'_> {
    fn read(v: &Value) -> Option<Question<'_>> {
        let options = v["options"].as_array()?.iter();
        let option = |o| {
            let o: &Value = o;
            let description = o["description"].as_str().unwrap_or_default();
            Some((o["label"].as_str()?, description))
        };
        Some(Question {
            header: v["header"].as_str().unwrap_or_default(),
            text: v["question"].as_str()?,
            multi: v["multiSelect"].as_bool().unwrap_or_default(),
            options: options.map(option).collect::<Option<_>>()?,
        })
    }

    /// The labels of the options `chosen`, as Claude Code writes them itself.
    fn labels(&self, chosen: &[usize]) -> Option<String> {
        if chosen.is_empty() || (chosen.len() > 1 && !self.multi) {
            return None;
        }
        let labels = chosen.iter().map(|n| self.options.get(*n).map(|o| o.0));
        Some(labels.collect::<Option<Vec<_>>>()?.join(", "))
    }
}

/// Makes text safe to show, and remembers whether it had invisible characters.
struct Shown<'a> {
    secrets: &'a [String],
    marked: bool,
}

impl Shown<'_> {
    fn text(&mut self, text: &str) -> String {
        let (text, marked) = visible::marked(&util::mask_secrets(text, self.secrets));
        self.marked |= marked;
        text
    }
}

impl Prompts {
    /// `permission`, `question` and `answered` for the page. Without `secrets`, which could not be
    /// read, it cannot show what a prompt is about, so nobody can decide on it here.
    pub(super) fn view(&self, secrets: Option<&[String]>) -> [(&'static str, Value); 3] {
        let mut shown = Shown {
            secrets: secrets.unwrap_or_default(),
            marked: false,
        };
        let mut text = |text: &str| match secrets {
            Some(_) => shown.text(text),
            None => String::new(),
        };
        let (mut permission, mut question) = (Value::Null, Value::Null);
        if let Some(p) = self.open.first() {
            let about = if p.tool == QUESTION {
                question = json!({"questions": p.questions().unwrap_or_default().iter().map(|q| {
                    let options: Vec<_> = q.options.iter().map(|(label, description)| {
                        json!({"label": text(label), "description": text(description)})
                    }).collect();
                    json!({"header": text(q.header), "question": text(q.text),
                        "multi": q.multi, "options": options})
                }).collect::<Vec<_>>()});
                &mut question
            } else {
                let mut is_cut = false;
                let more: Vec<_> = p
                    .more()
                    .into_iter()
                    .map(|(name, value)| {
                        // Masked as a whole: a part of a secret is not found.
                        let value = text(&value);
                        let shown: String = value.chars().take(FIELD_CHARS).collect();
                        is_cut |= shown.len() < value.len();
                        json!({"name": text(name), "value": shown})
                    })
                    .collect();
                permission = json!({"tool": text(&p.tool), "text": text(&p.text()),
                    "folder": text(&p.folder), "more": more, "is_cut": is_cut});
                &mut permission
            };
            let refusal = p.refusal().or(secrets.is_none().then_some(IN_TERMINAL));
            about["id"] = json!(p.id);
            about["at_ms"] = json!(p.at_ms);
            about["answerable"] = json!(refusal.is_none());
            about["message"] = json!(refusal);
            about["marked"] = json!(shown.marked);
        }
        let answered = self.answered.as_ref().map(|a| {
            let kind = if a.tool == QUESTION {
                "question"
            } else {
                "permission"
            };
            let (tool, text) = match secrets {
                Some(_) => (shown.text(&a.tool), shown.text(&a.text)),
                None => Default::default(),
            };
            json!({"id": a.id, "kind": kind, "tool": tool, "text": text, "answer": a.answer,
                "at_ms": a.at_ms})
        });
        [
            ("permission", permission),
            ("question", question),
            ("answered", json!(answered)),
        ]
    }

    fn close(&mut self, at: usize, answer: &'static str, now_ms: i64) {
        let prompt = self.open.remove(at);
        self.answered = Some(Answered {
            text: prompt.text(),
            id: prompt.id,
            tool: prompt.tool,
            answer,
            at_ms: now_ms,
        });
    }

    /// Closes the prompts for which `is_closed`, at most `most`.
    fn close_all(&mut self, now_ms: i64, most: usize, is_closed: impl Fn(&Prompt) -> bool) {
        for _ in 0..most {
            let Some(at) = self.open.iter().position(&is_closed) else {
                return;
            };
            let answer = if self.open[at].stopped {
                "closed"
            } else {
                "in_terminal"
            };
            self.close(at, answer, now_ms);
        }
    }

    /// A tool is called or has run. Claude Code keeps the hook when a person allows the tool in the
    /// terminal, so a tool that ran closes its prompt. Another tool that runs at the same time says
    /// nothing, but Claude calls no new one as long as an old prompt is open.
    pub(super) fn tool_called(&mut self, event: &str, input: &Value, now_ms: i64) {
        if event == "PreToolUse" {
            self.close_all(now_ms, usize::MAX, |p| p.hook.is_none());
            return;
        }
        let is_its = |p: &Prompt| {
            input["tool_name"] == p.tool.as_str()
                && input["agent_id"] == p.agent
                && (p.tool == QUESTION || input["tool_input"] == p.input)
        };
        self.close_all(now_ms, 1, is_its);
    }

    /// The main conversation has ended its turn; an agent in the background can still ask.
    pub(super) fn turn_ended(&mut self, now_ms: i64) {
        self.close_all(now_ms, usize::MAX, |p| {
            p.agent.is_null() || p.hook.is_none()
        });
    }

    /// Stop was pressed, which closes them.
    pub(super) fn stopped(&mut self) {
        for prompt in &mut self.open {
            prompt.stopped = true;
        }
    }
}

fn not_open() -> Refused {
    refuse(
        409,
        "not_open",
        "This is not open any more, so the answer was not used.",
    )
}

impl Service {
    /// Claude Code in `shell` shows a prompt, and its hook waits; the id of the prompt.
    pub(super) fn prompt_opened(
        &self,
        shell: &Shell,
        input: &Value,
        hook: UnixStream,
    ) -> Option<String> {
        let id = util::uuid_v4().ok()?;
        // A hook reads its answer at once.
        hook.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
        let text = |name: &str| input[name].as_str().unwrap_or_default().to_owned();
        let mut inner = lock(&self.inner);
        if inner.run.is_none() || !inner.is_open_in(shell) {
            return None;
        }
        // A subagent can have a mode of its own.
        if input["agent_id"].is_null() {
            self.take_prompting(&mut inner, input);
        }
        inner.asked.answered = None;
        inner.asked.open.push(Prompt {
            id: id.clone(),
            tool: text("tool_name"),
            input: input["tool_input"].clone(),
            agent: input["agent_id"].clone(),
            folder: text("cwd"),
            at_ms: self.clock.now_ms(),
            hook: Some(hook),
            stopped: false,
        });
        self.prompts_changed(&mut inner);
        Some(id)
    }

    /// Claude Code ended the hook of the prompt `id`. If no answer came from here, a person refused
    /// in the terminal, or Stop closed it.
    pub(super) fn prompt_gone(&self, id: &str) {
        self.without_hook(id, |_| {});
        let mut inner = lock(&self.inner);
        inner
            .asked
            .close_all(self.clock.now_ms(), 1, |p| p.id == id);
        self.prompts_changed(&mut inner);
    }

    /// Nobody answered in time. The prompt stays open in the terminal.
    pub(super) fn prompt_time_over(&self, id: &str) {
        self.without_hook(id, |mut hook| {
            let _ = send_line(&mut hook, &hook_answer(None));
        });
    }

    fn without_hook(&self, id: &str, last: impl FnOnce(UnixStream)) {
        let mut inner = lock(&self.inner);
        let prompt = inner.asked.open.iter_mut().find(|p| p.id == id);
        if let Some(hook) = prompt.and_then(|p| p.hook.take()) {
            last(hook);
        }
    }

    pub(super) fn prompts_changed(&self, inner: &mut Inner) {
        let is_open = !inner.asked.open.is_empty();
        self.handle(inner, Input::PromptOpen(is_open));
    }

    /// Gives the answer of a person to the hook, unless the prompt was answered before.
    pub(super) fn answer_prompt(&self, id: &str, answer: &PromptAnswer) -> Result<(), Refused> {
        let _ = self.read_switch();
        let mut inner = lock(&self.inner);
        if inner.is_left_open() {
            return Err(locked(LockReason::Off));
        }
        let session = inner.run.as_ref().map(|r| r.session.clone());
        let mut open = inner.asked.open.iter_mut().enumerate();
        let found = open.find(|(_, p)| p.id == id && p.refusal().is_none());
        let (Some((at, prompt)), Some(session)) = (found, session) else {
            return Err(not_open());
        };
        let Some((output, name)) = prompt.output(answer) else {
            return Err(refuse(
                400,
                "bad_request",
                "This answer does not fit the question.",
            ));
        };
        let details = [
            ("tool", prompt.tool.as_str()),
            ("answer", name),
            ("session", &session),
        ];
        terminal::record(&self.home, "prompt_answered", &details).map_err(|_| {
            let message = "The audit log cannot be written, so the answer was not given. \
                           Answer in Terminal view.";
            refuse(503, "audit_unavailable", message)
        })?;
        let hook = prompt.hook.as_mut().ok_or_else(not_open)?;
        // Fails when it was answered in the terminal a moment ago.
        send_line(hook, &hook_answer(Some(output))).map_err(|_| not_open())?;
        inner.asked.close(at, name, self.clock.now_ms());
        self.prompts_changed(&mut inner);
        Ok(())
    }
}
