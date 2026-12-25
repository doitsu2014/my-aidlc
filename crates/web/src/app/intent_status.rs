//! The status panel of the intent page: what happened, one primary action, and the other ways on.
//! The server decides the situation (`situation::of`). Its texts, the actions it offers and what a
//! decision may send are in `format.rs`; the page's state is in `intent_state.rs`.

use super::board::file_name;
use super::client::{copy_text, local, NavLink};
use super::editor::MarkdownEditor;
use super::format::{
    actions, block_notice, bound_revision, capitalised, checked_at, ci_checks, ci_line, ci_rollup,
    context_line, decision_row, deploy_waits, earlier_stages, finished, gate_risks, happened,
    merged_failing, merged_failing_text, named_checks, pending_questions, questions_lead,
    sent_back_entry, short, situation, uncommitted_repos, Act, Action, Check, Form, NextStep,
    Review, FOLLOW_UP_WHY, NO_REVISION,
};
use super::intent_state::{act_id, editor_id, IntentUi, MORE_ID};
use super::settings::{rows_of, text};
use super::{ui, Menu, MenuItem, StageChip};
use leptos::prelude::*;
use serde_json::Value;

/// First on the page. A decision and its warnings are in `#decision`, a form takes the place of
/// the buttons, and what warns stays in view while a form is open.
#[component]
pub fn StatusPanel(cx: IntentUi) -> impl IntoView {
    #[cfg(feature = "hydrate")]
    decision_keys(cx);
    let intent = cx.intent;
    let tone = Memo::new(move |_| intent.with(|s| situation(s).map_or("", |k| k.tone)));
    let why = Memo::new(move |_| intent.with(|s| (happened(s), named_checks(s))));
    let waits = Memo::new(move |_| intent.with(|s| decision_row(s).is_some()));
    // Apart from the rest: an unfolded detail stays open when something else changes.
    let detail = Memo::new(move |_| intent.with(technical_detail));
    let context = Memo::new(move |_| cx.live.with(context_line));
    ui! {
        <section id="status" tabindex="-1" class=move || format!("card p-0 min-w-0 status tone-{}", tone.get()) aria-label="Status">
            <div class="now">
                <div class="hd">{move || intent.with(|s| head(cx, s))}</div>
                <p class="m-0 whitespace-pre-wrap break-words" role="status">{move || {
                    let (text, checks) = why.get();
                    linked(&text, &checks)
                }}</p>
                {move || context.get().map(|line| ui! { <p id="session-line" class="m-0 label">{line}</p> })}
                {move || intent.with(|s| steps_and_note(cx, s))}
                <div id=move || waits.get().then_some("decision") tabindex="-1" class="now-part">
                    {move || intent.with(|s| facts(cx, s))}
                    <Notices cx/>
                    <Controls cx/>
                </div>
                {move || detail.get().map(|(facts, reason)| ui! { <TechnicalDetail facts reason/> })}
                {move || intent.with(removed)}
            </div>
        </section>
    }
    .into_any()
}

/// `A` and `R` on the page: the same two presses as the buttons.
#[cfg(feature = "hydrate")]
fn decision_keys(cx: IntentUi) {
    use super::format::Decision;
    use super::palette::{
        in_editable, modal_open, shortcut, KeyPress, Overlay, OverlaySignal, Shortcut,
    };
    let overlays = use_context::<OverlaySignal>();
    let handle = window_event_listener(leptos::ev::keydown, move |ev| {
        if ev.repeat() {
            return;
        }
        let key = ev.key();
        let press = KeyPress {
            key: &key,
            ctrl: ev.ctrl_key(),
            meta: ev.meta_key(),
            alt: ev.alt_key(),
        };
        let open = overlays
            .and_then(|o| o.0.get_untracked())
            .or_else(|| modal_open().then_some(Overlay::Dialog));
        let decision = match shortcut(&press, in_editable(&ev), open) {
            Some(Shortcut::Approve) => Decision::Approve,
            Some(Shortcut::FocusReason) => Decision::Reject,
            _ => return,
        };
        ev.prevent_default();
        cx.decide(decision);
    });
    on_cleanup(move || handle.remove());
}

/// The heading, the stage, when it was blocked, and at Deploy when the CI was read.
fn head(cx: IntentUi, s: &Value) -> AnyView {
    let stage = text(&s["stage"]);
    let heading = situation(s).map_or_else(|| capitalised(&stage), |k| capitalised(k.board));
    let blocked_at = block_notice(&s["runner"]["block"], &text(&s["runner"]["reason"]))
        .and_then(|_| s["runner"]["block"]["last_at"].as_str().map(local));
    let has_ci = stage == "deploy" && !rows_of(&s["repos"]).is_empty();
    let checked = has_ci.then(|| checked_at(&s["repos"])).flatten();
    let leads = actions(s).primary.is_some_and(|a| a.act == RELOAD_CI);
    let reload = (has_ci && !leads).then(|| {
        ui! { <button type="button" id=act_id(RELOAD_CI) class="btn btn-sm" disabled=move || cx.busy.get() on:click=move |_| cx.run(RELOAD_CI)>"Reload CI"</button> }
    });
    let chip = (!finished(s)).then(|| ui! { <StageChip stage/> });
    ui! {
        <h2 class="m-0 text-base font-semibold">{heading}</h2>
        {chip}
        <span class="flex-1"></span>
        {blocked_at.map(|t| ui! { <span class="text-xs text-muted">{t}</span> })}
        {checked.map(|t| ui! { <span class="text-xs text-muted">{format!("Checked {t}")}</span> })}
        {reload}
    }
    .into_any()
}

const RELOAD_CI: Act = Act::Post("ci");

/// `text` with the name of each check as a link to its page, where it has one.
fn linked(text: &str, checks: &[Check]) -> AnyView {
    let mut parts: Vec<AnyView> = Vec::new();
    let mut rest = text;
    for (_, name, url) in checks {
        let (Some(at), Some(url)) = (rest.find(name.as_str()), url) else {
            continue;
        };
        parts.push(rest[..at].to_owned().into_any());
        parts.push(
            ui! { <a href=url.clone() target="_blank" rel="noopener noreferrer">{name.clone()}</a> }
                .into_any(),
        );
        rest = &rest[at + name.len()..];
    }
    parts.push(rest.to_owned().into_any());
    parts.collect_view().into_any()
}

