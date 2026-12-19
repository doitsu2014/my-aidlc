//! Extensions (P2d D8): `/board/extensions` in a hub (the hub layer is editable), `/extensions` in
//! Mode 1 (read-only). Extension text is project-authored and is only ever a text node. The only
//! write is `put_ext`, reachable from the hub branch only.

use super::client::{copy_text, spawn, use_session, ApiError, Session};
use super::editor::MarkdownEditor;
use super::format::short;
use super::settings::{rows_of, text};
use super::{ui, use_mode, Field, Modal, Mode, PageBar};
use leptos::prelude::*;
use serde_json::{json, Value};
use std::time::Duration;

const STALE: &str = "The hub file changed since this page loaded. Reload before saving.";
/// Live validation waits this long after the last keystroke.
const DEBOUNCE: Duration = Duration::from_millis(300);

/// The single write path: the hub layer PUT (a dry run for live validation, then Save).
async fn put_ext(
    session: Session,
    kind: &str,
    name: &str,
    content: &str,
    revision: &Value,
    dry_run: bool,
) -> Result<Value, ApiError> {
    let body = json!({"content": content, "revision": revision, "dry_run": dry_run});
    session
        .send("PUT", &format!("/api/extensions/hub/{kind}/{name}"), &body)
        .await
}

/// A readable message for a refused save: the validation errors, the stale text, the field, the
/// error code in words, or the status.
fn message(e: &ApiError) -> String {
    match e {
        ApiError::Status(status, b) => {
            let errors: Vec<String> = rows_of(&b["errors"]).iter().map(text).collect();
            if !errors.is_empty() {
                errors.join("\n")
            } else if b["error"] == "stale_revision" {
                STALE.to_owned()
            } else if let Some(f) = b["field"].as_str() {
                format!("Invalid {f}")
            } else if let Some(code) = b["error"].as_str() {
                format!("{} ({status})", code.replace('_', " "))
            } else {
                format!("Error {status}")
            }
        }
        other => other.to_string(),
    }
}

/// The page: loads the listing, then the selected item's detail.
#[component]
pub fn ExtensionsView() -> impl IntoView {
    let session = use_session();
    let reload = RwSignal::new(0);
    let selected = RwSignal::new(("template".to_owned(), "design".to_owned()));
    let saved = RwSignal::new(String::new());
    let list = LocalResource::new(move || {
        reload.track();
        async move { session.get("/api/extensions").await }
    });
    let detail = LocalResource::new(move || {
        reload.track();
        let (kind, name) = selected.get();
        async move { session.get(&format!("/api/extensions/{kind}/{name}")).await }
    });
    let page = move || {
        let (list, detail) = (list.get()?, detail.get()?);
        Some(match (list, detail) {
            (Ok(list), Ok(detail)) => {
                ui! { <ExtensionsPage list detail selected saved reload/> }.into_any()
            }
            (Err(e), _) | (_, Err(e)) => ui! { <p class="m-0 err">{e.to_string()}</p> }.into_any(),
        })
    };
    ui! {
        <main id="view-extensions">
            <PageBar title="Extensions"/>
            <div class="px-4 py-6 flex flex-col gap-6"><Suspense>{page}</Suspense></div>
        </main>
    }
}

