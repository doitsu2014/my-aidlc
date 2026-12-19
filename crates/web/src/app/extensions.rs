//! Extensions (P2d D8): `/board/extensions` in a hub (the hub layer is editable), `/extensions` in
//! Mode 1 (read-only). Extension text is project-authored and is only ever a text node. The only
//! write is `put_ext`, reachable from the hub branch only.

use super::client::{copy_text, focus, spawn, use_session, ApiError, Session};
use super::editor::MarkdownEditor;
use super::format::{next_tab, short};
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
    let tab = RwSignal::new(if hub_mode { "hub" } else { "repo" });
    let write_error = RwSignal::new(None::<String>);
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
        ui! { <button type="button" aria-pressed=move || (layer.get() == l).to_string() on:click=move |_| { layer.set(l); tab.set(l) }>{label}</button> }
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
                let hub_title = if hub_on { "hub layer present" } else { "no hub layer" };
                let repo_title = move || {
                    if repo_on.get() {
                        "repo layer present"
                    } else {
                        "no repo layer"
                    }
                };
                ui! {
                    <li>
                        <button type="button" aria-current=current.then_some("true") on:click=move |_| { saved.set(String::new()); selected.set(pick.clone()) }>
                            <span class="min-w-0 truncate">{iname.clone()}</span>
                            <span class="hr">
                                {hub_mode.then(|| ui! { <span class:on=hub_on title=hub_title>"H"<span class="sr-only">{format!(", {hub_title}")}</span></span> })}
                                <span class:on=move || repo_on.get() title=repo_title>"R"<span class="sr-only">{move || format!(", {}", repo_title())}</span></span>
                            </span>
                            {(it["conflict"] == true).then(|| ui! { <span class="badge warn plain">"conflict"</span> })}
                        </button>
                    </li>
                }
            })
            .collect_view();
        ui! {
            <div class="eyebrow px-2.5 pt-2 pb-1">{format!("{title} · {count}")}</div>
            <ul class="list-none m-0 p-0 flex flex-col gap-0.5">{lis}</ul>
        }
    };
    // The editor card: one tab per layer. The hub editor stays mounted (hidden) on the other tabs,
    // so its draft and undo history survive a tab switch.
    let tabs: &'static [(&'static str, &'static str, Option<&'static str>)] =
        if hub_mode { &HUB_TABS } else { &REPO_TABS };
    let on_tab_key = move |ev: leptos::ev::KeyboardEvent| {
        let current = tabs
            .iter()
            .position(|t| t.0 == tab.get_untracked())
            .unwrap_or(0);
        let next = next_tab(current, &ev.key(), tabs.len());
        if next != current {
            ev.prevent_default();
            tab.set(tabs[next].0);
            focus(&format!("ext-tab-{}", tabs[next].0));
        }
    };
    let tab_buttons = tabs
        .iter()
        .map(|&(key, label, name)| {
            let on = move || tab.get() == key;
            ui! {
                <button type="button" role="tab" id=format!("ext-tab-{key}") aria-controls="ext-layer-panel" aria-label=name
                    aria-selected=move || on().to_string() tabindex=move || if on() { "0" } else { "-1" }
                    on:click=move |_| tab.set(key)>{label}</button>
            }
        })
        .collect_view();
    let path = text(&detail["path"]);
    let detail_repos = rows_of(&detail["repos"]);
    let hub_chip = if detail["hub"].is_null() {
        "new".to_owned()
    } else {
        format!("rev {}", short(hub_rev.as_str()))
    };
    let chip = {
        let dr = detail_repos.clone();
        move || {
            match tab.get() {
                "hub" => Some(hub_chip.clone()),
                "repo" => {
                    let r = repo.get();
                    dr.iter()
                        .find(|x| x["name"] == r.as_str())
                        .and_then(|x| x["revision"].as_str())
                        .map(|v| format!("rev {}", short(Some(v))))
                }
                _ => None,
            }
            .map(|c| ui! { <span class="chip self-center">{c}</span> })
        }
    };
    let layer_text = |where_: String, body: String| {
        ui! {
            <div class="px-4 py-2 border-b border-border font-mono text-xs text-muted">{where_}</div>
            <pre class="m-0 p-4 overflow-auto max-h-[70vh] text-xs whitespace-pre-wrap">{body}</pre>
        }
    };
    let standard_pane = {
        let (where_, body) = (
            format!("assets/{}", path.trim_start_matches(".dtech-aidlc/")),
            text(&detail["standard"]),
        );
        move || (tab.get() == "standard").then(|| layer_text(where_.clone(), body.clone()))
    };
    let repo_pane = {
        let (dr, path) = (detail_repos.clone(), path.clone());
        move || {
            (tab.get() == "repo").then(|| {
                let r = repo.get();
                let body = dr
                    .iter()
                    .find(|x| x["name"] == r.as_str())
                    .and_then(|x| x["text"].as_str().or(x["error"].as_str()))
                    .unwrap_or("absent")
                    .to_owned();
                let r = if r.is_empty() { "-".to_owned() } else { r };
                ui! {
                    {layer_text(format!("{r}:{path}"), body)}
                    {hub_mode.then(|| ui! { <p class="m-0 px-4 pb-3 text-xs text-subtle">"Edit through a commit or PR in the repo. Runs read it from the base commit."</p> })}
                }
            })
        }
    };
    let hub_pane = hub_mode.then(|| {
        let placeholder = if kind == "template" {
            "## Section heading\nWhat the agent must add…"
        } else {
            "Extra instruction for this agent…"
        };
        let schedule = schedule.clone();
        // Every edit of the draft (textarea or editor) clears "Saved" and the `:w` error, and
        // starts the dry run.
        Effect::new(move |last: Option<String>| {
            let now = draft.get();
            if last.is_some_and(|l| l != now) {
                saved.set(String::new());
                write_error.set(None);
                schedule();
            }
            now
        });
        let save = save.clone();
        // `:w` runs the same `save` as the button, unless validation failed.
        let on_write = Callback::new(move |()| {
            match errors.with(|e| write_refusal(e)) {
                None => save(()),
                Some(e) => write_error.set(Some(e)),
            }
        });
        let label = format!("Hub layer · {path}");
        ui! {
            <div class="p-3 flex flex-col" hidden=move || tab.get() != "hub">
                <MarkdownEditor label value=draft placeholder=placeholder on_write error=Signal::from(write_error)/>
            </div>
        }
    });
    let footer = if hub_mode {
        let count = move || match errors.with(Vec::len) {
            0 => "No validation errors".to_owned(),
            1 => "1 validation error".to_owned(),
            n => format!("{n} validation errors"),
        };
        let save = save.clone();
        ui! {
            <div aria-live="polite">
                {move || {
                    let errs = errors.get();
                    (!errs.is_empty()).then(|| ui! {
                        <div class="callout err mx-3 mb-3">
                            <ul class="m-0 pl-4 flex flex-col gap-1">{errs.into_iter().map(|e| ui! { <li class="whitespace-pre-wrap">{e}</li> }).collect_view()}</ul>
                        </div>
                    })
                }}
            </div>
            <div class="card-ft items-center">
                <span class=move || if errors.with(Vec::is_empty) { "badge ok mr-auto" } else { "badge err mr-auto" }>{count}</span>
                <span class="text-xs text-subtle" role="status">{move || saved.get()}</span>
                <button type="button" class="btn btn-primary" disabled=move || !errors.with(Vec::is_empty) on:click=move |_| save(())>"Save hub layer"</button>
            </div>
        }
        .into_any()
    } else {
        let p = path.clone();
        ui! {
            <div class="card-ft items-center">
                <span class="mr-auto text-xs text-subtle">"Edit "<span class="font-mono">{path.clone()}</span>" in the repo and commit"</span>
                <button type="button" class="btn" aria-label=format!("Copy path {path}") on:click=move |_| copy_text(&p)>"Copy path"</button>
            </div>
        }
        .into_any()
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
    let wizard_list = StoredValue::new(list.clone());
    let seeded = StoredValue::new(vec![(format!("{kind}/{name}"), detail.clone())]);
    ui! {
        <div class="flex flex-wrap gap-x-3 gap-y-2 items-center">
            <div class="seg items-center" role="group" aria-label="Layer context">
                {hub_mode.then(|| layer_button("hub", "Hub layer"))}{layer_button("repo", "Repo:")}
                <select class="h-[26px] py-0 border-0 bg-transparent" aria-label="Repo for the repo layer" on:change=move |ev| { repo.set(event_target_value(&ev)); saved.set(String::new()) }>{repo_options}</select>
            </div>
            <p class="m-0 flex-1 text-xs text-muted">{hint}</p>
            {hub_mode.then(|| ui! { <button type="button" class="btn" on:click=move |_| wizard_open.set(true)>"Expand wizard"</button> })}
        </div>
        <div class="card ext p-0">
            <nav class="tree" aria-label="Extension files">
                {group("agent", "Agents")}{group("template", "Templates")}
                <p class="m-0 px-2.5 pt-3 text-[11px] text-subtle">{if hub_mode { "H hub · R repo · highlighted = present" } else { "R repo · highlighted = present" }}</p>
            </nav>
            <div class="flex flex-col">
                <div class="tabs" role="tablist" aria-label="Layer" on:keydown=on_tab_key>
                    {tab_buttons}
                    <div class="grow"></div>
                    {(!hub_mode).then(|| ui! { <span class="badge plain self-center">"read-only in Mode 1"</span> })}
                    {chip}
                </div>
                <div role="tabpanel" id="ext-layer-panel" class="flex-1 flex flex-col" aria-labelledby=move || format!("ext-tab-{}", tab.get())>
                    {standard_pane}{hub_pane}{repo_pane}
                </div>
                {footer}
            </div>
            <div class="min-w-0 p-4 flex flex-col gap-4">
                <section class="card p-4 min-w-0 flex flex-col gap-2">
                    <h3 class="card-title m-0">"Resolved brief"</h3>
                    <span class="label">"what claude -p receives"</span>
                    <pre class="m-0 overflow-auto max-h-[70vh] text-xs whitespace-pre-wrap">{preview}</pre>
                </section>
                <section class="card p-4 flex flex-col gap-2"><h3 class="card-title m-0">"Audit"</h3>{audit}</section>
            </div>
        </div>
        {hub_mode.then(|| ui! {
            <Modal title="Expand wizard" open=wizard_open>
                {move || ui! { <Wizard list=wizard_list.get_value() repo=repo.get_untracked() details=seeded.get_value() open=wizard_open saved reload/> }}
            </Modal>
        })}
    }
}

/// The editor card's layer tabs: `(key, label, accessible name)`.
const HUB_TABS: [(&str, &str, Option<&str>); 3] = [
    ("standard", "Standard", None),
    ("hub", "Hub ✎", Some("Hub layer, editable")),
    ("repo", "Repo 🔒", Some("Repo layer, read-only")),
];
const REPO_TABS: [(&str, &str, Option<&str>); 2] = [
    ("standard", "Standard", None),
    ("repo", "Repo 🔒", Some("Repo layer, read-only")),
];

/// Why `:w` saves nothing: the first validation error as the status line shows it, with the
/// number of others. `None` when there is no error.
pub(crate) fn write_refusal(errors: &[String]) -> Option<String> {
    let first = errors.first()?.lines().next().unwrap_or_default();
    Some(match errors.len() - 1 {
        0 => format!("E: {first}"),
        more => format!("E: {first} (+{more} more)"),
    })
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