/// What to do about a block, the note of a stage sent back, or the command for a terminal.
fn steps_and_note(cx: IntentUi, s: &Value) -> AnyView {
    let kind = situation(s).map_or("", |k| k.kind);
    let steps = block_notice(&s["runner"]["block"], &text(&s["runner"]["reason"]))
        .map(|n| n.next_steps)
        .filter(|steps| !steps.is_empty())
        .map(|steps| {
            let steps = steps
                .into_iter()
                .map(|s| ui! { <li>{next_step_view(s)}</li> })
                .collect_view();
            ui! { <ol class="m-0 pl-5 list-decimal text-sm flex flex-col gap-1">{steps}</ol> }
        });
    let note = (kind == "sent_back")
        .then(|| sent_back_entry(s))
        .flatten()
        .map(|e| {
            text(if e["note"].is_string() {
                &e["note"]
            } else {
                &e["reason"]
            })
        })
        .filter(|n| !n.is_empty())
        .map(|note| {
            ui! {
                <div id="sent-back-note" class="now-part">
                    <p class="m-0 text-sm font-semibold">"Note for the session"</p>
                    <p class="m-0 text-sm whitespace-pre-wrap break-words">{note}</p>
                </div>
            }
        });
    let terminal = (kind == "decide_in_terminal").then(
        || ui! { <code class="text-sm select-all break-words">{cx.approve_command()}</code> },
    );
    ui! { {steps}{note}{terminal} }.into_any()
}

/// One next step: a link when a page helps, else its text.
pub fn next_step_view(step: NextStep) -> AnyView {
    match step.href {
        Some(href) => ui! { <a href=href>{step.label}</a> }.into_any(),
        None => ui! { <span>{step.label}</span> }.into_any(),
    }
}

/// What the decision is about and what speaks against it. It is outside the forms, so it stays
/// in view while a reason is written.
fn facts(cx: IntentUi, s: &Value) -> AnyView {
    let kind = situation(s).map_or("", |k| k.kind);
    // Only a merged PR with failing CI leads over an extension error; an unknown kind shows it too.
    let extensions = (kind != "extensions_invalid" && !finished(s))
        .then(|| s["extension_error"].as_str())
        .flatten()
        .map(|e| ui! { <div role="alert" class="callout err break-words">{format!("Extensions: {e}")}</div> });
    let follow_up = if kind == "ci_failed_after_merge" {
        follow_up_result(cx, s)
    } else {
        follow_up_callout(cx, s)
    };
    let release = deploy_waits(s)
        .then(|| s["release_decision"].as_str())
        .flatten()
        .map(|d| {
            let class = match d {
                "ready" => "badge ok",
                "ready-with-risks" => "badge warn",
                _ => "badge err",
            };
            ui! { <span>"Release decision "<span class=class>{d.to_owned()}</span></span> }
        });
    let ci = ci_line(s).map(|(text, checks, failed)| {
        let class = if failed {
            "m-0 text-sm err"
        } else {
            "m-0 text-sm"
        };
        ui! { <p class=class>{linked(&text, &checks)}</p> }
    });
    let risks = gate_risks(s);
    let overriding = (!risks.is_empty()).then(|| {
        let text = format!(
            "Approving overrides: {}. A reason is required and recorded with the decision.",
            risks.join(", ")
        );
        ui! { <p class="m-0 text-sm text-warn">{text}</p> }
    });
    let decides = decision_row(s)
        .is_some_and(|r| matches!(r["stage"].as_str(), Some("build" | "test" | "deploy")));
    let uncommitted = decides
        .then(|| uncommitted_repos(&s["repos"]))
        .flatten()
        .map(|list| {
            ui! { <p class="m-0 text-sm text-warn">{format!("{list}. Approving is refused until they are committed or removed.")}</p> }
        });
    ui! {
        {decision_row(s).map(|row| binding(&row, release.into_any()))}
        {extensions}{follow_up}{ci}{overriding}{uncommitted}
    }
    .into_any()
}

/// Which revision of which file the decision is about, and who decides.
fn binding(row: &Value, release: AnyView) -> AnyView {
    let policy = if row["policy"] == "delegated" {
        "delegated, handed to you: the loop's review made no decision"
    } else {
        "human"
    };
    let revision = row["revision"].as_str().filter(|r| !r.is_empty());
    let about = match revision {
        Some(r) => {
            let file = file_name(row["artifact"].as_str().unwrap_or("")).to_owned();
            ui! {
                "Your decision is bound to revision "<span class="font-mono" title=r.to_owned()>{short(Some(r))}</span>
                " of "<span class="font-mono">{file}</span>" (gate policy "<b>{policy}</b>
                "). If the file changes first, the decision is refused and you reload."
            }
            .into_any()
        }
        None => ui! { "Gate policy "<b>{policy}</b>". "{NO_REVISION} }.into_any(),
    };
    ui! { <p id="binding" class="m-0 text-xs text-muted">{release}" "{about}</p> }.into_any()
}

/// The refresh while CI runs, a revision that changed, and what went wrong.
#[component]
fn Notices(cx: IntentUi) -> impl IntoView {
    let refreshing = Memo::new(move |_| cx.intent.with(refreshes));
    let refresh = move || {
        refreshing.get().then(|| {
            let text = if cx.has_decision_draft() {
                "Refresh paused: a reason is written"
            } else {
                "This page refreshes every 30 s while no reason is written."
            };
            ui! { <p id="refresh" class="m-0 text-xs text-muted">{text}</p> }
        })
    };
    let no_report = move || {
        cx.page
            .with(|p| matches!(p.as_ref().map(|p| &p.report), Some(Some(Err(_)))))
    };
    let changed = move || {
        let (text, label, asks) = match cx.review.get() {
            Review::Current => return None,
            Review::Locked if no_report() => (
                "The report could not be loaded, so nothing can be decided yet.",
                "Reload to review",
                true,
            ),
            Review::Locked => (super::client::STALE, "Reload to review", true),
            Review::Changed => (
                "The artifact changed. Your text is kept. Review the new revision before you send it.",
                "Review new revision",
                false,
            ),
        };
        let click = move |_| {
            if asks {
                cx.load(true);
            } else {
                cx.review_new_revision();
            }
        };
        Some(ui! {
            <div id="stale" role="alert" class="callout err flex-wrap items-center">
                <span class="flex-1">{text}</span>
                <button type="button" class="btn" on:click=click>{label}</button>
            </div>
        })
    };
    ui! {
        {refresh}
        {changed}
        {move || cx.not_refreshed.get().map(|e| ui! { <p id="not-refreshed" class="m-0 text-sm err" role="alert">{e}</p> })}
        <p class="m-0 text-sm err empty:hidden" role="alert">{move || cx.msg.get()}</p>
    }
    .into_any()
}

