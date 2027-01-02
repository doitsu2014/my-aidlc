//! The routes of the Assistant page. A session needs a terminal, so on Windows the chat says that
//! it is not available; old chats and memory stay readable.

use super::http::{bad, refused, shape, Ctx, Obj, Response};
use dtech_aidlc_core::ask::Refused;
use dtech_aidlc_core::{ai, assistant, home, spawn, util, visible};
use serde_json::{json, Value};

type Answer = Result<Value, Refused>;

#[cfg(not(unix))]
use dtech_aidlc_core::{assistant_history, terminal::LockReason};

#[cfg(not(unix))]
const NOT_AVAILABLE: &str = "The Assistant is not available on Windows.";

/// What `GET /api/assistant` asks for: nothing, or `chat=<id>` and then `after=<message id>`.
fn query(q: Option<&str>) -> Option<(Option<&str>, i64)> {
    let Some(q) = q else {
        return Some((None, 0));
    };
    let (chat, after) = match q.split_once('&') {
        Some((chat, after)) => (chat, after.strip_prefix("after=")?),
        None => (q, "0"),
    };
    let chat = chat.strip_prefix("chat=").filter(|c| util::valid_id(c))?;
    let after = number(after)?;
    Some((Some(chat), after))
}

fn number(text: &str) -> Option<i64> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    text.parse().ok().filter(|_| digits)
}

pub(super) fn get(ctx: &Ctx, h: &home::Root, path: &[&str], q: Option<&str>) -> Response {
    let answer = match path {
        [] => match query(q) {
            Some((chat, after)) => overview(ctx, h, chat, after),
            None => return Response::err(400, "bad_query"),
        },
        ["memory"] => memory(h),
        _ => return Response::err(404, "not_found"),
    };
    answer.map_or_else(refused, Response::json)
}

/// What a hub without a session says about it: nothing runs here.
#[cfg(not(unix))]
fn chat_view(_: &Ctx, h: &home::Root, chat: Option<&str>, after: i64) -> Answer {
    let (mut lock, mut messages) = (LockReason::NotAvailable, json!([]));
    if let Some(chat) = chat {
        messages = assistant_history::old_messages(&h.path, chat, after)?;
        if !assistant::has_session(&h.path, chat)? {
            lock = LockReason::OldChat;
        }
    }
    Ok(
        json!({"lock": super::terminal::lock_json(lock, None), "state": "not_available", "session": null, "mode": null,
        "busy": null, "doing": null, "permission": null, "question": null, "answered": null,
        "stop_problem": null, "history_error": null, "messages": messages}),
    )
}

#[cfg(unix)]
fn chat_view(ctx: &Ctx, h: &home::Root, chat: Option<&str>, after: i64) -> Answer {
    let place = super::terminal::place(ctx, h);
    ctx.terminal.chat_view(&place, chat, after)
}

/// The AI profile, the chats, and the session with the messages and proposals of `chat`. The
/// document of the contract is `evidence/chat-api.md` of the intent.
fn overview(ctx: &Ctx, h: &home::Root, chat: Option<&str>, after: i64) -> Answer {
    let hub = &h.path;
    let mut proposals = json!([]);
    if let Some(chat) = chat {
        assistant::require_chat(hub, chat)?;
        proposals = assistant::proposals(hub, chat, util::now_ms())?;
        for proposal in proposals.as_array_mut().into_iter().flatten() {
            proposal["marked"] = json!(mark(&mut proposal["action"]));
        }
    }
    let active = ai::load(hub).map(|a| a.active).ok();
    let not_sent = active
        .as_ref()
        .map(|p| spawn::chat_profile_env(hub, p).left_out)
        .unwrap_or_default();
    let sees = active.as_ref().map(|p| {
        let (model, mark) = ai::reply_mark(hub, p);
        json!({"model": dtech_aidlc_core::ai_caps::shown(&model), "value": mark.value.as_str()})
    });
    let mut all = chat_view(ctx, h, chat, after)?;
    all["available"] = json!(reason().is_none());
    all["reason"] = json!(reason());
    all["profile"] = json!(active.map(|p| p.name));
    all["not_sent"] = json!(not_sent);
    all["sees_images"] = json!(sees);
    all["chats"] = assistant::chats(hub)?;
    all["proposals"] = proposals;
    Ok(all)
}

