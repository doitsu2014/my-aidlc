//! The routes of Terminal view: what a request asks for and what it is answered. The open terminal
//! is in `terminal_service`. What is typed or shown goes to no log and into no error.

use super::http::{Ctx, Obj, Response};
use dtech_aidlc_core::home;
use dtech_aidlc_core::terminal::LockReason;
#[cfg(not(unix))]
use dtech_aidlc_core::terminal::{Settings, State};
use serde_json::{json, Value};

#[cfg(unix)]
pub(super) use on_unix::{get, place, stream, write};

/// The route of the output. It answers without an end, so `server` does not send it through `route`.
pub(super) const STREAM: &str = "/api/assistant/terminal/stream";

/// Why nobody can write, as both views get it.
pub(super) fn lock_json(reason: LockReason, at_ms: Option<i64>) -> Value {
    json!({"reason": reason.as_str(), "message": reason.sentence(), "at_ms": at_ms})
}

pub(super) fn not_available() -> Response {
    let message = LockReason::NotAvailable.sentence();
    Response::err_msg(501, "not_available", message)
}

#[cfg(not(unix))]
pub(super) fn get(_: &Ctx) -> Response {
    Response::json(json!({
        "on": false, "available": false, "state": State::NotAvailable.as_str(),
        "lock": lock_json(LockReason::NotAvailable, None),
        "session": null, "mode": null,
        "skip_permissions": Settings::default().skip_permissions, "position": 0, "viewers": 0,
    }))
}

#[cfg(not(unix))]
pub(super) fn write(_: &Ctx, _: &home::Root, _: &[&str], _: &Obj) -> Response {
    not_available()
}

#[cfg(not(unix))]
pub(super) async fn stream(_: &Ctx, _: Option<&str>, _: String) -> axum::response::Response {
    super::server::to_axum(not_available())
}

#[cfg(unix)]
mod on_unix {
    use super::super::http::{self, bad, shape};
    use super::super::server::to_axum;
    use super::super::terminal_service::{Place, Refused};
    use super::*;
    use axum::http::{header, HeaderValue};
    use dtech_aidlc_core::audit::Via;
    use dtech_aidlc_core::terminal::{self, MAX_INPUT_BYTES, MAX_VIEWERS};
    use dtech_aidlc_core::terminal_pty::Size;
    use dtech_aidlc_core::{assistant, util};

    const MAX_SIDE: u64 = 1_000;

    fn refused(why: Refused) -> Response {
        let err = Response::err_msg;
        match why {
            Refused::NotAvailable => not_available(),
            Refused::Off => err(403, "terminal_off", LockReason::Off.sentence()),
            Refused::NoTerminal => err(409, "no_terminal", LockReason::NoTerminal.sentence()),
            Refused::Busy => err(
                409,
                "terminal_busy",
                "A program runs in the terminal. End it there first.",
            ),
            Refused::InputWaits => err(
                409,
                "input_waits",
                "The program in the terminal does not read its input. Try again in a moment.",
            ),
            Refused::TooManyViewers => err(
                429,
                "too_many_viewers",
                &format!("The terminal is already open in {MAX_VIEWERS} places."),
            ),
            Refused::Settings => err(
                503,
                "settings_unavailable",
                "The settings of Terminal view cannot be read.",
            ),
            Refused::Audit => err(
                503,
                "audit_unavailable",
                "The audit log cannot be written, so no terminal was opened.",
            ),
            Refused::Stopping => err(503, "stopping", "The hub is stopping."),
            Refused::NotStarted(e) => err(
                500,
                "shell_not_started",
                &format!("The shell did not start: {e}"),
            ),
        }
    }

    /// The hub of this server.
    pub(in super::super) fn place(ctx: &Ctx, h: &home::Root) -> Place {
        Place {
            hub: h.path.clone(),
            claude: ctx.tools.claude.clone(),
            env: ctx.base_env.clone(),
        }
    }

    fn state(ctx: &Ctx) -> Response {
        ctx.terminal.view().map_or_else(refused, Response::json)
    }

    pub(in super::super) fn get(ctx: &Ctx) -> Response {
        state(ctx)
    }

