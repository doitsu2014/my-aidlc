//! Settings: a vertical WAI-ARIA tablist with one panel, in groups. Mode 1: Access, Registry and
//! Updates (Machine). A hub adds Tools and Host control to Machine, then General, Repos, Workflow and Agents (Hub), and
//! GitHub and AI profiles (Integrations). Rare forms open on demand.

use super::client::{confirm, copy_text, local, spawn, use_session, ApiError, Session};
use super::format::{next_tab, policy_preview, STAGES};
use super::profile_options::{with_stored_options, ProfileOptions};
use super::sidebar::HubInfo;
use super::{or_error, ui, use_mode, Field, Menu, MenuItem, Modal, Mode, PageBar, Status};
use leptos::prelude::*;
use serde_json::{json, Value};
#[cfg(feature = "hydrate")]
use wasm_bindgen::JsCast;

/// The default gate policy in `STAGES` order; it mirrors `core::config::DEFAULT_GATES`.
pub const DEFAULT_GATES: [&str; 6] = [
    "delegated",
    "delegated",
    "delegated",
    "delegated",
    "human",
    "human",
];

/// The tabs of a mode, in order: `(key, label)`. The palette lists them in the same order.
pub fn tabs(mode: Mode) -> &'static [(&'static str, &'static str)] {
    const ALL: [(&str, &str); 11] = [
        ("access", "Access"),
        ("registry", "Registry"),
        ("updates", "Updates"),
        ("tools", "Tools"),
        ("host-control", "Host control"),
        ("general", "General"),
        ("repos", "Repos"),
        ("workflow", "Workflow"),
        ("agents", "Agents"),
        ("github", "GitHub"),
        ("ai", "AI profiles"),
    ];
    match mode {
        // Tools and host control need a hub.
        Mode::Repo => ALL.split_at(3).0,
        Mode::Hub => &ALL,
    }
}

/// The group label shown before the tab with this key.
const GROUPS: [(&str, &str); 3] = [
    ("access", "Machine"),
    ("general", "Hub"),
    ("github", "Integrations"),
];

/// The section a deep link names (`#repos`, `#hub-repos`, `#token=…&hub-repos`), as an index
/// into `tabs(mode)`. Sign-in `token=` parts and keys of the other mode are ignored.
pub fn section_from_hash(hash: &str, mode: Mode) -> Option<usize> {
    let tabs = tabs(mode);
    hash.strip_prefix('#')
        .unwrap_or(hash)
        .split('&')
        .filter(|p| !p.starts_with("token="))
        .map(|p| p.strip_prefix("hub-").unwrap_or(p))
        .find_map(|p| tabs.iter().position(|(k, _)| *k == p))
}

/// Goes to `/settings` and opens the section `key`, also when Settings is open already.
pub fn open_section(navigate: &impl Fn(&str), key: &'static str) {
    navigate("/settings");
    super::palette::next_tick(move || {
        let tab = format!("tab-{key}");
        super::client::click(&tab);
        super::client::focus(&tab);
    });
}

/// Whether GitHub access works for the configured method (the GitHub section's ✓).
fn github_ok(st: &Value) -> bool {
    if st["method"] == "B" {
        st["b"]["set"] == true
    } else {
        st["a"]["logged_in"] == true
    }
}

/// `/settings`. `initial` is the first selected tab; a deep link (`#hub-repos`) overrides it.
#[component]
pub fn SettingsView(#[prop(optional)] initial: usize) -> impl IntoView {
    let mode = use_mode();
    let tabs = tabs(mode);
    let selected = RwSignal::new(initial.min(tabs.len() - 1));
    // The deep link is read after hydration (so the first render matches the server's) and after
    // the router has written the new address (an in-app link to `/settings#hub-repos`).
    Effect::new(move |_| {
        set_timeout(
            move || {
                if let Some(i) = section_from_hash(&super::client::location_hash(), mode) {
                    selected.set(i);
                }
            },
            std::time::Duration::ZERO,
        )
    });
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        let next = next_tab(selected.get_untracked(), &ev.key(), tabs.len());
        if next != selected.get_untracked() {
            ev.prevent_default();
            selected.set(next);
            super::client::focus(&format!("tab-{}", tabs[next].0));
        }
    };
    // Badges (hub only): the repo count and whether GitHub access works.
    let session = use_session();
    let hub = mode == Mode::Hub;
    let repos = hub.then(|| load(session, "/api/settings/repos", RwSignal::new(0)));
    let github = hub.then(|| load(session, "/api/settings/github", RwSignal::new(0)));
    // On a phone the sections are one scrolling row: the open one stays in view, also when a badge
    // comes in before it.
    #[cfg(feature = "hydrate")]
    Effect::new(move |_| {
        let open = format!("tab-{}", tabs[selected.get()].0);
        if let Some((repos, github)) = repos.zip(github) {
            repos.track();
            github.track();
        }
        super::palette::next_tick(move || {
            let tab = document().get_element_by_id(&open);
            let tab = tab.and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok());
            if let Some((tab, row)) = tab.and_then(|t| Some((t.clone(), t.parent_element()?))) {
                // 60 px keep a part of the section before it in view.
                row.set_scroll_left(tab.offset_left() - 60);
            }
        });
    });
    let badge = move |key: &str| {
        match key {
        "repos" => repos.map(|r| {
            (move || {
                r.get().and_then(Result::ok).map(|v| {
                    let n = rows_of(&v["repos"]).len();
                    ui! { <span class="ml-auto text-[11px] text-muted">{n}</span> }
                })
            })
            .into_any()
        }),
        "github" => github.map(|g| {
            (move || {
                g.get().and_then(Result::ok).filter(github_ok).map(|_| {
                    ui! { <span class="badge ok plain ml-auto" aria-hidden="true">"✓"</span><span class="sr-only">", connected"</span> }
                })
            })
            .into_any()
        }),
        _ => None,
    }
    };
    let tab_buttons = tabs
        .iter()
        .enumerate()
        .map(|(i, (key, label))| {
            let on = move || selected.get() == i;
            let group = GROUPS.iter().find(|(at, _)| at == key).map(|(_, g)| *g);
            ui! {
                {group.map(|g| ui! { <div class="eyebrow" role="presentation">{g}</div> })}
                <button type="button" role="tab" id=format!("tab-{key}") aria-controls="settings-panel"
                    aria-selected=move || on().to_string() tabindex=move || if on() { "0" } else { "-1" }
                    on:click=move |_| selected.set(i)>{*label}{badge(key)}</button>
            }
        })
        .collect_view();
    let panel = move || match tabs[selected.get()].0 {
        "access" => ui! { <AccessPanel/> }.into_any(),
        "registry" => ui! { <RegistryPanel/> }.into_any(),
        "updates" => ui! { <super::settings_update::UpdatesPanel/> }.into_any(),
        "general" => ui! { <GeneralPanel/> }.into_any(),
        "repos" => ui! { <ReposPanel/> }.into_any(),
        "workflow" => ui! { <WorkflowPanel/> }.into_any(),
        "github" => ui! { <GitHubPanel/> }.into_any(),
        "ai" => ui! { <AiPanel/> }.into_any(),
        "tools" => ui! { <ToolsPanel/> }.into_any(),
        "host-control" => ui! { <super::settings_host::HostPanel/> }.into_any(),
        _ => ui! { <AgentsPanel/> }.into_any(),
    };
    ui! {
        <main id="view-settings">
            <PageBar title="Settings"/>
            <div class="page settings">
                <div role="tablist" aria-label="Settings" aria-orientation="vertical" class="vtabs" on:keydown=on_key>
                    {tab_buttons}
                </div>
                <section role="tabpanel" id="settings-panel" class="card p-4 min-w-0 flex flex-col gap-4"
                    aria-labelledby=move || format!("tab-{}", tabs[selected.get()].0)>
                    {panel}
                </section>
            </div>
        </main>
    }
}

/// Loads `path` on the client, again whenever `reload` changes.
fn load(
    session: Session,
    path: &'static str,
    reload: RwSignal<u32>,
) -> LocalResource<Result<Value, ApiError>> {
    LocalResource::new(move || {
        reload.track();
        async move { session.get(path).await }
    })
}

/// Runs a write, then shows its error text in `msg` or calls `done` with the reply.
fn write(
    session: Session,
    method: &'static str,
    path: &'static str,
    body: Value,
    msg: RwSignal<String>,
    done: impl FnOnce(Value) + 'static,
) {
    spawn(async move {
        match session.send(method, path, &body).await {
            Ok(v) => done(v),
            Err(e) => msg.set(e.to_string()),
        }
    });
}

fn heading(text: &'static str) -> impl IntoView {
    heading_with(text, ())
}

/// A section's title with its action at the end.
pub(super) fn heading_with(text: &'static str, action: impl IntoView) -> impl IntoView {
    ui! { <div class="card-hd -mx-4 -mt-4"><h2 class="m-0 text-sm font-semibold">{text}</h2><span class="flex-1"></span>{action}</div> }
}

/// A closed part of a section: what is rarely needed.
#[component]
fn Fold(title: &'static str, children: Children) -> impl IntoView {
    ui! { <details class="fold"><summary>{title}</summary><div class="flex flex-col gap-2">{children()}</div></details> }
}

// --- Mode 1 and hub: Access and Registry ---