/// The page reads the intent again now and then: a Deploy decision waits and its CI still runs.
pub fn refreshes(s: &Value) -> bool {
    deploy_waits(s) && ci_rollup(&s["repos"]) == "pending"
}

/// The buttons, or the open form in their place; the questions of a session above both.
#[component]
fn Controls(cx: IntentUi) -> impl IntoView {
    let leads = Memo::new(move |_| cx.intent.with(questions_lead));
    let shown = Memo::new(move |_| {
        let form = cx.form.get();
        let asks = form == Some(Form::Answer) || (form.is_none() && leads.get());
        (form, asks)
    });
    move || {
        let (form, asks) = shown.get();
        let questions = asks.then(|| ui! { <Questions cx/> });
        let below = match form {
            Some(form) => ui! { <FormPanel cx form/> }.into_any(),
            None => ui! { <ButtonRow cx/> }.into_any(),
        };
        if asks {
            ui! { <div id="answer" class="now-part">{questions}{below}</div> }.into_any()
        } else {
            below
        }
    }
}

/// At most one primary button, the next actions beside it and the rest in the menu.
#[component]
fn ButtonRow(cx: IntentUi) -> impl IntoView {
    let all = Memo::new(move |_| cx.intent.with(actions));
    let off = move |a: &Action| {
        let decides = matches!(a.act, Act::Approve) || matches!(a.act, Act::Open(f) if f.decides());
        let done = a.act == Act::FollowUp && cx.followed.with(Option::is_some);
        a.disabled || done || cx.busy.get() || (decides && cx.review.get() != Review::Current)
    };
    let button = move |a: Action, primary: bool| {
        let (act, label) = (a.act, a.label.clone());
        if act == Act::OpenExtensions {
            return ui! { <NavLink class="btn btn-primary" href="/board/extensions">{label}</NavLink> }
                .into_any();
        }
        let class = match act {
            _ if primary => "btn btn-primary",
            Act::Open(Form::Reject) => "btn btn-danger",
            _ => "btn",
        };
        let key = match act {
            Act::Approve => Some("A"),
            Act::Open(Form::Reject) => Some("R"),
            _ => None,
        };
        let title = key
            .map(|k| format!("Shortcut: {k}"))
            .or(a.hint.filter(|_| a.disabled).map(str::to_owned));
        ui! {
            <button type="button" id=act_id(act) class=class title=title aria-keyshortcuts=key disabled=move || off(&a)
                on:click=move |_| cx.run(act)>{label}</button>
        }
        .into_any()
    };
    let items = Signal::derive(move || {
        let menu = all.with(|a| a.menu.clone());
        menu.into_iter()
            .map(|a| {
                let act = a.act;
                let item = MenuItem::new(a.label.clone(), move || cx.run(act)).disabled(off(&a));
                match a.hint {
                    Some(hint) => item.hint(hint),
                    None => item,
                }
            })
            .collect::<Vec<_>>()
    });
    let saved = move || {
        (cx.intent.with(questions_lead)).then(
            || ui! { <span class="text-xs text-muted">"Saved to answers.md; the next session reads it."</span> },
        )
    };
    ui! {
        <div class="acts">
            {move || all.with(|a| a.primary.clone()).map(|a| button(a, true))}
            {move || all.with(|a| a.visible.clone()).into_iter().map(|a| button(a, false)).collect_view()}
            <Menu id=MORE_ID items/>
            {saved}
        </div>
    }
    .into_any()
}

/// One form: what it does, its text, Cancel and the button that sends. Only one is open.
#[component]
fn FormPanel(cx: IntentUi, form: Form) -> impl IntoView {
    let back = matches!(form, Form::Back | Form::BackCi);
    let (label, placeholder, max_length) = match form {
        Form::Note => ("Reason", "Optional: recorded with the approval", 2000),
        Form::Override => ("Reason", "Required: why approve over the risks above", 2000),
        Form::Reject => ("Reason", "Required to reject", 2000),
        Form::Back | Form::BackCi => (
            "What should change",
            "Required: the stage's agent reads this",
            2000,
        ),
        Form::Reply => ("Reply", "What the next session should do", 8000),
        Form::Answer => ("Note for the session · optional", "", 8000),
    };
    let intro = move || {
        // The note comes from GitHub, so it is not there at once.
        if form == Form::BackCi && cx.draft(form).with(|d| d.trim().is_empty()) {
            return if cx.msg.with(String::is_empty) {
                "Reading the CI failure…"
            } else {
                ""
            };
        }
        cx.intent.with(|s| match form {
            Form::Reject => "The reason is recorded and the stage's agent reads it.",
            Form::BackCi => "The CI failure is in the reason. Edit it if needed. The chosen stage and every stage after it run again.",
            Form::Back if pending_questions(s).is_some() => "Use this instead of answering: the session's questions are closed and the chosen stage runs again with your reason.",
            Form::Back if s["runner"]["state"] == "paused" => "The chosen stage and every stage after it run again with your reason, once you press Resume.",
            Form::Back => "The chosen stage and every stage after it run again with your reason.",
            Form::Reply => "The session stopped without reporting or asking. Read its last message in the Run log, then tell the next session what to do; sending queues the stage again. Saved to answers.md.",
            _ => "",
        })
    };
    let send = move || {
        cx.intent.with(|s| {
            let revision = short(bound_revision(s).as_deref());
            match form {
                Form::Note | Form::Override if gate_risks(s).is_empty() => {
                    format!("Approve {revision}")
                }
                Form::Note | Form::Override => format!("Approve {revision} anyway"),
                Form::Reject => "Reject".to_owned(),
                Form::Back | Form::BackCi => {
                    format!("Go back to {}", capitalised(&cx.back_to.get()))
                }
                Form::Reply => "Send reply and continue".to_owned(),
                Form::Answer => "Send answers and continue".to_owned(),
            }
        })
    };
    let class = if form == Form::Reject {
        "btn btn-danger"
    } else {
        "btn btn-primary"
    };
    let id = match form {
        Form::Reply => Some("answer"),
        _ if back => Some("go-back"),
        _ => None,
    };
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        // The editor needs Escape for itself (Vim); the select closes its list with it.
        if ev.key() == "Escape" && !ev.default_prevented() && !in_editor(&ev) {
            ev.prevent_default();
            cx.cancel();
        }
    };
    ui! {
        <div id=id class="now-part" on:keydown=on_key>
            <p class="m-0 text-sm text-muted empty:hidden">{intro}</p>
            <MarkdownEditor label value=cx.draft(form) id=editor_id(form) rows=3 max_length placeholder/>
            <div class="acts justify-end">
                <button type="button" class="btn btn-ghost" on:click=move |_| cx.cancel()>"Cancel"</button>
                {back.then(|| ui! { <BackTo cx/> })}
                <button type="button" class=class disabled=move || !cx.may_send(form) on:click=move |_| cx.send(form)>{send}</button>
            </div>
        </div>
    }
    .into_any()
}