/// The entries. `text` is what a person edits, `shown` the same with marks.
fn memory(h: &home::Root) -> Answer {
    let mut entries = assistant::memory(&h.path)?;
    for entry in entries.as_array_mut().into_iter().flatten() {
        entry["shown"] = entry["text"].clone();
        entry["marked"] = json!(mark(&mut entry["shown"]));
    }
    Ok(json!({ "entries": entries }))
}

/// Shows invisible characters in every text of `value` as marks: a person decides on what they see.
/// Whether there was one.
fn mark(value: &mut Value) -> bool {
    match value {
        Value::String(text) => {
            let (shown, has_marks) = visible::marked(text);
            *text = shown;
            has_marks
        }
        Value::Array(all) => all.iter_mut().fold(false, |has, v| mark(v) | has),
        Value::Object(fields) => {
            let mut has = false;
            for (name, mut v) in std::mem::take(fields) {
                let (name, is_marked) = visible::marked(&name);
                has |= mark(&mut v) | is_marked;
                fields.insert(name, v);
            }
            has
        }
        _ => false,
    }
}

pub(super) fn write(ctx: &Ctx, h: &home::Root, put: bool, path: &[&str], o: &Obj) -> Response {
    let hub = &h.path;
    let done = |()| json!({"ok": true});
    let text = || o.get("text").and_then(Value::as_str);
    let answer = match (put, path) {
        (false, ["messages"]) => {
            let chat = o.get("chat").map(Value::as_str);
            let images = o.get("images").map_or(Some(Vec::new()), image_ids);
            let known = shape(o, &["text"], &["chat", "images"]);
            match (known, text(), chat, images) {
                (true, Some(text), None, Some(images)) => send(ctx, h, None, text, &images),
                (true, Some(text), Some(Some(chat)), Some(images)) => {
                    send(ctx, h, Some(chat), text, &images)
                }
                _ => return bad(),
            }
        }
        (false, ["stop"]) if o.is_empty() => stop(ctx).map(done),
        (false, ["permissions", id]) => match prompt_answer(o) {
            Some(answer) => answer_prompt(ctx, id, &answer).map(done),
            None => return bad(),
        },
        (false, ["actions", id]) => {
            let id = number(id);
            match (
                shape(o, &["decision"], &[]),
                id,
                o.get("decision").and_then(Value::as_str),
            ) {
                (true, Some(id), Some("confirm")) => {
                    assistant::confirm(hub, id, &util::who(), util::now_ms())
                }
                (true, Some(id), Some("dismiss")) => assistant::dismiss(hub, id).map(done),
                _ => return bad(),
            }
        }
        (false, ["chats", chat, "delete"]) if o.is_empty() => delete_chat(ctx, h, chat).map(done),
        (false, ["memory"]) => {
            let proposal = o.get("proposal").and_then(Value::as_i64);
            match (text(), proposal) {
                (Some(text), None) if shape(o, &["text"], &[]) => {
                    assistant::add_memory(hub, text, util::now_ms()).map(|_| done(()))
                }
                (None, Some(id)) if shape(o, &["proposal"], &[]) => {
                    assistant::save_memory(hub, id).map(done)
                }
                _ => return bad(),
            }
        }
        (false, ["memory", "clear"]) if o.is_empty() => assistant::clear_memory(hub).map(done),
        (true, ["memory", id]) => match (shape(o, &["text"], &[]), number(id), text()) {
            (true, Some(id), Some(text)) => assistant::edit_memory(hub, id, text).map(done),
            _ => return bad(),
        },
        (false, ["memory", id, "delete"]) if o.is_empty() => match number(id) {
            Some(id) => assistant::remove_memory(hub, id).map(done),
            None => return bad(),
        },
        _ => return bad(),
    };
    answer.map_or_else(refused, Response::json)
}