#[component]
fn AccessPanel() -> impl IntoView {
    let session = use_session();
    let reload = RwSignal::new(0);
    let access = load(session, "/api/settings/access", reload);
    let msg = RwSignal::new(String::new());
    let port = RwSignal::new(String::new());
    let current = RwSignal::new(String::new());
    let rotated = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if let Some(Ok(a)) = access.get() {
            port.set(
                a["port_saved"]
                    .as_u64()
                    .map(|p| p.to_string())
                    .unwrap_or_default(),
            );
        }
    });
    let masked = move || {
        access
            .get()
            .and_then(Result::ok)
            .and_then(|a| a["token_masked"].as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    let placeholder = move || {
        access
            .get()
            .and_then(Result::ok)
            .map(|a| a["port_default"].to_string())
            .unwrap_or_default()
    };
    let save_port = move |_| {
        let v = port.get_untracked();
        let value = match v.trim() {
            "" => Value::Null,
            p => match p.parse::<u16>() {
                Ok(n) if n >= 1 => json!(n),
                _ => return msg.set("Port must be 1 to 65535".into()),
            },
        };
        write(
            session,
            "PUT",
            "/api/settings/access",
            json!({"port": value}),
            msg,
            move |_| msg.set("Saved. Restart dtech-aidlc-web to use it.".into()),
        );
    };
    let rotate = move |_| {
        let body = json!({"rotate": true, "current": current.get_untracked()});
        spawn(async move {
            match session.send("PUT", "/api/settings/access", &body).await {
                Ok(v) => {
                    let token = v["token"].as_str().unwrap_or_default().to_owned();
                    session.replace_token(&token);
                    rotated.set(Some(token));
                    current.set(String::new());
                    msg.set("Rotated. Other open tabs must sign in again.".into());
                    reload.update(|n| *n += 1);
                }
                Err(ApiError::Status(403, _)) => {
                    msg.set("Rotate refused: the current value does not match.".into())
                }
                Err(e) => msg.set(e.to_string()),
            }
        });
    };
    ui! {
        {heading("Access")}
        <Status msg/>
        <div class="flex flex-wrap gap-x-4 gap-y-2 items-center">
            <span class="text-sm">"Token"</span>
            <code id="token-masked"><Suspense>{masked}</Suspense></code>
            <button id="copy-access" type="button" class="btn" on:click=move |_| session.copy_token()>"Copy"</button>
        </div>
        <div class="flex flex-wrap gap-x-4 gap-y-3 items-end">
            <Field label="Port"><input id="port" type="number" min="1" max="65535" bind:value=port placeholder=placeholder/></Field>
            <button id="port-save" type="button" class="btn" on:click=save_port>"Save"</button>
            <span class="text-sm text-muted">"Port changes apply after a restart (restart required)."</span>
        </div>
        <Fold title="Rotate the token">
            <div class="flex flex-wrap gap-x-4 gap-y-3 items-end">
                <Field label="Current token"><input id="rotate-current" type="password" autocomplete="off" bind:value=current/></Field>
                <button id="rotate" type="button" class="btn btn-danger" on:click=rotate>"Rotate"</button>
                <span class="text-sm text-muted">"The new token is shown once. Other open tabs must sign in again."</span>
            </div>
        </Fold>
        <div id="rotate-out" class="flex flex-wrap gap-x-4 gap-y-3 items-end" hidden=move || rotated.get().is_none()>
            <Field label="New token, shown once" grow=true><input id="rotate-new" readonly prop:value=move || rotated.get().unwrap_or_default()/></Field>
            <button id="copy-new" type="button" class="btn" on:click=move |_| copy_text(&rotated.get_untracked().unwrap_or_default())>"Copy"</button>
        </div>
    }
}

#[component]
fn RegistryPanel() -> impl IntoView {
    let session = use_session();
    let reload = RwSignal::new(0);
    let registry = load(session, "/api/settings/registry", reload);
    let msg = RwSignal::new(String::new());
    let remove = move |name: String| {
        let done_name = name.clone();
        write(
            session,
            "PUT",
            "/api/settings/registry",
            json!({"remove": name}),
            msg,
            move |_| {
                msg.set(format!("Removed {done_name}"));
                reload.update(|n| *n += 1);
            },
        );
    };
    let rows = move || {
        registry.get().map(|r| {
            or_error(r, |v| {
                rows_of(&v["roots"])
                    .into_iter()
                    .map(|r| {
                        let name = text(&r["name"]);
                        let missing = r["status"] == "missing";
                        ui! {
                            <tr>
                                <td data-label="Name"><b>{name.clone()}</b></td><td data-label="Path" class="whitespace-normal break-all">{text(&r["path"])}</td><td data-label="Status">{text(&r["status"])}</td>
                                <td>{missing.then(|| ui! { <button type="button" class="btn btn-sm btn-danger" on:click=move |_| remove(name.clone())>"Remove"</button> })}</td>
                            </tr>
                        }
                    })
                    .collect_view()
            })
        })
    };
    ui! {
        {heading("Registry")}
        <Status msg/>
        <div>
            <table id="registry" class="stacked tight w-full border-collapse">
                <thead><tr><th>"Name"</th><th>"Path"</th><th>"Status"</th><th>"Action"</th></tr></thead>
                <tbody><Suspense>{rows}</Suspense></tbody>
            </table>
        </div>
    }
}

/// The array at `v` (empty when absent).
pub fn rows_of(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

/// A JSON value as display text: strings bare, null empty.
pub fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

// --- Hub: General, Repos, Workflow ---

#[component]
fn GeneralPanel() -> impl IntoView {
    let session = use_session();
    let general = load(session, "/api/settings/general", RwSignal::new(0));
    let form = move || {
        general
            .get()
            .map(|r| or_error(r, |g| ui! { <GeneralForm g/> }))
    };
    ui! { {heading("General")} <Suspense>{form}</Suspense> }
}

#[component]
fn GeneralForm(g: Value) -> impl IntoView {
    let session = use_session();
    let msg = RwSignal::new(String::new());
    let name = RwSignal::new(text(&g["name"]));
    let description = RwSignal::new(text(&g["description"]));
    let hub = use_context::<HubInfo>();
    let save = move |_| {
        let body =
            json!({"name": name.get_untracked(), "description": description.get_untracked()});
        write(
            session,
            "PUT",
            "/api/settings/general",
            body,
            msg,
            move |v| {
                if let Some(HubInfo(h)) = hub {
                    h.update(|h| {
                        if let Some(h) = h.as_mut() {
                            h["name"] = v["name"].clone();
                            h["description"] = v["description"].clone();
                        }
                    });
                }
                msg.set("Saved.".into());
            },
        );
    };
    ui! {
        <div class="flex flex-wrap gap-x-4 gap-y-3 items-end">
            <Field label="Hub name"><input maxlength="80" bind:value=name/></Field>
            <Field label="Description" grow=true><input maxlength="500" bind:value=description/></Field>
            <button type="button" class="btn" on:click=save>"Save"</button>
        </div>
        <Status msg/>
    }
}

#[component]
fn ReposPanel() -> impl IntoView {
    let session = use_session();
    let repos = load(session, "/api/settings/repos", RwSignal::new(0));
    let body = move || {
        repos
            .get()
            .map(|r| or_error(r, |v| ui! { <ReposTable repos=rows_of(&v["repos"])/> }))
    };
    ui! { <div id="hub-repos" class="flex flex-col gap-4"><Suspense>{body}</Suspense></div> }
}

/// The badge class of a repo's access: push, read-only, not-found or not-checked.
fn access_badge(access: &str) -> &'static str {
    match access {
        "push" => "badge ok",
        "read-only" => "badge warn",
        "not-found" => "badge err",
        _ => "badge plain",
    }
}

/// The repos.json rows with Check access, and Edit and Delete in their menu; "Add repo…" and Edit
/// open the form.
#[component]
fn ReposTable(repos: Vec<Value>) -> impl IntoView {
    let session = use_session();
    let msg = RwSignal::new(String::new());
    let list = RwSignal::new(repos);
    let editing = RwSignal::new(None::<String>);
    let form_open = RwSignal::new(false);
    let fields = ["name", "github", "path", "default_branch", "description"]
        .map(|_| RwSignal::new(String::new()));
    let edit = move |cur: Option<Value>| {
        editing.set(cur.as_ref().map(|c| text(&c["name"])));
        for (f, k) in fields
            .iter()
            .zip(["name", "github", "path", "default_branch", "description"])
        {
            f.set(cur.as_ref().map(|c| text(&c[k])).unwrap_or_default());
        }
        form_open.set(true);
        super::palette::next_tick(|| super::client::focus("repo-name"));
    };
    let put = move |body: Value| {
        write(session, "PUT", "/api/settings/repos", body, msg, move |v| {
            list.set(rows_of(&v["repos"]));
            form_open.set(false);
            msg.set(String::new());
        })
    };
    let check = move |name: String| {
        msg.set(format!("Checking {name}…"));
        write(
            session,
            "POST",
            "/api/settings/repos/check",
            json!({"name": name}),
            msg,
            move |v| {
                list.set(rows_of(&v["repos"]));
                msg.set(String::new());
            },
        );
    };
    let submit = move |_| {
        let opt = |s: RwSignal<String>| match s.get_untracked().trim() {
            "" => Value::Null,
            t => json!(t),
        };
        let repo = json!({"name": fields[0].get_untracked().trim(), "github": fields[1].get_untracked().trim(), "path": opt(fields[2]),
            "default_branch": opt(fields[3]), "description": fields[4].get_untracked().trim()});
        put(match editing.get_untracked() {
            Some(name) => json!({"edit": {"name": name, "repo": repo}}),
            None => json!({"add": repo}),
        });
    };
    let rows = move || {
        let repos = list.get();
        if repos.is_empty() {
            return ui! { <tr><td colspan="7" class="text-muted">"No repos yet."</td></tr> }
                .into_any();
        }
        repos
            .into_iter()
            .map(|r| {
                let name = text(&r["name"]);
                let (n1, n2) = (name.clone(), name.clone());
                let description = Some(text(&r["description"])).filter(|d| !d.is_empty()).unwrap_or_else(|| "add a description".into());
                let access = Some(text(&r["access"])).filter(|a| !a.is_empty()).unwrap_or_else(|| "not-checked".into());
                let row = r.clone();
                let actions = vec![
                    MenuItem::new("Edit…", move || edit(Some(row.clone()))),
                    MenuItem::new("Delete…", move || {
                        if confirm(&format!("Delete repo {n2}?")) {
                            put(json!({"delete": n2.clone()}))
                        }
                    })
                    .danger(),
                ];
                ui! {
                    <tr>
                        <td data-label="Name"><b>{name.clone()}</b></td><td data-label="GitHub">{text(&r["github"])}</td><td data-label="Path">{text(&r["path"])}</td><td data-label="Default branch">{text(&r["default_branch"])}</td>
                        <td data-label="Description">{description}</td><td data-label="Access"><span class=access_badge(&access)>{access.clone()}</span></td>
                        <td><div class="row-acts">
                            <button type="button" class="btn btn-sm" on:click=move |_| check(n1.clone())>"Check access"</button>
                            <Menu label=format!("More for {name}") items=Signal::stored(actions)/>
                        </div></td>
                    </tr>
                }
            })
            .collect_view()
            .into_any()
    };
    let cancel = move |_| {
        form_open.set(false);
        super::palette::next_tick(|| super::client::focus("repo-add"));
    };
    let input = move |label: &'static str, i: usize, placeholder: &'static str| {
        ui! { <Field label=label grow={i == 4}><input id=(i == 0).then_some("repo-name") bind:value=fields[i] placeholder=placeholder/></Field> }
    };
    let add = ui! { <button type="button" id="repo-add" class="btn" disabled=move || form_open.get() on:click=move |_| edit(None)>"Add repo…"</button> };
    ui! {
        {heading_with("Repos", add)}
        <div>
            <table class="stacked tight w-full border-collapse">
                <thead><tr><th>"Name"</th><th>"GitHub"</th><th>"Path"</th><th>"Default branch"</th><th>"Description"</th><th>"Access"</th><th><span class="sr-only">"Actions"</span></th></tr></thead>
                <tbody>{rows}</tbody>
            </table>
        </div>
        <p class="m-0 text-xs text-muted">"Access is not-checked until you press Check access, which asks gh for your permission on the repo (push, read-only or not-found)."</p>
        <Show when=move || form_open.get()>
            <div class="flex flex-wrap gap-x-4 gap-y-3 items-end">
                {input("Name", 0, "")}{input("GitHub", 1, "owner/repo")}{input("Path", 2, "optional, absolute")}
                {input("Default branch", 3, "optional")}{input("Description", 4, "")}
                <button type="button" class="btn btn-ghost" on:click=cancel>"Cancel"</button>
                <button type="button" class="btn btn-primary" on:click=submit>{move || if editing.get().is_some() { "Save repo" } else { "Add repo" }}</button>
            </div>
            <p class="m-0 text-xs text-muted">"Saving a path checks it locally: the folder must be a clone whose origin is this GitHub repo."</p>
        </Show>
        <Status msg/>
    }
}

/// The gate values of a stage: a person decides, or the loop's agent review does.
const HUMAN: &str = "human";
const DELEGATED: &str = "delegated";

/// The gate value after its switch is pressed.
fn toggled(gate: &str) -> &'static str {
    if gate == HUMAN {
        DELEGATED
    } else {
        HUMAN
    }
}