#[cfg(feature = "hydrate")]
fn in_editor(ev: &leptos::ev::KeyboardEvent) -> bool {
    super::palette::in_editable(ev)
        && super::client::active_element()
            .is_some_and(|el| el.closest(".ed").ok().flatten().is_some())
}

#[cfg(not(feature = "hydrate"))]
fn in_editor(_: &leptos::ev::KeyboardEvent) -> bool {
    false
}

/// Which earlier stage runs again.
#[component]
fn BackTo(cx: IntentUi) -> impl IntoView {
    let stage = Memo::new(move |_| cx.intent.with(|s| text(&s["stage"])));
    let options = move || {
        earlier_stages(&stage.get())
            .into_iter()
            .map(|v| ui! { <option value=v selected=move || cx.back_to.get() == v>{v}</option> })
            .collect_view()
    };
    ui! {
        <label class="text-sm text-muted" for="back-to">"Back to"</label>
        <select id="back-to" class="text-sm" prop:value=move || cx.back_to.get() on:change=move |ev| cx.back_to.set(event_target_value(&ev))>{options}</select>
    }
}

/// The session's questions as a survey. The answers are kept in the page's state, so a reload or
/// another form does not lose them.
#[component]
fn Questions(cx: IntentUi) -> impl IntoView {
    let asked = Memo::new(move |_| cx.intent.with(pending_questions));
    move || {
        let asked = asked.get()?;
        let context = text(&asked["context"]);
        let fields = rows_of(&asked["questions"])
            .iter()
            .map(|q| question(cx, q))
            .collect_view();
        Some(ui! {
            {(!context.is_empty()).then(|| ui! { <p class="m-0 text-sm whitespace-pre-wrap">{context}</p> })}
            {fields}
        })
    }
}

fn question(cx: IntentUi, q: &Value) -> AnyView {
    let id = StoredValue::new(text(&q["id"]));
    let multi = q["multi"] == true;
    let kind = if multi { "checkbox" } else { "radio" };
    let given = move || cx.answers.with(|a| a.get(&id.get_value()).cloned());
    let given = move || given().unwrap_or_default();
    let options = rows_of(&q["options"])
        .iter()
        .map(|o| {
            let o = text(o);
            let (shown, name) = (o.clone(), format!("ask-{}", id.get_value()));
            let value = StoredValue::new(o);
            let on_change = move |ev| {
                let on = event_target_checked(&ev);
                cx.answer(id.get_value(), move |(choices, _)| {
                    let value = value.get_value();
                    choices.retain(|c| multi && *c != value);
                    if on {
                        choices.push(value);
                    }
                });
            };
            ui! {
                <label class="flex items-center gap-2 text-sm">
                    <input type=kind name=name prop:checked=move || given().0.contains(&value.get_value()) on:change=on_change/>
                    <span>{shown}</span>
                </label>
            }
        })
        .collect_view();
    let free = (q["other"] != false).then(|| {
        let hint = if rows_of(&q["options"]).is_empty() {
            "Your answer"
        } else {
            "Or write your own answer"
        };
        let on_input = move |ev| {
            let own = event_target_value(&ev);
            cx.answer(id.get_value(), move |(_, text)| *text = own);
        };
        ui! { <input type="text" maxlength="2000" placeholder=hint aria-label=hint prop:value=move || given().1 on:input=on_input/> }
    });
    ui! {
        <fieldset class="flex flex-col gap-1.5 m-0 p-0 border-0">
            <legend class="text-sm font-semibold mb-1">{text(&q["text"])}</legend>
            {options}
            {free}
        </fieldset>
    }
    .into_any()
}

/// A merged PR whose CI fails, while another state leads: what is broken and a follow-up intent
/// in the same task, seeded with the CI failure (`ci-failure.md`, read by Plan).
fn follow_up_callout(cx: IntentUi, s: &Value) -> Option<AnyView> {
    let broken = merged_failing(&s["repos"]);
    let from_deploy_on = matches!(
        s["stage"].as_str(),
        Some("deploy" | "maintain" | "done" | "closed")
    );
    if broken.is_empty() || !from_deploy_on {
        return None;
    }
    let checks = ci_checks(&Value::Array(broken), "failed");
    let title = merged_failing_text(&s["repos"], &checks);
    let label = if s["task"].is_string() {
        "Start follow-up intent"
    } else {
        "Copy command"
    };
    Some(
        ui! {
            <div id="follow-up" role="alert" class="callout err flex-col">
                <b>{linked(&title, &checks)}</b>
                <span>{FOLLOW_UP_WHY}</span>
                {follow_up_result(cx, s)}
                <button type="button" id=act_id(Act::FollowUp) class="btn btn-sm" disabled=move || cx.busy.get() || cx.followed.get().is_some()
                    on:click=move |_| cx.run(Act::FollowUp)>{label}</button>
            </div>
        }
        .into_any(),
    )
}

