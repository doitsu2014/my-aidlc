//! The routes of host control: the setting, its check, and a host command that was confirmed. The
//! decisions are in `core::host_run`; without a sandbox for this system they all say so.

use super::assistant::{number, refuse, Answer};
use super::http::{bad, refused, shape, Ctx, Obj, Response};
use dtech_aidlc_core::assistant::Shown;
use dtech_aidlc_core::home;
use dtech_aidlc_core::host_control::{Access, Folder};
use serde_json::{json, Value};
use std::path::Path;

/// How many commands Settings lists.
#[cfg(unix)]
const RECENT: usize = 50;

#[cfg(unix)]
use dtech_aidlc_core::host_run::{self, Host};

/// The host commands of a hub that starts. What an earlier start left running is ended first; if
/// that cannot be written down, nothing new is started.
#[cfg(unix)]
pub(super) fn open(
    hub: &Path,
    home: &Path,
    env: &[(String, String)],
    port: u16,
) -> std::sync::Arc<Host> {
    let processes = dtech_aidlc_core::host_sandbox::processes();
    let host = Host::new(hub, home, env, port, processes);
    if let Err(e) = host.recover() {
        eprintln!("monitor: host control: {}", e.message);
        host.shutdown();
    }
    std::sync::Arc::new(host)
}

fn none() -> Response {
    refused(refuse(
        409,
        "no_sandbox",
        "Host control is not available here.",
    ))
}

/// What the card shows of this machine beside a command.
pub(super) fn facts() -> Value {
    #[cfg(unix)]
    return host_run::facts();
    #[cfg(not(unix))]
    Value::Null
}

/// `{command, folder, limit_s}`, and nothing else.
pub(super) fn shown(v: &Value) -> Option<Shown> {
    let o = v.as_object()?;
    let text = |key: &str| o.get(key)?.as_str().map(str::to_owned);
    shape(o, &["command", "folder", "limit_s"], &[]).then_some(())?;
    Some(Shown {
        command: text("command")?,
        folder: text("folder")?,
        limit_s: o.get("limit_s")?.as_u64()?,
    })
}

/// `[{path, access}]`, and nothing else.
fn folders(v: &Value) -> Option<Vec<Folder>> {
    let one = |v: &Value| {
        let whole = shape(v.as_object()?, &["path", "access"], &[]);
        whole.then_some(())?;
        Folder::from_json(v).filter(|f| Access::parse(f.access.as_str()).is_some())
    };
    v.as_array()?.iter().map(one).collect()
}

#[cfg(unix)]
pub(super) fn confirm(ctx: &Ctx, h: &home::Root, id: i64, shown: &Shown) -> Answer {
    use dtech_aidlc_core::{assistant, util};
    let host = ctx.host.as_ref();
    let host = host.ok_or_else(|| refuse(409, "no_sandbox", "Host control is not available."))?;
    assistant::confirm_host(host, &h.path, id, shown, &util::who(), util::now_ms())
}

#[cfg(not(unix))]
pub(super) fn confirm(_: &Ctx, _: &home::Root, _: i64, _: &Shown) -> Answer {
    Err(refuse(409, "no_sandbox", "Host control is not available."))
}

/// The setting, whether it can be used here, and the last commands.
#[cfg(unix)]
pub(super) fn settings(ctx: &Ctx) -> Response {
    let Some(host) = &ctx.host else {
        return none();
    };
    let view = host.settings().map(|mut v| {
        v["recent"] = json!(host.recent(RECENT));
        v
    });
    view.map_or_else(refused, Response::json)
}

#[cfg(unix)]
pub(super) fn view(ctx: &Ctx, id: &str) -> Response {
    match (&ctx.host, number(id)) {
        (_, None) => Response::err(404, "not_found"),
        (None, _) => none(),
        (Some(host), Some(id)) => host.view(id).map_or_else(refused, Response::json),
    }
}

#[cfg(unix)]
pub(super) fn stop(ctx: &Ctx, _: &home::Root, id: &str, o: &Obj) -> Response {
    match (&ctx.host, number(id)) {
        (_, None) => bad(),
        _ if !o.is_empty() => bad(),
        (None, _) => none(),
        (Some(host), Some(id)) => {
            let done = host.stop(id).map(|()| json!({"ok": true}));
            done.map_or_else(refused, Response::json)
        }
    }
}