/// What a person answered to a prompt of Claude Code.
// Windows has no prompts, so nothing reads the answer there.
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) enum PromptAnswer {
    Allow,
    Deny,
    /// For each question, in their order, the numbers of the chosen options.
    Options(Vec<Vec<usize>>),
}

fn prompt_answer(o: &Obj) -> Option<PromptAnswer> {
    if shape(o, &["answers"], &[]) {
        let answers = o["answers"].as_object()?;
        let of_question = |n: usize| {
            let chosen = answers.get(&n.to_string())?.as_array()?.iter();
            chosen.map(|v| usize::try_from(v.as_u64()?).ok()).collect()
        };
        let all: Option<_> = (0..answers.len()).map(of_question).collect();
        return all.map(PromptAnswer::Options);
    }
    match o.get("answer").and_then(Value::as_str) {
        Some("allow") if shape(o, &["answer"], &[]) => Some(PromptAnswer::Allow),
        Some("deny") if shape(o, &["answer"], &[]) => Some(PromptAnswer::Deny),
        _ => None,
    }
}

/// The ids of uploaded images, in the order of the message.
fn image_ids(list: &Value) -> Option<Vec<String>> {
    let ids = list.as_array()?.iter();
    ids.map(|id| id.as_str().filter(|i| util::valid_id(i)).map(str::to_owned))
        .collect()
}

#[cfg(unix)]
fn reason() -> Option<&'static str> {
    None
}

#[cfg(unix)]
fn stop(ctx: &Ctx) -> Result<(), Refused> {
    ctx.terminal.stop()
}

#[cfg(unix)]
fn answer_prompt(ctx: &Ctx, id: &str, answer: &PromptAnswer) -> Result<(), Refused> {
    ctx.terminal.answer_prompt(id, answer)
}

#[cfg(unix)]
fn send(ctx: &Ctx, h: &home::Root, chat: Option<&str>, text: &str, images: &[String]) -> Answer {
    let place = super::terminal::place(ctx, h);
    ctx.terminal.send(&place, chat, text, images)
}

#[cfg(unix)]
fn delete_chat(ctx: &Ctx, h: &home::Root, chat: &str) -> Result<(), Refused> {
    let place = super::terminal::place(ctx, h);
    ctx.terminal.delete_chat(&place, chat)
}

#[cfg(not(unix))]
fn reason() -> Option<&'static str> {
    Some(NOT_AVAILABLE)
}

#[cfg(not(unix))]
fn answer_prompt(_: &Ctx, _: &str, _: &PromptAnswer) -> Result<(), Refused> {
    Err(not_available())
}

#[cfg(not(unix))]
fn not_available() -> Refused {
    Refused {
        status: 501,
        code: "not_available",
        message: NOT_AVAILABLE.to_owned(),
    }
}

#[cfg(not(unix))]
fn stop(_: &Ctx) -> Result<(), Refused> {
    Err(not_available())
}

#[cfg(not(unix))]
fn send(_: &Ctx, h: &home::Root, chat: Option<&str>, _: &str, _: &[String]) -> Answer {
    if let Some(chat) = chat {
        assistant::require_session(&h.path, chat)?;
    }
    Err(not_available())
}

#[cfg(not(unix))]
fn delete_chat(_: &Ctx, h: &home::Root, chat: &str) -> Result<(), Refused> {
    assistant::delete_chat(&h.path, chat)
}

#[cfg(test)]
mod tests {
    use super::super::http::tests::{fixture, fixture_hub, get, json, post, put, request, ORIGIN};
    use super::*;
    use dtech_aidlc_core::assistant::{MessageState, Role};
    use dtech_aidlc_core::task;

    const PAGE: &str = "/api/assistant";

    fn hub(ctx: &Ctx) -> &std::path::Path {
        &ctx.hub.as_ref().unwrap().path
    }