/// The command to copy when there is no task, or the intent that was started.
fn follow_up_result(cx: IntentUi, s: &Value) -> Option<AnyView> {
    if !s["task"].is_string() {
        return Some(
            ui! { <p class="m-0 text-sm">"Start a follow-up: "<code class="select-all break-words">{cx.follow_up_command()}</code></p> }
                .into_any(),
        );
    }
    let started = move || {
        cx.followed.get().map(|id| {
            let href = format!("/board/intent/{id}");
            ui! { <span class="text-sm">"Started "<NavLink href>{id}</NavLink></span> }
        })
    };
    Some(started.into_any())
}

/// What the runner recorded about a stop: counts, and its own words.
fn technical_detail(s: &Value) -> Option<(Vec<String>, String)> {
    let reason = text(&s["runner"]["reason"]);
    let facts = block_notice(&s["runner"]["block"], &reason).map_or(Vec::new(), |n| n.facts);
    (!finished(s) && !(facts.is_empty() && reason.is_empty())).then_some((facts, reason))
}

#[component]
fn TechnicalDetail(facts: Vec<String>, reason: String) -> impl IntoView {
    let facts = facts
        .into_iter()
        .map(|f| ui! { <li>{f}</li> })
        .collect_view();
    let raw = (!reason.is_empty()).then(|| {
        let copy = reason.clone();
        ui! {
            <div class="flex items-start gap-2">
                <code class="text-xs select-all flex-1 min-w-0 whitespace-pre-wrap break-words">{reason}</code>
                <button type="button" class="btn btn-sm btn-ghost" on:click=move |_| copy_text(&copy)>"Copy"</button>
            </div>
        }
    });
    ui! {
        <details class="fold">
            <summary>"Technical detail"</summary>
            <ul class="m-0 pl-5 text-sm">{facts}</ul>
            {raw}
        </details>
    }
}

/// Who removed the intent from Monitor, and when.
fn removed(s: &Value) -> Option<AnyView> {
    let day = local(s["removal"]["at"].as_str()?)
        .chars()
        .take(10)
        .collect::<String>();
    let by = text(&s["removal"]["by"]);
    Some(
        ui! { <p id="removal" class="m-0 text-sm text-muted">{format!("Removed from Monitor by {by} on {day}. Its worktrees were deleted.")}</p> }
            .into_any(),
    )
}

/// Intents as `GET /api/intents/<id>` answers, for the tests of the page and of its rules.
#[cfg(all(test, feature = "ssr"))]
pub(super) mod samples {
    use dtech_aidlc_core::situation;
    use serde_json::{json, Value};

    /// Joined here: app sources may hold no remote URL (`app_sources_are_csp_safe`).
    pub(in crate::app) fn pr(state: &str) -> Value {
        let url = ["https", "//github.com/o/api/pull/12"].join(":");
        json!({"number": 12, "state": state, "url": url})
    }

    pub(in crate::app) fn repo(pr: Value, ci: Value) -> Value {
        json!({"name": "api", "pr": pr, "ci": ci, "pr_error": null, "ahead": 2, "unpushed": 0,
            "failed": [], "pending": [], "checked_at": "2026-12-21T14:02:00Z"})
    }

    /// An intent as `GET /api/intents/<id>` answers, with its situation.
    pub(in crate::app) fn intent(stage: &str, status: &str, runner: Value, repo: Value) -> Value {
        json!({"id": "add-login", "title": "Add login", "stage": stage, "task": "t-0012",
            "stages": [{"stage": stage, "status": status, "policy": "human", "artifact": "-",
                "revision": "fnv1a64:a1b2c3d4e5f6"}],
            "runner": runner, "repos": [repo], "history": [], "ask": null, "extension_error": null})
    }

    pub(in crate::app) fn run(state: &str) -> Value {
        json!({"state": state, "stage": "build", "elapsed_ms": 720000, "reason": null, "block": null})
    }

    pub(in crate::app) fn block(kind: &str) -> Value {
        json!({"state": "blocked", "stage": "deploy", "reason": "raw reason", "block": {
            "kind": kind, "stage": "build", "timeout": "30m", "count": 1, "retries": 0, "spawns": 1,
            "last_at": "2026-12-21T14:02:00Z", "log": "runs/build-1.log", "repo": "api", "message": "no route"}})
    }

    pub(in crate::app) fn set(mut v: Value, key: &str, to: Value) -> Value {
        v[key] = to;
        v
    }

    /// With the situation the server adds.
    pub(in crate::app) fn placed(mut v: Value) -> Value {
        situation::attach(&mut v);
        v
    }