#[component]
fn WorkflowPanel() -> impl IntoView {
    let session = use_session();
    let workflow = load(session, "/api/settings/workflow", RwSignal::new(0));
    let form = move || {
        workflow
            .get()
            .map(|r| or_error(r, |w| ui! { <WorkflowForm w/> }))
    };
    ui! {
        {heading("Gate policy")}
        <p class="m-0 text-sm text-muted">
            <b>"On"</b>" = "<b>"human"</b>": the loop stops at this stage and a person approves on the board or CLI (agent review is refused). "
            <b>"Off"</b>" = "<b>"delegated"</b>": the loop's agent review decides (board approval is refused). "
            "Changes apply only to stages that have not started."
        </p>
        <Suspense>{form}</Suspense>
    }
}

/// The gate policy as one switch per stage with a live preview, the runner limits, and a save bar that
/// appears only while the form differs from what was loaded.
#[component]
pub(crate) fn WorkflowForm(w: Value) -> impl IntoView {
    let session = use_session();
    let msg = RwSignal::new(String::new());
    let gates = STAGES.map(|s| RwSignal::new(text(&w["gates"][s])));
    let max_parallel = RwSignal::new(text(&w["max_parallel"]));
    let timeout = RwSignal::new(text(&w["stage_timeout"]));
    let auto = w["auto_compact"].as_u64().is_none();
    let compact_mode = RwSignal::new(if auto { "auto" } else { "number" }.to_owned());
    let compact_at = RwSignal::new(if auto {
        String::new()
    } else {
        text(&w["auto_compact"])
    });
    let values = move || {
        let limits = [max_parallel, timeout, compact_mode, compact_at].map(|s| s.get());
        (gates.map(|g| g.get()), limits)
    };
    let loaded = RwSignal::new(untrack(values));
    let dirty = Memo::new(move |_| loaded.with(|l| *l != values()));
    let discard = move |()| {
        let (g, limits) = loaded.get_untracked();
        for (sig, v) in gates.iter().zip(g) {
            sig.set(v);
        }
        for (sig, v) in [max_parallel, timeout, compact_mode, compact_at]
            .into_iter()
            .zip(limits)
        {
            sig.set(v);
        }
    };
    let save = move |()| {
        let g: serde_json::Map<String, Value> = STAGES
            .iter()
            .zip(gates)
            .map(|(s, v)| ((*s).to_owned(), json!(v.get_untracked())))
            .collect();
        let n = max_parallel
            .get_untracked()
            .trim()
            .parse::<u64>()
            .map_or(Value::Null, |n| json!(n));
        // Text that is not a whole number is sent as it is: the hub refuses it with the range.
        let threshold = if compact_mode.get_untracked() == "auto" {
            json!("auto")
        } else {
            let typed = compact_at.get_untracked();
            let typed = typed.trim();
            typed
                .parse::<u64>()
                .map_or_else(|_| json!(typed), |n| json!(n))
        };
        let body = json!({"gates": g, "max_parallel": n,
            "stage_timeout": timeout.get_untracked().trim(), "auto_compact": threshold});
        let sent = untrack(values);
        write(
            session,
            "PUT",
            "/api/settings/workflow",
            body,
            msg,
            move |_| {
                loaded.set(sent);
                msg.set("Saved. Stages that already started keep their policy.".into());
            },
        );
    };
    let switches = STAGES
        .iter()
        .zip(gates)
        .map(|(stage, sig)| {
            let on = move || sig.get() == HUMAN;
            let toggle = move |_| sig.set(toggled(&sig.get_untracked()).to_owned());
            ui! {
                <label>
                    <button type="button" role="switch" class="switch" class:on=on aria-checked=move || on().to_string()
                        aria-label=format!("{stage}: a person approves") on:click=toggle></button>
                    <b class="capitalize">{*stage}</b>
                    <span class="ml-auto text-xs text-muted">{move || sig.get()}</span>
                </label>
            }
        })
        .collect_view();
    let preview =
        Memo::new(move |_| policy_preview(&gates.map(|g| g.get()).each_ref().map(String::as_str)));
    ui! {
        <div class="gates">{switches}</div>
        <div class="callout accent">
            <b aria-hidden="true">"→"</b>
            <div><span id="policy-preview">{move || preview.get().0}</span>". "{move || preview.get().1}</div>
        </div>
        <details id="runner-limits" class="fold">
            <summary>{move || limits_text(&max_parallel.get(), &timeout.get(), &compact_mode.get(), &compact_at.get())}</summary>
            <div class="flex flex-col gap-3">
                <div class="flex flex-wrap gap-x-4 gap-y-3 items-end">
                    <Field label="Max parallel"><input type="number" min="1" max="16" bind:value=max_parallel/></Field>
                    <Field label="Stage timeout"><input bind:value=timeout/></Field>
                    <Field label="Auto-compact">
                        <select id="compact-mode" bind:value=compact_mode>
                            <option value="auto" selected=auto>"Claude's default"</option>
                            <option value="number" selected=!auto>"Set a threshold"</option>
                        </select>
                    </Field>
                    <Show when=move || compact_mode.with(|m| m != "auto")>
                        <Field label="Threshold (tokens)"><input id="compact-at" inputmode="numeric" placeholder="150000" aria-describedby="compact-help" bind:value=compact_at/></Field>
                    </Show>
                </div>
                <p id="compact-help" class="m-0 text-xs text-muted">"Auto-compact: Claude starts to compact about 33,000 tokens before the threshold. 100,000 is the lowest value, 1,000,000 the highest. Only sessions started after you save use it."</p>
                <p class="m-0 text-xs text-muted">"Max parallel and stage timeout are stored now and used by the runner later."</p>
            </div>
        </details>
        <SaveBar dirty discard=Callback::new(discard) save=Callback::new(save)/>
        <Status msg/>
    }
}

/// The runner limits in one line, for the closed fold.
fn limits_text(parallel: &str, timeout: &str, mode: &str, threshold: &str) -> String {
    let compact = match mode {
        "auto" => "Claude's default".to_owned(),
        _ => format!("{} tokens", threshold.trim()),
    };
    format!("Runner limits: {parallel} at a time, {timeout} per stage, auto-compact at {compact}")
}

