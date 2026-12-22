//! Extensions (P2d D8): `/board/extensions` in a hub (the hub layer is editable), `/extensions` in
//! Mode 1 (read-only). Extension text is project-authored and is only ever a text node. The only
//! write is `put_ext`, reachable from the hub branch only.

use super::client::{confirm, copy_text, focus, spawn, use_session, ApiError, Session};
use super::editor::MarkdownEditor;
use super::format::{next_tab, short};
use super::markdown::{DocBody, ViewToggle};
use super::settings::{rows_of, text};
use super::{ui, use_mode, Field, Modal, Mode, PageBar};
use leptos::prelude::*;
use serde_json::{json, Value};
use std::time::Duration;

const STALE: &str = "The hub file changed since this page loaded. Reload before saving.";
/// Live validation waits this long after the last keystroke.
const DEBOUNCE: Duration = Duration::from_millis(300);

/// A read-only layer: where its text comes from, then the text (Markdown or its source).
#[component]
fn LayerText(place: String, body: String) -> impl IntoView {
    ui! {
        <div class="flex flex-wrap items-center gap-2 px-4 py-2 border-b border-border">
            <span class="font-mono text-xs text-muted break-all">{place}</span>
            <span class="flex-1"></span>
            <ViewToggle/>
        </div>
        <div class="p-4 overflow-auto max-h-[70vh]"><DocBody text=body markdown=true/></div>
    }
    .into_any()
}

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
            (Err(e), _) | (_, Err(e)) => {
                ui! { <p class="m-0 text-sm text-err">{e.to_string()}</p> }.into_any()
            }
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
    // The last dry run's preview, with the draft it was built from (spec Q4).
    let preview_map = RwSignal::new(None::<(Value, String)>);
    let seq = StoredValue::new(0u32);
    let wizard_open = RwSignal::new(false);
    let tab = RwSignal::new(if hub_mode { "hub" } else { "repo" });
    let write_error = RwSignal::new(None::<String>);
    let (kind, name) = (text(&detail["kind"]), text(&detail["name"]));
    let hub_rev = detail["hub"]["revision"].clone();
    let loaded = (
        detail["preview"].clone(),
        detail["hub"]["text"].as_str().map(str::to_owned),
    );
    let (standard, detail_repos) = (text(&detail["standard"]), rows_of(&detail["repos"]));
    let agent_selected = kind == "agent";
    // The resolved brief for the context (`-` for the hub, else the repo, falling back to `-`),
    // split by source against the layer texts that built it.
    let preview = {
        let dr = detail_repos.clone();
        move || {
            let (m, hub_text) = preview_map
                .get()
                .map(|(m, sent)| (m, Some(sent)))
                .unwrap_or_else(|| loaded.clone());
            let r = repo.get();
            let key = if layer.get() == "hub" || r.is_empty() {
                "-"
            } else {
                r.as_str()
            };
            let (brief, key) = match m.get(key) {
                Some(b) => (text(b), key),
                None => (m.get("-").map(text).unwrap_or_default(), "-"),
            };
            let repo_text = (key != "-")
                .then(|| dr.iter().find(|x| x["name"] == key))
                .flatten()
                .and_then(|x| x["text"].as_str());
            let hub_text = hub_text.as_deref().filter(|_| hub_mode);
            let layers: Vec<&str> = hub_text.into_iter().chain(repo_text).collect();
            segments(&brief, agent_selected, &standard, &layers)
                .into_iter()
                .map(|(source, piece)| {
                    let (class, piece) = match source {
                        Source::Standard => ("res-std", piece.as_str()),
                        // A block starts on its own line anyway.
                        Source::Hub => ("res-hub", piece.strip_prefix('\n').unwrap_or(&piece)),
                        Source::Repo => ("res-repo", piece.strip_prefix('\n').unwrap_or(&piece)),
                    };
                    ui! { <span class=class>{piece.to_owned()}</span> }
                })
                .collect_view()
        }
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
                    let sent = draft.get_untracked();
                    let r = put_ext(session, &k, &n, &sent, &rev, true).await;
                    if seq.get_value() != mine {
                        return;
                    }
                    match r {
                        Ok(b) => {
                            errors.set(rows_of(&b["errors"]).iter().map(text).collect());
                            let p = b["preview"].clone();
                            preview_map.set((!p.is_null()).then_some((p, sent)));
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
    let standard_pane = {
        let (where_, body) = (
            format!("assets/{}", path.trim_start_matches(".dtech-aidlc/")),
            text(&detail["standard"]),
        );
        move || {
            (tab.get() == "standard")
                .then(|| ui! { <LayerText place=where_.clone() body=body.clone()/> })
        }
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
                    <LayerText place=format!("{r}:{path}") body/>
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
    let audit = hub_mode.then(|| {
        let rows = rows_of(&list["audit"]);
        if rows.is_empty() {
            return ui! { <p class="m-0 p-4 text-xs text-subtle">"No hub layer changes yet."</p> }
                .into_any();
        }
        let lines = rows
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
        ui! { <ol class="m-0 py-4 pr-4 pl-8 flex flex-col gap-1 text-xs">{lines}</ol> }.into_any()
    });
    let pane = RwSignal::new("resolved");
    let pane_button = move |p: &'static str, label: &'static str| {
        ui! { <button type="button" aria-pressed=move || (pane.get() == p).to_string() on:click=move |_| pane.set(p)>{label}</button> }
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
            <div class="flex flex-col">
                <div class="tabs" role="group" aria-label="Resolved brief or audit">
                    {pane_button("resolved", "Resolved brief")}
                    {hub_mode.then(|| pane_button("audit", "Audit"))}
                    <div class="grow"></div>
                    <span class="self-center text-xs text-subtle">"what claude -p receives"</span>
                </div>
                <pre class="m-0 p-4 overflow-auto text-xs whitespace-pre-wrap" hidden=move || pane.get() != "resolved">{preview}</pre>
                {audit.map(|a| ui! { <div hidden=move || pane.get() != "audit">{a}</div> })}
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

/// Where a piece of the resolved brief comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Standard,
    Hub,
    Repo,
}

/// Splits a resolved brief (`core::extension::preview`: per kind, the standard text, then each
/// layer as `\n<!-- … layer · rev -->\n<text>`) into pieces by source (spec Q4). `layers` is the
/// selected item's layer texts in preview order, the texts the preview was built from. Its blocks
/// are the first markers (agent selected) or the last ones (template selected); each ends after
/// its known text, or, when that text does not match, without running over standard text. The
/// other kind's blocks end at the next marker, the selected template's standard text, or the end.
pub fn segments(
    preview: &str,
    agent_selected: bool,
    standard: &str,
    layers: &[&str],
) -> Vec<(Source, String)> {
    // (start of the leading "\n", end of the marker line, source)
    let markers: Vec<(usize, usize, Source)> = preview
        .match_indices("\n<!-- ")
        .filter_map(|(at, _)| {
            let line = &preview[at + 1..];
            let line_end = at + 1 + line.find('\n').unwrap_or(line.len());
            let head = &preview[at + 1..line_end];
            if !head.ends_with(" -->") || !head.contains(" layer · ") {
                return None;
            }
            let source = if head.starts_with("<!-- hub layer") {
                Source::Hub
            } else {
                Source::Repo
            };
            Some((at, line_end, source))
        })
        .collect();
    let (n, k) = (markers.len(), layers.len().min(markers.len()));
    let first_selected = if agent_selected { 0 } else { n - k };
    let selected = |i: usize| (first_selected..first_selected + k).contains(&i);
    let mut out: Vec<(Source, String)> = Vec::new();
    let mut push = |source: Source, piece: &str| {
        if piece.is_empty() {
            return;
        }
        match out.last_mut() {
            Some((s, t)) if *s == source && source == Source::Standard => t.push_str(piece),
            _ => out.push((source, piece.to_owned())),
        }
    };
    let mut pos = 0;
    for (i, &(start, line_end, source)) in markers.iter().enumerate() {
        if start < pos {
            continue;
        }
        push(Source::Standard, &preview[pos..start]);
        let next = markers.get(i + 1).map_or(preview.len(), |m| m.0);
        let end = if selected(i) {
            let known = layers[i - first_selected];
            let body = line_end + 1;
            match preview.get(body..) {
                Some(t) if t.starts_with(known) => (body + known.len()).min(next),
                _ if !agent_selected || selected(i + 1) => next,
                _ => line_end,
            }
        } else if !agent_selected && !standard.is_empty() {
            preview[line_end..next]
                .find(standard)
                .map_or(next, |at| line_end + at)
        } else {
            next
        };
        push(source, &preview[start..end]);
        pos = end;
    }
    push(Source::Standard, &preview[pos..]);
    out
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

/// The Expand wizard (hub only, D8), as `/dtech-aidlc-expand`. Nothing is sent before Save (the
/// button or `:w`); the repo layer gets a suggestion to copy and commit, never a write.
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
    // One text per `layer:kind/name`: (key, starting text, text). The text signals outlive the
    // editors, which are rebuilt when the type, layer or item changes.
    let texts = RwSignal::new(Vec::<(String, String, ArcRwSignal<String>)>::new());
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
    let seg = move |legend: &'static str,
                    opts: Vec<(&'static str, String)>,
                    sig: RwSignal<&'static str>| {
        let buttons = opts
            .into_iter()
            .map(|(v, label)| ui! { <button type="button" aria-pressed=move || (sig.get() == v).to_string() on:click=move |_| sig.set(v)>{label}</button> })
            .collect_view();
        ui! { <div class="field"><span>{legend}</span><div class="seg normal-case tracking-normal" role="group" aria-label=legend>{buttons}</div></div> }
    };
    let pick = move |label: &'static str, k: &'static str, sig: RwSignal<String>| {
        let opts = names(k)
            .into_iter()
            .map(|n| {
                let (v, n2) = (n.clone(), n.clone());
                ui! { <option value=v selected=move || sig.get() == n2>{n}</option> }
            })
            .collect_view();
        ui! { <Field label=label grow=true><select class="select" on:change=move |ev| sig.set(event_target_value(&ev))>{opts}</select></Field> }
    };
    let close = move || open.set(false);
    // `:q` asks before dropping changed text; `:q!` does not.
    let quit = Callback::new(move |force: bool| {
        let dirty =
            texts.with_untracked(|t| t.iter().any(|(_, start, s)| s.get_untracked() != *start));
        if force || !dirty || confirm("Discard the wizard's changes?") {
            close();
        }
    });
    let save = move |()| {
        msg.set(String::new());
        let jobs: Vec<(&'static str, String, Option<Value>, String)> = targets()
            .into_iter()
            .map(|(k, n)| {
                let key = format!("{k}/{n}");
                let d =
                    details.with(|ds| ds.iter().find(|(x, _)| *x == key).map(|(_, d)| d.clone()));
                let t = texts.with(|t| {
                    t.iter()
                        .find(|(x, _, _)| *x == format!("hub:{key}"))
                        .map(|(_, _, s)| s.get_untracked())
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
            return ui! { <p class="m-0 text-sm text-muted">{format!("Loading {key}…")}</p> }
                .into_any();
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
        let found = texts.with_untracked(|t| {
            t.iter()
                .find(|(x, _, _)| *x == tk)
                .map(|(_, _, s)| s.clone())
        });
        let value = found.unwrap_or_else(|| {
            let start = old
                .clone()
                .filter(|o| !o.trim().is_empty())
                .unwrap_or_else(|| example.to_owned());
            let s = ArcRwSignal::new(start.clone());
            texts.update(|t| t.push((tk, start, s.clone())));
            s
        });
        let suggestion = value.clone();
        let value = RwSignal::from(value);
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
        let editor = if hub_layer {
            ui! { <MarkdownEditor label=heading rows=6 value on_write=Callback::new(move |()| save(())) on_quit=quit/> }.into_any()
        } else {
            ui! { <MarkdownEditor label=heading rows=6 value on_quit=quit/> }.into_any()
        };
        ui! {
            <section class="flex flex-col gap-2">
                <div class="eyebrow">"Existing content"</div>
                <pre class="card p-3 m-0 overflow-auto max-h-48 text-xs whitespace-pre-wrap">{old.unwrap_or_else(|| "absent".into())}</pre>
                <div class="callout info"><b>"i"</b><div class="whitespace-pre-wrap"><b>"Example"</b>" · "{example}</div></div>
                {editor}
                {(!hub_layer).then(|| ui! {
                    <div class="flex flex-wrap gap-2 items-center">
                        <button type="button" class="btn" on:click=move |_| { copy_text(&suggestion.get_untracked()); msg.set(copy_note.clone()) }>"Copy suggestion"</button>
                        <code class="text-xs">{path.clone()}</code>
                    </div>
                })}
            </section>
        }
        .into_any()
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
            <div class="flex flex-wrap gap-4 items-end">
                {seg("Layer", layers, layer)}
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
            ui! { <button type="button" class="btn btn-primary" on:click=move |_| save(())>"Save hub layer"</button> }.into_any()
        } else {
            ui! { <span class="mr-auto text-xs text-subtle">"Repo layer: copy the suggestion and commit it in the repo; Build and later read it from the base commit."</span> }.into_any()
        }
    };
    ui! {
        <div class="flex flex-col gap-4">
            <div class="flex items-end gap-4">
                {seg("Type", TYPES.iter().map(|(v, l)| (*v, (*l).to_owned())).collect(), kind)}
                <div class="grow"></div>
                <button type="button" class="btn btn-ghost btn-sm" aria-label="Close the wizard" on:click=move |_| close()>"✕"</button>
            </div>
            {body}
            <p class="m-0 text-sm text-err" role="alert">{move || msg.get()}</p>
            <div class="flex flex-wrap gap-2 items-center justify-end">
                {foot}
                <button type="button" class="btn btn-ghost" on:click=move |_| close()>"Close"</button>
            </div>
        </div>
    }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::markdown::MdView;
    use crate::app::render;

    /// The Standard and Repo layers open as Markdown and switch to their source.
    #[test]
    fn layer_text_previews_markdown_and_switches_to_source() {
        let layer =
            || ui! { <LayerText place="api:x.md".to_owned() body="## Rule <b>".to_owned()/> };
        let html = render(Mode::Hub, layer);
        assert!(
            html.contains("aria-label=\"Markdown view\"") && html.contains("api:x.md"),
            "{html}"
        );
        assert!(html.contains("<h3") && !html.contains("## Rule"), "{html}");
        let html = render(Mode::Hub, move || {
            provide_context(RwSignal::new(MdView::Source));
            layer()
        });
        assert!(html.contains("## Rule &lt;b&gt;"), "{html}");
    }
}