    /// `PUT` has no `path`; each of the others is a `POST` with its name.
    pub(in super::super) fn write(ctx: &Ctx, h: &home::Root, path: &[&str], o: &Obj) -> Response {
        let service = &ctx.terminal;
        if !service.available() {
            return not_available();
        }
        let done = match path {
            [] => return change(ctx, o),
            ["open"] => match size(o) {
                Some(size) => service.open(place(ctx, h), size),
                None => return bad(),
            },
            ["close"] if o.is_empty() => {
                service.close("closed");
                Ok(())
            }
            ["input"] => match (size(o), o.get("text").and_then(Value::as_str)) {
                (Some(size), _) => service.resize(size),
                (None, Some(text)) if shape(o, &["text"], &[]) => {
                    if text.len() > MAX_INPUT_BYTES {
                        return Response::err_msg(
                            413,
                            "input_too_long",
                            "One input can have at most 64 KiB.",
                        );
                    }
                    service.input(text)
                }
                _ => return bad(),
            },
            ["claude"] => {
                let chat = o.get("chat").map(Value::as_str);
                let end_running = o.get("end_running").map(Value::as_bool);
                let (chat, end_running) = match (chat, end_running) {
                    (None | Some(Some(_)), None | Some(Some(_)))
                        if shape(o, &[], &["chat", "end_running"]) =>
                    {
                        (chat.flatten(), end_running.flatten().unwrap_or(false))
                    }
                    _ => return bad(),
                };
                if chat.is_some_and(|c| !util::valid_id(c)) {
                    return bad();
                }
                if let Some(Err(why)) = chat.map(|c| assistant::require_session(&h.path, c)) {
                    return http::refused(why);
                }
                service.start_claude(chat, end_running)
            }
            _ => return bad(),
        };
        match done {
            Ok(()) => state(ctx),
            Err(why) => refused(why),
        }
    }

    /// `{"on": false}`, or the choice about permission prompts; skipping them must be accepted.
    fn change(ctx: &Ctx, o: &Obj) -> Response {
        let flag = |name: &str| o.get(name).and_then(Value::as_bool);
        let saved = if shape(o, &["on"], &[]) {
            match flag("on") {
                Some(false) => terminal::turn_off(&ctx.home, Via::Board),
                Some(true) => {
                    return Response::err_msg(
                        403,
                        "turn_on_at_machine",
                        "Terminal view is turned on only at the machine: dtech-aidlc terminal on",
                    )
                }
                None => return bad(),
            }
        } else {
            match (
                shape(o, &["skip_permissions"], &["accept"]),
                flag("skip_permissions"),
                flag("accept"),
            ) {
                (true, Some(true), Some(true)) => terminal::set_skip(&ctx.home, true, Via::Board),
                (true, Some(false), _) => terminal::set_skip(&ctx.home, false, Via::Board),
                _ => return bad(),
            }
        };
        if saved.is_err() {
            return refused(Refused::Settings);
        }
        ctx.terminal.follow_switch();
        state(ctx)
    }

    /// `{"cols", "rows"}`, both 1 to 1000.
    fn size(o: &Obj) -> Option<Size> {
        let side = |name: &str| {
            let n = o
                .get(name)?
                .as_u64()
                .filter(|n| (1..=MAX_SIDE).contains(n))?;
            u16::try_from(n).ok()
        };
        let size = Size {
            cols: side("cols")?,
            rows: side("rows")?,
        };
        shape(o, &["cols", "rows"], &[]).then_some(size)
    }

    /// The output from `from=<position>` on, as server-sent events. `token` let the request in.
    pub(in super::super) async fn stream(
        ctx: &Ctx,
        query: Option<&str>,
        token: String,
    ) -> axum::response::Response {
        let from = match query {
            None => Some(0),
            Some(q) => q
                .strip_prefix("from=")
                .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|n| n.parse().ok()),
        };
        let Some(from) = from else {
            return to_axum(Response::err(400, "bad_query"));
        };
        let body = match ctx.terminal.stream(from, token).await {
            Ok(body) => body,
            Err(why) => return to_axum(refused(why)),
        };
        let mut response = axum::response::Response::new(body);
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream"),
        );
        // A proxy such as nginx would collect the output otherwise.
        headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
        response
    }
}

#[cfg(test)]
mod tests {
    use super::super::http::tests::{fixture_hub, get, json, post, put, Response as Reply};
    use super::*;
    use serde_json::json;

    const PAGE: &str = "/api/assistant/terminal";

