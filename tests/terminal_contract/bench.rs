//! The test plays the hub: a real terminal, launcher, chat mod and Claude Code, and the same
//! [`Session`] as in the hub, with a small loop over the socket.

use super::{pause, visible, wait, web_program, Places, DOWN};
use dtech_aidlc_core::terminal::{
    self, Action, Delivery, Event, Input, Mode, Note, Pty, Refusal, Session, State, Why, STOP_NOTE,
};
use dtech_aidlc_core::terminal_launcher::quoted;
use dtech_aidlc_core::terminal_link::{
    self, Caller, Connection, Folder, ModSays, Report, Start, SOCKET_ENV,
};
use dtech_aidlc_core::terminal_pty::{shell_env, Output, Shell, Size};
use dtech_aidlc_core::util;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub struct Bench {
    pub places: Arc<Places>,
    shell: Shell,
    state: Arc<Mutex<Played>>,
    folder: Folder,
    last_id: std::cell::Cell<i64>,
}

/// What the played hub does with the hook of a permission prompt.
#[derive(Clone, Copy, Debug, Default)]
pub enum OnPrompt {
    /// Answers that it allows nothing, as the hub does when its time limit is over.
    #[default]
    NoAnswer,
    /// Closes the connection without a word, as a hub that is gone.
    Gone,
    /// Keeps the hook waiting.
    Silent,
}

/// What the played hub knows.
pub struct Played {
    session: Session,
    pub id: String,
    chat_mod: Option<UnixStream>,
    /// How often a chat mod connected.
    pub links: usize,
    prompts: VecDeque<Sender<Option<Note>>>,
    /// As in the row of the session.
    pub note: bool,
    pub saves: Vec<(i64, Delivery)>,
    pub refusals: Vec<Refusal>,
    /// How often Stop could not end a command.
    pub commands_may_run: usize,
    /// All that the chat mod said.
    pub mod_lines: Vec<Value>,
    /// The input of every hook.
    pub hooks: Vec<Value>,
    pub on_prompt: OnPrompt,
    /// Keeps the next prompts in their hook.
    pub hold_prompts: bool,
    /// Messages do not get to the chat mod; they are kept here.
    pub withhold: bool,
    withheld: Vec<Value>,
}

fn lock(state: &Mutex<Played>) -> MutexGuard<'_, Played> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

fn handle(state: &Arc<Mutex<Played>>, hub: &mut Played, input: Input) {
    for action in hub.session.handle(input) {
        match action {
            Action::SendToMod { id, text } => hub.give_to_mod(terminal_link::message(id, &text)),
            Action::SendStop { id } => hub.give_to_mod(terminal_link::stop(id)),
            Action::Refuse(refusal) => hub.refusals.push(refusal),
            Action::AnswerPromptHook { note, .. } => {
                let _ = hub.prompts.pop_front().unwrap().send(note);
            }
            Action::SaveNote(is_due) => hub.note = is_due,
            Action::CommandMayRun => hub.commands_may_run += 1,
            Action::Save { id, delivery } => hub.saves.push((id, delivery)),
            Action::SetTimer { timer, after_ms } => {
                let state = Arc::downgrade(state);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(after_ms.unsigned_abs()));
                    if let Some(state) = state.upgrade() {
                        handle(&state, &mut lock(&state), Input::TimeIsUp(timer));
                    }
                });
            }
        }
    }
}

impl Played {
    fn give_to_mod(&mut self, line: Value) {
        if self.withhold {
            self.withheld.push(line);
        } else if let Some(chat_mod) = &mut self.chat_mod {
            let _ = terminal_link::send_line(chat_mod, &line);
        }
    }
}

