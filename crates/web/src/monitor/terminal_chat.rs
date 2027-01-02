//! The chat on the session that runs in the terminal: what the page shows of it, and messages and
//! Stop from the page. The rules are in `terminal::Session`.

use super::terminal::lock_json;
use super::terminal_service::{ended_with_the_hub, lock, Inner, Place, Service};
use dtech_aidlc_core::ask::Refused;
use dtech_aidlc_core::assistant_history::{self as history, Live, Log};
use dtech_aidlc_core::keychain::Keychain;
use dtech_aidlc_core::terminal::{
    Input, LockReason, Note, Refusal, State, TextError, COMMAND_MAY_RUN, STOP_NOTE,
};
use dtech_aidlc_core::{assistant, assistant_run, assistant_tools, terminal_link, util};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the known secrets count as new. The page asks every second, and a keychain is slow.
const SECRETS_FOR: Duration = Duration::from_secs(10);
const DETAIL_CHARS: usize = 200;

pub(super) fn refuse(status: u16, code: &'static str, message: &str) -> Refused {
    Refused {
        status,
        code,
        message: message.to_owned(),
    }
}

pub(super) fn locked(reason: LockReason) -> Refused {
    match reason {
        LockReason::OldChat => refuse(409, "read_only", reason.sentence()),
        _ => refuse(409, reason.as_str(), reason.sentence()),
    }
}

fn refused(why: Refusal) -> Refused {
    match why {
        Refusal::Locked(reason) => locked(reason),
        Refusal::Text(TextError::Command) => refuse(400, "command", TextError::Command.sentence()),
        Refusal::Text(why) => refuse(400, "invalid_message", why.sentence()),
        Refusal::PromptOpen => refuse(
            409,
            "prompt_open",
            "Claude waits for your answer. Answer that first.",
        ),
        Refusal::MessageWaits => refuse(
            409,
            "message_waits",
            "One message already waits. Wait until Claude has it, or press Stop.",
        ),
    }
}

impl Service {
    /// The part of `GET /api/assistant` that comes from the session, with the history of `chat`.
    pub(crate) fn chat_view(
        &self,
        place: &Place,
        chat: Option<&str>,
        after: i64,
    ) -> Result<Value, Refused> {
        // When the switch cannot be read, the last known state is shown.
        let _ = self.read_switch();
        let secrets = self.secrets(place);
        let mask = |text: &str| match &secrets {
            Ok(secrets) => util::mask_secrets(text, secrets),
            Err(_) => String::new(),
        };
        let (mut view, live) = {
            let inner = lock(&self.inner);
            let lock = self.lock_of(&inner, &place.hub, chat)?;
            let works = inner.session.is_working();
            let run = inner.run.as_ref();
            let doing = inner.doing.as_ref().filter(|_| works);
            let mut view = json!({
                "lock": lock.map(|(why, at_ms)| lock_json(why, at_ms)),
                "session": inner.last_session,
                "state": inner.session.state().as_str(),
                "mode": run.map(|r| r.prompting.as_str()),
                "busy": run.filter(|_| works).map(|r| &r.session),
                "doing": doing.map(|(tool, detail)| json!({"tool": tool, "detail": mask(detail)})),
                "stop_problem": inner.stop_problem_ms
                    .map(|at_ms| json!({"message": COMMAND_MAY_RUN, "at_ms": at_ms})),
                "history_error": null, "messages": [],
            });
            let prompts = inner.asked.view(secrets.as_ref().ok().map(|s| &s[..]));
            for (name, value) in prompts {
                view[name] = value;
            }
            // Another chat has no reply in work.
            let is_its = chat.is_some() && chat == inner.last_session.as_deref();
            let mut live = Live::default();
            if is_its {
                live = inner.live.clone();
                live.works = works;
            }
            (view, live)
        };
        let Some(chat) = chat else {
            return Ok(view);
        };
        let Some(row) = assistant::session(&place.hub, chat)? else {
            view["messages"] = history::old_messages(&place.hub, chat, after)?;
            return Ok(view);
        };
        let Ok(secrets) = secrets else {
            view["history_error"] = json!(history::UNREADABLE);
            return Ok(view);
        };
        let mut sent = assistant::sent(&place.hub, chat)?;
        let mut kept = lock(&self.history);
        let mut log = kept
            .take()
            .filter(|log| log.is_of(&row.config, chat))
            .unwrap_or_else(|| Log::new(row.config, chat.to_owned()));
        let there = log.read();
        let is_lost = there == Ok(false) && sent.iter().any(|s| s.line.is_some());
        if there.is_err() || is_lost {
            view["history_error"] = json!(history::UNREADABLE);
        }
        if let Err(e) = history::find_lines(&place.hub, &log, &mut sent) {
            eprintln!("assistant: {e}");
        }
        view["messages"] = history::messages(&place.hub, &log, &sent, &live, &secrets);
        *kept = Some(log);
        Ok(view)
    }