/// The extensions page for a loaded listing and item detail.
#[component]
pub fn ExtensionsPage(
    list: Value,
    detail: Value,
    selected: RwSignal<(String, String)>,
    saved: RwSignal<String>,
    reload: RwSignal<u32>,
) -> impl IntoView {
    let session = use_session();
    let hub_mode = use_mode() == Mode::Hub;
    let repos = rows_of(&list["repos"]);
    let repo = RwSignal::new(repos.first().map(|r| text(&r["name"])).unwrap_or_default());
    let layer = RwSignal::new(if hub_mode { "hub" } else { "repo" });
    let draft = RwSignal::new(text(&detail["hub"]["text"]));
    let errors = RwSignal::new(
        rows_of(&detail["errors"])
            .iter()
            .map(text)
            .collect::<Vec<_>>(),
    );
    let preview_map = RwSignal::new(None::<Value>);
    let seq = StoredValue::new(0u32);
    let wizard_open = RwSignal::new(false);
    let (kind, name) = (text(&detail["kind"]), text(&detail["name"]));
    let hub_rev = detail["hub"]["revision"].clone();
    let standard_preview = detail["preview"].clone();
    let preview = move || {
        let m = preview_map
            .get()
            .unwrap_or_else(|| standard_preview.clone());
        let r = repo.get();
        m.get(&r).or(m.get("-")).map(text).unwrap_or_default()
    };
    let hint = {
        let (list, repos) = (list.clone(), repos.clone());
        move || {
            let r = repo.get();
            if !hub_mode {
                return format!(
                    "Mode 1 · one layer: {}:.dtech-aidlc/ · read-only here",
                    if r.is_empty() { "-" } else { &r }
                );
            }
            if layer.get() == "hub" {
                return format!(
                    "Hub layer · {}/.dtech-aidlc/ · editable here",
                    text(&list["hub"]["path"])
                );
            }
            let source = repos.iter().find(|x| x["name"] == r.as_str()).map_or_else(
                || "-".to_owned(),
                |x| {
                    format!(
                        "{}{}",
                        text(&x["source"]),
                        x["base"]
                            .as_str()
                            .map(|b| format!(" @ {}", &b[..b.len().min(7)]))
                            .unwrap_or_default()
                    )
                },
            );
            format!(
                "Repo layer · {}:.dtech-aidlc/ · read-only, read from {source}",
                if r.is_empty() { "-" } else { &r }
            )
        }
    };
    let save_hint = move || {
        if !hub_mode {
            "Mode 1 resolves the standard prompt plus the project layer only."
        } else if !errors.with(Vec::is_empty) {
            "Save is disabled while validation errors exist."
        } else {
            "Saves the hub layer · bearer token + Origin"
        }
    };
    // Live validation: a dry-run PUT 300 ms after the last keystroke; a newer one wins.
    let (k1, n1, rev1) = (kind.clone(), name.clone(), hub_rev.clone());
    let schedule = move || {
        seq.update_value(|n| *n += 1);
        let mine = seq.get_value();
        let (k, n, rev) = (k1.clone(), n1.clone(), rev1.clone());
        set_timeout(
            move || {
                if seq.get_value() != mine {
                    return;
                }
                spawn(async move {
                    let r = put_ext(session, &k, &n, &draft.get_untracked(), &rev, true).await;
                    if seq.get_value() != mine {
                        return;
                    }
                    match r {
                        Ok(b) => {
                            errors.set(rows_of(&b["errors"]).iter().map(text).collect());
                            preview_map.set(Some(b["preview"].clone()).filter(|p| !p.is_null()));
                        }
                        Err(e) => errors.set(vec![message(&e)]),
                    }
                });
            },
            DEBOUNCE,
        );
    };
    let (k2, n2, rev2) = (kind.clone(), name.clone(), hub_rev.clone());
    let save = move |()| {
        let (k, n, rev) = (k2.clone(), n2.clone(), rev2.clone());
        spawn(async move {
            match put_ext(session, &k, &n, &draft.get_untracked(), &rev, false).await {
                Ok(b) => {
                    saved.set(format!("Saved · rev {}", short(b["revision"].as_str())));
                    reload.update(|x| *x += 1);
                }
                Err(e) => errors.set(match &e {
                    ApiError::Status(_, b) if !rows_of(&b["errors"]).is_empty() => {
                        rows_of(&b["errors"]).iter().map(text).collect()
                    }
                    _ => vec![message(&e)],
                }),
            }
        });
    };

    let layer_button = move |l: &'static str, label: &'static str| {
        ui! { <button type="button" disabled={!hub_mode && l == "hub"} aria-pressed=move || (layer.get() == l).to_string() on:click=move |_| layer.set(l)>{label}</button> }
    };
    let repo_options = repos
        .iter()
        .map(|r| {
            let n = text(&r["name"]);
            let label = format!(
                "{n}{}",
                r["error"]
                    .as_str()
                    .map(|e| format!(" ({e})"))
                    .unwrap_or_default()
            );
            let n2 = n.clone();
            ui! { <option value=n selected=move || repo.get() == n2>{label}</option> }
        })
        .collect_view();
    let items = rows_of(&list["items"]);
    let group = |k: &'static str, title: &'static str| {
        let these: Vec<Value> = items.iter().filter(|i| i["kind"] == k).cloned().collect();
        let count = these.len();
        let lis = these
            .into_iter()
            .map(|it| {
                let (ik, iname) = (text(&it["kind"]), text(&it["name"]));
                let hub_on = it["hub"]["present"] == true;
                let it2 = it.clone();
                let repo_on = Signal::derive(move || it2["repos"][repo.get()]["present"] == true);
                let current = selected.with_untracked(|(sk, sn)| *sk == ik && *sn == iname);
                let pick = (ik.clone(), iname.clone());
                ui! {
                    <li>
                        <button type="button" class="side-item" aria-current=current.to_string() on:click=move |_| { saved.set(String::new()); selected.set(pick.clone()) }>
                            <span class="flex-1 min-w-0 truncate">{iname.clone()}</span>
                            {hub_mode.then(|| ui! { <span class=if hub_on { "badge ok plain" } else { "label" } title=if hub_on { "hub layer present" } else { "no hub layer" }>{if hub_on { "H" } else { "·" }}</span> })}
                            <span class=move || if repo_on.get() { "badge ok plain" } else { "label" } title=move || if repo_on.get() { "repo layer present" } else { "no repo layer" }>{move || if repo_on.get() { "R" } else { "·" }}</span>
                            {(it["conflict"] == true).then(|| ui! { <span class="badge err">"conflict"</span> })}
                        </button>
                    </li>
                }
            })
            .collect_view();
        ui! {
            <h3 class="card-title m-0">{format!("{title} ({count})")}</h3>
            <ul class="list-none m-0 p-0 flex flex-col gap-1">{lis}</ul>
        }
    };
    let col = |title: String, sub: String, body: AnyView| {
        ui! {
            <section class="card p-4 min-w-0 flex flex-col gap-2">
                <h3 class="card-title m-0">{title}</h3>
                {(!sub.is_empty()).then(|| ui! { <span class="label">{sub}</span> })}
                {body}
            </section>
        }
    };
    let pre = |t: String| {
        ui! { <pre class="m-0 overflow-auto max-h-[70vh] text-xs whitespace-pre-wrap">{t}</pre> }
            .into_any()
    };
    let hub_col = if hub_mode {
        let placeholder = if kind == "template" {
            "## Section heading\nWhat the agent must add…"
        } else {
            "Extra instruction for this agent…"
        };
        let sub = if detail["hub"].is_null() {
            "absent — type to create".to_owned()
        } else {
            format!("rev {}", short(hub_rev.as_str()))
        };
        let schedule = schedule.clone();
        // Every edit of the draft (textarea or editor) clears "Saved" and starts the dry run.
        Effect::new(move |last: Option<String>| {
            let now = draft.get();
            if last.is_some_and(|l| l != now) {
                saved.set(String::new());
                schedule();
            }
            now
        });
        let save = save.clone();
        let editor = ui! {
            <MarkdownEditor label="Hub layer text" value=draft placeholder=placeholder on_write=Callback::new(move |()| save(()))/>
        };
        col("Hub layer · editable".into(), sub, editor.into_any())
    } else {
        col(
            "Hub layer".into(),
            "not used in Mode 1".into(),
            pre("no hub layer in Mode 1".into()),
        )
    };
    let detail_repos = rows_of(&detail["repos"]);
    let repo_col = {
        let dr = detail_repos.clone();
        let sub = move || {
            let r = repo.get();
            let rev = dr
                .iter()
                .find(|x| x["name"] == r.as_str())
                .and_then(|x| {
                    x["revision"]
                        .as_str()
                        .map(|v| format!(" · rev {}", short(Some(v))))
                })
                .unwrap_or_default();
            format!("{}{rev}", if r.is_empty() { "-" } else { &r })
        };
        let dr = detail_repos.clone();
        let body = move || {
            let r = repo.get();
            let row = dr.iter().find(|x| x["name"] == r.as_str());
            row.and_then(|x| x["text"].as_str().or(x["error"].as_str()))
                .unwrap_or("absent")
                .to_owned()
        };
        let note = if hub_mode {
            "edit via commit/PR in the repo — read from base commit"
        } else {
            "edit in the repo working copy"
        };
        ui! {
            <section class="card p-4 min-w-0 flex flex-col gap-2">
                <h3 class="card-title m-0">"Repo layer · read-only"</h3>
                <span class="label">{sub}</span>
                <pre class="m-0 overflow-auto max-h-[70vh] text-xs whitespace-pre-wrap">{body}</pre>
                <span class="label">{note}</span>
            </section>
        }
    };
    let save_row = if hub_mode {
        ui! { <button type="button" class="btn-primary" disabled=move || !errors.with(Vec::is_empty) on:click=move |_| save(())>"Save hub layer"</button> }.into_any()
    } else {
        ui! { <span class="label">"read-only in Mode 1 — no hub layer to save"</span> }.into_any()
    };
    let audit = if hub_mode {
        let lines = rows_of(&list["audit"])
            .iter()
            .take(10)
            .map(|a| {
                let line = format!(
                    "{} · {}/{}/{} · rev {} · {}",
                    text(&a["at"]),
                    text(&a["layer"]),
                    text(&a["kind"]),
                    text(&a["name"]),
                    short(a["revision"].as_str()),
                    text(&a["actor"])
                );
                ui! { <li>{line}</li> }
            })
            .collect_view();
        ui! { <ol class="m-0 flex flex-col gap-1 text-xs">{lines}</ol> }.into_any()
    } else {
        ui! { <p class="m-0 label">"Mode 1 has no hub audit; repo-layer changes are tracked in the repo’s git history."</p> }.into_any()
    };
    let path = text(&detail["path"]);
    let kind_label = if kind == "agent" {
        "agent instruction"
    } else {
        "template section"
    };
    let standard_path = format!("assets/{}", path.trim_start_matches(".dtech-aidlc/"));
    let wizard_list = StoredValue::new(list.clone());
    let seeded = StoredValue::new(vec![(format!("{kind}/{name}"), detail.clone())]);
    ui! {
        <div class="flex flex-wrap gap-x-4 gap-y-2 items-center">
            <h2 class="m-0 text-base font-semibold tracking-tight">"Extensions"</h2>
            <span class="label flex-1">"Markdown layered on top of the standard prompts — never replaces them"</span>
            {if hub_mode { ui! { <button type="button" on:click=move |_| wizard_open.set(true)>"Expand wizard"</button> }.into_any() } else { ui! { <span class="label">"read-only in Mode 1"</span> }.into_any() }}
        </div>
        <div class="flex flex-wrap gap-x-4 gap-y-2 items-center">
            <div class="flex gap-1 items-center" role="group" aria-label="Layer">
                {layer_button("hub", "Hub")}{layer_button("repo", "Repo:")}
                <select aria-label="Repo for the repo layer" on:change=move |ev| { repo.set(event_target_value(&ev)); saved.set(String::new()) }>{repo_options}</select>
            </div>
            <p class="m-0 label">{hint}</p>
        </div>
        <div class="flex flex-wrap gap-4 items-start">
            <nav class="card p-4 flex flex-col gap-2" aria-label="Extension files">
                {group("agent", "Agents")}{group("template", "Templates")}
                <p class="m-0 text-xs text-muted">{if hub_mode { "H hub · R repo · · absent" } else { "R repo · · absent" }}</p>
            </nav>
            <div class="flex-1 min-w-0 flex flex-col gap-4">
                <div class="flex flex-wrap gap-2 items-center">
                    <h3 class="m-0 text-sm font-semibold">{path.clone()}</h3>
                    <span class="label">{kind_label}</span>
                </div>
                <div class="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-4">
                    {col("Standard · read-only".into(), standard_path, pre(text(&detail["standard"])))}
                    {hub_col}
                    {repo_col}
                    <section class="card p-4 min-w-0 flex flex-col gap-2">
                        <h3 class="card-title m-0">"Resolved brief"</h3>
                        <span class="label">"what claude -p receives"</span>
                        <pre class="m-0 overflow-auto max-h-[70vh] text-xs whitespace-pre-wrap">{preview}</pre>
                    </section>
                </div>
                <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
                    <section class="card p-4 flex flex-col gap-2">
                        <h3 class="card-title m-0">"Validation"</h3>
                        <ul class="m-0 flex flex-col gap-1" aria-live="polite">
                            {move || {
                                let errs = errors.get();
                                if errs.is_empty() { ui! { <li class="label">"No validation errors."</li> }.into_any() } else { errs.into_iter().map(|e| ui! { <li class="err whitespace-pre-wrap">{e}</li> }).collect_view().into_any() }
                            }}
                        </ul>
                        <div class="flex flex-wrap gap-2 items-center">{save_row}<span class="label" role="status">{move || saved.get()}</span></div>
                        <p class="m-0 label">{save_hint}</p>
                    </section>
                    <section class="card p-4 flex flex-col gap-2"><h3 class="card-title m-0">"Audit"</h3>{audit}</section>
                </div>
            </div>
        </div>
        {hub_mode.then(|| ui! {
            <Modal title="Expand wizard" open=wizard_open>
                {move || ui! { <Wizard list=wizard_list.get_value() repo=repo.get_untracked() details=seeded.get_value() open=wizard_open saved reload/> }}
            </Modal>
        })}
    }
}