    /// One intent per kind and a part of what its panel must say.
    pub(in crate::app) fn every_kind() -> Vec<(&'static str, Value, &'static str)> {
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
                "Waiting for CI: api: test (macos).",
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
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::samples::*;
    use super::*;
    use crate::app::format::{Form::*, SITUATIONS};
    use crate::app::{render, Mode};
    use dtech_aidlc_core::situation;
    use serde_json::json;

    fn html_of(s: Value) -> String {
        html_with(s, |_| ())
    }

    /// The panel after `then` changed the page's state.
    fn html_with(s: Value, then: impl FnOnce(IntentUi) + Send + 'static) -> String {
        let s = placed(s);
        render(Mode::Hub, move || {
            provide_context(leptos_router::location::RequestUrl::new("/board/intent/x"));
            let cx = IntentUi::of(s);
            then(cx);
            ui! { <leptos_router::components::Router><StatusPanel cx/></leptos_router::components::Router> }
        })
    }

    fn html_with_form(s: Value, form: Form) -> String {
        html_with(s, move |cx| cx.form.set(Some(form)))
    }

    /// The opening tag of the button whose text starts with `label`.
    fn button<'a>(html: &'a str, label: &str) -> Option<&'a str> {
        html.split("<button").skip(1).find_map(|b| {
            let end = b.find('>')?;
            b[end + 1..]
                .trim_start_matches("<!>")
                .starts_with(label)
                .then_some(&b[..end])
        })
    }

    /// The gate of `stage` with this repo, waiting for a person.
    fn gate(stage: &str, r: Value) -> Value {
        intent(stage, "ready", run("awaiting_approval"), r)
    }

    fn open_pr(ci: &str) -> Value {
        let mut r = repo(pr("open"), json!(ci));
        let key = if ci == "pending" { "pending" } else { "failed" };
        if ci != "pass" {
            let url = ["https", "//github.com/o/api/actions/runs/1"].join(":");
            r[key] = json!([{"name": "lint", "url": url}]);
        }
        r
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

    /// AC5, AC3: every kind has one panel with its text, and the primary button of the spec or
    /// none.
    #[test]
    fn status_panel_every_kind_has_at_most_one_primary_button() {
        let cases = every_kind();
        let kinds: Vec<&str> = cases.iter().map(|c| c.0).collect();
        assert_eq!(kinds, SITUATIONS.map(|s| s.kind));
        for ((kind, s, said), known) in cases.into_iter().zip(&SITUATIONS) {
            let mut seen = s.clone();
            situation::attach(&mut seen);
            assert_eq!(seen["situation"]["kind"], kind);
            let html = html_of(s);
            assert_eq!(html.matches("id=\"status\"").count(), 1, "{kind}");
            assert!(plain(&html).contains(said), "{kind}: {said}: {html}");
            assert!(
                html.contains(&format!(">{}</h2>", capitalised(known.board))),
                "{kind}"
            );
            let buttons = primaries(&html);
            assert_eq!(
                buttons.len(),
                usize::from(known.primary.is_some()),
                "{kind}: {buttons:?}"
            );
            if let Some((_, label)) = known.primary {
                assert!(buttons[0].starts_with(label), "{kind}: {buttons:?}");
            }
        }
    }

    /// The text of the page without its tags.
    fn plain(html: &str) -> String {
        html.split('<')
            .filter_map(|p| p.split_once('>').map(|(_, text)| text))
            .collect()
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

    /// CI fails and no decision waits here: the way back to Build leads.
    #[test]
    fn ci_failed_without_a_decision_still_goes_back() {
        let (_, mut s, _) = every_kind().remove(19);
        s["stages"][0]["policy"] = json!("delegated");
        let html = html_of(s.clone());
        assert!(!html.contains("id=\"decision\""), "{html}");
        assert!(!html.contains("Approving now ships"), "{html}");
        assert_eq!(primaries(&html), ["Back to Build with the CI failure…"]);
        assert!(html_with_form(s, BackCi).contains("id=\"go-back\""));
    }

    /// An approval over a risk keeps the one primary button, and asks for the reason first.
    #[test]
    fn waiting_approval_over_a_risk_stays_primary() {
        let mut r = repo(pr("open"), json!("pass"));
        r["unpushed"] = json!(1);
        let s = gate("deploy", r);
        let html = html_of(s.clone());
        assert_eq!(primaries(&html), ["Approve anyway…"]);
        assert!(html.contains("commits not pushed"), "{html}");
        let html = html_with_form(s, Override);
        assert_eq!(primaries(&html), ["Approve a1b2c3d4e5 anyway"]);
        assert!(
            html.contains("Required: why approve over the risks above"),
            "{html}"
        );
    }

    /// The reply opens on demand, and a kind this page does not know shows the raw state.
    #[test]
    fn blocked_reply_opens_on_demand_and_unknown_kind_is_raw() {
        let blocked = intent("build", "pending", block("session_exit"), json!({}));
        let html = html_of(blocked.clone());
        assert!(button(&html, "Reply…").is_some() && !html.contains("id=\"answer\""));
        let html = html_with_form(blocked, Reply);
        assert!(html.contains("id=\"answer\"") && html.contains("id=\"answer-note\""));
        assert_eq!(primaries(&html), ["Send reply and continue"]);

        let html = render(Mode::Hub, move || {
            let s = set(
                intent("build", "pending", run("new-state"), json!({})),
                "situation",
                json!({"kind": "from_the_future"}),
            );
            ui! { <StatusPanel cx=IntentUi::of(s)/> }
        });
        assert!(html.contains("Stage build, status pending."), "{html}");
    }

    /// The CI is reloadable on every Deploy with repos, once, and says when it was read.
    #[test]
    fn deploy_shows_when_ci_was_read_and_reloads_it() {
        for (kind, s, _) in every_kind() {
            let deploy = s["stage"] == "deploy";
            let html = html_of(s);
            let n = html.matches(">Reload CI</button>").count();
            assert_eq!(n, usize::from(deploy), "{kind}");
            let checked = format!("Checked {}", local("2026-12-21T14:02:00Z"));
            assert_eq!(html.contains(&checked), deploy, "{kind}: {html}");
        }
    }

    /// The decision is bound to the revision on the page, and its buttons say what they do.
    #[test]
    fn gate_panel_with_revision_binds_it_and_names_the_keys() {
        let mut s = gate("deploy", open_pr("pass"));
        s["stages"][0]["artifact"] = json!(".dtech-aidlc/intents/x/review.md");
        s["release_decision"] = json!("ready");
        let html = html_of(s);
        let text = plain(&html);
        assert!(html.contains("id=\"decision\""), "{html}");
        assert!(
            text.contains("bound to revision a1b2c3d4e5 of review.md (gate policy human)"),
            "{text}"
        );
        assert!(text.contains("Release decision ready"), "{text}");
        assert!(text.contains("CI passed on every PR."), "{text}");
        assert!(!text.contains("Approving overrides"), "{text}");
        for (label, key) in [("Approve a1b2c3d4e5", "A"), ("Reject…", "R")] {
            let tag = button(&html, label).expect(label);
            assert!(tag.contains(&format!("Shortcut: {key}")), "{tag}");
            assert!(!tag.contains("disabled"), "{tag}");
        }
        assert_eq!(primaries(&html), ["Approve a1b2c3d4e5"]);
        assert!(button(&html, "Add a note…").is_some(), "{html}");
    }

    /// AC7: a reason editor answers no ex command, so no `:w` can decide a gate.
    #[test]
    fn gate_reason_editor_has_no_ex() {
        for form in [Note, Override, Reject, Back] {
            let html = html_with_form(gate("test", open_pr("pass")), form);
            assert!(html.contains("data-ex=\"\""), "{form:?}: {html}");
        }
        let html = html_with_form(gate("test", open_pr("pass")), Reject);
        assert!(html.contains("id=\"gate-reason\""), "{html}");
    }

    /// A Deploy gate whose CI fails: the failing check is linked once, there is one way back to
    /// Build, and approving is over the risks.
    #[test]
    fn gate_panel_deploy_ci_fail_offers_back_and_override() {
        let mut s = gate("deploy", open_pr("fail"));
        s["release_decision"] = json!("not-ready");
        let html = html_of(s.clone());
        let text = plain(&html);
        for part in [
            "CI failed on api #12: lint.",
            "Approving now ships a failing build.",
            "Release decision not-ready",
            "Approving overrides: CI failing, release decision not-ready.",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert_eq!(html.matches("actions/runs/1").count(), 1, "{html}");
        assert_eq!(primaries(&html), ["Back to Build with the CI failure…"]);
        assert!(button(&html, "Approve anyway…").is_some(), "{html}");
        assert!(button(&html, "Go back…").is_none(), "{html}");
        let html = html_with_form(s, BackCi);
        for stage in ["test", "build", "design", "plan"] {
            assert!(
                html.contains(&format!(">{stage}</option>")),
                "{stage}: {html}"
            );
        }
        assert!(!html.contains(">maintain</option>"), "{html}");
        assert!(
            plain(&html).contains("Approving overrides"),
            "stays with the form"
        );
    }

    #[test]
    fn gate_panel_deploy_ci_pending_says_what_runs_and_when_it_refreshes() {
        let html = html_of(gate("deploy", open_pr("pending")));
        let text = plain(&html);
        assert!(text.contains("Waiting for CI: api: lint."), "{text}");
        assert!(text.contains("refreshes every 30 s"), "{text}");
        assert_eq!(primaries(&html), ["Reload CI"]);
        assert!(button(&html, "Approve anyway…").is_some(), "{html}");
        // A draft in a closed form pauses it too.
        let html = html_with(gate("deploy", open_pr("pending")), |cx| {
            cx.draft(Reject).set("not yet".to_owned())
        });
        assert!(
            html.contains("Refresh paused: a reason is written"),
            "{html}"
        );
    }

    #[test]
    fn gate_panel_without_revision_disables_every_decision() {
        let mut s = gate("deploy", open_pr("pass"));
        s["stages"][0]["revision"] = Value::Null;
        let html = html_of(s.clone());
        for label in ["Approve", "Add a note…", "Go back…", "Reject…"] {
            let tag = button(&html, label).expect(label);
            assert!(tag.contains("disabled"), "{label}: {html}");
        }
        assert!(html.contains("No reported revision yet."), "{html}");
        for (form, send) in [(Note, "Approve"), (Reject, "Reject"), (Back, "Go back to")] {
            let html = html_with_form(s.clone(), form);
            assert!(
                button(&html, send).expect(send).contains("disabled"),
                "{html}"
            );
        }
    }

    /// AC13: a refused or a changed revision disables what decides, and says what to do.
    #[test]
    fn gate_panel_locked_or_changed_disables_every_decision() {
        for (review, says) in [
            (Review::Locked, "Reload to review"),
            (Review::Changed, "Review new revision"),
        ] {
            let html = html_with(gate("test", open_pr("pass")), move |cx| {
                cx.review.set(review)
            });
            assert!(html.contains(&format!(">{says}</button>")), "{html}");
            for label in ["Approve a1b2", "Go back…", "Reject…"] {
                let tag = button(&html, label).expect(label);
                assert!(tag.contains("disabled"), "{review:?} {label}: {html}");
            }
            let html = html_with(gate("test", open_pr("pass")), move |cx| {
                cx.review.set(review);
                cx.form.set(Some(Reject));
                cx.draft(Reject).set("why".to_owned());
            });
            let send = html.rsplit("<button").find(|b| b.contains(">Reject"));
            assert!(
                send.expect("send").contains("disabled"),
                "{review:?}: {html}"
            );
        }
    }

    /// AC9, AC10: the same facts about the repo mean something only at Deploy.
    #[test]
    fn deploy_only_parts_are_absent_at_build_and_test_gates() {
        let mut unshipped = repo(Value::Null, Value::Null);
        unshipped["unpushed"] = json!(2);
        let deploy_only = [
            "Approving overrides",
            "Release decision",
            "Approving now ships",
            "CI passed on every PR",
            "CI is still running",
            "Back to Build",
            "Reload CI",
            "refreshes every 30 s",
        ];
        for r in [
            unshipped,
            open_pr("fail"),
            open_pr("pending"),
            open_pr("pass"),
        ] {
            for stage in ["build", "test"] {
                let s = set(
                    gate(stage, r.clone()),
                    "release_decision",
                    json!("not-ready"),
                );
                let html = html_of(s);
                let text = plain(&html);
                for part in deploy_only {
                    assert!(!text.contains(part), "{stage} {part}: {text}");
                }
                assert_eq!(primaries(&html), ["Approve a1b2c3d4e5"], "{stage}");
                assert!(button(&html, "Add a note…").is_some(), "{html}");
            }
            let s = set(gate("deploy", r), "release_decision", json!("not-ready"));
            let text = plain(&html_of(s));
            for part in ["Approving overrides", "Release decision", "Reload CI"] {
                assert!(text.contains(part), "deploy {part}: {text}");
            }
        }
    }

    /// AC31: a paused gate shows its decision, and only Resume is primary.
    #[test]
    fn waiting_decision_under_another_lead_is_visible_and_not_primary() {
        let gates = [
            ("Resume", run("paused"), Value::Null),
            ("Retry push", block("push_failed"), Value::Null),
            (
                "Open Extensions",
                run("awaiting_approval"),
                json!("two headings"),
            ),
        ];
        for (lead, runner, error) in gates {
            let s = intent("deploy", "ready", runner, open_pr("pass"));
            let html = html_of(set(s, "extension_error", error));
            assert_eq!(primaries(&html), [lead]);
            assert!(
                plain(&html).contains("bound to revision a1b2c3d4e5"),
                "{html}"
            );
            for label in ["Approve a1b2c3d4e5", "Go back…", "Reject…"] {
                let tag = button(&html, label).expect(label);
                assert!(
                    !tag.contains("btn-primary") && !tag.contains("disabled"),
                    "{tag}"
                );
            }
        }
    }

    /// AC26: a warning before the click, also above an open form.
    #[test]
    fn uncommitted_warning_only_at_build_test_deploy_and_kept_with_a_form_open() {
        const WARNING: &str =
            "web: 2 uncommitted files. Approving is refused until they are committed or removed.";
        let dirty = |stage: &str| {
            let r = json!({"name": "web", "uncommitted": 2, "ahead": 1, "unpushed": 0});
            gate(stage, r)
        };
        for (stage, warns) in [
            ("plan", false),
            ("design", false),
            ("build", true),
            ("test", true),
            ("deploy", true),
        ] {
            assert_eq!(html_of(dirty(stage)).contains(WARNING), warns, "{stage}");
            let html = html_with_form(dirty(stage), Reject);
            assert_eq!(html.contains(WARNING), warns, "{stage}, form open");
        }
        let running = set(dirty("build"), "runner", run("running"));
        assert!(!html_of(running).contains("Approving is refused"));
    }

    /// AC29: a merged PR with failing CI leads over an extension error, which is then an alert.
    #[test]
    fn extension_error_is_an_alert_when_another_state_leads() {
        let (_, s, _) = every_kind().remove(2);
        let html = html_of(set(s, "extension_error", json!("two headings")));
        assert_eq!(primaries(&html), ["Start follow-up intent"]);
        let at = html.find("Extensions: two headings").expect("error");
        let tag = &html[html[..at].rfind('<').unwrap()..at];
        assert!(tag.contains("role=\"alert\""), "{tag}");
        // When it leads itself, it is the reason and not said twice.
        let (_, s, _) = every_kind().remove(5);
        assert_eq!(html_of(s).matches("two headings").count(), 1);
    }

    /// AC29: the follow-up stays offered on a closed intent, and is not the main action.
    #[test]
    fn follow_up_callout_is_not_primary_when_closed() {
        let mut s = every_kind().remove(1).1;
        s["repos"] = json!([open_pr("fail")]);
        s["repos"][0]["pr"] = pr("merged");
        let html = html_of(s.clone());
        let text = plain(&html);
        assert!(
            text.contains("Merged while CI fails: api #12 (lint)"),
            "{text}"
        );
        assert!(text.contains("The default branch may be broken."), "{text}");
        assert!(html.contains("actions/runs/1"), "{html}");
        assert!(primaries(&html).is_empty(), "{html}");
        assert!(button(&html, "Start follow-up intent").is_some(), "{html}");
        let html = html_of(set(s, "task", Value::Null));
        assert!(button(&html, "Copy command").is_some(), "{html}");
        // Nothing merged yet: no callout.
        let html = html_of(gate("deploy", open_pr("fail")));
        assert!(!html.contains("id=\"follow-up\""), "{html}");
        // The same facts before Deploy do not count.
        let mut early = gate("test", open_pr("fail"));
        early["repos"][0]["pr"] = pr("merged");
        assert!(!html_of(early).contains("id=\"follow-up\""));
    }

    /// A session's questions are in view with their own primary button; the note and the way back
    /// are one click away.
    #[test]
    fn ask_panel_shows_the_survey_for_pending_questions() {
        let mut s = every_kind().remove(7).1;
        s["ask"]["questions"] = json!({"context": "No C linker here.", "answered_at": null, "questions": [
            {"id": "env", "text": "Install a toolchain?", "options": ["Yes", "No"], "multi": false, "other": false},
            {"id": "why", "text": "Anything else?", "options": [], "multi": false, "other": true}]});
        let html = html_of(s.clone());
        for part in [
            "id=\"answer\"",
            "No C linker here.",
            "type=\"radio\"",
            "name=\"ask-env\"",
            ">Install a toolchain?<",
            ">Yes<",
            "placeholder=\"Your answer\"",
            "Saved to answers.md",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
        assert_eq!(primaries(&html), ["Send answers and continue"]);
        for label in ["Add a note…", "Go back instead…"] {
            assert!(button(&html, label).is_some(), "{label}: {html}");
        }
        assert!(!html.contains("id=\"answer-note\""), "{html}");
        let html = html_with_form(s.clone(), Answer);
        assert!(html.contains("name=\"ask-env\"") && html.contains("id=\"answer-note\""));
        // Another state leads: the questions are behind their button.
        let html = html_of(set(s, "extension_error", json!("x")));
        assert!(button(&html, "Answer…").is_some(), "{html}");
        assert!(!html.contains("name=\"ask-env\""), "{html}");
    }

    #[test]
    fn go_back_says_what_happens_and_is_locked_while_running() {
        let at = |state: &str| intent("build", "pending", run(state), json!({}));
        let html = html_of(at("running"));
        let tag = button(&html, "Go back…").expect("go back");
        assert!(tag.contains("disabled"), "{tag}");
        assert!(html.contains("Pause it first"), "{html}");
        let html = html_with_form(at("paused"), Back);
        assert!(html.contains("once you press Resume"), "{html}");
        assert!(html.contains(">Go back to Design</button>"), "{html}");
        let html = html_with_form(every_kind().remove(7).1, Back);
        assert!(html.contains("Use this instead of answering"), "{html}");
        let plan = intent("plan", "pending", run("paused"), json!({}));
        assert!(button(&html_of(plan), "Go back").is_none());
    }

    /// AC6: a removed intent's page says who removed it from Monitor and when.
    #[test]
    fn status_names_who_removed_the_intent() {
        let (_, s, _) = every_kind().remove(4);
        assert!(!html_of(s.clone()).contains("Removed from Monitor"));
        let removal = json!({"by": "sam", "at": "2026-12-22T08:00:41.000Z"});
        let html = html_of(set(s, "removal", removal));
        assert!(
            html.contains("Removed from Monitor by sam on 2026-12-22. Its worktrees were deleted."),
            "{html}"
        );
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
}