/// `PUT {on: true, accept: true}`, `{on: false}` or `{folders}`, and `POST check {}`. Each answers
/// with the setting as it is then.
#[cfg(unix)]
pub(super) fn write(ctx: &Ctx, _: &home::Root, put: bool, path: &[&str], o: &Obj) -> Response {
    let Some(host) = &ctx.host else {
        return none();
    };
    let who = dtech_aidlc_core::util::who();
    let is = |key: &str| o.get(key).and_then(Value::as_bool);
    let done = match (put, path) {
        (false, ["check"]) if o.is_empty() => host.check(),
        (true, []) if o.contains_key("folders") && o.len() == 1 => match folders(&o["folders"]) {
            Some(list) => host.set_folders(&list, &who),
            None => return bad(),
        },
        (true, []) => match (is("on"), is("accept"), o.len()) {
            (Some(true), Some(true), 2) => host.turn_on(&who),
            (Some(true), None, 1) => {
                let message = "Say that you understand what confirmed commands can do.";
                Err(refuse(400, "not_accepted", message))
            }
            (Some(false), None, 1) => host.turn_off(&who),
            _ => return bad(),
        },
        _ => return bad(),
    };
    match done {
        Ok(()) => settings(ctx),
        Err(e) => refused(e),
    }
}

#[cfg(not(unix))]
pub(super) fn settings(_: &Ctx) -> Response {
    none()
}

#[cfg(not(unix))]
pub(super) fn view(_: &Ctx, _: &str) -> Response {
    none()
}

#[cfg(not(unix))]
pub(super) fn stop(_: &Ctx, _: &home::Root, _: &str, _: &Obj) -> Response {
    none()
}