    /// Every terminal route with a body that it takes, but for the two that only read.
    const WRITES: [(&str, &str); 6] = [
        ("", r#"{"skip_permissions":false}"#),
        ("/open", r#"{"cols":80,"rows":24}"#),
        ("/close", "{}"),
        ("/input", r#"{"text":"x"}"#),
        ("/input", r#"{"cols":80,"rows":24}"#),
        ("/claude", "{}"),
    ];

    fn send(ctx: &Ctx, route: &str, body: &str, token: &str) -> Reply {
        let path = format!("{PAGE}{route}");
        if route.is_empty() {
            put(ctx, &path, body, token)
        } else {
            post(ctx, &path, body, token)
        }
    }

    #[test]
    fn terminal_routes_answer_not_available() {
        #[allow(unused_mut)]
        let (mut ctx, parent, token) = fixture_hub(&[]);
        #[cfg(unix)]
        {
            ctx.terminal = super::super::terminal_service::Service::not_available(&ctx.home);
        }

        let view = json(&get(&ctx, PAGE, &token));
        assert_eq!(
            (&view["state"], &view["available"], &view["on"]),
            (&json!("not_available"), &json!(false), &json!(false))
        );
        assert_eq!(view["lock"]["reason"], "not_available");
        for (route, body) in WRITES {
            let r = send(&ctx, route, body, &token);
            assert_eq!(
                (r.status, &json(&r)["error"]),
                (501, &json!("not_available")),
                "{route}"
            );
        }
        let r = get(&ctx, STREAM, &token);
        assert_eq!(
            (r.status, &json(&r)["error"]),
            (501, &json!("not_available"))
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    mod on_unix {
        use super::*;
        use dtech_aidlc_core::audit::Via;
        use dtech_aidlc_core::terminal;

        #[test]
        fn terminal_routes_when_off_answer_403_and_start_nothing() {
            let (ctx, parent, token) = fixture_hub(&[]);

            for (route, body) in &WRITES[1..] {
                if *route == "/close" {
                    continue;
                }
                let r = send(&ctx, route, body, &token);
                assert_eq!(
                    (r.status, &json(&r)["error"]),
                    (403, &json!("terminal_off")),
                    "{route}"
                );
            }
            let r = get(&ctx, STREAM, &token);
            assert_eq!(
                (r.status, &json(&r)["error"]),
                (403, &json!("terminal_off"))
            );

            let view = json(&get(&ctx, PAGE, &token));
            assert_eq!(
                (&view["state"], &view["position"]),
                (&json!("off"), &json!(0))
            );
            std::fs::remove_dir_all(parent).unwrap();
        }

        #[test]
        fn put_on_true_is_refused_and_changes_nothing() {
            let (ctx, parent, token) = fixture_hub(&[]);

            let r = send(&ctx, "", r#"{"on":true}"#, &token);

            assert_eq!(
                (r.status, &json(&r)["error"]),
                (403, &json!("turn_on_at_machine"))
            );
            assert!(!terminal::settings(&ctx.home).unwrap().on);
            std::fs::remove_dir_all(parent).unwrap();
        }

        #[test]
        fn skipping_permissions_must_be_accepted() {
            let (ctx, parent, token) = fixture_hub(&[]);
            let skips = || terminal::settings(&ctx.home).unwrap().skip_permissions;

            for body in [
                r#"{"skip_permissions":true}"#,
                r#"{"skip_permissions":true,"accept":false}"#,
                r#"{"skip_permissions":true,"accept":true,"on":false}"#,
            ] {
                assert_eq!(send(&ctx, "", body, &token).status, 400, "{body}");
                assert!(!skips());
            }
            let yes = r#"{"skip_permissions":true,"accept":true}"#;
            let r = send(&ctx, "", yes, &token);
            assert_eq!(
                (r.status, &json(&r)["skip_permissions"]),
                (200, &json!(true))
            );
            send(&ctx, "", r#"{"skip_permissions":false}"#, &token);

            assert!(!skips());
            std::fs::remove_dir_all(parent).unwrap();
        }

        #[test]
        fn input_over_64_kib_is_refused() {
            let (ctx, parent, token) = fixture_hub(&[]);
            terminal::turn_on(&ctx.home, Via::Cli).unwrap();
            let size = r#"{"cols":80,"rows":24}"#;
            assert_eq!(send(&ctx, "/open", size, &token).status, 200);

            let long = json!({"text": "x".repeat(terminal::MAX_INPUT_BYTES + 1)}).to_string();
            let r = send(&ctx, "/input", &long, &token);
            assert_eq!(
                (r.status, &json(&r)["error"]),
                (413, &json!("input_too_long"))
            );
            let fits = json!({"text": " ".repeat(terminal::MAX_INPUT_BYTES)}).to_string();
            assert_eq!(send(&ctx, "/input", &fits, &token).status, 200);

            assert_eq!(send(&ctx, "/close", "{}", &token).status, 200);
            std::fs::remove_dir_all(parent).unwrap();
        }

        #[test]
        fn malformed_bodies_are_400() {
            let (ctx, parent, token) = fixture_hub(&[]);
            terminal::turn_on(&ctx.home, Via::Cli).unwrap();

            for (route, body) in [
                ("/open", "{}"),
                ("/open", r#"{"cols":0,"rows":24}"#),
                ("/open", r#"{"cols":80,"rows":1001}"#),
                ("/open", r#"{"cols":80,"rows":24,"shell":"sh"}"#),
                ("/input", r#"{"text":1}"#),
                ("/input", r#"{"text":"x","cols":1}"#),
                ("/close", r#"{"x":1}"#),
                ("/claude", r#"{"chat":1}"#),
                ("/claude", r#"{"chat":"a b"}"#),
            ] {
                assert_eq!(
                    send(&ctx, route, body, &token).status,
                    400,
                    "{route} {body}"
                );
            }
            for query in ["", "from=", "from=-1", "from=1&x=1", "x=1"] {
                let r = get(&ctx, &format!("{STREAM}?{query}"), &token);
                assert_eq!(r.status, 400, "{query}");
            }
            std::fs::remove_dir_all(parent).unwrap();
        }
    }
}