const TYPES: [(&str, &str); 4] = [
    ("agent", "Agent instruction"),
    ("template", "Template section"),
    ("both", "Both"),
    ("none", "None"),
];
const EXAMPLE_AGENT: &str =
    "Explain how the design addresses the project's accessibility requirements.";
const EXAMPLE_TEMPLATE: &str = "## Accessibility considerations\nDescribe the accessibility requirements and how the design addresses them.";

/// The Expand wizard (hub only, D8), as `/dtech-aidlc-expand`. Nothing is sent before the Save
/// click; the repo layer gets a suggestion to copy and commit, never a write.
#[component]
pub fn Wizard(
    list: Value,
    repo: String,
    /// Item details already loaded, by `kind/name`.
    details: Vec<(String, Value)>,
    open: RwSignal<bool>,
    saved: RwSignal<String>,
    reload: RwSignal<u32>,
    #[prop(optional)] initial_type: Option<&'static str>,
    #[prop(optional)] initial_layer: Option<&'static str>,
) -> impl IntoView {
    let session = use_session();
    let kind = RwSignal::new(initial_type.unwrap_or("agent"));
    let layer = RwSignal::new(initial_layer.unwrap_or("hub"));
    let agent = RwSignal::new("dtech-aidlc-designer".to_owned());
    let template = RwSignal::new("design".to_owned());
    let details = RwSignal::new(details);
    let texts = RwSignal::new(Vec::<(String, String)>::new());
    let msg = RwSignal::new(String::new());
    let repo = StoredValue::new(repo);
    let names = move |k: &str| {
        rows_of(&list["items"])
            .iter()
            .filter(|i| i["kind"] == k)
            .map(|i| text(&i["name"]))
            .collect::<Vec<_>>()
    };
    let targets = move || match kind.get() {
        "none" => vec![],
        "both" => vec![("agent", agent.get()), ("template", template.get())],
        "template" => vec![("template", template.get())],
        _ => vec![("agent", agent.get())],
    };
    let radios = move |legend: &'static str,
                       group: &'static str,
                       opts: Vec<(&'static str, String)>,
                       sig: RwSignal<&'static str>| {
        let inputs = opts
            .into_iter()
            .map(|(v, label)| ui! { <label class="flex items-center gap-1 text-sm"><input type="radio" name=group value=v prop:checked=move || sig.get() == v on:change=move |_| sig.set(v)/>{label}</label> })
            .collect_view();
        ui! { <fieldset class="flex flex-wrap gap-2 items-center"><legend class="text-xs text-muted">{legend}</legend>{inputs}</fieldset> }
    };
    let pick = move |label: &'static str, k: &'static str, sig: RwSignal<String>| {
        let opts = names(k)
            .into_iter()
            .map(|n| {
                let (v, n2) = (n.clone(), n.clone());
                ui! { <option value=v selected=move || sig.get() == n2>{n}</option> }
            })
            .collect_view();
        ui! { <Field label=label><select on:change=move |ev| sig.set(event_target_value(&ev))>{opts}</select></Field> }
    };
    let block = move |k: &'static str, n: String| {
        let key = format!("{k}/{n}");
        let Some(d) = details.with(|ds| ds.iter().find(|(x, _)| *x == key).map(|(_, d)| d.clone()))
        else {
            let path = format!("/api/extensions/{key}");
            let key2 = key.clone();
            spawn(async move {
                match session.get(&path).await {
                    Ok(d) => details.update(|ds| ds.push((key2, d))),
                    Err(e) => msg.set(e.to_string()),
                }
            });
            return ui! { <p class="m-0 label">{format!("Loading {key}…")}</p> }.into_any();
        };
        let hub_layer = layer.get() == "hub";
        let r = repo.get_value();
        let old = if hub_layer {
            d["hub"]["text"].as_str().map(str::to_owned)
        } else {
            rows_of(&d["repos"])
                .iter()
                .find(|x| x["name"] == r.as_str())
                .and_then(|x| x["text"].as_str().map(str::to_owned))
        };
        let example = if k == "agent" {
            EXAMPLE_AGENT
        } else {
            EXAMPLE_TEMPLATE
        };
        let tk = format!("{}:{key}", layer.get());
        if !texts.with(|t| t.iter().any(|(x, _)| *x == tk)) {
            let start = old
                .clone()
                .filter(|o| !o.trim().is_empty())
                .unwrap_or_else(|| example.to_owned());
            texts.update(|t| t.push((tk.clone(), start)));
        }
        let tk2 = tk.clone();
        let value = move || {
            texts.with(|t| {
                t.iter()
                    .find(|(x, _)| *x == tk2)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default()
            })
        };
        let tk3 = tk.clone();
        let path = text(&d["path"]);
        let heading = format!(
            "{}{path}",
            if hub_layer {
                "hub ".to_owned()
            } else {
                format!("{}:", if r.is_empty() { "-" } else { &r })
            }
        );
        let copy_note = format!(
            "Copied. Commit it at {path} in repo {} through a PR.",
            if r.is_empty() { "-" } else { &r }
        );
        let value2 = value.clone();
        ui! {
            <section class="card p-4 flex flex-col gap-2">
                <h3 class="card-title m-0">{heading}</h3>
                <span class="label">"Existing content"</span>
                <pre class="m-0 overflow-auto max-h-48 text-xs whitespace-pre-wrap">{old.unwrap_or_else(|| "absent".into())}</pre>
                <span class="label">"Example"</span>
                <pre class="m-0 overflow-auto max-h-48 text-xs whitespace-pre-wrap">{example}</pre>
                <span class="label">{if hub_layer { "New hub layer text" } else { "Suggestion" }}</span>
                <textarea rows="6" spellcheck="false" class="w-full font-mono" aria-label=format!("Suggested text for {path}") prop:value=value
                    on:input=move |ev| { let v = event_target_value(&ev); texts.update(|t| if let Some(x) = t.iter_mut().find(|(x, _)| *x == tk3) { x.1 = v; }) }></textarea>
                {(!hub_layer).then(|| ui! {
                    <div class="flex flex-wrap gap-2 items-center">
                        <button type="button" on:click=move |_| { copy_text(&value2()); msg.set(copy_note.clone()) }>"Copy suggestion"</button>
                        <code class="text-xs">{path.clone()}</code>
                    </div>
                })}
            </section>
        }
        .into_any()
    };
    let save = move |_| {
        msg.set(String::new());
        let jobs: Vec<(&'static str, String, Option<Value>, String)> = targets()
            .into_iter()
            .map(|(k, n)| {
                let key = format!("{k}/{n}");
                let d =
                    details.with(|ds| ds.iter().find(|(x, _)| *x == key).map(|(_, d)| d.clone()));
                let t = texts.with(|t| {
                    t.iter()
                        .find(|(x, _)| *x == format!("hub:{key}"))
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default()
                });
                (k, n, d, t)
            })
            .collect();
        spawn(async move {
            for (k, n, d, t) in jobs {
                let Some(d) = d else {
                    return msg.set(format!("Still loading {k}/{n}."));
                };
                if let Err(e) = put_ext(session, k, &n, &t, &d["hub"]["revision"], false).await {
                    return msg.set(format!("{k}/{n}: {}", message(&e)));
                }
            }
            open.set(false);
            saved.set("Saved by the wizard".into());
            reload.update(|x| *x += 1);
        });
    };
    let body = move || {
        if kind.get() == "none" {
            return ui! { <p class="m-0">"Use the standard workflow. No extension is needed."</p> }
                .into_any();
        }
        let r = repo.get_value();
        let layers = vec![
            ("hub", "Hub".to_owned()),
            (
                "repo",
                format!("Repo: {}", if r.is_empty() { "-" } else { &r }),
            ),
        ];
        let k = kind.get();
        ui! {
            {radios("Layer", "wiz-layer", layers, layer)}
            <div class="flex flex-wrap gap-4">
                {(k != "template").then(|| pick("Agent", "agent", agent))}
                {(k != "agent").then(|| pick("Stage", "template", template))}
            </div>
            {targets().into_iter().map(|(k, n)| block(k, n)).collect_view()}
        }
        .into_any()
    };
    let foot = move || {
        if kind.get() == "none" {
            return ().into_any();
        }
        if layer.get() == "hub" {
            ui! { <button type="button" class="btn-primary" on:click=save>"Save hub layer"</button> }.into_any()
        } else {
            ui! { <span class="label">"Repo layer: copy the suggestion and commit it in the repo; Build and later read it from the base commit."</span> }.into_any()
        }
    };
    ui! {
        <div class="flex flex-col gap-4">
            {radios("Type", "wiz-type", TYPES.iter().map(|(v, l)| (*v, (*l).to_owned())).collect(), kind)}
            {body}
            <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
            <div class="flex flex-wrap gap-2 items-center">
                {foot}
                <button type="button" on:click=move |_| open.set(false)>"Close"</button>
            </div>
        </div>
    }
}