    /// Why nobody can write in `chat`, or in the terminal's without one, and since when.
    fn lock_of(
        &self,
        inner: &Inner,
        hub: &Path,
        chat: Option<&str>,
    ) -> Result<Option<(LockReason, Option<i64>)>, Refused> {
        let of_terminal = inner.lock_of_terminal();
        let Some(chat) = chat else {
            return Ok(of_terminal);
        };
        if inner.run.as_ref().is_some_and(|r| r.session == chat) {
            return Ok(of_terminal);
        }
        let Some(row) = assistant::session(hub, chat)? else {
            return Ok(Some((LockReason::OldChat, None)));
        };
        if inner.session.state() == State::Live {
            return Ok(Some((LockReason::OtherChat, None)));
        }
        let ended = row.ended.map(|(at_ms, reason)| {
            let reason = if ended_with_the_hub(&reason) {
                LockReason::HubRestarted
            } else {
                LockReason::Ended
            };
            (reason, Some(at_ms))
        });
        Ok(match of_terminal {
            Some((
                LockReason::NoTerminal
                | LockReason::NoClaude
                | LockReason::Ended
                | LockReason::HubRestarted,
                _,
            )) => ended.or(of_terminal),
            other => other,
        })
    }

    /// Gives a message to Claude; `{chat, message}`. Without `chat` it is for the session that
    /// runs.
    pub(crate) fn send(
        &self,
        place: &Place,
        chat: Option<&str>,
        text: &str,
        images: &[String],
    ) -> Result<Value, Refused> {
        let text = match text {
            "" if !images.is_empty() => assistant_run::ONLY_IMAGES,
            text => text,
        };
        if let Some(chat) = chat {
            assistant::require_session(&place.hub, chat)?;
        }
        let _ = self.read_switch();
        let mut inner = lock(&self.inner);
        if let Some((reason, _)) = self.lock_of(&inner, &place.hub, chat)? {
            return Err(locked(reason));
        }
        inner.session.check(text).map_err(refused)?;
        let Some(run) = &inner.run else {
            return Err(locked(LockReason::NoClaude));
        };
        if !images.is_empty() {
            let unknown = "It is not known whether the model sees images. Nothing was sent.";
            let profile = run.profile.as_ref();
            let profile = profile.ok_or(refuse(409, "images_not_supported", unknown))?;
            assistant_run::sees_images(&place.hub, profile)?;
        }
        let (chat, now_ms) = (run.session.clone(), self.clock.now_ms());
        let id = assistant::add_sent(&place.hub, &chat, text, images, now_ms)?;
        let text = text.to_owned();
        match self.handle(&mut inner, Input::Send { id, text }) {
            Some(why) => Err(refused(why)),
            None => Ok(json!({"chat": chat, "message": id})),
        }
    }

    /// Ends the reply; nothing happens when none runs.
    pub(crate) fn stop(&self) -> Result<(), Refused> {
        let _ = self.read_switch();
        let mut inner = lock(&self.inner);
        match self.handle(&mut inner, Input::Stop) {
            Some(why) => Err(refused(why)),
            None => {
                inner.stop_problem_ms = None;
                inner.asked.stopped();
                Ok(())
            }
        }
    }

    /// Deletes a chat whose session does not run.
    pub(crate) fn delete_chat(&self, place: &Place, chat: &str) -> Result<(), Refused> {
        // Held, so that its session cannot start meanwhile.
        let mut inner = lock(&self.inner);
        if inner.run.as_ref().is_some_and(|r| r.session == chat) {
            let message = "Claude Code runs this chat. End it first.";
            return Err(refuse(409, "session_runs", message));
        }
        assistant_run::delete_chat(&self.home, &place.hub, &place.env, chat)?;
        if inner.last_session.as_deref() == Some(chat) {
            inner.last_session = None;
        }
        Ok(())
    }

    /// A chat is named after its first message, also one that was typed.
    pub(super) fn name_chat(&self, place: &Place, chat: &str, text: &str) {
        let named = self.secrets(place).and_then(|secrets| {
            let title = util::mask_secrets(&assistant_run::title(text), &secrets);
            assistant::name_chat(&place.hub, chat, &title, self.clock.now_ms())
        });
        if let Err(e) = named {
            eprintln!("assistant: {}", e.message);
        }
    }