/// The bar of a form that differs from what was loaded; nothing otherwise.
#[component]
pub(crate) fn SaveBar(
    #[prop(into)] dirty: Signal<bool>,
    discard: Callback<()>,
    save: Callback<()>,
) -> impl IntoView {
    ui! {
        <Show when=move || dirty.get()>
            <div class="flex gap-2 items-center justify-end">
                <span class="mr-auto text-xs text-muted">"Unsaved changes"</span>
                <button type="button" class="btn btn-ghost" on:click=move |_| discard.run(())>"Discard"</button>
                <button type="button" class="btn btn-primary" on:click=move |_| save.run(())>"Save"</button>
            </div>
        </Show>
    }
}

// --- Hub: GitHub (method A: the machine's gh accounts; method B: the hub's PAT) ---

/// The PAT's JSON field name in the GitHub routes (not the board access value).
const PAT_FIELD: &str = "token";
const PAT_CHECKLIST: &str = "Fine-grained PAT, only the hub repos: Contents RW, Pull requests RW, Metadata R, Checks R, Actions R";
const LOGIN: &str = "/api/settings/github/login";

#[component]
fn GitHubPanel() -> impl IntoView {
    let session = use_session();
    let state = RwSignal::new(None::<Result<Value, ApiError>>);
    let reload =
        move || spawn(async move { state.set(Some(session.get("/api/settings/github").await)) });
    Effect::new(move |_| reload());
    let body = move || {
        state
            .get()
            .map(|r| or_error(r, |st| ui! { <GitHubForm st state/> }))
    };
    ui! { <div id="hub-github" class="flex flex-col gap-4">{heading("GitHub")}{body}</div> }
}

#[component]
fn GitHubForm(st: Value, state: RwSignal<Option<Result<Value, ApiError>>>) -> impl IntoView {
    let session = use_session();
    let msg = RwSignal::new(String::new());
    let put = move |body: Value| {
        write(
            session,
            "PUT",
            "/api/settings/github",
            body,
            msg,
            move |v| state.set(Some(Ok(v))),
        )
    };
    let method = text(&st["method"]);
    let m = method.clone();
    let body = if method == "B" {
        ui! { <GitHubB b=st["b"].clone() put msg state/> }.into_any()
    } else {
        ui! { <GitHubA a=st["a"].clone() put state/> }.into_any()
    };
    ui! {
        <div class="flex gap-2 items-end">
            <Field label="Auth method">
                <select on:change=move |ev| put(json!({"method": event_target_value(&ev)}))>
                    <option value="A" selected={m == "A"}>"A: gh login on this machine"</option>
                    <option value="B" selected={m == "B"}>"B: hub PAT (fine-grained)"</option>
                </select>
            </Field>
        </div>
        {keychain_line(&st)}
        {body}
        <Status msg/>
    }
}

/// Where the secrets live; the test keychain is flagged.
fn keychain_line(st: &Value) -> AnyView {
    match text(&st["keychain"]).as_str() {
        "fake (test)" => {
            ui! { <p class="m-0"><span class="badge err">"keychain: fake (test)"</span></p> }
                .into_any()
        }
        k => ui! { <p class="m-0 text-sm text-muted">{format!("keychain: {k}")}</p> }.into_any(),
    }
}

#[component]
fn GitHubA(
    a: Value,
    put: impl Fn(Value) + Copy + Send + Sync + 'static,
    state: RwSignal<Option<Result<Value, ApiError>>>,
) -> impl IntoView {
    let status = if a["gh"] == "missing" {
        "gh: missing. Install the GitHub CLI (gh 2.40 or later)."
    } else if a["logged_in"] == true {
        "gh: signed in"
    } else {
        "gh: not signed in"
    };
    let accounts = rows_of(&a["accounts"]);
    let rows = accounts
        .iter()
        .map(|x| {
            let login = text(&x["login"]);
            let active = x["active"] == true;
            let (l1, l2) = (login.clone(), login.clone());
            ui! {
                <tr>
                    <td>{format!("{login}{}", if active { " (active)" } else { "" })}</td>
                    <td class="flex gap-1">
                        {(!active).then(|| ui! { <button type="button" class="btn btn-sm btn-ghost" on:click=move |_| put(json!({"switch": l1.clone()}))>"Switch"</button> })}
                        <button type="button" class="btn btn-sm btn-danger" on:click=move |_| if confirm(&format!("Sign out {l2} from gh on this machine?")) { put(json!({"logout": l2.clone()})) }>"Sign out"</button>
                    </td>
                </tr>
            }
        })
        .collect_view();
    ui! {
        <div class="flex flex-col gap-2">
            <p class="m-0">{status}</p>
            {(!accounts.is_empty()).then(|| ui! {
                <div class="overflow-x-auto"><table class="w-full border-collapse">
                    <thead><tr><th>"Account"</th><th>"Action"</th></tr></thead><tbody>{rows}</tbody>
                </table></div>
            })}
            <SignIn state/>
            <p class="m-0 text-xs text-muted">"Or run dtech-aidlc github login in a terminal."</p>
        </div>
    }
}

// --- Hub: Machine → Tools ---

const TOOLS: &str = "/api/settings/tools";
/// What "Update to stable" does, asked before it runs (spec R13, plan fix 6, risk K3).
const UPDATE_CONFIRM: &str = "Installs the latest stable Rust for every runner session. A container recreate returns to the image toolchain. Until then it uses up to about 1 GB more disk, and a session that starts during the update may fail its build.";
const TOOLS_NOTE: &str = "The versions runner sessions use. Rust updates stay until the container is recreated; each update is recorded in the settings audit.";

/// The tool versions and the Rust update. Polls every 2 s while the update runs.
#[component]
fn ToolsPanel() -> impl IntoView {
    let session = use_session();
    let state = RwSignal::new(None::<Result<Value, ApiError>>);
    let reload = move || spawn(async move { state.set(Some(session.get(TOOLS).await)) });
    Effect::new(move |_| reload());
    // While the job runs, ask again every 2 s (the view is dropped when the panel closes).
    Effect::new(move |_| {
        if matches!(state.get(), Some(Ok(v)) if v["job"]["state"] == "running") {
            set_timeout(reload, std::time::Duration::from_secs(2));
        }
    });
    let msg = RwSignal::new(String::new());
    let install = Callback::new(move |action: String| {
        if confirm(UPDATE_CONFIRM) {
            write(
                session,
                "POST",
                "/api/settings/tools/install",
                json!({"action": action}),
                msg,
                move |_| reload(),
            )
        }
    });
    let body = move || {
        state
            .get()
            .map(|r| or_error(r, |data| ui! { <ToolsTable data install/> }))
    };
    ui! {
        <div id="hub-tools" class="flex flex-col gap-4">
            {heading("Tools")}
            <p class="m-0 text-sm text-muted">{TOOLS_NOTE}</p>
            {body}
            <Status msg/>
        </div>
    }
}

/// The tools table (Tool, Version, Action) and the update job, from `GET /api/settings/tools`.
/// `install` gets a managed row's action. Output is only ever text.
#[component]
fn ToolsTable(data: Value, install: Callback<String>) -> impl IntoView {
    let running = data["job"]["state"] == "running";
    let rows = rows_of(&data["tools"])
        .into_iter()
        .map(|t| {
            let version = match t["status"].as_str() {
                Some("installed") => ui! { <span class="font-mono">{text(&t["version"])}</span> }.into_any(),
                Some("failed") => ui! { <span class="err">{text(&t["error"])}</span> }.into_any(),
                _ => ui! { <span class="text-muted">"not installed"</span> }.into_any(),
            };
            let action = match t["action"].as_str().filter(|_| t["managed"] == true) {
                Some(a) => {
                    let a = a.to_owned();
                    ui! { <button type="button" class="btn btn-sm btn-primary" disabled=running on:click=move |_| install.run(a.clone())>"Update to stable"</button> }.into_any()
                }
                None => ui! { <span class="text-xs text-muted">{text(&t["hint"])}</span> }.into_any(),
            };
            ui! {
                <tr>
                    <td class="whitespace-normal"><b>{text(&t["label"])}</b><div class="tool-path text-xs text-muted font-mono">{text(&t["path"])}</div></td>
                    <td data-label="Version" class="whitespace-normal">{version}</td>
                    <td class="whitespace-normal">{action}</td>
                </tr>
            }
        })
        .collect_view();
    ui! {
        <div><table class="tools stacked tight w-full border-collapse">
            <thead><tr><th>"Tool"</th><th>"Version"</th><th>"Action"</th></tr></thead>
            <tbody>{rows}</tbody>
        </table></div>
        {tools_job(&data["job"])}
    }
}

/// The update job: running (step n of m), done (`before → after`), or failed with its step,
/// exit, error and output tail in an alert.
fn tools_job(job: &Value) -> Option<AnyView> {
    let line = |s: String| ui! { <p class="m-0 text-sm" role="status">{s}</p> }.into_any();
    match job["state"].as_str()? {
        "running" => Some(line(format!(
            "Updating Rust: step {} of {}…",
            text(&job["step"]),
            text(&job["steps"])
        ))),
        "succeeded" => Some(line(format!(
            "Rust updated: {} → {}",
            text(&job["before"]),
            text(&job["after"])
        ))),
        "failed" => {
            let exit = job["exit"]
                .as_i64()
                .map_or_else(String::new, |c| format!(" (exit {c})"));
            let head = format!(
                "Rust update failed at step {}{exit}: {}",
                text(&job["step"]),
                text(&job["error"])
            );
            Some(
                ui! {
                    <div class="callout err flex-col" role="alert">
                        <p class="m-0">{head}</p>
                        <pre class="m-0 overflow-auto max-h-[40vh] text-xs whitespace-pre-wrap">{text(&job["output_tail"])}</pre>
                    </div>
                }
                .into_any(),
            )
        }
        _ => None,
    }
}