fn serve(state: &Arc<Mutex<Played>>, places: &Places, stream: UnixStream) {
    let mut caller = Connection::new(stream);
    let Ok(Some(line)) = caller.receive() else {
        return;
    };
    match Caller::from_json(&line).unwrap() {
        Caller::Launcher { resume, .. } => {
            let id = resume.unwrap_or_else(|| util::uuid_v4().unwrap());
            let start = Start {
                claude: places.root.join("claude-wrapper"),
                telemetry: false,
                hub: places.hub(),
                home: places.home(),
                session: id.clone(),
                run: 1,
                mode: Mode::Manual,
                config: places.config(),
                config_is_set: false,
            };
            lock(state).id = id;
            let event = |e| handle(state, &mut lock(state), Input::Terminal(e));
            event(Event::LauncherStarted);
            caller.send(&start.to_json()).unwrap();
            while let Ok(Some(line)) = caller.receive() {
                assert_eq!(Report::from_json(&line), Some(Report::Started));
            }
            event(Event::ClaudeEnded);
        }
        Caller::Hook(input) => {
            let note = heard(state, &input);
            if input["hook_event_name"] == "PermissionRequest" {
                let on_prompt = lock(state).on_prompt;
                match on_prompt {
                    OnPrompt::NoAnswer => {}
                    OnPrompt::Gone => return,
                    OnPrompt::Silent => {
                        while let Ok(Some(_)) = caller.receive() {}
                        return;
                    }
                }
            }
            let output = note.map(|_| terminal_link::beside_the_prompt(STOP_NOTE));
            let sent = caller.send(&terminal_link::hook_answer(output));
            if let (Ok(()), Some(note)) = (sent, note) {
                handle(state, &mut lock(state), Input::NoteTold(note));
            }
        }
        Caller::Tools { .. } => {
            let chat = lock(state).id.clone();
            let _ = caller.send(&terminal_link::chat_answer(Some(&chat)));
        }
        Caller::Mod => {
            lock(state).chat_mod = Some(caller.sender().unwrap());
            lock(state).links += 1;
            handle(state, &mut lock(state), Input::ModConnected);
            while let Ok(Some(line)) = caller.receive() {
                let mut hub = lock(state);
                hub.mod_lines.push(line.clone());
                let input = match ModSays::from_json(&line) {
                    Some(ModSays::Turn(true)) => Input::TurnStarted,
                    Some(ModSays::Turn(false)) => Input::TurnEnded,
                    Some(ModSays::Waits(id)) => Input::ModWaits { id },
                    Some(ModSays::Entered(id, text)) => Input::ModEntered { id, text },
                    Some(ModSays::Dropped(id, reason)) => Input::ModGaveBack {
                        id,
                        why: Why::of_drop(&reason),
                    },
                    Some(ModSays::Back(id)) => Input::ModGaveBack {
                        id,
                        why: Why::Stopped,
                    },
                    Some(ModSays::Stopped { id, stopped, held }) => {
                        Input::ModStopped { id, stopped, held }
                    }
                    Some(ModSays::CommandsEnded(all)) => Input::CommandsEnded { all },
                    Some(ModSays::Lost) => break,
                    None => continue,
                };
                handle(state, &mut hub, input);
            }
            lock(state).chat_mod = None;
            handle(state, &mut lock(state), Input::ModLost);
        }
    }
}

