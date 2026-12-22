//! The status panel of the intent page: what happened, one primary action, and the other ways on.
//! The server decides the situation (`situation::of`); its texts are in `format.rs`.

use super::board::{
    finished, next_step_view, AskPanel, BackPanel, FollowUpPanel, GatePanel, PauseButton,
};
use super::client::{click, copy_text, local, show, spawn, use_session, NavLink};
use super::format::{
    block_notice, capitalised, checked_at, decision_row, happened, pending_questions,
    sent_back_entry, situation, Act, RUN,
};
use super::settings::{rows_of, text};
use super::{ui, StageChip};
use leptos::prelude::*;
use serde_json::{json, Value};

/// The one status panel, first on the page. A question or a decision has its form in here, so the
/// form's button is the primary one.
#[component]
pub fn StatusPanel(s: Value, reload: RwSignal<u32>) -> impl IntoView {
    let session = use_session();
    let msg = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let (id, stage) = (text(&s["id"]), text(&s["stage"]));
    let sit = situation(&s);
    let kind = sit.map_or("", |k| k.kind);
    let tone = sit.map_or("", |k| k.tone);
    let post = {
        let id = id.clone();
        move |verb: &'static str| {
            let path = format!("/api/intents/{id}/{verb}");
            msg.set(String::new());
            busy.set(true);
            spawn(async move {
                match session.send("POST", &path, &json!({})).await {
                    Ok(_) => reload.update(|n| *n += 1),
                    Err(e) => msg.set(e.to_string()),
                }
                busy.set(false);
            });
        }
    };

    let decision =
        decision_row(&s).map(|row| ui! { <GatePanel id=id.clone() row reload intent=s.clone()/> });
    let asking = pending_questions(&s).is_some();
    let blocked = s["runner"]["state"] == "blocked";
    // The decision card has its own "Go back".
    let back = decision
        .is_none()
        .then(|| ui! { <BackPanel s=s.clone() reload open=asking/> });
    let ask = || ui! { <AskPanel s=s.clone() reload/> };
    let reply = (blocked && !asking).then(|| {
        ui! {
            <details class="act">
                <summary>"Reply to the session"</summary>
                {ask()}
            </details>
        }
    });
    let follow_up =
        (kind == "ci_failed_after_merge").then(|| ui! { <FollowUpPanel s=s.clone() lead=true/> });

    let command = format!("dtech-aidlc approve {id} {stage}");
    let primary = sit.and_then(|k| {
        let (act, label) = if k.kind == "sent_back" && s["runner"].is_null() {
            RUN
        } else {
            (k.act, k.action)
        };
        let click = match act {
            Act::Panel => return None,
            Act::OpenExtensions => {
                return Some(
                    ui! { <NavLink class="btn btn-primary" href="/board/extensions">{label}</NavLink> }
                        .into_any(),
                )
            }
            Act::Show(target) => Callback::new(move |()| show(target)),
            Act::Post(verb) => {
                let post = post.clone();
                Callback::new(move |()| post(verb))
            }
            Act::ReloadCi => {
                let post = post.clone();
                Callback::new(move |()| post("ci"))
            }
            // The Work in progress panel asks first and lists the result of each repo.
            Act::OpenPr => Callback::new(move |()| {
                show("wip");
                click("open-pr");
            }),
            Act::CopyCommand => {
                let command = command.clone();
                Callback::new(move |()| copy_text(&command))
            }
        };
        Some(ui! { <button type="button" class="btn btn-primary" disabled=move || busy.get() on:click=move |_| click.run(())>{label}</button> }.into_any())
    });
    let act = sit.map(|k| k.act);
    // What the runner takes besides the primary action.
    let again = |verb: &'static str, label: &'static str| {
        let post = post.clone();
        ui! { <button type="button" class="btn" disabled=move || busy.get() on:click=move |_| post(verb)>{label}</button> }
    };
    let retry = (blocked && act != Some(Act::Post("retry"))).then(|| again("retry", "Retry"));
    let run =
        (s["runner"].is_null() && !finished(&s) && !matches!(kind, "not_started" | "sent_back"))
            .then(|| again("run", "Run"));
    let pause = (kind != "paused").then(
        || ui! { <PauseButton id=id.clone() runner=text(&s["runner"]["state"]) reload msg/> },
    );

    let finished = finished(&s);
    let has_ci = stage == "deploy" && !rows_of(&s["repos"]).is_empty();
    let ci = has_ci.then(|| {
        let reload_ci = (act != Some(Act::ReloadCi)).then(|| {
            let post = post.clone();
            ui! { <button type="button" class="btn btn-sm" disabled=move || busy.get() on:click=move |_| post("ci")>"Reload CI"</button> }
        });
        let checked = checked_at(&s["repos"]).map(|t| format!("Checked {t}"));
        ui! { <span class="text-xs text-muted">{checked}</span>{reload_ci} }
    });

    let reason = text(&s["runner"]["reason"]);
    let notice = block_notice(&s["runner"]["block"], &reason);
    let since = notice
        .is_some()
        .then(|| s["runner"]["block"]["last_at"].as_str().map(local))
        .flatten()
        .map(|t| ui! { <span class="text-xs text-muted">{t}</span> });
    let (facts, steps) = notice.map_or((Vec::new(), Vec::new()), |n| (n.facts, n.next_steps));
    let steps = (!steps.is_empty()).then(|| {
        let steps = steps
            .into_iter()
            .map(|s| ui! { <li>{next_step_view(s)}</li> })
            .collect_view();
        ui! { <ol class="m-0 pl-5 list-decimal text-sm flex flex-col gap-1">{steps}</ol> }
    });
    let note = (kind == "sent_back").then(|| {
        let note = sent_back_entry(&s)
            .map(|e| {
                text(if e["note"].is_string() {
                    &e["note"]
                } else {
                    &e["reason"]
                })
            })
            .unwrap_or_default();
        ui! {
            <details id="sent-back-note" tabindex="-1" class="act">
                <summary>"Note for the session"</summary>
                <p class="m-0 text-sm whitespace-pre-wrap break-words">{note}</p>
            </details>
        }
    });
    let terminal = (kind == "decide_in_terminal")
        .then(|| ui! { <code class="text-sm select-all break-words">{command.clone()}</code> });
    let detail = (!finished && !(facts.is_empty() && reason.is_empty())).then(|| {
        let facts = facts.into_iter().map(|f| ui! { <li>{f}</li> }).collect_view();
        let raw = (!reason.is_empty()).then(|| {
            let copy = reason.clone();
            ui! {
                <div class="flex items-start gap-2">
                    <code class="text-xs select-all flex-1 min-w-0 whitespace-pre-wrap break-words">{reason.clone()}</code>
                    <button type="button" class="btn btn-sm btn-ghost" on:click=move |_| copy_text(&copy)>"Copy"</button>
                </div>
            }
        });
        ui! {
            <details class="act">
                <summary>"Technical detail"</summary>
                <ul class="m-0 pl-5 text-sm">{facts}</ul>
                {raw}
            </details>
        }
    });

    let heading = sit.map_or_else(|| capitalised(&stage), |k| capitalised(k.board));
    let form = decision.is_some() || asking;
    let class = format!("card p-0 min-w-0 status tone-{tone}");
    ui! {
        <section id="status" class=class class:approve=form aria-label="Status">
            <div class="card-hd flex-wrap">
                <h2 class="m-0 text-base font-semibold">{heading}</h2>
                {(!finished).then(|| ui! { <StageChip stage=stage.clone()/> })}
                <span class="flex-1"></span>
                {since}
                {ci}
            </div>
            <div class="p-4 flex flex-col gap-3">
                <p class="m-0 whitespace-pre-wrap break-words" role="status">{happened(&s)}</p>
                {steps}
                {terminal}
                <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
                <div class="acts">{primary}{retry}{run}{pause}{follow_up}</div>
            </div>
            {asking.then(ask)}
            {decision}
            <div class="acts px-4 pb-4">{back}{reply}{note}{detail}</div>
        </section>
    }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::format::SITUATIONS;
    use crate::app::{render, Mode};
    use dtech_aidlc_core::situation;

    /// Joined here: app sources may hold no remote URL (`app_sources_are_csp_safe`).
    fn pr(state: &str) -> Value {
        let url = ["https", "//github.com/o/api/pull/12"].join(":");
        json!({"number": 12, "state": state, "url": url})
    }

    fn repo(pr: Value, ci: Value) -> Value {
        json!({"name": "api", "pr": pr, "ci": ci, "pr_error": null, "ahead": 2, "unpushed": 0,
            "failed": [], "pending": [], "checked_at": "2026-12-21T14:02:00Z"})
    }

    /// An intent as `GET /api/intents/<id>` answers, with its situation.
    fn intent(stage: &str, status: &str, runner: Value, repo: Value) -> Value {
        json!({"id": "add-login", "title": "Add login", "stage": stage, "task": "t-0012",
            "stages": [{"stage": stage, "status": status, "policy": "human", "artifact": "-",
                "revision": "fnv1a64:a1b2c3d4e5f6"}],
            "runner": runner, "repos": [repo], "history": [], "ask": null, "extension_error": null})
    }

    fn run(state: &str) -> Value {
        json!({"state": state, "stage": "build", "elapsed_ms": 720000, "reason": null, "block": null})
    }

    fn block(kind: &str) -> Value {
        json!({"state": "blocked", "stage": "deploy", "reason": "raw reason", "block": {
            "kind": kind, "stage": "build", "timeout": "30m", "count": 1, "retries": 0, "spawns": 1,
            "last_at": "2026-12-21T14:02:00Z", "log": "runs/build-1.log", "repo": "api", "message": "no route"}})
    }

    fn set(mut v: Value, key: &str, to: Value) -> Value {
        v[key] = to;
        v
    }

    /// One intent per kind and a part of what its panel must say.
    fn every_kind() -> Vec<(&'static str, Value, &'static str)> {
        let work = || repo(Value::Null, Value::Null);
        let closed = |unpushed: Value, r: Value| {
            set(
                intent("closed", "", run("done"), r),
                "closed",
                json!({"at_stage": "test", "by": "dev", "reason": "not needed", "unpushed": unpushed}),
            )
        };
        let back = |runner: Value| {
            set(
                intent("build", "pending", runner, work()),
                "history",
                json!([{"stage": "build", "action": "back", "via": "runner", "note": "CI: lint"}]),
            )
        };
        let delegated = |runner: Value| {
            let mut v = intent("test", "ready", runner, repo(pr("open"), json!("pass")));
            v["stages"][0]["policy"] = json!("delegated");
            v
        };
        let mut failing = repo(pr("open"), json!("fail"));
        failing["failed"] = json!([{"name": "test (ubuntu)", "url": null}]);
        let mut waiting = repo(pr("open"), json!("pending"));
        waiting["pending"] = json!([{"name": "test (macos)", "url": null}]);
        let mut unread = work();
        unread["pr_error"] = json!("gh: no answer");
        let asked = json!({"questions": {"context": "", "answered_at": null, "questions": [
            {"id": "q", "text": "Which?", "options": ["A"], "multi": false, "other": true}]}});
        let wait = || run("awaiting_approval");
        let at_build = |runner: Value| intent("build", "pending", runner, work());
        let mut questions = set(at_build(run("needs_input")), "ask", asked);
        questions["pending_questions"] = json!(true);
        vec![
            (
                "closed_no_pr",
                closed(json!(["api"]), work()),
                "Closed without shipping api: commits not pushed.",
            ),
            (
                "closed",
                closed(json!(null), repo(pr("merged"), json!("pass"))),
                "Closed at Test by dev. Reason: not needed",
            ),
            (
                "ci_failed_after_merge",
                intent("deploy", "ready", wait(), repo(pr("merged"), json!("fail"))),
                "Merged while CI fails: api #12.",
            ),
            (
                "finished_no_pr",
                intent("done", "", run("done"), work()),
                "Finished, but api has no pull request.",
            ),
            (
                "finished",
                intent("done", "", run("done"), repo(pr("merged"), json!("pass"))),
                "All stages are complete.",
            ),
            (
                "extensions_invalid",
                set(
                    at_build(run("queued")),
                    "extension_error",
                    json!("two headings"),
                ),
                "two headings",
            ),
            (
                "running",
                at_build(run("running")),
                "Build has been running for 12 m 0 s. Nothing for you to do.",
            ),
            (
                "waiting_answers",
                questions,
                "The Build session needs your answers.",
            ),
            (
                "push_refused_workflow",
                intent("deploy", "pending", block("push_workflow_login"), work()),
                "GitHub refused the push of api",
            ),
            (
                "push_failed",
                intent("deploy", "pending", block("push_failed"), work()),
                "The push of api failed: no route",
            ),
            (
                "commit_failed",
                at_build(block("commit_failed")),
                "Build is not complete",
            ),
            (
                "repos_change",
                at_build(block("repos_change")),
                "Build needs other repos than Design chose.",
            ),
            (
                "timed_out",
                at_build(block("stage_timeout")),
                "Build ran past the 30m limit and was stopped.",
            ),
            (
                "interrupted",
                at_build(block("restarted")),
                "The hub stopped while Build was running.",
            ),
            (
                "session_ended",
                at_build(block("session_exit")),
                "The Build session ended without a report or a question.",
            ),
            ("blocked", at_build(block("other")), "raw reason"),
            ("paused", at_build(run("paused")), "Paused by a person"),
            (
                "sent_back",
                back(run("queued")),
                "Sent back to Build by the hub after failed CI.",
            ),
            (
                "queued",
                at_build(run("queued")),
                "Build waits for a free slot.",
            ),
            (
                "ci_failed",
                intent("deploy", "ready", wait(), failing),
                "CI failed on api #12: test (ubuntu).",
            ),
            (
                "ci_pending",
                intent("deploy", "ready", wait(), waiting),
                "Waiting for CI: test (macos).",
            ),
            (
                "ci_unknown",
                intent("deploy", "ready", wait(), unread),
                "GitHub could not be read: gh: no answer.",
            ),
            (
                "no_pr",
                intent("deploy", "ready", wait(), work()),
                "Deploy is ready, but api has no pull request.",
            ),
            (
                "decide_in_terminal",
                delegated(wait()),
                "only in a terminal",
            ),
            (
                "waiting_approval",
                intent("test", "ready", wait(), repo(pr("open"), json!("pass"))),
                "Test is ready for your decision.",
            ),
            (
                "in_review",
                delegated(Value::Null),
                "The loop's reviewer checks Test.",
            ),
            (
                "not_started",
                intent("plan", "pending", Value::Null, json!({"name": "api"})),
                "Plan has not started.",
            ),
        ]
    }

    fn html_of(mut s: Value) -> String {
        situation::attach(&mut s);
        render(Mode::Hub, move || {
            provide_context(leptos_router::location::RequestUrl::new("/board/intent/x"));
            ui! { <leptos_router::components::Router><StatusPanel s reload=RwSignal::new(0)/></leptos_router::components::Router> }
        })
    }

    /// The visible text of the primary buttons and links, in order.
    fn primaries(html: &str) -> Vec<String> {
        html.split("btn-primary")
            .skip(1)
            .map(|b| {
                let b = &b[b.find('>').unwrap() + 1..];
                let b = &b[..b.find("</").unwrap()];
                b.replace("<!>", "")
            })
            .collect()
    }

    /// AC20: every kind has one panel, its text and exactly one primary button, with its label.
    #[test]
    fn status_panel_every_kind_has_one_primary_button() {
        let cases = every_kind();
        let kinds: Vec<&str> = cases.iter().map(|c| c.0).collect();
        assert_eq!(kinds, SITUATIONS.map(|s| s.kind));
        for ((kind, s, said), known) in cases.into_iter().zip(&SITUATIONS) {
            let mut seen = s.clone();
            situation::attach(&mut seen);
            assert_eq!(seen["situation"]["kind"], kind);
            let html = html_of(s);
            assert_eq!(html.matches("id=\"status\"").count(), 1, "{kind}");
            assert!(html.contains(said), "{kind}: {said}: {html}");
            assert!(
                html.contains(&format!(">{}</h2>", capitalised(known.board))),
                "{kind}"
            );
            let buttons = primaries(&html);
            assert_eq!(buttons.len(), 1, "{kind}: {buttons:?}");
            assert!(buttons[0].starts_with(known.action), "{kind}: {buttons:?}");
        }
    }

    /// AC5: each sign-in method shows its own way to the `workflow` permission, not the other's.
    #[test]
    fn push_refused_shows_the_steps_of_its_method_only() {
        let page = |kind: &str| {
            html_of(intent(
                "deploy",
                "pending",
                block(kind),
                repo(Value::Null, Value::Null),
            ))
        };
        let (login, token) = (page("push_workflow_login"), page("push_workflow_token"));
        for html in [&login, &token] {
            assert!(html.contains("no workflow permission"), "{html}");
            assert!(html.contains("nothing was lost"), "{html}");
        }
        let (sign_in, access) = (
            "gh auth refresh -h github.com -s workflow",
            "Workflows: Read and write",
        );
        assert!(
            login.contains(sign_in) && !login.contains(access),
            "{login}"
        );
        assert!(
            token.contains(access) && !token.contains(sign_in),
            "{token}"
        );
        assert!(login.contains("href=\"/settings#github\""), "{login}");
    }

    /// A stage sent back with no runner starts with Run; its note stays in the panel.
    #[test]
    fn sent_back_without_a_runner_offers_run_and_shows_the_note() {
        let (_, s, _) = every_kind().remove(17);
        let html = html_of(set(s, "runner", Value::Null));
        assert_eq!(primaries(&html), ["Run"]);
        assert!(html.contains("CI: lint"), "{html}");
    }

    /// Without a task a follow-up starts in a terminal: the command is there to copy.
    #[test]
    fn follow_up_without_a_task_copies_the_command() {
        let (_, s, _) = every_kind().remove(2);
        let html = html_of(set(s, "task", Value::Null));
        assert_eq!(primaries(&html), ["Copy command"]);
        assert!(
            html.contains("dtech-aidlc start --parent add-login"),
            "{html}"
        );
        // A merged branch is finished: nothing sends it back to Build with the CI failure.
        assert!(
            !html.contains("Back to Build with the CI failure"),
            "{html}"
        );
    }

    /// CI fails and the board has no decision card: the way back to Build is in the panel.
    #[test]
    fn ci_failed_without_a_decision_card_still_goes_back() {
        let (_, mut s, _) = every_kind().remove(19);
        s["stages"][0]["policy"] = json!("delegated");
        let html = html_of(s);
        assert!(!html.contains("id=\"decision\""), "{html}");
        assert_eq!(primaries(&html), ["Back to Build with the CI failure"]);
        assert!(html.contains("id=\"go-back\""), "{html}");
    }

    /// An approval over a risk keeps the one primary button of a stage that waits for approval.
    #[test]
    fn waiting_approval_over_a_risk_stays_primary() {
        let mut r = repo(pr("open"), json!("pass"));
        r["unpushed"] = json!(1);
        let html = html_of(intent("deploy", "ready", run("awaiting_approval"), r));
        assert_eq!(primaries(&html), ["Approve a1b2c3d4e5 anyway"]);
        assert!(html.contains("commits not pushed"), "{html}");
    }

    /// The reply is folded on a block, and a kind this page does not know shows the raw state.
    #[test]
    fn blocked_reply_is_folded_and_unknown_kind_is_raw() {
        let html = html_of(intent("build", "pending", block("session_exit"), json!({})));
        let fold = &html[..html.find("id=\"answer\"").expect("reply form")];
        let fold = &fold[fold.rfind("<details").unwrap()..];
        assert!(!fold[..fold.find('>').unwrap()].contains("open"), "{fold}");

        let s = set(
            intent("build", "pending", run("new-state"), json!({})),
            "situation",
            json!({"kind": "from_the_future"}),
        );
        let html = render(
            Mode::Hub,
            move || ui! { <StatusPanel s reload=RwSignal::new(0)/> },
        );
        assert!(html.contains("Stage build, status pending."), "{html}");
    }

    /// AC22: the CI is reloadable on every Deploy with repos, and says when it was read.
    #[test]
    fn deploy_shows_when_ci_was_read_and_reloads_it() {
        let (_, s, _) = every_kind().remove(19);
        let html = html_of(s);
        assert!(html.contains(">Reload CI</button>"), "{html}");
        assert!(
            html.contains(&format!("Checked {}", local("2026-12-21T14:02:00Z"))),
            "{html}"
        );
    }
}