/// Device-code sign-in: gh prints a code; the person opens the link and types it. Polls every 2 s.
#[component]
fn SignIn(state: RwSignal<Option<Result<Value, ApiError>>>) -> impl IntoView {
    let session = use_session();
    let flow = RwSignal::new(None::<Result<Value, ApiError>>);
    let poll = move || {
        spawn(async move {
            let r = session.get(LOGIN).await;
            if matches!(&r, Ok(v) if v["state"] == "done") {
                state.set(Some(session.get("/api/settings/github").await));
                return;
            }
            flow.set(Some(r));
        })
    };
    Effect::new(move |_| poll());
    // While a code is shown, ask again every 2 s (the view is dropped when the panel closes).
    Effect::new(move |_| {
        if matches!(flow.get(), Some(Ok(v)) if v["state"] == "waiting") {
            set_timeout(poll, std::time::Duration::from_secs(2));
        }
    });
    let start = move |_| {
        spawn(async move {
            match session.send("POST", LOGIN, &json!({})).await {
                Ok(v) => flow.set(Some(Ok(v))),
                Err(ApiError::Status(409, mut v)) => {
                    v["state"] = json!("waiting");
                    flow.set(Some(Ok(v)));
                }
                Err(e) => flow.set(Some(Err(e))),
            }
        })
    };
    let cancel = move |_| {
        spawn(async move {
            let _ = session.send("DELETE", LOGIN, &json!({})).await;
            flow.set(Some(Ok(json!({"state": "idle"}))));
        })
    };
    let view = move || {
        match flow.get() {
        Some(Ok(v)) if v["state"] == "waiting" => {
            let url = text(&v["url"]);
            let href = url.clone();
            ui! {
                <p class="m-0">"Open the link and enter this code:"</p>
                <code class="text-2xl select-all">{text(&v["code"])}</code>
                <a href=href target="_blank" rel="noopener">{url}</a>
                <div class="flex gap-2"><button type="button" class="btn btn-ghost" on:click=cancel>"Cancel"</button></div>
            }
            .into_any()
        }
        Some(Ok(v)) => ui! {
            {(v["state"] == "error").then(|| ui! { <p class="m-0 text-sm text-err-text">{format!("Sign in failed: {}", text(&v["message"]))}</p> })}
            <div><button type="button" class="btn btn-primary" on:click=start>"Sign in"</button></div>
        }
        .into_any(),
        Some(Err(e)) => ui! {
            <p class="m-0 text-sm text-err-text">{e.to_string()}</p>
            <div><button type="button" class="btn btn-primary" on:click=start>"Sign in"</button></div>
        }
        .into_any(),
        None => ().into_any(),
    }
    };
    ui! { <div class="flex flex-col gap-2">{view}</div> }
}

#[component]
fn GitHubB(
    b: Value,
    put: impl Fn(Value) + Copy + Send + Sync + 'static,
    msg: RwSignal<String>,
    state: RwSignal<Option<Result<Value, ApiError>>>,
) -> impl IntoView {
    let session = use_session();
    let token = RwSignal::new(String::new());
    let set = b["set"] == true;
    let test = move |_| {
        let pat = token.get_untracked();
        let body = if pat.is_empty() {
            json!({})
        } else {
            json!({ PAT_FIELD: pat })
        };
        msg.set("Testing…".into());
        spawn(async move {
            match session
                .send("POST", "/api/settings/github/test", &body)
                .await
            {
                Err(e) => msg.set(e.to_string()),
                Ok(v) if !pat.is_empty() => {
                    let expires = v["expires_at"]
                        .as_str()
                        .map(|e| format!(", expires {e}"))
                        .unwrap_or_default();
                    msg.set(format!(
                        "PAT works for {}{expires}. Not saved yet.",
                        text(&v["login"])
                    ));
                }
                Ok(_) => state.set(Some(session.get("/api/settings/github").await)),
            }
        });
    };
    let save = move |_| {
        let pat = token.get_untracked();
        if pat.is_empty() {
            return msg.set("Paste a PAT first.".into());
        }
        token.set(String::new());
        put(json!({ PAT_FIELD: pat }));
    };
    let summary = if set {
        format!(
            "Token: {}{}",
            text(&b["last4"]),
            b["login"]
                .as_str()
                .map(|l| format!(" · login {l}"))
                .unwrap_or_else(|| " · not tested".into())
        )
    } else {
        "Token: not set".to_owned()
    };
    let expiry = match b["expires_at"].as_str() {
        Some(at) => format!("Expiry: {at} ({} days)", text(&b["expires_in_days"])),
        None => "Expiry: unknown (GitHub sent no expiry)".to_owned(),
    };
    let placeholder = if set {
        format!("{} (paste a new PAT to replace)", text(&b["last4"]))
    } else {
        "github_pat_…".to_owned()
    };
    ui! {
        <div class="flex flex-col gap-2">
            <p class="m-0">{summary}</p>
            {set.then(|| ui! { <p class="m-0 text-sm text-muted">{expiry}</p> })}
            {(b["warn"] == true).then(|| ui! { <p class="m-0 callout warn">{format!("The PAT expires in {} days; replace it soon.", text(&b["expires_in_days"]))}</p> })}
            <div class="flex flex-wrap gap-2 items-end">
                <Field label="Token"><input type="password" autocomplete="new-password" placeholder=placeholder bind:value=token/></Field>
                <button type="button" class="btn" on:click=test>"Test"</button>
                <button type="button" class="btn btn-primary" on:click=save>{if set { "Replace" } else { "Save" }}</button>
                {set.then(|| ui! { <button type="button" class="btn btn-danger" on:click=move |_| if confirm("Remove the hub PAT from the keychain?") { put(json!({"remove_token": true})) }>"Remove"</button> })}
            </div>
            <p class="m-0 text-xs text-muted">{PAT_CHECKLIST}</p>
        </div>
    }
}

// --- Hub: AI profiles and Agents ---

const ALIASES: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];
const KEY_WARN: &str = "Use a key made only for this hub; agents can read their own environment.";

#[component]
fn AiPanel() -> impl IntoView {
    let session = use_session();
    let state = RwSignal::new(None::<Result<Value, ApiError>>);
    Effect::new(move |_| {
        spawn(async move { state.set(Some(session.get("/api/settings/ai").await)) })
    });
    let body = move || {
        state
            .get()
            .map(|r| or_error(r, |st| ui! { <AiProfiles st state/> }))
    };
    ui! { <div id="hub-ai" class="flex flex-col gap-4">{body}</div> }
}