    /// A chat with one open proposal to create a task; the proposal's route.
    fn proposed(ctx: &Ctx) -> (String, String) {
        let chat = assistant::new_chat(hub(ctx), "Chat", util::now_ms()).unwrap();
        let create = json!({"kind": "create_task", "title": "Export"});
        let id = assistant::propose(hub(ctx), &chat, &create, util::now_ms()).unwrap();
        (chat, format!("{PAGE}/actions/{id}"))
    }

    fn tasks(ctx: &Ctx) -> usize {
        task::list(hub(ctx)).unwrap().as_array().unwrap().len()
    }

    /// A person decides on what they see, and edits what is stored.
    #[test]
    fn invisible_characters_of_proposals_and_memory_are_marked() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let chat = assistant::new_chat(hub(&ctx), "Chat", util::now_ms()).unwrap();
        for title in ["Ex\u{202e}port", "Export"] {
            let create = json!({"kind": "create_task", "title": title});
            assistant::propose(hub(&ctx), &chat, &create, util::now_ms()).unwrap();
        }
        assistant::propose_memory(hub(&ctx), &chat, "a\u{200b}b", 1).unwrap();

        let page = json(&get(&ctx, &format!("{PAGE}?chat={chat}"), &token));
        let memory = json(&get(&ctx, &format!("{PAGE}/memory"), &token));

        let proposals = &page["proposals"];
        assert_eq!(proposals[0]["action"]["title"], "Ex⟨U+202E⟩port");
        assert_eq!(proposals[1]["action"]["title"], "Export");
        assert_eq!(
            (&proposals[0]["marked"], &proposals[1]["marked"]),
            (&json!(true), &json!(false))
        );
        let entry = &memory["entries"][0];
        assert_eq!(
            (&entry["shown"], &entry["marked"]),
            (&json!("a⟨U+200B⟩b"), &json!(true))
        );
        assert_eq!(entry["text"], "a\u{200b}b");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC12: confirm acts once; a decided, an unknown and an expired proposal are refused.
    #[test]
    fn actions_confirm_once_and_dismiss() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let (chat, action) = proposed(&ctx);
        let page = json(&get(&ctx, &format!("{PAGE}?chat={chat}"), &token));
        assert_eq!(page["proposals"][0]["state"], "open", "{page}");
        assert_eq!(tasks(&ctx), 0);

        let confirm = r#"{"decision":"confirm"}"#;
        let done = post(&ctx, &action, confirm, &token);
        assert_eq!((done.status, tasks(&ctx)), (200, 1), "{}", done.body);
        assert_eq!(json(&done)["result"], "t-0001");
        assert_eq!(post(&ctx, &action, confirm, &token).status, 409);
        assert_eq!(tasks(&ctx), 1);

        let (_, other) = proposed(&ctx);
        let dismiss = r#"{"decision":"dismiss"}"#;
        assert_eq!(post(&ctx, &other, dismiss, &token).status, 200);
        assert_eq!(post(&ctx, &other, confirm, &token).status, 409);
        let missing = format!("{PAGE}/actions/999");
        assert_eq!(post(&ctx, &missing, confirm, &token).status, 404);

