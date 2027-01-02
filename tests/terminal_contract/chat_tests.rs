//! The chat through the routes of a real hub, against the real Claude Code in its terminal.

use super::*;
use dtech_aidlc_core::terminal::STOP_NOTE;
use dtech_aidlc_core::{ai, images};

const PAGE: &str = "/api/assistant";

impl Hub {
    pub fn page(&self, chat: &str) -> Value {
        let (status, page) = self.ask("GET", &format!("{PAGE}?chat={chat}"), "");
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["history_error"], Value::Null, "{page}");
        page
    }

    pub fn messages(&self, chat: &str) -> Vec<Value> {
        self.page(chat)["messages"].as_array().unwrap().clone()
    }

    fn message(&self, chat: &str, is_it: impl Fn(&Value) -> bool) -> Option<Value> {
        self.messages(chat).into_iter().rev().find(is_it)
    }

    fn try_send(&self, body: &Value) -> (u16, Value) {
        self.ask("POST", &format!("{PAGE}/messages"), &body.to_string())
    }

    pub fn send(&self, chat: &str, text: &str) {
        self.send_with(chat, text, &[]);
    }

    fn send_with(&self, chat: &str, text: &str, images: &[String]) {
        let (status, answer) =
            self.try_send(&json!({"chat": chat, "text": text, "images": images}));
        assert_eq!(status, 200, "{text}: {answer}");
        assert_eq!(answer["chat"], chat);
    }

    pub fn stop(&self) {
        let (status, answer) = self.ask("POST", &format!("{PAGE}/stop"), "{}");
        assert_eq!(status, 200, "{answer}");
    }

    fn wait_for_message(&self, chat: &str, what: &str, is_it: impl Fn(&Value) -> bool) {
        let start = Instant::now();
        while self.message(chat, &is_it).is_none() {
            let is_late = start.elapsed() > Duration::from_secs(20);
            assert!(!is_late, "no {what} in {:#}", self.page(chat));
            pause(50);
        }
    }

    /// Waits until Claude has finished a reply with `text`.
    pub fn wait_for_reply(&self, chat: &str, text: &str) {
        self.wait_for_message(chat, text, |m| {
            m["role"] == "assistant"
                && m["state"] == "done"
                && m["text"].as_str().unwrap().contains(text)
        });
        wait("end of the reply", 15, || self.page(chat)["busy"].is_null());
        pause(300);
    }

    /// Uploads a picture as the page does; its id, and its data as a request holds it.
    fn upload(&self) -> (String, String) {
        let png = images::bands_png(&[[200, 0, 0], [0, 200, 0], [0, 0, 200]]);
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        let at = format!("127.0.0.1:{}", self.port);
        let token = home::token(&self.places.home()).unwrap();
        write!(
            stream,
            "POST /api/images/chat HTTP/1.1\r\nHost: {at}\r\nOrigin: http://{at}\r\n\
             Authorization: Bearer {token}\r\nX-Image-Name: a.png\r\nContent-Length: {}\r\n\r\n",
            png.len()
        )
        .unwrap();
        stream.write_all(&png).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let (_, body) = answer.split_once("\r\n\r\n").unwrap();
        let body: Value = serde_json::from_str(body).unwrap();
        let data = dtech_aidlc_core::util::base64(&png);
        (body["id"].as_str().expect(&answer).to_owned(), data)
    }
}

fn is_person(text: &str) -> impl Fn(&Value) -> bool + '_ {
    move |m| m["role"] == "person" && m["text"] == text
}

/// AC1.
#[test]
#[ignore = "runs the real claude"]
fn chat_and_terminal_messages_reach_both_views() {
    let hub = Hub::new();
    let chat = hub.start();

    hub.send(&chat, "from the chat");
    hub.wait_for_reply(&chat, "ECHO from the chat");
    hub.wait_for_screen("ECHO from the chat");
    hub.type_line("typed by hand");
    hub.wait_for_reply(&chat, "ECHO typed by hand");

    let messages = hub.messages(&chat);
    let shown: Vec<_> = messages
        .iter()
        .map(|m| {
            (
                m["text"].as_str().unwrap(),
                &m["delivery"],
                &m["from_terminal"],
            )
        })
        .collect();
    let (none, yes, no) = (&Value::Null, &json!(true), &json!(false));
    assert_eq!(
        shown,
        [
            ("from the chat", &json!("delivered"), no),
            ("ECHO from the chat", none, no),
            ("typed by hand", none, yes),
            ("ECHO typed by hand", none, no),
        ]
    );
    assert_eq!(hub.page(&chat)["chats"][0]["title"], "from the chat");
    // The hub does not keep what the transcript has.
    let c = db::open(&hub.places.home()).unwrap();
    let kept: String = c
        .query_row(
            "SELECT group_concat(text) FROM assistant_messages",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kept, "");
}