#[component]
fn AiProfiles(st: Value, state: RwSignal<Option<Result<Value, ApiError>>>) -> impl IntoView {
    let session = use_session();
    let msg = RwSignal::new(String::new());
    let put = move |body: Value| {
        write(session, "PUT", "/api/settings/ai", body, msg, move |v| {
            state.set(Some(Ok(v)))
        })
    };
    let test = move |name: String| {
        msg.set(format!(
            "Testing {name} (a short answer and a picture per model)…"
        ));
        spawn(async move {
            match session
                .send("POST", "/api/settings/ai/test", &json!({"profile": name}))
                .await
            {
                Err(ApiError::Status(status, b)) => msg.set(
                    b["message"]
                        .as_str()
                        .map_or_else(|| format!("Test failed ({status})"), str::to_owned),
                ),
                Err(e) => msg.set(e.to_string()),
                Ok(_) => state.set(Some(session.get("/api/settings/ai").await)),
            }
        });
    };
    let dialog_open = RwSignal::new(false);
    let editing = RwSignal::new(None::<Value>);
    // Closing without Save still shows what a sign-in stored.
    let close_profile = move || {
        dialog_open.set(false);
        spawn(async move { state.set(Some(session.get("/api/settings/ai").await)) });
    };
    let open = move |p: Option<Value>| {
        editing.set(p);
        dialog_open.set(true);
    };
    let options_open = RwSignal::new(false);
    let optioned = RwSignal::new(Value::Null);
    let options = move |p: Value| {
        optioned.set(p);
        options_open.set(true);
    };
    // Closing without Save still shows what a Test stored.
    let close_options = move || {
        options_open.set(false);
        spawn(async move {
            match session.get("/api/settings/ai").await {
                Ok(v) => {
                    state.try_set(Some(Ok(v)));
                }
                Err(e) => {
                    msg.try_set(format!("Could not refresh the profiles: {e}"));
                }
            }
        });
    };
    let active = text(&st["active"]);
    let last_test = |t: &Value| {
        if t.is_null() {
            return "never".to_owned();
        }
        let parts: Vec<String> = rows_of(&t["results"])
            .iter()
            .map(|p| {
                format!(
                    "{} {} {} ms",
                    text(&p["model"]),
                    text(&p["status"]),
                    text(&p["ms"])
                )
            })
            .collect();
        format!(
            "{} · {}",
            parts.join(", "),
            local(t["at"].as_str().unwrap_or(""))
        )
    };
    let rows = rows_of(&st["profiles"])
        .into_iter()
        .map(|p| {
            let name = text(&p["name"]);
            let is_active = name == active;
            let key = match p["kind"].as_str() {
                Some("machine") => "Claude Code login".to_owned(),
                Some("oauth") => p["key"].as_str().map_or_else(|| "not signed in".to_owned(), |k| format!("token {k}")),
                _ => p["key"].as_str().unwrap_or("not set").to_owned(),
            };
            let endpoint = match (text(&p["base_url"]), p["format"].as_str()) {
                (u, Some("openai")) => format!("{u} (OpenAI)"),
                (u, _) => u,
            };
            let (n1, n2, n3) = (name.clone(), name.clone(), name.clone());
            let profile = p.clone();
            let with_options = p.clone();
            let mut actions = vec![
                MenuItem::new("Edit…", move || open(Some(profile.clone()))),
                MenuItem::new("Reasoning and images…", move || options(with_options.clone())),
            ];
            if !is_active {
                actions.insert(0, MenuItem::new("Set active", move || put(json!({"active": n1.clone()}))));
                actions.push(
                    MenuItem::new("Delete…", move || {
                        if confirm(&format!("Delete AI profile {n3}?")) {
                            put(json!({"delete": n3.clone()}))
                        }
                    })
                    .danger(),
                );
            }
            ui! {
                <tr>
                    <td data-label="Profile"><b>{name.clone()}</b>{is_active.then_some(" (active)")}</td>
                    <td data-label="Kind">{text(&p["kind"])}</td><td data-label="Endpoint">{endpoint}</td><td data-label="Key">{key}</td><td data-label="Last test" data-vague="">{last_test(&p["last_test"])}</td>
                    <td><div class="row-acts">
                        <button type="button" class="btn btn-sm" title="Costs a few tokens: a short answer and a picture per model" on:click=move |_| test(n2.clone())>"Test (costs tokens)"</button>
                        <Menu label=format!("More for {name}") items=Signal::stored(actions)/>
                    </div></td>
                </tr>
            }
        })
        .collect_view();
    let preview = match st["env_preview"].as_array() {
        Some(kv) => {
            let lines: Vec<String> = kv
                .iter()
                .map(|p| format!("{}={}", text(&p[0]), text(&p[1])))
                .collect();
            let t = if lines.is_empty() {
                "(no ANTHROPIC_* variables)".to_owned()
            } else {
                lines.join("\n")
            };
            ui! { <pre class="m-0 text-xs">{t}</pre> }.into_any()
        }
        None => {
            ui! { <p class="m-0 text-sm text-err-text">{text(&st["env_error"])}</p> }.into_any()
        }
    };
    let add = ui! { <button type="button" class="btn" on:click=move |_| open(None)>"Add profile…"</button> };
    ui! {
        {heading_with("AI profiles", add)}
        {keychain_line(&st)}
        {(st["warn_machine_unverified"] == true).then(|| ui! { <p class="m-0 callout warn">"Claude Code login on this machine is not verified; run Test"</p> })}
        <div><table class="stacked tight w-full border-collapse">
            <thead><tr><th>"Profile"</th><th>"Kind"</th><th>"Endpoint"</th><th>"Key"</th><th>"Last test"</th><th><span class="sr-only">"Actions"</span></th></tr></thead>
            <tbody>{rows}</tbody>
        </table></div>
        <Fold title="Session env of the active profile (secrets masked)">{preview}</Fold>
        <Status msg/>
        <Modal title="AI profile" open=dialog_open cancel=move |()| close_profile()>
            {move || ui! { <ProfileForm cur=editing.get() open=dialog_open state cancel=move |()| close_profile()/> }}
        </Modal>
        <Modal title="Reasoning and images" open=options_open cancel=move |()| close_options()>
            <ProfileOptions profile=optioned.get_untracked() saved=move |v| { options_open.set(false); state.set(Some(Ok(v))) } cancel=move |()| close_options()/>
        </Modal>
    }
    .into_any()
}

/// `(value, label)` of each profile kind.
const KINDS: [(&str, &str); 4] = [
    ("machine", "Claude Code login on this machine"),
    ("oauth", "Claude account (sign in)"),
    ("apikey", "Anthropic API key"),
    ("endpoint", "Custom endpoint"),
];
const FORMATS: [(&str, &str); 2] = [
    ("anthropic", "Anthropic Messages"),
    ("openai", "OpenAI Chat Completions"),
];
const AI_LOGIN: &str = "/api/settings/ai/login";

/// Whether a profile kind takes a typed key: not `machine` (Claude Code's own login) and not
/// `oauth` (Sign in with Claude stores the token).
fn takes_key(kind: &str) -> bool {
    !matches!(kind, "machine" | "oauth")
}

/// A `<select>` of `(value, label)` options bound to `sig`.
fn labeled_select(
    sig: RwSignal<String>,
    options: &'static [(&'static str, &'static str)],
) -> impl IntoView {
    ui! {
        <select on:change=move |ev| sig.set(event_target_value(&ev))>
            {options.iter().map(|(v, l)| ui! { <option value=*v selected=move || sig.get() == *v>{*l}</option> }).collect_view()}
        </select>
    }
}

/// Add/Edit a profile: fields per kind, Fetch models into the alias table, default model, a
/// write-only key, and for `oauth` the Claude sign-in.
#[component]
fn ProfileForm(
    cur: Option<Value>,
    open: RwSignal<bool>,
    state: RwSignal<Option<Result<Value, ApiError>>>,
    #[prop(into)] cancel: Callback<()>,
) -> impl IntoView {
    let session = use_session();
    let msg = RwSignal::new(String::new());
    let c = cur.clone().unwrap_or(Value::Null);
    let editing = cur.is_some();
    let stored = StoredValue::new(c.clone());
    let name = RwSignal::new(text(&c["name"]));
    let kind = RwSignal::new(c["kind"].as_str().unwrap_or("machine").to_owned());
    let url = RwSignal::new(text(&c["base_url"]));
    let format = RwSignal::new(c["format"].as_str().unwrap_or("anthropic").to_owned());
    let auth = RwSignal::new(c["auth"].as_str().unwrap_or("bearer").to_owned());
    let models = ALIASES.map(|a| RwSignal::new(text(&c["models"][a])));
    let default_model = RwSignal::new(text(&c["default_model"]));
    // A profile that names models opens with them in view; Fetch models opens them too.
    let has_models = c["models"].as_object().is_some_and(|m| !m.is_empty())
        || c["default_model"].as_str().is_some_and(|m| !m.is_empty());
    let key = RwSignal::new(String::new());
    let available = RwSignal::new(Vec::<String>::new());
    let key_placeholder = StoredValue::new(c["key"].as_str().map_or_else(
        || "key".to_owned(),
        |k| format!("{k} (leave empty to keep)"),
    ));
    // The profile as the PUT body wants it.
    let body = move || {
        let k = kind.get_untracked();
        let mut p = json!({"name": name.get_untracked().trim(), "kind": k});
        if k == "endpoint" {
            p["base_url"] = json!(url.get_untracked().trim());
            p["format"] = json!(format.get_untracked());
            if format.get_untracked() == "anthropic" {
                p["auth"] = json!(auth.get_untracked());
            }
        }
        let m: serde_json::Map<String, Value> = ALIASES
            .iter()
            .zip(models)
            .filter_map(|(a, s)| {
                Some(s.get_untracked().trim().to_owned())
                    .filter(|v| !v.is_empty())
                    .map(|v| ((*a).to_owned(), json!(v)))
            })
            .collect();
        if !m.is_empty() {
            p["models"] = Value::Object(m);
        }
        if !default_model.get_untracked().trim().is_empty() {
            p["default_model"] = json!(default_model.get_untracked().trim());
        }
        with_stored_options(p, &stored.get_value())
    };
    // Saves the profile, then a typed key; `then` gets the new AI view. With `refresh` the AI
    // panel shows that view at once, which redraws the panel and so closes this dialog: Sign in
    // with Claude saves without it, so its steps stay on screen (the panel refreshes on close).
    let save_with = move |refresh: bool, then: Box<dyn FnOnce(Value) + 'static>| {
        let p = body();
        let k = kind.get_untracked();
        let key_value = key.get_untracked();
        spawn(async move {
            let r = match session
                .send("PUT", "/api/settings/ai", &json!({"profile": p}))
                .await
            {
                Ok(_) if !key_value.is_empty() && takes_key(&k) => {
                    key.set(String::new());
                    session
                        .send(
                            "PUT",
                            "/api/settings/ai",
                            &json!({"key": {"profile": p["name"], "value": key_value}}),
                        )
                        .await
                }
                other => other,
            };
            match r {
                Ok(v) => {
                    if refresh {
                        state.set(Some(Ok(v.clone())));
                    }
                    then(v);
                }
                Err(e) => msg.set(e.to_string()),
            }
        });
    };
    let save = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        save_with(true, Box::new(move |_| open.set(false)));
    };
    let fetch = move |_| {
        msg.set("Fetching models…".into());
        let mut req = json!({"kind": kind.get_untracked()});
        if editing {
            req["profile"] = json!(name.get_untracked().trim());
        }
        if kind.get_untracked() == "endpoint" {
            req["base_url"] = json!(url.get_untracked().trim());
            req["format"] = json!(format.get_untracked());
            req["auth"] = json!(auth.get_untracked());
        }
        if !key.get_untracked().is_empty() {
            req["key"] = json!(key.get_untracked());
        }
        spawn(async move {
            match session.send("POST", "/api/settings/ai/models", &req).await {
                Ok(v) => {
                    let ids: Vec<String> = rows_of(&v["models"]).iter().map(text).collect();
                    msg.set(format!("{} models; pick one per alias below", ids.len()));
                    available.set(ids);
                }
                Err(ApiError::Status(_, b)) if b["message"].is_string() => {
                    msg.set(text(&b["message"]))
                }
                Err(e) => msg.set(e.to_string()),
            }
        });
    };
    let alias_rows = ALIASES
        .iter()
        .zip(models)
        .map(|(a, s)| ui! { <tr><td>{*a}</td><td><input bind:value=s list="ai-models" placeholder="model id (optional)"/></td></tr> })
        .collect_view();
    let url_placeholder = move || {
        if format.get() == "openai" {
            "api.openai.com/v1 (https base that ends in /v1)"
        } else {
            "gateway.example/anthropic (https or localhost)"
        }
    };
    ui! {
        <form class="modal-form" on:submit=save>
            <div class="modal-bd">
            <Field label="Name"><input bind:value=name disabled=editing/></Field>
            <Field label="Kind">{labeled_select(kind, &KINDS)}</Field>
            <Show when=move || kind.get() == "endpoint">
                <div class="flex flex-col gap-2">
                    <Field label="API format">{labeled_select(format, &FORMATS)}</Field>
                    <Field label="Base URL"><input bind:value=url placeholder=url_placeholder/></Field>
                    <Show when=move || format.get() == "anthropic">
                        <Field label="Auth header">{labeled_select(auth, &[("bearer", "Authorization: Bearer"), ("apikey", "x-api-key")])}</Field>
                    </Show>
                    <Show when=move || format.get() == "openai">
                        <p class="m-0 text-xs text-muted">"Sessions reach this endpoint through a local proxy that turns Claude Code's Anthropic requests into Chat Completions."</p>
                    </Show>
                </div>
            </Show>
            <Show when=move || takes_key(&kind.get())>
                <div class="flex flex-col gap-1">
                    <Field label="API key or token"><input type="password" autocomplete="new-password" placeholder=move || key_placeholder.get_value() bind:value=key/></Field>
                    <p class="m-0 text-xs text-err-text">{KEY_WARN}</p>
                </div>
            </Show>
            <Show when=move || kind.get() == "oauth">
                <p class="m-0 text-xs text-muted">"No API key: Sign in with Claude stores a long-lived (1-year) token from your Claude subscription as this profile's key."</p>
                <ClaudeSignIn name save_with/>
            </Show>
            <Show when=move || kind.get() != "machine">
                <div class="flex gap-2 items-center">
                    <button type="button" class="btn btn-sm" on:click=fetch>"Fetch models"</button>
                    <span class="text-xs text-muted">{move || if kind.get() == "oauth" {
                        "Lists the models with the signed-in token"
                    } else {
                        "Lists the endpoint's models with the key above, or the stored key"
                    }}</span>
                </div>
            </Show>
            <datalist id="ai-models">
                {move || available.get().into_iter().map(|m| ui! { <option value=m.clone()></option> }).collect_view()}
            </datalist>
            <details class="fold" prop:open=move || has_models || !available.with(Vec::is_empty)>
                <summary>"Models · optional (default model and one id per alias)"</summary>
                <table class="w-full border-collapse">
                    <thead><tr><th>"Alias"</th><th>"Model id"</th></tr></thead>
                    <tbody>{alias_rows}</tbody>
                </table>
                <Field label="Default model"><input bind:value=default_model list="ai-models" placeholder="alias or model id (optional)"/></Field>
            </details>
            <p class="m-0 text-sm text-err-text" role="alert">{move || msg.get()}</p>
            </div>
            <div class="modal-ft">
                <button type="button" class="btn btn-ghost" on:click=move |_| cancel.run(())>"Close"</button>
                <button type="submit" class="btn btn-primary">"Save"</button>
            </div>
        </form>
    }
}