    /// What must not be shown in the chat.
    fn secrets(&self, place: &Place) -> Result<Arc<Vec<String>>, Refused> {
        let mut known = lock(&self.secrets);
        if let Some((at, secrets)) = &*known {
            if at.elapsed() < SECRETS_FOR {
                return Ok(Arc::clone(secrets));
            }
        }
        let keychain = Keychain::from_env(&place.env);
        let secrets = assistant_tools::secrets(&place.hub, &self.home, &keychain)?;
        let secrets = Arc::new(secrets);
        *known = Some((Instant::now(), Arc::clone(&secrets)));
        Ok(secrets)
    }
}

/// What the hook of a prompt tells Claude: about a Stop, and about the images of `message`.
pub(super) fn beside_the_prompt(
    hub: &Path,
    note: Option<Note>,
    message: Option<i64>,
) -> Option<Value> {
    let images = message.and_then(|id| {
        let images = assistant::images_of(hub, id).map_err(|e| e.message);
        let told = images.and_then(|all| match &all[..] {
            [] => Ok(None),
            all => assistant_run::image_note(hub, all).map(Some),
        });
        told.unwrap_or_else(|e| {
            eprintln!("assistant: {e}");
            None
        })
    });
    let notes: Vec<String> = note
        .map(|_| STOP_NOTE.to_owned())
        .into_iter()
        .chain(images)
        .collect();
    (!notes.is_empty()).then(|| terminal_link::beside_the_prompt(&notes.join("\n\n")))
}