/// A line that is typed while Claude works is not lost for the chat.
#[test]
#[ignore = "runs the real claude"]
fn line_typed_during_a_reply_is_in_the_history_once() {
    let hub = Hub::new();
    let chat = hub.start();
    hub.send(&chat, "DOSLOW");
    hub.wait_for_screen("slow0");

    hub.type_line("typed meanwhile");

    wait("request", 30, || {
        let all = json!(hub.places.model.requests()).to_string();
        all.contains("typed meanwhile")
    });
    hub.wait_for_message(&chat, "typed line", is_person("typed meanwhile"));
    wait("end of the reply", 30, || hub.page(&chat)["busy"].is_null());
    pause(500);
    let messages = hub.messages(&chat);
    let is_it = is_person("typed meanwhile");
    assert_eq!(
        messages.iter().filter(|m| is_it(m)).count(),
        1,
        "{messages:#?}"
    );
}

/// AC2.
#[test]
#[ignore = "runs the real claude"]
fn clear_moves_both_views_to_the_new_id() {
    let hub = Hub::new();
    let first = hub.start();
    hub.send(&first, "in the first");
    hub.wait_for_reply(&first, "ECHO in the first");

    hub.type_line("/clear");
    wait("new id", 15, || hub.session() != first);
    let second = hub.session();
    wait("open chat", 5, || hub.page(&second)["lock"].is_null());

    let old = hub.page(&first);
    assert_eq!(old["lock"]["reason"], "other_chat");
    assert_eq!(old["messages"].as_array().unwrap().len(), 2);
    let (status, refused) = hub.try_send(&json!({"chat": first, "text": "Hi"}));
    assert_eq!((status, &refused["error"]), (409, &json!("other_chat")));
    hub.send(&second, "in the second");
    hub.wait_for_reply(&second, "ECHO in the second");
    assert_eq!(hub.messages(&second).len(), 2);
}

/// AC5, AC6.
#[test]
#[ignore = "runs the real claude"]
fn ended_session_locks_the_chat_and_keeps_the_history() {
    let hub = Hub::new();
    let chat = hub.start();
    hub.send(&chat, "remember me");
    hub.wait_for_reply(&chat, "ECHO remember me");

    hub.exit();

    let page = hub.page(&chat);
    assert_eq!(page["lock"]["reason"], "ended");
    assert!(page["lock"]["at_ms"].as_i64().unwrap() > 0);
    assert_eq!(page["messages"].as_array().unwrap().len(), 2);
    let (status, refused) = hub.try_send(&json!({"text": "Hi"}));
    assert_eq!((status, &refused["error"]), (409, &json!("ended")));
}

/// AC6.
#[test]
#[ignore = "runs the real claude"]
fn reopen_answers_with_the_earlier_messages() {
    let hub = Hub::new();
    let chat = hub.start();
    hub.send(&chat, "remember me");
    hub.wait_for_reply(&chat, "ECHO remember me");
    hub.exit();

    hub.reopen(&chat);
    hub.wait_live();
    hub.send(&chat, "go on");
    hub.wait_for_reply(&chat, "ECHO go on");

    let requests = hub.places.model.requests();
    let last = requests.last().unwrap()["messages"].to_string();
    assert!(last.contains("remember me"));
    assert_eq!(hub.messages(&chat).len(), 4);
}

/// AC35, AC39. A hook of the person makes the start of each turn slow, so that Claude Code has the
/// second message before the first turn began.
#[test]
#[ignore = "runs the real claude"]
fn stop_route_shows_stopped_and_the_late_message_line() {
    let places = Places::new();
    let slow = json!({"hooks": {"UserPromptSubmit":
        [{"hooks": [{"type": "command", "command": "sleep 2"}]}]}});
    std::fs::write(places.config().join("settings.json"), slow.to_string()).unwrap();
    let hub = Hub::with(places);
    let chat = hub.start();
    let writes =
        |m: &Value| m["state"] == "writing" && m["text"].as_str().unwrap().contains("slow0");
    let is_stopped = |m: &Value| m["role"] == "assistant" && m["state"] == "interrupted";

    hub.type_line("DOSLOW typed");
    pause(500);
    hub.send(&chat, "DOSLOW from the chat");
    hub.wait_for_message(&chat, "live text", writes);
    hub.stop();

    hub.wait_for_message(&chat, "stopped reply", is_stopped);
    hub.wait_for_message(&chat, "late line", |m| {
        is_person("DOSLOW from the chat")(m) && m["late_stop"] == true
    });
    hub.wait_for_message(&chat, "its reply", writes);
    hub.stop();
    wait("end of the reply", 5, || hub.page(&chat)["busy"].is_null());
    assert_eq!(hub.page(&chat)["stop_problem"], Value::Null);
}