#[cfg(not(unix))]
pub(super) fn write(_: &Ctx, _: &home::Root, _: bool, _: &[&str], _: &Obj) -> Response {
    none()
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::http::tests::{fixture_hub, get, json, post, put, request, ORIGIN};
    use super::*;
    use dtech_aidlc_core::{assistant, util};

    const SETTING: &str = "/api/settings/host-control";
    const ACTIONS: &str = "/api/assistant/actions";
    const RUNS: &str = "/api/assistant/host-actions";

    /// A hub as the server opens it.
    fn hub() -> (Ctx, std::path::PathBuf, String) {
        let (mut ctx, parent, token) = fixture_hub(&[]);
        let env = [("HOME".to_owned(), parent.display().to_string())];
        let hub = ctx.hub.as_ref().unwrap().path.clone();
        ctx.host = Some(open(&hub, &ctx.home, &env, ctx.port));
        (ctx, parent, token)
    }

    /// Every write needs the token and the hub's own `Origin`; reading needs the token.
    #[test]
    fn routes_need_the_token_and_the_origin() {
        let (ctx, parent, token) = hub();
        for (method, path, body) in [
            ("PUT", SETTING.to_owned(), r#"{"on":true,"accept":true}"#),
            ("PUT", SETTING.to_owned(), r#"{"on":false}"#),
            ("PUT", SETTING.to_owned(), r#"{"folders":[]}"#),
            ("POST", format!("{SETTING}/check"), "{}"),
            ("POST", format!("{RUNS}/1/stop"), "{}"),
        ] {
            let send = |origin: &str, token: &str| {
                let head = format!(
                    "Authorization: Bearer {token}\r\n{origin}Content-Type: application/json\r\nContent-Length: {}\r\n",
                    body.len()
                );
                let host = "127.0.0.1:12345";
                request(&ctx, method, &path, host, &head, body.as_bytes()).status
            };
            assert_eq!(send(ORIGIN, "wrong"), 401, "{path}");
            for origin in ["", "Origin: http://evil.example\r\n"] {
                assert_eq!(send(origin, &token), 403, "{path}");
            }
        }
        for path in [SETTING.to_owned(), format!("{RUNS}/1")] {
            assert_eq!(get(&ctx, &path, "wrong").status, 401, "{path}");
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn wrong_shapes_are_refused() {
        let (ctx, parent, token) = hub();
        for body in [
            "{}",
            r#"{"on":1}"#,
            r#"{"on":true}"#,
            r#"{"on":true,"accept":false}"#,
            r#"{"on":true,"accept":true,"folders":[]}"#,
            r#"{"on":false,"accept":true}"#,
            r#"{"folders":["/srv"]}"#,
            r#"{"folders":[{"path":"/srv"}]}"#,
            r#"{"folders":[{"path":"/srv","access":"all"}]}"#,
            r#"{"folders":[{"path":"/srv","access":"read","x":1}]}"#,
        ] {
            assert_eq!(put(&ctx, SETTING, body, &token).status, 400, "{body}");
        }
        let check = format!("{SETTING}/check");
        assert_eq!(post(&ctx, &check, r#"{"x":1}"#, &token).status, 400);
        for body in [
            r#"{"decision":"confirm","shown":"ls"}"#,
            r#"{"decision":"confirm","shown":{"command":"ls","folder":"/x"}}"#,
            r#"{"decision":"confirm","shown":{"command":"ls","folder":"/x","limit_s":"1"}}"#,
            r#"{"decision":"confirm","shown":{"command":"ls","folder":"/x","limit_s":1,"y":1}}"#,
            r#"{"decision":"dismiss","shown":{"command":"ls","folder":"/x","limit_s":1}}"#,
        ] {
            let sent = post(&ctx, &format!("{ACTIONS}/1"), body, &token);
            assert_eq!(sent.status, 400, "{body}");
        }
        let long = format!(
            r#"{{"decision":"confirm","shown":{{"command":"{}","folder":"/x","limit_s":1}}}}"#,
            "x".repeat(64 * 1024)
        );
        assert_eq!(
            post(&ctx, &format!("{ACTIONS}/1"), &long, &token).status,
            413
        );
        assert_eq!(get(&ctx, &format!("{RUNS}/x1"), &token).status, 404);
        assert_eq!(get(&ctx, &format!("{RUNS}/1"), &token).status, 404);
        let stop = post(&ctx, &format!("{RUNS}/1/stop"), "{}", &token);
        assert_eq!(
            (stop.status, &json(&stop)["error"]),
            (409, &json!("not_running"))
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC2: a new hub has it off, and the way to confirm a command is closed.
    #[test]
    fn new_hub_has_host_control_off() {
        let (ctx, parent, token) = hub();
        let v = json(&get(&ctx, SETTING, &token));
        assert_eq!((&v["on"], &v["recent"]), (&json!(false), &json!([])), "{v}");
        assert_eq!(v["folders"], json!([]));
        let hub = &ctx.hub.as_ref().unwrap().path;
        let chat = assistant::new_chat(hub, "Chat", 1).unwrap();
        let command =
            json!({"kind": "host_command", "command": "ls", "folder": "/x", "reason": "y"});
        let e = assistant::propose(hub, &chat, &command, util::now_ms()).unwrap_err();
        assert_eq!((e.status, e.code), (409, "host_control_off"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// Review note 2: a proposal of a reply whose tools are not checked yet is not confirmed, also
    /// with the text a page could have shown.
    #[test]
    fn unchecked_proposal_of_a_command_is_not_confirmed() {
        use dtech_aidlc_core::assistant::Mark;
        let (ctx, parent, _) = hub();
        let o = json!({"decision": "confirm",
            "shown": {"command": "ls", "folder": "/x", "limit_s": 1}});
        let o = o.as_object().unwrap();
        let held = Some(Mark {
            action: 4,
            memory: 0,
        });
        let h = ctx.hub.as_ref().unwrap();
        let answer = |id, held| {
            let (status, body) = {
                let r = super::super::assistant::decide(&ctx, h, id, o, held);
                (r.status, r.body)
            };
            let body: Value = serde_json::from_slice(&body).unwrap();
            (status, body["error"].as_str().unwrap().to_owned())
        };
        assert_eq!(answer("5", held), (409, "not_checked".into()));
        assert_eq!(answer("4", held), (404, "no_proposal".into()));
        assert_eq!(answer("5", None), (404, "no_proposal".into()));
        std::fs::remove_dir_all(parent).unwrap();
    }
}