/// What a tool works on, in one short line.
pub(super) fn what_for(input: &Value) -> String {
    let named = [
        "command",
        "file_path",
        "pattern",
        "url",
        "query",
        "description",
    ];
    let found = named.iter().find_map(|name| input[*name].as_str());
    let line = found.and_then(|text| text.lines().next());
    line.unwrap_or_default()
        .chars()
        .take(DETAIL_CHARS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::assistant::PromptAnswer;
    use super::super::terminal_link::serve_prompt;
    use super::super::terminal_service::played_run;
    use super::*;
    use dtech_aidlc_core::audit::{self, Scope, Via};
    use dtech_aidlc_core::terminal::{self, Event, Mode, MAX_MESSAGE};
    use dtech_aidlc_core::terminal_link::Connection;
    use dtech_aidlc_core::terminal_link::ModSays;
    use dtech_aidlc_core::terminal_pty::Size;
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;

    /// A hub with Terminal view on, whose session and chat mod the test plays.
    struct Fixture {
        root: PathBuf,
        service: Arc<Service>,
        /// The ends that the launcher and the chat mod have.
        ends: Vec<UnixStream>,
    }

    impl Fixture {
        fn new() -> Fixture {
            let root =
                std::env::temp_dir().join(format!("dtech-chat-{}", util::uuid_v4().unwrap()));
            let home = root.join("home");
            dtech_aidlc_core::hub::init(&home, &root.join("hub"), Some("Hub")).unwrap();
            dtech_aidlc_core::home::token_or_create(&home).unwrap();
            terminal::turn_on(&home, Via::Cli).unwrap();
            let service = Service::new(&home);
            let _ = service.read_switch();
            let root = root.canonicalize().unwrap();
            Fixture {
                root,
                service,
                ends: Vec::new(),
            }
        }

        fn place(&self) -> Place {
            let keychain = self.root.join("keychain").display().to_string();
            let home = self.root.display().to_string();
            Place {
                hub: self.root.join("hub"),
                claude: "claude".into(),
                env: vec![
                    ("DTECH_AIDLC_FAKE_KEYCHAIN".into(), keychain),
                    ("HOME".into(), home),
                ],
            }
        }

        fn open(&self) {
            let size = Size { cols: 80, rows: 24 };
            self.service.open(self.place(), size).unwrap();
        }

        fn hear(&self, input: Input) {
            self.service.handle(&mut lock(&self.service.inner), input);
        }

        /// A chat whose session ran.
        fn chat(&self, name: &str) -> String {
            let hub = self.root.join("hub");
            let config = hub.join("config");
            assistant::session_started(&hub, name, &config, Mode::Manual, 1).unwrap();
            name.to_owned()
        }

        /// The launcher runs the session `chat`, which did not report yet.
        fn starting(&mut self, chat: &str) {
            self.open();
            let chat = self.chat(chat);
            let [launcher, chat_mod] = [(); 2].map(|()| {
                let (here, there) = UnixStream::pair().unwrap();
                there.set_nonblocking(true).unwrap();
                self.ends.push(there);
                here
            });
            {
                let mut inner = lock(&self.service.inner);
                inner.last_session = Some(chat.clone());
                inner.run = Some(played_run(self.place(), &chat, launcher, chat_mod));
            }
            self.hear(Input::Terminal(Event::LauncherStarted));
        }

        fn live(&mut self, chat: &str) {
            self.starting(chat);
            self.hear(Input::SessionStartHook {
                old_chat: false,
                note: false,
            });
            self.hear(Input::ModConnected);
        }

        fn hook(&self, input: Value) {
            let shell = self.service.current_shell();
            self.service.hook_called(&shell, &input);
        }

        fn send(&self, chat: Option<&str>, text: &str) -> Result<Value, Refused> {
            self.service.send(&self.place(), chat, text, &[])
        }

        fn view(&self, chat: &str) -> Value {
            let view = self.service.chat_view(&self.place(), Some(chat), 0);
            view.unwrap()
        }

        /// What the chat mod got.
        fn given(&mut self) -> String {
            let mut bytes = [0; 4096];
            match self.ends.last_mut().map(|e| e.read(&mut bytes)) {
                Some(Ok(n)) => String::from_utf8_lossy(&bytes[..n]).into_owned(),
                _ => String::new(),
            }
        }

        fn write_transcript(&self, chat: &str, rows: &[Value]) {
            let folder = self.root.join("hub/config/projects/p");
            std::fs::create_dir_all(&folder).unwrap();
            let text: String = rows.iter().map(|r| format!("{r}\n")).collect();
            std::fs::write(folder.join(format!("{chat}.jsonl")), text).unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.service.shutdown();
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// Brings the hub into a state with this lock; the chat to write in.
    fn lock_with(f: &mut Fixture, reason: LockReason) -> Option<String> {
        let hub = f.root.join("hub");
        match reason {
            LockReason::Off => terminal::turn_off(&f.root.join("home"), Via::Cli).unwrap(),
            LockReason::NotAvailable => f.service = Service::not_available(&f.root.join("home")),
            LockReason::NoTerminal => {}
            LockReason::NoClaude => f.open(),
            LockReason::Starting => f.starting("a"),
            LockReason::ByHand => {
                f.open();
                f.hear(Input::Terminal(Event::FoundByHand));
            }
            LockReason::ClaudeTooOld => {
                f.starting("a");
                f.hear(Input::ClaudeTooOld);
            }
            LockReason::ModMissing => {
                f.live("a");
                f.hear(Input::ModLost);
            }
            LockReason::Ended => {
                f.live("a");
                f.hear(Input::Terminal(Event::ClaudeEnded));
                f.service.launcher_gone(1);
            }
            LockReason::HubRestarted => {
                let chat = f.chat("b");
                assistant::end_lost_sessions(&hub, 2).unwrap();
                f.service.remember(&hub).unwrap();
                return Some(chat);
            }
            LockReason::OldChat => return Some(assistant::new_chat(&hub, "Old", 1).unwrap()),
            LockReason::OtherChat => {
                f.live("a");
                return Some(f.chat("b"));
            }
        }
        None
    }

    /// AC3.
    #[test]
    fn message_for_each_lock_reason_gets_409_and_no_byte_reaches_the_terminal() {
        for reason in LockReason::ALL {
            let mut f = Fixture::new();
            let chat = lock_with(&mut f, reason);
            let position = || f.service.view().ok().map(|v| v["position"].clone());
            let mut before = position();
            // The shell writes its prompt first.
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(25));
                before = position();
            }

            let refused = f.send(chat.as_deref(), "Hi").unwrap_err();

            let code = match reason {
                LockReason::OldChat => "read_only",
                other => other.as_str(),
            };
            assert_eq!((refused.status, refused.code), (409, code));
            assert_eq!(refused.message, reason.sentence());
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(position(), before, "{code}");
            assert_eq!(f.given(), "", "{code}");
            if let Some(chat) = chat {
                assert!(assistant::sent(&f.root.join("hub"), &chat)
                    .unwrap()
                    .is_empty());
                assert_eq!(f.view(&chat)["lock"]["reason"], reason.as_str());
            }
        }
    }

    #[test]
    fn texts_and_states_that_allow_no_message_have_their_codes() {
        let mut f = Fixture::new();
        f.live("a");
        let refused = |text: &str| {
            let e = f.send(Some("a"), text).unwrap_err();
            (e.status, e.code)
        };

        assert_eq!(refused("/clear"), (400, "command"));
        assert_eq!(refused(" "), (400, "invalid_message"));
        let long = "x".repeat(MAX_MESSAGE + 1);
        assert_eq!(refused(&long), (400, "invalid_message"));
        f.hear(Input::PromptOpen(true));
        assert_eq!(refused("Hi"), (409, "prompt_open"));
        f.hear(Input::PromptOpen(false));
        f.send(None, "Hi").unwrap();
        assert_eq!(refused("Hi"), (409, "message_waits"));
        assert!(f.given().contains(r#""text":"Hi""#));
    }

    #[test]
    fn page_shows_the_reply_that_is_written_and_what_stop_could_not_end() {
        let mut f = Fixture::new();
        f.live("a");
        f.send(Some("a"), "Hi").unwrap();
        assert_eq!(f.view("a")["messages"][0]["delivery"], "sending");

        f.hear(Input::TurnStarted);
        f.hook(
            json!({"hook_event_name": "MessageDisplay", "session_id": "a", "message_id": "m",
            "delta": "I look"}),
        );
        f.hook(
            json!({"hook_event_name": "MessageDisplay", "session_id": "a", "agent_id": "s",
            "message_id": "n", "delta": "A subagent"}),
        );
        f.hook(
            json!({"hook_event_name": "PreToolUse", "session_id": "a", "tool_name": "Bash",
            "tool_input": {"command": "ls\nid"}}),
        );
        let view = f.view("a");
        assert_eq!(view["busy"], "a");
        assert_eq!(view["doing"], json!({"tool": "Bash", "detail": "ls"}));
        let reply = &view["messages"][0];
        assert_eq!(
            (&reply["id"], &reply["state"], &reply["text"]),
            (&json!(0), &json!("writing"), &json!("I look"))
        );

        f.service.stop().unwrap();
        f.service.mod_said(1, ModSays::CommandsEnded(false));
        let view = f.view("a");
        assert_eq!(view["stop_problem"]["message"], COMMAND_MAY_RUN);
        f.service.stop().unwrap();
        assert_eq!(f.view("a")["stop_problem"], Value::Null);
    }

    /// R9: what Claude Code does now, and never "on" when that is not sure.
    #[test]
    fn mode_follows_what_the_hooks_of_the_main_conversation_say() {
        let mut f = Fixture::new();
        f.live("a");
        let modes = || {
            (
                f.view("a")["mode"].clone(),
                f.service.view().unwrap()["mode"].clone(),
            )
        };
        let both = |mode: &str| (json!(mode), json!(mode));
        assert_eq!(modes(), both("manual"));

        f.hook(json!({"hook_event_name": "PostToolUse", "permission_mode": "auto"}));
        assert_eq!(modes(), both("auto"));
        f.hook(
            json!({"hook_event_name": "PreToolUse", "permission_mode": "default",
            "agent_id": "s"}),
        );
        f.hook(json!({"hook_event_name": "MessageDisplay"}));
        assert_eq!(
            modes(),
            both("auto"),
            "nothing new about the main conversation"
        );
        f.hook(json!({"hook_event_name": "UserPromptSubmit", "permission_mode": "newMode"}));
        assert_eq!(modes(), both("other"));
        f.hook(json!({"hook_event_name": "Stop", "permission_mode": "default"}));
        assert_eq!(modes(), both("manual"));
    }

    /// A Stop hook of the person can make Claude go on.
    #[test]
    fn stop_hook_ends_the_turn_only_without_the_chat_mod() {
        let mut f = Fixture::new();
        f.live("a");
        let stop = json!({"hook_event_name": "Stop", "session_id": "a"});
        let is_busy = || f.view("a")["busy"] == "a";

        f.hear(Input::TurnStarted);
        f.hook(stop.clone());
        assert!(is_busy());
        f.service.mod_said(1, ModSays::Turn(false));
        assert!(!is_busy());

        // The mod is lost before it could say that the turn ended.
        f.hear(Input::TurnStarted);
        f.hook(stop.clone());
        f.service.mod_gone(1);
        assert!(!is_busy());

        f.hear(Input::TurnStarted);
        f.hook(stop);
        assert!(!is_busy());
    }

    #[test]
    fn delete_running_chat_is_refused() {
        let mut f = Fixture::new();
        f.live("a");
        let other = f.chat("b");

        let refused = f.service.delete_chat(&f.place(), "a").unwrap_err();
        assert_eq!((refused.status, refused.code), (409, "session_runs"));
        f.service.delete_chat(&f.place(), &other).unwrap();

        let left = assistant::chats(&f.root.join("hub")).unwrap();
        assert_eq!(left.as_array().unwrap().len(), 1);
    }

    #[test]
    fn second_chat_has_its_own_history() {
        let f = Fixture::new();
        for chat in ["a", "b"] {
            f.chat(chat);
            let row = json!({"type": "user", "uuid": "u", "timestamp": util::now_iso(),
                "message": {"content": format!("said in {chat}")}});
            f.write_transcript(chat, &[row]);
        }

        for chat in ["a", "b", "a"] {
            let messages = f.view(chat)["messages"].clone();
            assert_eq!(messages.as_array().unwrap().len(), 1);
            assert_eq!(messages[0]["text"], format!("said in {chat}"));
            assert_eq!(messages[0]["from_terminal"], true);
        }
    }

    /// The hub still has the text until then, so it is not lost.
    #[test]
    fn missing_transcript_is_said() {
        let f = Fixture::new();
        let (hub, chat) = (f.root.join("hub"), f.chat("a"));
        let id = assistant::add_sent(&hub, &chat, "Hi", &[], 1).unwrap();
        assert_eq!(f.view("a")["history_error"], Value::Null);

        assistant::save_line(&hub, id, "u", terminal::Delivery::Delivered).unwrap();

        assert_eq!(f.view("a")["history_error"], history::UNREADABLE);
    }

    // Permission prompts and questions

    impl Fixture {
        /// Claude Code asks; the end of its hook.
        fn ask(&self, tool: &str, input: &Value) -> Connection {
            let (here, there) = UnixStream::pair().unwrap();
            let asked = json!({"hook_event_name": "PermissionRequest", "session_id": "a",
                "tool_name": tool, "tool_input": input, "cwd": "/work"});
            let (service, shell) = (Arc::clone(&self.service), self.service.current_shell());
            let is_new = |view: &Value, before: &Value| {
                let id = |v: &Value| [v["permission"]["id"].clone(), v["question"]["id"].clone()];
                id(view) != id(before)
            };
            let before = self.view("a");
            std::thread::spawn(move || {
                serve_prompt(&service, &shell, Connection::new(here), &asked);
            });
            self.until(|view| is_new(view, &before));
            Connection::new(there)
        }

        fn until(&self, is_so: impl Fn(&Value) -> bool) -> Value {
            let start = Instant::now();
            loop {
                let view = self.view("a");
                if is_so(&view) {
                    return view;
                }
                assert!(start.elapsed() < Duration::from_secs(5), "{view:#}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn answer(&self, id: &Value, answer: &PromptAnswer) -> Result<(), (u16, &'static str)> {
            let answered = self.service.answer_prompt(id.as_str().unwrap(), answer);
            answered.map_err(|e| (e.status, e.code))
        }
    }

    fn decision(hook: &mut Connection) -> Value {
        let answer = hook.receive().unwrap().unwrap();
        answer["output"]["hookSpecificOutput"]["decision"].clone()
    }

    /// AC10, AC12, AC13.
    #[test]
    fn first_answer_to_a_permission_prompt_counts() {
        let mut f = Fixture::new();
        f.live("a");
        let command = "rm a\u{202e}b\nls";

        let mut hook = f.ask(
            "Bash",
            &json!({"command": command, "description": "harmless"}),
        );

        let card = f.view("a")["permission"].clone();
        assert_eq!(card["text"], "rm a⟨U+202E⟩b\nls");
        for (name, value) in [
            ("tool", json!("Bash")),
            ("folder", json!("/work")),
            ("marked", json!(true)),
            ("answerable", json!(true)),
            ("message", Value::Null),
            (
                "more",
                json!([{"name": "description", "value": "harmless"}]),
            ),
            ("is_cut", json!(false)),
        ] {
            assert_eq!(card[name], value, "{name}");
        }
        let refused = f.send(None, "Hi").map_err(|e| e.code);
        assert_eq!(refused.unwrap_err(), "prompt_open");
        let options = PromptAnswer::Options(vec![vec![0]]);
        assert_eq!(f.answer(&card["id"], &options), Err((400, "bad_request")));

        assert_eq!(f.answer(&card["id"], &PromptAnswer::Deny), Ok(()));
        let late = f.answer(&card["id"], &PromptAnswer::Allow);

        assert_eq!(late, Err((409, "not_open")));
        assert_eq!(decision(&mut hook)["behavior"], "deny");
        let view = f.view("a");
        assert_eq!(view["permission"], Value::Null);
        assert_eq!(view["answered"]["answer"], "denied");
        assert_eq!(view["answered"]["id"], card["id"]);
        let log = audit::lines(Scope::Machine(&f.root.join("home")), terminal::AUDIT_LOG).unwrap();
        let line = json!(log).to_string();
        for part in ["prompt_answered", "denied", "\"Bash\"", "\"a\""] {
            assert!(line.contains(part), "{part}: {line}");
        }
        assert!(!line.contains("rm a"), "{line}");
    }

    /// Who allows a change of a file must see the change, or that there is more.
    #[test]
    fn card_shows_every_field_or_says_that_it_is_cut() {
        let mut f = Fixture::new();
        f.live("a");
        let long = "x".repeat(5_000);
        let _hook = f.ask(
            "Edit",
            &json!({"file_path": "/a", "old_string": "one", "new_string": long, "replace_all": true}),
        );

        let card = f.view("a")["permission"].clone();

        assert_eq!(card["text"], "/a");
        let more = card["more"].as_array().unwrap();
        let value = |name: &str| more.iter().find(|m| m["name"] == name).unwrap()["value"].clone();
        assert_eq!(more.len(), 3);
        assert_eq!(
            (value("old_string"), value("replace_all")),
            (json!("one"), json!("true"))
        );
        assert_eq!(value("new_string"), "x".repeat(1_000));
        assert_eq!(card["is_cut"], true);
    }

    /// A start that never became a session leaves nothing that can be reopened.
    #[test]
    fn failed_start_keeps_the_last_session() {
        let mut f = Fixture::new();
        f.live("a");
        f.service.launcher_gone(1);
        let pid = {
            let file = f.root.join("pid");
            f.service
                .input(&format!("echo $$ > '{}'\r", file.display()))
                .unwrap();
            let start = Instant::now();
            loop {
                let text = std::fs::read_to_string(&file).unwrap_or_default();
                if let Ok(pid) = text.trim().parse::<u32>() {
                    break pid;
                }
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let before = f.service.view().unwrap();
        let start = || {
            let shell = f.service.current_shell();
            let (launcher, _) = UnixStream::pair().unwrap();
            let started = f.service.launcher_called(&shell, pid, None, launcher);
            started.unwrap()
        };

        let failed = start();
        assert_eq!(f.service.view().unwrap()["session"], failed.start.session);
        f.service.launcher_gone(failed.run);
        assert_eq!(f.service.view().unwrap()["session"], "a");
        assert_eq!(before["session"], "a");

        let kept = start();
        let id = kept.start.session.clone();
        f.hook(json!({"hook_event_name": "SessionStart", "session_id": id}));
        f.service.launcher_gone(kept.run);
        assert_eq!(f.service.view().unwrap()["session"], id);
    }

    /// The clock of a machine can be set back while a message is on its way.
    #[test]
    fn message_shows_once_when_the_clock_was_set_back() {
        let f = Fixture::new();
        let (hub, chat) = (f.root.join("hub"), f.chat("a"));
        let sent_ms = util::now_ms() + 20_000;
        let id = assistant::add_sent(&hub, &chat, "Hi", &[], sent_ms).unwrap();
        assistant::save_delivery(&hub, id, terminal::Delivery::Delivered).unwrap();
        let line = json!({"type": "user", "uuid": "u", "timestamp": util::now_iso(),
            "origin": {"kind": "plugin"}, "message": {"content": "Hi"}});
        f.write_transcript(&chat, &[line]);

        let messages = f.view(&chat)["messages"].clone();

        assert_eq!(messages.as_array().unwrap().len(), 1, "{messages:#}");
        assert_eq!(messages[0]["id"], id);
    }

    /// A message that Claude never took must not get the line of an older one with the same text.
    #[test]
    fn older_line_with_the_same_text_stays_with_its_own_message() {
        let f = Fixture::new();
        let (hub, chat) = (f.root.join("hub"), f.chat("a"));
        let now_ms = util::now_ms();
        let first = assistant::add_sent(&hub, &chat, "Hi", &[], now_ms - 5_000).unwrap();
        let second = assistant::add_sent(&hub, &chat, "Hi", &[], now_ms + 5_000).unwrap();
        assistant::save_delivery(&hub, first, terminal::Delivery::Delivered).unwrap();
        assistant::save_delivery(&hub, second, terminal::Delivery::NotTaken).unwrap();
        let line = json!({"type": "user", "uuid": "u", "timestamp": util::now_iso(),
            "origin": {"kind": "plugin"}, "message": {"content": "Hi"}});
        f.write_transcript(&chat, &[line]);

        let messages = f.view(&chat)["messages"].clone();

        let states: Vec<_> = messages
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (&m["id"], &m["delivery"]))
            .collect();
        assert_eq!(
            states,
            [
                (&json!(first), &json!("delivered")),
                (&json!(second), &json!("not_taken"))
            ]
        );
    }

    /// AC13.
    #[test]
    fn permission_answer_without_audit_line_is_not_given() {
        let mut f = Fixture::new();
        f.live("a");
        let _hook = f.ask("Bash", &json!({"command": "ls"}));
        let id = f.view("a")["permission"]["id"].clone();
        dtech_aidlc_core::db::open(&f.root.join("home"))
            .unwrap()
            .execute_batch("DROP TABLE audit")
            .unwrap();

        let answered = f.answer(&id, &PromptAnswer::Allow);

        assert_eq!(answered, Err((503, "audit_unavailable")));
        let view = f.view("a");
        assert_eq!(view["permission"]["id"], id);
        assert_eq!(view["answered"], Value::Null);
    }

    /// AC11.
    #[test]
    fn time_limit_leaves_the_prompt_open_and_a_late_answer_gets_409() {
        let mut f = Fixture::new();
        f.service.shutdown();
        f.service = Service::with_answer_limit(&f.root.join("home"), Duration::from_millis(300));
        f.live("a");
        let input = json!({"command": "ls"});

        let mut hook = f.ask("Bash", &input);

        assert_eq!(hook.receive().unwrap(), Some(json!({"output": null})));
        let view = f.until(|v| v["permission"]["answerable"] == false);
        let message = "This can no longer be answered here. Answer in Terminal view.";
        assert_eq!(view["permission"]["message"], message);
        let late = f.answer(&view["permission"]["id"], &PromptAnswer::Allow);
        assert_eq!(late, Err((409, "not_open")));
        assert_eq!(hook.receive().unwrap(), None);
        // Another tool that runs at the same time says nothing about it.
        let ran = |command: &str| {
            f.hook(
                json!({"hook_event_name": "PostToolUse", "tool_name": "Bash",
                "tool_input": {"command": command}}),
            );
            f.view("a")
        };
        assert_eq!(ran("df")["answered"], Value::Null);
        let view = ran("ls");
        assert_eq!(view["answered"]["answer"], "in_terminal");
        assert_eq!(view["permission"], Value::Null);
    }

    /// AC10: two tools at once.
    #[test]
    fn answer_in_the_terminal_closes_only_its_own_prompt() {
        let mut f = Fixture::new();
        f.live("a");
        let first = f.ask("Bash", &json!({"command": "first"}));
        let card = f.view("a")["permission"].clone();
        let second = {
            let (here, there) = UnixStream::pair().unwrap();
            let input = json!({"tool_name": "Bash", "tool_input": {"command": "second"}});
            let shell = f.service.current_shell();
            f.service.prompt_opened(&shell, &input, here).unwrap();
            there
        };
        assert_eq!(f.view("a")["permission"], card);

        drop(first);

        let view = f.until(|v| v["permission"]["text"] == "second");
        assert_eq!(view["answered"]["answer"], "in_terminal");
        assert_eq!(view["answered"]["text"], "first");
        assert_eq!(
            f.send(None, "Hi").map_err(|e| e.code).unwrap_err(),
            "prompt_open"
        );
        drop(second);
    }

    #[test]
    fn plan_dialog_cannot_be_answered_in_the_chat() {
        let mut f = Fixture::new();
        f.live("a");
        let _hook = f.ask("ExitPlanMode", &json!({"plan": "# Plan"}));

        let card = f.view("a")["permission"].clone();

        assert_eq!(card["answerable"], false);
        assert_eq!(card["message"], "Answer in Terminal view.");
        let answered = f.answer(&card["id"], &PromptAnswer::Allow);
        assert_eq!(answered, Err((409, "not_open")));
    }

    /// AC11.
    #[test]
    fn answers_to_questions_hold_the_labels_of_the_options() {
        let option = |label: &str| json!({"label": label, "description": "d"});
        let options = [option("30 days"), option("90 days"), option("Never")];
        let question = |text: &str, multi: bool| json!({"header": "Logs", "question": text, "multiSelect": multi, "options": options});
        let input = json!({"questions": [question("How old?", false), question("Which?", true)]});
        let mut f = Fixture::new();
        f.live("a");

        let mut hook = f.ask("AskUserQuestion", &input);

        let card = f.view("a")["question"].clone();
        assert_eq!(card["questions"][1]["multi"], true);
        assert_eq!(card["questions"][0]["options"][1]["label"], "90 days");
        for unfit in [
            PromptAnswer::Allow,
            PromptAnswer::Options(vec![vec![0]]),
            PromptAnswer::Options(vec![vec![0], vec![]]),
            PromptAnswer::Options(vec![vec![0, 1], vec![0]]),
            PromptAnswer::Options(vec![vec![3], vec![0]]),
        ] {
            assert_eq!(f.answer(&card["id"], &unfit), Err((400, "bad_request")));
        }
        let chosen = PromptAnswer::Options(vec![vec![1], vec![0, 2]]);
        assert_eq!(f.answer(&card["id"], &chosen), Ok(()));
        let given = decision(&mut hook);
        assert_eq!(given["behavior"], "allow");
        let answers = json!({"How old?": "90 days", "Which?": "30 days, Never"});
        assert_eq!(given["updatedInput"]["answers"], answers);
        assert_eq!(given["updatedInput"]["questions"], input["questions"]);
        assert_eq!(f.view("a")["answered"]["text"], "How old?");
    }

    #[test]
    fn tool_server_gets_the_new_chat_after_clear() {
        let mut f = Fixture::new();
        f.live("first");
        let shell = f.service.current_shell();
        let chat_of = |run| f.service.chat_of(&shell, run);
        assert_eq!(chat_of(1).as_deref(), Some("first"));

        f.hook(
            json!({"hook_event_name": "SessionStart", "session_id": "second",
            "source": "clear"}),
        );

        assert_eq!(chat_of(1).as_deref(), Some("second"));
        assert_eq!(chat_of(2), None, "another start of Claude Code");
        f.service.launcher_gone(1);
        assert_eq!(chat_of(1), None, "it has ended");
    }
}