        let old = json!({"kind": "create_task", "title": "Old"});
        let id = assistant::propose(hub(&ctx), &chat, &old, 1).unwrap();
        let expired = post(&ctx, &format!("{PAGE}/actions/{id}"), confirm, &token);
        assert_eq!(
            (expired.status, json(&expired)["error"].as_str()),
            (409, Some("expired"))
        );
        for body in [
            "{}",
            r#"{"decision":"yes"}"#,
            r#"{"decision":"confirm","title":"x"}"#,
        ] {
            assert_eq!(post(&ctx, &action, body, &token).status, 400, "{body}");
        }
        assert_eq!(tasks(&ctx), 1);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC16: every write needs the token and the hub's own Origin, and changes nothing without.
    #[test]
    fn writes_need_the_token_and_the_origin() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let (chat, action) = proposed(&ctx);
        let memory = assistant::add_memory(hub(&ctx), "Keep", 1).unwrap();
        let send = |method: &str, path: &str, body: &str, origin: &str, token: &str| {
            let head = format!(
                "Authorization: Bearer {token}\r\n{origin}Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            );
            request(
                &ctx,
                method,
                path,
                "127.0.0.1:12345",
                &head,
                body.as_bytes(),
            )
            .status
        };
        for (method, path, body) in [
            ("POST", action, r#"{"decision":"confirm"}"#),
            ("POST", format!("{PAGE}/messages"), r#"{"text":"Hi"}"#),
            ("POST", format!("{PAGE}/stop"), "{}"),
            ("POST", format!("{PAGE}/chats/{chat}/delete"), "{}"),
            ("POST", format!("{PAGE}/memory"), r#"{"text":"x"}"#),
            ("PUT", format!("{PAGE}/memory/{memory}"), r#"{"text":"x"}"#),
            ("POST", format!("{PAGE}/memory/{memory}/delete"), "{}"),
            ("POST", format!("{PAGE}/memory/clear"), "{}"),
        ] {
            assert_eq!(send(method, &path, body, ORIGIN, "wrong"), 401, "{path}");
            for origin in ["", "Origin: http://evil.example\r\n"] {
                assert_eq!(send(method, &path, body, origin, &token), 403, "{path}");
            }
        }
        assert_eq!(get(&ctx, PAGE, "wrong").status, 401);
        assert_eq!(tasks(&ctx), 0);
        let kept = json(&get(&ctx, &format!("{PAGE}/memory"), &token));
        assert_eq!(kept["entries"][0]["text"], "Keep");
        assert_eq!(
            assistant::chats(hub(&ctx))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn page_needs_a_hub_and_a_right_query() {
        let (repo, other, token) = fixture(&[]);
        assert_eq!(get(&repo, PAGE, &token).status, 404);
        std::fs::remove_dir_all(other).unwrap();
        let (ctx, parent, token) = fixture_hub(&[]);
        let empty = json(&get(&ctx, PAGE, &token));
        assert_eq!(empty["chats"], json!([]));
        assert_eq!(empty["profile"], "machine");
        assert_eq!(empty["available"], cfg!(unix));
        for q in [
            "chat=",
            "chat=../x",
            "chat=a&after=-1",
            "after=1",
            "chat=a&x=1",
        ] {
            assert_eq!(get(&ctx, &format!("{PAGE}?{q}"), &token).status, 400, "{q}");
        }
        assert_eq!(
            get(&ctx, &format!("{PAGE}?chat=a&after=3"), &token).status,
            404
        );
        assert_eq!(
            get(&ctx, &format!("{PAGE}/memory?chat=a"), &token).status,
            400
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// R8: a person adds, saves, corrects, removes and clears entries.
    #[test]
    fn memory_is_edited_by_the_person() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let (chat, _) = proposed(&ctx);
        let memory = format!("{PAGE}/memory");
        let texts = || {
            let all = json(&get(&ctx, &memory, &token));
            let rows = all["entries"].as_array().unwrap().clone();
            rows.iter()
                .map(|e| {
                    format!(
                        "{}: {}",
                        e["state"].as_str().unwrap(),
                        e["text"].as_str().unwrap()
                    )
                })
                .collect::<Vec<_>>()
        };
        let id = assistant::propose_memory(hub(&ctx), &chat, "Small tasks", 1).unwrap();
        assert_eq!(texts(), ["proposed: Small tasks"]);
        let save = format!(r#"{{"proposal":{id}}}"#);
        assert_eq!(post(&ctx, &memory, &save, &token).status, 200);
        assert_eq!(post(&ctx, &memory, &save, &token).status, 404);
        assert_eq!(
            post(&ctx, &memory, r#"{"text":"Friday"}"#, &token).status,
            200
        );
        assert_eq!(texts(), ["saved: Small tasks", "saved: Friday"]);
        let entry = format!("{memory}/{id}");
        assert_eq!(
            put(&ctx, &entry, r#"{"text":"Tiny tasks"}"#, &token).status,
            200
        );
        assert_eq!(put(&ctx, &entry, r#"{"text":" "}"#, &token).status, 400);
        assert_eq!(texts()[0], "saved: Tiny tasks");
        assert_eq!(
            post(&ctx, &format!("{entry}/delete"), "{}", &token).status,
            200
        );
        assert_eq!(texts(), ["saved: Friday"]);
        assert_eq!(
            post(&ctx, &format!("{memory}/clear"), "{}", &token).status,
            200
        );
        assert_eq!(texts(), Vec::<String>::new());
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// A chat as 2.43.0 stored it.
    fn old_chat(ctx: &Ctx) -> String {
        let chat = assistant::new_chat(hub(ctx), "Old", 1).unwrap();
        for (role, state, text) in [
            (Role::Person, MessageState::Done, "Why?"),
            (Role::Assistant, MessageState::Done, "Because."),
        ] {
            assistant::add_message(hub(ctx), &chat, role, state, text, 2).unwrap();
        }
        chat
    }

    /// AC22.
    #[test]
    fn old_chat_can_be_read_and_not_continued() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let chat = old_chat(&ctx);
        let page = format!("{PAGE}?chat={chat}");

        let got = json(&get(&ctx, &page, &token));
        assert_eq!(got["chats"][0]["read_only"], true);
        assert_eq!(got["lock"]["reason"], "old_chat");
        let texts: Vec<&Value> = (0..2).map(|n| &got["messages"][n]["text"]).collect();
        assert_eq!(texts, ["Why?", "Because."]);
        assert_eq!(got["messages"][0]["delivery"], Value::Null);
        assert_eq!(got["messages"][0]["late_stop"], false);
        let last = got["messages"][1]["id"].as_i64().unwrap();
        let newer = json(&get(&ctx, &format!("{page}&after={last}"), &token));
        assert_eq!(newer["messages"].as_array().unwrap().len(), 1);

        let body = json!({"text": "Go on", "chat": chat}).to_string();
        let sent = post(&ctx, &format!("{PAGE}/messages"), &body, &token);
        assert_eq!(
            (sent.status, &json(&sent)["error"]),
            (409, &json!("read_only"))
        );
        assert_eq!(json(&get(&ctx, &page, &token))["messages"], got["messages"]);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn old_chat_proposals_of_memory_can_be_saved_and_the_chat_deleted() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let chat = old_chat(&ctx);
        let id = assistant::propose_memory(hub(&ctx), &chat, "Small tasks", 1).unwrap();

        let save = format!(r#"{{"proposal":{id}}}"#);
        let saved = post(&ctx, &format!("{PAGE}/memory"), &save, &token);
        let delete = format!("{PAGE}/chats/{chat}/delete");

        assert_eq!(saved.status, 200);
        assert_eq!(post(&ctx, &delete, "{}", &token).status, 200);
        assert_eq!(post(&ctx, &delete, "{}", &token).status, 404);
        let page = format!("{PAGE}?chat={chat}");
        assert_eq!(get(&ctx, &page, &token).status, 404);
        let memory = json(&get(&ctx, &format!("{PAGE}/memory"), &token));
        assert_eq!(memory["entries"][0]["state"], "saved");
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn malformed_messages_are_400_and_an_unknown_chat_is_404() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let messages = format!("{PAGE}/messages");
        for body in [
            "{}",
            r#"{"text":1}"#,
            r#"{"text":"Hi","chat":1}"#,
            r#"{"text":"Hi","images":"x"}"#,
            r#"{"text":"Hi","images":["../x"]}"#,
            r#"{"text":"Hi","images":[1]}"#,
        ] {
            assert_eq!(post(&ctx, &messages, body, &token).status, 400, "{body}");
        }
        let unknown = r#"{"text":"Hi","chat":"no-chat"}"#;
        assert_eq!(post(&ctx, &messages, unknown, &token).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }
}