/// AC39.
#[test]
#[ignore = "runs the real claude"]
fn stop_note_is_not_in_the_history() {
    let hub = Hub::new();
    let chat = hub.start();
    hub.send(&chat, "DOSLOW");
    hub.wait_for_screen("slow0");
    pause(600);
    hub.stop();
    wait("end of the reply", 5, || hub.page(&chat)["busy"].is_null());
    pause(300);

    hub.send(&chat, "after Stop");
    hub.wait_for_reply(&chat, "ECHO");

    let asked = hub.places.model.requests().last().unwrap().to_string();
    assert!(asked.contains(STOP_NOTE));
    let shown = json!(hub.messages(&chat)).to_string();
    assert!(!shown.contains("pressed Stop"), "{shown}");
}

#[test]
#[ignore = "runs the real claude"]
fn chat_ignores_claude_md_own_memory_and_attachments() {
    let places = Places::new();
    std::fs::write(places.config().join("CLAUDE.md"), "USER-RULES").unwrap();
    let private = places.root.join("private.txt");
    std::fs::write(&private, "PRIVATE-TEXT").unwrap();
    let hub = Hub::with(places);
    let chat = hub.start();

    hub.send(&chat, &format!("Look at @{}", private.display()));
    hub.wait_for_reply(&chat, "ECHO Look at");

    let asked = json!(hub.places.model.requests()).to_string();
    for text in ["USER-RULES", "PRIVATE-TEXT"] {
        assert!(!asked.contains(text), "{text}");
    }
}

/// AC36.
#[test]
#[ignore = "runs the real claude"]
fn image_is_read_without_a_prompt_and_reaches_the_model() {
    let hub = Hub::new();
    let chat = hub.start();
    let (image, data) = hub.upload();

    hub.send_with(&chat, "DOREAD", &[image]);
    hub.wait_for_reply(&chat, "TOOL DONE");

    let asked = hub.places.model.requests().last().unwrap().to_string();
    assert!(asked.contains(&data), "{asked}");
    let sent = hub.message(&chat, is_person("DOREAD")).unwrap();
    assert_eq!(sent["image_opened"], true, "{sent}");
    assert_eq!(sent["images"][0]["name"], "a.png");
    assert!(!hub.screen().contains("Doyouwant"));
    let shown = json!(hub.messages(&chat)).to_string();
    assert!(!shown.contains("The person attached"), "{shown}");
}

/// AC36.
#[test]
#[ignore = "runs the real claude"]
fn image_not_opened_is_reported() {
    let hub = Hub::new();
    let chat = hub.start();
    let (image, _) = hub.upload();

    hub.send_with(&chat, "", &[image]);
    hub.wait_for_reply(&chat, "ECHO See the attached image.");

    let is_it = is_person("See the attached image.");
    assert_eq!(hub.message(&chat, is_it).unwrap()["image_opened"], false);
}

/// AC36.
#[test]
#[ignore = "runs the real claude"]
fn file_outside_the_image_folder_asks() {
    let hub = Hub::new();
    let chat = hub.start();
    let file = hub.places.root.join("private.txt");
    std::fs::write(&file, "PRIVATE-TEXT").unwrap();

    hub.send(&chat, &format!("DOREAD {}", file.display()));

    hub.wait_for_screen("Do you want to");
    let asked = json!(hub.places.model.requests()).to_string();
    assert!(!asked.contains("PRIVATE-TEXT"));
    let (status, refused) = hub.try_send(&json!({"text": "Hi"}));
    assert_eq!((status, &refused["error"]), (409, &json!("prompt_open")));
}

/// The level of the AI profile beats the person's own settings. Without one, theirs is sent.
#[test]
#[ignore = "runs the real claude"]
fn level_of_the_profile_beats_personal_settings() {
    let own = r#"{"env": {"CLAUDE_CODE_EFFORT_LEVEL": "low"}}"#;
    for (profile, sent) in [
        (json!({"kind": "machine"}), "low"),
        (json!({"kind": "machine", "reasoning": "max"}), "max"),
    ] {
        let places = Places::new();
        std::fs::write(places.config().join("settings.json"), own).unwrap();
        ai::upsert_profile(&places.hub(), "machine", &profile, Via::Cli).unwrap();
        let hub = Hub::with(places);
        let chat = hub.start();

        hub.send(&chat, "Hello");
        hub.wait_for_reply(&chat, "ECHO Hello");

        let asked = hub.places.model.requests();
        assert_eq!(asked.last().unwrap()["output_config"]["effort"], sent);
    }
}

// Permission prompts and questions

