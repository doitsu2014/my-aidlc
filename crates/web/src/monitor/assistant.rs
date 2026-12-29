//! The routes of the Assistant page. A reply needs a process group, so on Windows the chat says
//! that it is not available; chats and memory stay readable.

#[cfg(unix)]
use super::http::kc;
use super::http::{bad, refused, shape, Ctx, Obj, Response};
use dtech_aidlc_core::ask::Refused;
use dtech_aidlc_core::{ai, assistant, home, spawn, util};
use serde_json::{json, Value};

pub(super) type Answer = Result<Value, Refused>;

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

pub(super) fn number(text: &str) -> Option<i64> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    text.parse().ok().filter(|_| digits)
}

pub(super) fn get(ctx: &Ctx, h: &home::Root, path: &[&str], q: Option<&str>) -> Response {
    let answer = match path {
        [] => match query(q) {
            Some((chat, after)) => overview(ctx, h, chat, after),
            None => return Response::err(400, "bad_query"),
        },
        ["memory"] => memory(ctx, h),
        _ => return Response::err(404, "not_found"),
    };
    answer.map_or_else(refused, Response::json)
}

/// `{available, reason, profile, not_sent, busy, sees_images: {model, value}, chats, messages, proposals, machine}`; messages and proposals of `chat`, `machine` is what a host command runs as.
fn overview(ctx: &Ctx, h: &home::Root, chat: Option<&str>, after: i64) -> Answer {
    let hub = &h.path;
    // Before the messages: a reply that ends in between is read again.
    let busy = busy(ctx);
    let chats = assistant::chats(hub)?;
    let (mut messages, mut proposals) = (json!([]), json!([]));
    if let Some(chat) = chat {
        if !chats
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c["id"] == chat))
        {
            return Err(refuse(404, "no_chat", "This chat does not exist any more."));
        }
        messages = assistant::messages(hub, chat, after)?;
        proposals = assistant::proposals(hub, chat, util::now_ms())?;
        hide_held(&mut proposals, held(ctx).map(|m| m.action));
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
    let profile = active.map(|p| p.name);
    Ok(
        json!({"available": reason().is_none(), "reason": reason(), "profile": profile, "not_sent": not_sent, "busy": busy,
        "sees_images": sees, "chats": chats, "messages": messages, "proposals": proposals,
        "machine": super::host::facts()}),
    )
}

fn memory(ctx: &Ctx, h: &home::Root) -> Answer {
    let mut entries = assistant::memory(&h.path)?;
    let held = held(ctx).map(|m| m.memory);
    if let Some(all) = entries.as_array_mut() {
        all.retain(|e| e["state"] == "saved" || !is_held(e["id"].as_i64(), held));
    }
    Ok(json!({ "entries": entries }))
}

fn hide_held(rows: &mut Value, held: Option<i64>) {
    if let Some(all) = rows.as_array_mut() {
        all.retain(|row| !is_held(row["id"].as_i64(), held));
    }
}