/// Sign in with Claude (`claude setup-token` on the server): save the profile, open the link,
/// paste the code the page shows; the token is stored as the profile's key.
#[component]
fn ClaudeSignIn(
    name: RwSignal<String>,
    save_with: impl Fn(bool, Box<dyn FnOnce(Value) + 'static>) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let session = use_session();
    let flow = RwSignal::new(json!({"state": "idle"}));
    let code = RwSignal::new(String::new());
    let show = move |r: Result<Value, ApiError>| {
        match r {
        Ok(v) => flow.set(v),
        Err(ApiError::Status(_, b)) => flow.set(json!({"state": "error", "message": b["message"].as_str().or(b["error"].as_str()).unwrap_or("failed")})),
        Err(e) => flow.set(json!({"state": "error", "message": e.to_string()})),
    }
    };
    let poll = move || spawn(async move { show(session.get(AI_LOGIN).await) });
    Effect::new(move |_| {
        if matches!(flow.get()["state"].as_str(), Some("waiting" | "verifying")) {
            set_timeout(poll, std::time::Duration::from_secs(2));
        }
    });
    let start = move |_| {
        flow.set(json!({"state": "starting"}));
        save_with(
            false,
            Box::new(move |_| {
                let profile = name.get_untracked().trim().to_owned();
                spawn(async move {
                    show(
                        session
                            .send("POST", AI_LOGIN, &json!({"profile": profile}))
                            .await,
                    )
                });
            }),
        );
    };
    let submit = move |_| {
        let c = code.get_untracked().trim().to_owned();
        code.set(String::new());
        spawn(async move { show(session.send("POST", AI_LOGIN, &json!({"code": c})).await) });
    };
    let cancel = move |_| {
        spawn(async move {
            let _ = session.send("DELETE", AI_LOGIN, &json!({})).await;
            flow.set(json!({"state": "idle"}));
        })
    };
    let view = move || {
        let v = flow.get();
        match v["state"].as_str().unwrap_or("idle") {
            "starting" => ui! { <p class="m-0 text-sm">"Starting claude setup-token…"</p> }.into_any(),
            "waiting" => {
                let url = text(&v["url"]);
                ui! {
                    <ol class="m-0 pl-5 text-sm flex flex-col gap-1">
                        <li>"Open the Claude sign-in page and approve access."</li>
                        <li>"Copy the code the page shows, paste it here."</li>
                    </ol>
                    <div class="flex gap-2 items-center">
                        <a class="btn btn-sm btn-primary" href=url.clone() target="_blank" rel="noopener noreferrer">"Open sign-in page ↗"</a>
                        <input class="grow font-mono text-xs" readonly aria-label="Sign-in link" prop:value=url.clone()/>
                    </div>
                    <div class="flex gap-2">
                        <input class="grow" bind:value=code placeholder="code from claude.ai"/>
                        <button type="button" class="btn btn-sm btn-primary" on:click=submit>"Submit code"</button>
                        <button type="button" class="btn btn-sm btn-ghost" on:click=cancel>"Cancel"</button>
                    </div>
                }
                .into_any()
            }
            "verifying" => ui! { <p class="m-0 text-sm">"Checking the code…"</p> }.into_any(),
            "done" => ui! { <p class="m-0 text-sm text-ok">"Signed in: the token is stored as this profile's key."</p> }.into_any(),
            s => ui! {
                {(s == "error").then(|| ui! { <p class="m-0 text-sm text-err-text">{format!("Sign in failed: {}", text(&v["message"]))}</p> })}
                <div><button type="button" class="btn btn-sm btn-primary" on:click=start>"Sign in with Claude"</button></div>
            }
            .into_any(),
        }
    };
    ui! { <div class="callout info flex-col">{view}</div> }
}

/// The model choices of an agent row: `default` clears the config entry.
const AGENT_MODELS: [(&str, &str); 6] = [
    ("default", "Default"),
    ("opus", "opus"),
    ("sonnet", "sonnet"),
    ("haiku", "haiku"),
    ("fable", "fable"),
    ("inherit", "inherit (session model)"),
];
const AGENTS: &str = "/api/settings/agents";

/// The model of each stage agent, editable, and the model it resolves to under the active
/// profile, and one menu to reload all of them or one.
#[component]
fn AgentsPanel() -> impl IntoView {
    let session = use_session();
    let state = RwSignal::new(None::<Result<Value, ApiError>>);
    let msg = RwSignal::new(String::new());
    let refresh = move || spawn(async move { state.set(Some(session.get(AGENTS).await)) });
    Effect::new(move |_| refresh());
    // "All agents" reads the models again; one agent's entry writes its model to its files again.
    let reload = move |agent: String| {
        spawn(async move {
            match session.send("PUT", AGENTS, &json!({"reload": agent})).await {
                Ok(v) => {
                    state.set(Some(Ok(v)));
                    msg.set(format!("{agent}: reloaded."));
                }
                Err(e) => msg.set(e.to_string()),
            }
        })
    };
    let reload_items = Signal::derive(move || {
        let Some(Ok(v)) = state.get() else {
            return vec![];
        };
        let all = MenuItem::new("All agents", move || {
            msg.set(String::new());
            refresh()
        })
        .hint("Read the models again");
        let one = rows_of(&v["agents"]).into_iter().map(|a| {
            let agent = text(&a["agent"]);
            MenuItem::new(agent.clone(), move || reload(agent.clone()))
        });
        std::iter::once(all).chain(one).collect()
    });
    let body = move || {
        state.get().map(|r| {
            or_error(r, |v| {
                let rows = rows_of(&v["agents"])
                    .into_iter()
                    .map(|a| ui! { <AgentRow a state msg/> })
                    .collect_view();
                ui! {
                    <p class="m-0 text-sm text-muted">{format!("Active AI profile: {}. A model change applies to sessions started from now on.", text(&v["profile"]))}</p>
                    <div><table class="stacked tight w-full border-collapse">
                        <thead><tr><th>"Agent"</th><th>"Stage"</th><th>"Model"</th><th>"Resolved model"</th></tr></thead>
                        <tbody>{rows}</tbody>
                    </table></div>
                    <Fold title="How the models are used">
                        <p class="m-0 text-sm text-muted">"A running session keeps its model. From Plan to Test the main session runs on the loop manager's model and starts the stage agent on its own. Reload of one agent writes its model to its installed agent files again."</p>
                    </Fold>
                }
            })
        })
    };
    ui! {
        <div id="hub-agents" class="flex flex-col gap-4">
            {heading_with("Agents", ui! { <Menu label="Reload model files" text="Reload…" items=reload_items/> })}
            {move || state.get().is_none().then(|| ui! { <p class="m-0 label">"Loading…"</p> })}
            {body}
            <Status msg/>
        </div>
    }
}

/// One agent: its model picker (a preset or a `claude-…` id) and the resolved model.
#[component]
fn AgentRow(
    a: Value,
    state: RwSignal<Option<Result<Value, ApiError>>>,
    msg: RwSignal<String>,
) -> impl IntoView {
    let session = use_session();
    let agent = text(&a["agent"]);
    let stage = text(&a["stage"]);
    let current = if a["source"] == "default" {
        "default".to_owned()
    } else {
        text(&a["model"])
    };
    let preset = AGENT_MODELS.iter().any(|(v, _)| *v == current);
    let custom = RwSignal::new(if preset {
        String::new()
    } else {
        current.clone()
    });
    let editing = RwSignal::new(!preset);
    let send = move |body: Value, done: String| {
        spawn(async move {
            match session.send("PUT", AGENTS, &body).await {
                Ok(v) => {
                    state.set(Some(Ok(v)));
                    msg.set(done);
                }
                Err(e) => msg.set(e.to_string()),
            }
        });
    };
    let (a1, a3) = (agent.clone(), agent.clone());
    let set = move |model: String| {
        let done = format!("{a1}: model set to {model}.");
        send(json!({"agent": a1.clone(), "model": model}), done);
    };
    let set2 = set.clone();
    let on_change = move |ev: leptos::ev::Event| {
        let v = event_target_value(&ev);
        if v == "custom" {
            editing.set(true);
        } else {
            editing.set(false);
            set(v);
        }
    };
    let save_custom = move |_| {
        let m = custom.get_untracked().trim().to_owned();
        if !m.is_empty() {
            set2(m);
        }
    };
    let default_model = if a["source"] == "default" {
        format!("Default ({})", text(&a["model"]))
    } else {
        "Default".to_owned()
    };
    let options = AGENT_MODELS
        .iter()
        .map(|(v, l)| {
            let label = if *v == "default" {
                default_model.clone()
            } else {
                (*l).to_owned()
            };
            ui! { <option value=*v selected=preset && *v == current>{label}</option> }
        })
        .collect_view();
    let resolved = format!("{} ({})", text(&a["resolved"]), text(&a["resolved_source"]));
    ui! {
        <tr>
            <td data-label="Agent"><b>{agent.clone()}</b></td>
            <td data-label="Stage">{stage}</td>
            <td data-label="Model">
                <div class="flex flex-col gap-1">
                    <select aria-label=format!("Model of {a3}") on:change=on_change>
                        {options}
                        <option value="custom" selected=!preset>"Custom id…"</option>
                    </select>
                    <div class="flex gap-1" class:hidden=move || !editing.get()>
                        <input class="grow font-mono" placeholder="claude-sonnet-5-5" aria-label=format!("Custom model id of {agent}") bind:value=custom/>
                        <button type="button" class="btn btn-sm" on:click=save_custom>"Save"</button>
                    </div>
                </div>
            </td>
            <td data-label="Resolved model" class="font-mono text-xs">{resolved}</td>
        </tr>
    }
}

#[cfg(test)]
mod tests {
    use super::{section_from_hash, tabs, toggled, Mode};

    fn at(mode: Mode, key: &str) -> Option<usize> {
        tabs(mode).iter().position(|(k, _)| *k == key)
    }

    /// Q5: deep links select a section of the current mode, also behind the sign-in token.
    #[test]
    fn section_from_hash_selects_the_linked_section() {
        assert_eq!(
            section_from_hash("#hub-repos", Mode::Hub),
            at(Mode::Hub, "repos")
        );
        assert_eq!(
            section_from_hash("#workflow", Mode::Hub),
            at(Mode::Hub, "workflow")
        );
        assert_eq!(section_from_hash("#workflow", Mode::Repo), None);
        assert_eq!(section_from_hash("#access", Mode::Repo), Some(0));
        assert_eq!(section_from_hash("", Mode::Hub), None);
        assert_eq!(
            section_from_hash("#token=abc&hub-repos", Mode::Hub),
            at(Mode::Hub, "repos")
        );
        assert_eq!(section_from_hash("#token=abc", Mode::Hub), None);
        assert_eq!(section_from_hash("#token=abc&decision", Mode::Hub), None);
    }

    /// R5: Tools is a section of the machine that only a hub has.
    #[test]
    fn tabs_hub_has_tools_under_machine_and_repo_has_none() {
        assert_eq!(tabs(Mode::Hub)[3], ("tools", "Tools"));
        assert!(at(Mode::Repo, "tools").is_none());
    }

    /// AC32 (R6): the switch writes the same two values as before.
    #[test]
    fn gate_switch_on_is_human_off_is_delegated() {
        assert_eq!(toggled("delegated"), "human");
        assert_eq!(toggled("human"), "delegated");
    }

    /// AC-C10 (R13): `#tools` selects the Tools section of a hub.
    #[test]
    fn section_from_hash_selects_tools() {
        assert_eq!(
            section_from_hash("#tools", Mode::Hub),
            at(Mode::Hub, "tools")
        );
        assert_eq!(section_from_hash("#tools", Mode::Repo), None);
    }

    /// R12/D-h: the section order and labels that the list and the palette share.
    #[test]
    fn tabs_follow_the_grouped_order() {
        let keys: Vec<&str> = tabs(Mode::Hub).iter().map(|t| t.0).collect();
        assert_eq!(
            keys,
            [
                "access",
                "registry",
                "updates",
                "tools",
                "host-control",
                "general",
                "repos",
                "workflow",
                "agents",
                "github",
                "ai"
            ]
        );
        assert_eq!(tabs(Mode::Hub)[10].1, "AI profiles");
        let repo: Vec<&str> = tabs(Mode::Repo).iter().map(|t| t.0).collect();
        assert_eq!(repo, ["access", "registry", "updates"]);
    }
}

#[cfg(all(test, feature = "ssr"))]
mod ssr_tests {
    use super::*;
    use crate::app::render;

    fn tools_html(data: Value) -> String {
        render(Mode::Hub, move || {
            ui! { <ToolsTable data install=Callback::new(|_: String| {})/> }
        })
    }

    fn tool(id: &str, managed: bool) -> Value {
        json!({"id": id, "label": id, "path": id, "version": format!("{id} 1.0"), "status": "installed",
            "error": null, "managed": managed, "action": managed.then_some("rust-stable"),
            "hint": (!managed).then_some("Comes with the image. Change it in deploy/Dockerfile and rebuild.")})
    }

    /// AC-C10 (R13): a read-only row shows its hint and no button; a managed row offers the
    /// update.
    #[test]
    fn tools_table_read_only_row_has_hint_and_no_button() {
        let html = tools_html(json!({"tools": [tool("gh", false)], "job": {"state": "idle"}}));
        assert!(
            html.contains("Change it in deploy/Dockerfile and rebuild"),
            "{html}"
        );
        assert!(!html.contains("<button"), "{html}");
        let html = tools_html(json!({"tools": [tool("rustc", true)], "job": {"state": "idle"}}));
        assert!(html.contains(">Update to stable</button>"), "{html}");
        assert!(html.contains("btn-primary"), "{html}");
    }

    /// R5: the whole path is on the page, however long it is; a phone scrolls it.
    #[test]
    fn tools_table_long_path_is_whole() {
        let path = format!("/{}/gh", "a-long-folder-name/".repeat(9));
        let mut gh = tool("gh", false);
        gh["path"] = json!(path);
        let html = tools_html(json!({"tools": [gh], "job": {"state": "idle"}}));
        assert!(html.contains("class=\"tools "), "{html}");
        assert!(html.contains(&path), "{html}");
    }

    /// R13: while the update runs, its button is disabled and the step shows.
    #[test]
    fn tools_table_running_job_disables_update() {
        let html = tools_html(json!({"tools": [tool("rustc", true)],
            "job": {"state": "running", "action": "rust-stable", "step": 1, "steps": 2}}));
        let button = &html[html.find("<button").expect("button")..];
        assert!(
            button[..button.find('>').unwrap()].contains("disabled"),
            "{html}"
        );
        assert!(html.contains("step 1 of 2"), "{html}");
    }

    /// AC-C4 (R13): a failed update shows its step, exit and error, and the output as text, in
    /// an alert.
    #[test]
    fn tools_failed_job_shows_error_in_alert() {
        let html = tools_html(
            json!({"tools": [], "job": {"state": "failed", "action": "rust-stable",
            "step": 1, "exit": 1, "error": "error: could not download file", "output_tail": "<b>x</b>"}}),
        );
        let alert = &html[html.find("role=\"alert\"").expect("alert")..];
        assert!(
            alert.contains("step 1 (exit 1): error: could not download file"),
            "{html}"
        );
        assert!(alert.contains("&lt;b&gt;x&lt;/b&gt;"), "{html}");
    }

    /// R13: a finished update shows the versions before and after.
    #[test]
    fn tools_succeeded_job_shows_before_and_after() {
        let html = tools_html(
            json!({"tools": [], "job": {"state": "succeeded", "action": "rust-stable",
            "before": "rustc 1.100.0", "after": "rustc 1.101.0", "output_tail": ""}}),
        );
        assert!(html.contains("rustc 1.100.0 → rustc 1.101.0"), "{html}");
    }
}