/// A hook with its input; the note for its answer.
fn heard(state: &Arc<Mutex<Played>>, input: &Value) -> Option<Note> {
    let event = input["hook_event_name"].as_str().unwrap();
    lock(state).hooks.push(input.clone());
    while event == "UserPromptSubmit" && lock(state).hold_prompts {
        pause(10);
    }
    let mut hub = lock(state);
    let input = match event {
        "SessionStart" => Input::SessionStartHook {
            old_chat: false,
            note: hub.note,
        },
        "UserPromptSubmit" => {
            let (answer, answered) = channel();
            hub.prompts.push_back(answer);
            let text = input["prompt"].as_str().unwrap().to_owned();
            handle(state, &mut hub, Input::PromptHook { text });
            drop(hub);
            return answered.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        "PermissionRequest" => Input::PromptOpen(true),
        "PreToolUse" | "PostToolUse" | "PostToolUseFailure" => Input::PromptOpen(false),
        "Stop" | "StopFailure" => Input::TurnEnded,
        _ => return None,
    };
    handle(state, &mut hub, input);
    None
}

impl Bench {
    /// With Claude Code running and the chat open.
    pub fn new() -> Bench {
        let places = Arc::new(Places::new());
        let (folder, listener) = Folder::create().unwrap();
        let mut env = shell_env(&places.env());
        env.push((SOCKET_ENV.into(), folder.socket().display().to_string()));
        let size = Size {
            cols: 120,
            rows: 40,
        };
        let shell = Shell::open(&env, &places.hub(), size, || {}).unwrap();
        let mut session = Session::new(State::Closed);
        session.handle(Input::Terminal(Event::TerminalOpened));
        let state = Arc::new(Mutex::new(Played {
            session,
            id: String::new(),
            chat_mod: None,
            links: 0,
            prompts: VecDeque::new(),
            note: false,
            saves: Vec::new(),
            refusals: Vec::new(),
            commands_may_run: 0,
            mod_lines: Vec::new(),
            hooks: Vec::new(),
            hold_prompts: false,
            on_prompt: OnPrompt::default(),
            withhold: false,
            withheld: Vec::new(),
        }));
        let (to, at) = (Arc::downgrade(&state), Arc::downgrade(&places));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (Some(state), Some(places)) = (to.upgrade(), at.upgrade()) else {
                    return;
                };
                std::thread::spawn(move || serve(&state, &places, stream));
            }
        });
        let bench = Bench {
            places,
            shell,
            state,
            folder,
            last_id: std::cell::Cell::default(),
        };
        bench.start(None);
        bench
    }

    fn start(&self, resume: Option<&str>) {
        wait("prompt of the shell", 10, || self.shell.edits_a_line());
        let from = self.shell.position();
        let mut command = format!("{} claude", quoted(&web_program().display().to_string()));
        if let Some(id) = resume {
            command += &format!(" --resume {id}");
        }
        terminal::enter(&self.shell, &command, || pause(300)).unwrap();
        if resume.is_none() {
            self.wait_for_screen(from, "trust this folder");
            pause(500);
            self.type_keys(DOWN);
            pause(300);
            self.type_keys("\r");
        }
        wait("live session", 25, || {
            self.hub().session.state() == State::Live
        });
        pause(700);
    }

    pub fn exit(&self) {
        self.type_line("/exit");
        self.wait_for_end();
    }

    pub fn wait_for_end(&self) {
        wait("end", 10, || self.hub().session.state() == State::Shell);
    }

    pub fn reopen(&self) {
        let id = self.hub().id.clone();
        self.start(Some(&id));
    }

    pub fn hub(&self) -> MutexGuard<'_, Played> {
        lock(&self.state)
    }

    pub fn type_keys(&self, keys: &str) {
        self.shell.write(keys.as_bytes()).unwrap();
    }

    pub fn type_line(&self, line: &str) {
        self.type_keys(line);
        pause(400);
        self.type_keys("\r");
    }

    pub fn position(&self) -> u64 {
        self.shell.position()
    }

    /// What was shown from `from` on, without spaces.
    pub fn screen(&self, from: u64) -> String {
        match self.shell.output(from, usize::MAX) {
            Output::Bytes { bytes, .. } => visible(&bytes),
            Output::Gone { .. } => panic!("too much output"),
        }
    }

    pub fn wait_for_screen(&self, from: u64, text: &str) {
        let wanted: String = text.split_whitespace().collect();
        let start = Instant::now();
        while !self.screen(from).contains(&wanted) {
            let is_late = start.elapsed() > Duration::from_secs(25);
            assert!(!is_late, "no {text} in {}", self.screen(from));
            pause(50);
        }
    }

    fn next_id(&self) -> i64 {
        self.last_id.set(self.last_id.get() + 1);
        self.last_id.get()
    }

    /// Sends a chat message as the hub does; its id.
    pub fn send(&self, text: &str) -> i64 {
        let (id, text) = (self.next_id(), text.to_owned());
        handle(&self.state, &mut self.hub(), Input::Send { id, text });
        assert_eq!(self.hub().refusals, []);
        id
    }

    /// Sends a message that the hub would refuse, because a prompt is open.
    pub fn send_without_a_check(&self, text: &str) -> i64 {
        let id = self.next_id();
        self.hub().give_to_mod(terminal_link::message(id, text));
        id
    }

    /// Something that the chat mod cannot read.
    pub fn send_nonsense(&self) {
        use std::io::Write;
        let mut hub = self.hub();
        let chat_mod = hub.chat_mod.as_mut().unwrap();
        chat_mod.write_all(b"not JSON\n").unwrap();
    }

    pub fn is_linked(&self) -> bool {
        self.hub().chat_mod.is_some()
    }

    pub fn stop(&self) {
        handle(&self.state, &mut self.hub(), Input::Stop);
        assert_eq!(self.hub().refusals, []);
    }

    /// Gives the chat mod what was withheld.
    pub fn hand_over(&self) {
        let mut hub = self.hub();
        hub.withhold = false;
        for line in std::mem::take(&mut hub.withheld) {
            hub.give_to_mod(line);
        }
    }

    pub fn delivery(&self, id: i64) -> Option<Delivery> {
        let hub = self.hub();
        hub.saves.iter().rfind(|s| s.0 == id).map(|s| s.1)
    }

    pub fn wait_for(&self, id: i64, delivery: Delivery, seconds: u64) {
        let start = Instant::now();
        while self.delivery(id) != Some(delivery) {
            let is_late = start.elapsed() > Duration::from_secs(seconds);
            assert!(
                !is_late,
                "{:?} and not {delivery:?}; {:?}",
                self.delivery(id),
                self.hub().mod_lines
            );
            pause(20);
        }
    }

    /// Whether a turn of Claude runs.
    pub fn is_working(&self) -> bool {
        let hub = self.hub();
        let mut turns = hub.mod_lines.iter().filter_map(|l| l["turn"].as_bool());
        turns.next_back() == Some(true)
    }

    pub fn wait_until_idle(&self, seconds: u64) {
        wait("end of the turn", seconds, || !self.is_working());
    }

    /// How often this hook came, for `tool` if it is not empty.
    pub fn hooks(&self, event: &str, tool: &str) -> usize {
        let hub = self.hub();
        let is = |h: &&Value| {
            h["hook_event_name"] == event && (tool.is_empty() || h["tool_name"] == tool)
        };
        hub.hooks.iter().filter(is).count()
    }

    /// Waits for the next permission prompt or question, which `open` causes.
    pub fn open_prompt(&self, open: impl FnOnce()) {
        let (before, from) = (self.hooks("PermissionRequest", ""), self.position());
        open();
        let start = Instant::now();
        while self.hooks("PermissionRequest", "") == before {
            let is_late = start.elapsed() > Duration::from_secs(20);
            assert!(
                !is_late,
                "no prompt in {} {:?}",
                self.screen(from),
                self.hub().mod_lines
            );
            pause(20);
        }
        pause(500);
    }

    pub fn made(&self, name: &str) -> bool {
        self.places.work().join(name).exists()
    }

    pub fn is_dropped(&self, id: i64) -> bool {
        let given_back = |l: &Value| l["id"] == id && (l["back"] == true || l["drop"].is_string());
        self.hub().mod_lines.iter().any(given_back)
    }

    pub fn answer_to_stop(&self) -> Option<Value> {
        let hub = self.hub();
        hub.mod_lines
            .iter()
            .rfind(|l| l["stopped"].is_boolean())
            .cloned()
    }

    pub fn claude_pid(&self) -> String {
        let id = self.hub().id.clone();
        self.places.claude_pid(&id)
    }

    /// Ends the terminal as the hub does.
    fn close(&self) {
        self.shell.close();
        // Wakes the listener, which then sees that the test is over.
        let _ = UnixStream::connect(self.folder.socket());
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.close();
    }
}

/// What the person and the hub added since the last reply, in the newest request with `text`.
pub fn newest_part(places: &Places, text: &str) -> Option<Vec<String>> {
    let requests = places.model.requests();
    requests.iter().rev().find_map(|r| {
        let messages = r["messages"].as_array().unwrap();
        let after = messages.iter().rposition(|m| m["role"] == "assistant");
        let new = &messages[after.map_or(0, |n| n + 1)..];
        let texts: Vec<String> = new
            .iter()
            .flat_map(|m| super::model::texts(&m["content"]))
            .collect();
        // Claude Code ends each of several messages in one request with a line break.
        let is_it = |t: &String| t == text || t.strip_suffix('\n') == Some(text);
        texts.iter().any(is_it).then_some(texts)
    })
}

/// The person's settings of Claude Code.
pub fn settings(places: &Places) -> Value {
    let text = std::fs::read_to_string(places.config().join("settings.json"));
    text.map_or(json!({}), |t| serde_json::from_str(&t).unwrap())
}