impl Hub {
    pub fn answer(&self, id: &Value, answer: &Value) -> (u16, Value) {
        let route = format!("{PAGE}/permissions/{}", id.as_str().unwrap());
        self.ask("POST", &route, &answer.to_string())
    }

    /// Sends `text`, which opens a prompt; the card of it.
    fn open_card(&self, chat: &str, kind: &str, text: &str) -> Value {
        self.send(chat, text);
        wait(kind, 20, || !self.page(chat)[kind].is_null());
        // Claude Code shows the prompt a moment later.
        pause(500);
        self.page(chat)[kind].clone()
    }

    fn made(&self, name: &str) -> bool {
        self.places.work().join(name).exists()
    }
}

/// AC10, AC13.
#[test]
#[ignore = "runs the real claude"]
fn allow_once_runs_and_deny_does_not() {
    let hub = Hub::new();
    let chat = hub.start();

    let card = hub.open_card(&chat, "permission", "DOBASH mkdir allowed");
    assert_eq!(
        (&card["tool"], &card["text"]),
        (&json!("Bash"), &json!("mkdir allowed"))
    );
    assert_eq!(card["answerable"], true, "{card}");
    assert!(!hub.made("allowed"));
    let (status, refused) = hub.try_send(&json!({"chat": chat, "text": "Hi"}));
    assert_eq!((status, &refused["error"]), (409, &json!("prompt_open")));
    assert_eq!(hub.answer(&card["id"], &json!({"answer": "allow"})).0, 200);
    hub.wait_for_reply(&chat, "TOOL DONE");
    assert!(hub.made("allowed"));
    assert_eq!(hub.page(&chat)["answered"]["answer"], "allowed");

    let card = hub.open_card(&chat, "permission", "DOBASH mkdir denied");
    assert_eq!(hub.answer(&card["id"], &json!({"answer": "deny"})).0, 200);
    wait("end of the reply", 15, || hub.page(&chat)["busy"].is_null());
    assert!(!hub.made("denied"));
    assert_eq!(hub.page(&chat)["permission"], Value::Null);
    // Once is once.
    let card = hub.open_card(&chat, "permission", "DOBASH mkdir allowed2");
    assert!(!hub.made("allowed2"), "{card}");
}

/// AC10.
#[test]
#[ignore = "runs the real claude"]
fn answer_in_the_terminal_closes_the_card() {
    let hub = Hub::new();
    let chat = hub.start();

    for (keys, is_made) in [("1", true), ("\u{1b}", false)] {
        let name = format!("made{is_made}");
        let card = hub.open_card(&chat, "permission", &format!("DOBASH mkdir {name}"));
        hub.type_keys(keys);
        wait("closed card", 5, || hub.page(&chat)["permission"].is_null());
        let answered = hub.page(&chat)["answered"].clone();
        assert_eq!(
            (&answered["id"], &answered["answer"]),
            (&card["id"], &json!("in_terminal"))
        );
        let (status, late) = hub.answer(&card["id"], &json!({"answer": "allow"}));
        assert_eq!((status, &late["error"]), (409, &json!("not_open")));
        wait("end of the reply", 15, || hub.page(&chat)["busy"].is_null());
        assert_eq!(hub.made(&name), is_made);
    }
}

#[test]
#[ignore = "runs the real claude"]
fn stop_closes_the_card() {
    let hub = Hub::new();
    let chat = hub.start();
    hub.open_card(&chat, "permission", "DOBASH mkdir never");

    hub.stop();

    wait("closed card", 5, || hub.page(&chat)["permission"].is_null());
    assert_eq!(hub.page(&chat)["answered"]["answer"], "closed");
    assert!(!hub.made("never"));
}

/// AC12. The hub dies while the prompt waits for its answer.
#[test]
#[ignore = "runs the real claude"]
fn hub_without_an_answer_allows_nothing() {
    let mut hub = Hub::new();
    let chat = hub.start();
    hub.open_card(&chat, "permission", "DOBASH mkdir never");

    hub.server.kill().unwrap();
    hub.server.wait().unwrap();

    pause(2000);
    assert!(!hub.made("never"));
}

/// AC11.
#[test]
#[ignore = "runs the real claude"]
fn question_answered_in_the_chat_reaches_claude() {
    let hub = Hub::new();
    let chat = hub.start();

    let card = hub.open_card(&chat, "question", "DOASK");
    assert_eq!(card["questions"][0]["question"], "Which one?");
    assert_eq!(
        hub.answer(&card["id"], &json!({"answers": {"0": [1]}})).0,
        200
    );
    hub.wait_for_reply(&chat, "TOOL DONE");

    let asked = hub.places.model.requests().last().unwrap()["messages"].to_string();
    assert!(asked.contains("Which one?\\\"=\\\"Blue"), "{asked}");
    assert_eq!(hub.page(&chat)["answered"]["answer"], "answered");
}