/// Whether the proposal comes from a reply whose tools are not checked yet.
fn is_held(id: Option<i64>, held: Option<i64>) -> bool {
    matches!((id, held), (Some(id), Some(held)) if id > held)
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
        (false, ["stop"]) if o.is_empty() => {
            stop(ctx);
            Ok(done(()))
        }
        (false, ["actions", id]) => return decide(ctx, h, id, o, held(ctx)),
        (false, ["chats", chat, "delete"]) if o.is_empty() => delete_chat(ctx, h, chat).map(done),
        (false, ["memory"]) => {
            let proposal = o.get("proposal").and_then(Value::as_i64);
            match (text(), proposal) {
                (Some(text), None) if shape(o, &["text"], &[]) => {
                    assistant::add_memory(hub, text, util::now_ms()).map(|_| done(()))
                }
                (None, Some(_)) if is_held(proposal, held(ctx).map(|m| m.memory)) => {
                    Err(unchecked())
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

/// `{decision}`, and for a host command also `shown`. `held`: proposals after it are not checked.
pub(super) fn decide(
    ctx: &Ctx,
    h: &home::Root,
    id: &str,
    o: &Obj,
    held: Option<assistant::Mark>,
) -> Response {
    let (hub, decision) = (&h.path, o.get("decision").and_then(Value::as_str));
    let (true, Some(id)) = (shape(o, &["decision"], &["shown"]), number(id)) else {
        return bad();
    };
    let shown = match o.get("shown").map(super::host::shown) {
        Some(None) => return bad(),
        shown => shown.flatten(),
    };
    let answer = match (decision, shown) {
        (Some("confirm"), _) if is_held(Some(id), held.map(|m| m.action)) => Err(unchecked()),
        (Some("confirm"), None) => assistant::confirm(hub, id, &util::who(), util::now_ms()),
        (Some("confirm"), Some(shown)) => super::host::confirm(ctx, h, id, &shown),
        (Some("dismiss"), None) => assistant::dismiss(hub, id).map(|()| json!({"ok": true})),
        _ => return bad(),
    };
    answer.map_or_else(refused, Response::json)
}

/// The ids of uploaded images, in the order of the message.
fn image_ids(list: &Value) -> Option<Vec<String>> {
    let ids = list.as_array()?.iter();
    ids.map(|id| id.as_str().filter(|i| util::valid_id(i)).map(str::to_owned))
        .collect()
}

pub(super) fn refuse(status: u16, code: &'static str, message: &str) -> Refused {
    Refused {
        status,
        code,
        message: message.to_owned(),
    }
}

fn unchecked() -> Refused {
    refuse(
        409,
        "not_checked",
        "The reply that proposed this is not checked yet. Try again in a moment.",
    )
}

#[cfg(unix)]
fn reason() -> Option<&'static str> {
    None
}

#[cfg(unix)]
fn busy(ctx: &Ctx) -> Option<String> {
    ctx.replies.busy()
}

#[cfg(unix)]
fn held(ctx: &Ctx) -> Option<assistant::Mark> {
    ctx.replies.held()
}

#[cfg(unix)]
fn stop(ctx: &Ctx) {
    ctx.replies.stop();
}

#[cfg(unix)]
fn with_setup<T>(
    ctx: &Ctx,
    h: &home::Root,
    f: impl FnOnce(&dtech_aidlc_core::assistant_run::Setup) -> Result<T, Refused>,
) -> Result<T, Refused> {
    // This program also serves the Assistant's tools.
    let server = std::env::current_exe().map_err(|e| {
        refuse(
            500,
            "no_tool_server",
            &format!("Cannot find the hub's program: {e}"),
        )
    })?;
    f(&dtech_aidlc_core::assistant_run::Setup {
        hub: &h.path,
        home: &ctx.home,
        base_env: &ctx.base_env,
        keychain: &kc(ctx),
        claude: &ctx.tools.claude,
        server: &server,
    })
}

#[cfg(unix)]
fn send(ctx: &Ctx, h: &home::Root, chat: Option<&str>, text: &str, images: &[String]) -> Answer {
    with_setup(ctx, h, |s| {
        ctx.replies.send(s, chat, text, images, util::now_ms())
    })
    .map(|chat| json!({ "chat": chat }))
}

#[cfg(unix)]
fn delete_chat(ctx: &Ctx, h: &home::Root, chat: &str) -> Result<(), Refused> {
    with_setup(ctx, h, |s| ctx.replies.delete_chat(s, chat))
}

#[cfg(not(unix))]
fn reason() -> Option<&'static str> {
    Some(NOT_AVAILABLE)
}

#[cfg(not(unix))]
fn busy(_: &Ctx) -> Option<String> {
    None
}

#[cfg(not(unix))]
fn held(_: &Ctx) -> Option<assistant::Mark> {
    None
}

#[cfg(not(unix))]
fn stop(_: &Ctx) {}

#[cfg(not(unix))]
fn send(_: &Ctx, _: &home::Root, _: Option<&str>, _: &str, _: &[String]) -> Answer {
    Err(refuse(501, "not_available", NOT_AVAILABLE))
}

#[cfg(not(unix))]
fn delete_chat(_: &Ctx, h: &home::Root, chat: &str) -> Result<(), Refused> {
    assistant::delete_chat(&h.path, chat)
}

#[cfg(test)]
mod tests {
    use super::super::http::tests::{fixture, fixture_hub, get, json, post, put, request, ORIGIN};
    use super::*;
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

    /// AC9: a message starts a chat, and a new server on the same home still has it.
    #[cfg(unix)]
    #[test]
    fn chat_survives_a_new_server_until_it_is_deleted() {
        let (mut ctx, parent, token) = fixture_hub(&[]);
        let messages = format!("{PAGE}/messages");
        // No program: the reply fails and says so.
        let sent = post(&ctx, &messages, r#"{"text":"Why?"}"#, &token);
        assert_eq!(sent.status, 200, "{}", sent.body);
        let chat = json(&sent)["chat"].as_str().unwrap().to_owned();
        let page = format!("{PAGE}?chat={chat}");
        let t = std::time::Instant::now();
        while !json(&get(&ctx, &page, &token))["busy"].is_null() {
            assert!(t.elapsed().as_secs() < 20);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        ctx.replies = std::sync::Arc::default();
        let got = json(&get(&ctx, &page, &token));
        assert_eq!(got["chats"][0]["title"], "Why?");
        assert_eq!(
            [&got["messages"][0]["text"], &got["messages"][1]["state"]],
            ["Why?", "failed"]
        );
        let last = got["messages"][1]["id"].as_i64().unwrap();
        let newer = json(&get(&ctx, &format!("{page}&after={last}"), &token));
        assert_eq!(newer["messages"].as_array().unwrap().len(), 1);

        for images in [r#""x""#, r#"["../x"]"#, r#"[1]"#, r#"["0123"]"#] {
            let body = format!(r#"{{"text":"Hi","images":{images}}}"#);
            assert_eq!(post(&ctx, &messages, &body, &token).status, 400, "{body}");
        }
        let unknown = r#"{"text":"Hi","chat":"no-chat"}"#;
        assert_eq!(post(&ctx, &messages, unknown, &token).status, 404);
        assert_eq!(post(&ctx, &messages, r#"{"text":" "}"#, &token).status, 400);
        let delete = format!("{PAGE}/chats/{chat}/delete");
        assert_eq!(post(&ctx, &delete, "{}", &token).status, 200);
        assert_eq!(get(&ctx, &page, &token).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn proposals_after_the_mark_are_held_back() {
        let mut rows = json!([{"id": 4}, {"id": 5}]);
        hide_held(&mut rows, None);
        assert_eq!(rows.as_array().unwrap().len(), 2);
        hide_held(&mut rows, Some(4));
        assert_eq!(rows, json!([{"id": 4}]));
    }
}
