# BRD App-01 — App shell, access and settings

| Field | Value |
|---|---|
| Area | ACC |
| Component | Web app `dtech-aidlc-web` |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | 2.14.0 (token, port), 2.15.0–2.17.0 (Settings), 2.19.0 (Leptos), 2.20.0–2.24.0 (v4 shell, mobile), 2.25.0 (Agents editable), 2.29.0 (Admin → Tools), 2.35.0 (logo), 2.38.0 (smaller sidebar, Settings groups, dialog frame) |
| Related | [App-08 GitHub](08-github.md), [App-09 AI profiles](09-ai-profiles.md), [App-05 Gate approval](05-gate-approval.md), [CLI-06 Parity](../cli/06-hub-commands-parity.md) |

## 1. Summary

One local web app, `dtech-aidlc-web`, on `127.0.0.1` with a fixed access token and a fixed port. A left sidebar lists the mode's pages; Settings is a list of sections in three groups (Machine, Hub, Integrations). Every settings change is audited and has a CLI equivalent.

## 2. Problem

The v2 monitor used a new random token and port on every run, and all configuration meant editing JSON by hand. A hub also needs a way to see and update the tools its sessions build with.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Stable access | Same URL and token across restarts | Yes |
| Configure without JSON | Settings editable in the UI | All listed below |
| Traceable changes | Settings changes without an audit row | 0 |
| Usable anywhere | Pages that scroll sideways at 375 px | 0 |

## 4. Scope

**In:** sidebar shell, theme, command palette, mobile layout, token and rotation, port, Settings sections General, Repos, Workflow, Agents, Access, Registry, Tools, settings audit.
**Out:** login, multiple users, binding beyond localhost. GitHub and AI profiles are in [App-08](08-github.md) and [App-09](09-ai-profiles.md).

## 5. Users

Hub owner (all sections), developer in Mode 1 (Access, Registry).

## 6. Process

```mermaid
flowchart TB
    SB["Sidebar: brand · pages · mode / GitHub / connection / version badges · theme"]
    SB --> Board["/board (hub)"]
    SB --> Mon["/monitor"]
    SB --> Ext["/board/extensions (hub) · /extensions (Mode 1)"]
    SB --> Set["/settings"]
    Set --> M["Machine: Access · Registry · Tools"]
    Set --> H["Hub: General · Repos · Workflow · Agents"]
    Set --> I["Integrations: GitHub · AI profiles"]
```

```mermaid
sequenceDiagram
    actor U as Person
    participant UI as Settings · Access
    participant API as dtech-aidlc-web
    participant F as ~/.dtech-aidlc/token
    U->>UI: Rotate, type current token
    UI->>API: PUT /api/settings/access
    API->>API: Check bearer, Origin, current token
    API->>F: Write new token (0600)
    API-->>UI: New token, shown once
    Note over UI: Other open tabs need the new token
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-ACC-01 | Left sidebar with the mode's pages and badges (Needs-you count on Board); each screen has a page bar. The sidebar has no repo filter and no list of intents: what belongs to one page is on that page. Board hidden in Mode 1 (was: top bar, replaced in 2.20.0) | M |
| BR-ACC-02 | Each route shows only its own screen; `/` opens the Board in a hub, else the Monitor | M |
| BR-ACC-03 | Fixed access token in `~/.dtech-aidlc/token` (0600), created from the OS random source | M |
| BR-ACC-04 | Rotate on Settings (in a fold of Access; requires current token) and `dtech-aidlc token show\|rotate`; new token shown once | M |
| BR-ACC-05 | Fixed default port 7420, editable on Settings or with `dtech-aidlc port`, applied after restart (no auto restart); `--port` overrides | S |
| BR-ACC-06 | Settings sections: Machine (Access, Registry, Tools) · Hub (General, Repos, Workflow, Agents) · Integrations (GitHub, AI profiles); deep links like `/settings#hub-repos`. Rare forms open on demand: "Add repo…" opens the repo form, and a repo row has Check access and a `⋯` menu with Edit and Delete. On a phone the sections are one scrolling row. Mode 1 shows Access and Registry only | M |
| BR-ACC-07 | General: hub name and description; name shown in the sidebar and browser title | S |
| BR-ACC-08 | Agents: model picker per stage agent (Default, opus, sonnet, haiku, fable, inherit, custom `claude-…` id), resolved model, and one "Reload…" menu for all agents or one (writes the model to the installed agent files again). "Custom id…" opens its field and Save in the row; the notes are folded | S |
| BR-ACC-09 | All writes via `PUT /api/settings/<group>` (POST for actions) with bearer + Origin and core validation; 400 names the bad field | M |
| BR-ACC-10 | Every change appends `{group, key, old, new, actor, via, at}` (`via`: `cli` or `board`) to the `audit` table (log `settings`, scope `machine` or the hub); secret values never recorded | M |
| BR-ACC-12 | Workflow: one gate policy switch per stage (on = `human`, off = `delegated`) with a policy sentence, `max_parallel`, `stage_timeout`, and an "Unsaved changes" bar with Discard and Save after a change | S |
| BR-ACC-13 | Machine → Tools (hub only): versions of gh, claude, node, npm, rustc, cargo; one action "Update Rust to stable" runs two fixed `rustup` commands into `/opt/rustup`. One job at a time, refused while a runner session runs, 409 `not_managed` when `rustup` is missing, each update audited. gh, claude, node and npm are read-only (change them in `deploy/Dockerfile`) | S |
| BR-ACC-14 | Light and dark themes from the v4 tokens, kept in `localStorage` (`dtech-aidlc.theme`) and applied before first paint | S |
| BR-ACC-15 | `⌘K` / `Ctrl+K` command palette and `?` shortcuts dialog; page shortcuts never fire inside an editor or dialog. Every dialog fits the window: its title and buttons stay in view and only its body scrolls | C |
| BR-ACC-16 | Below 1024 px the sidebar becomes a modal drawer (focus trapped, Esc closes); panes stack; buttons ≥ 44 px; no page scrolls sideways at 375 px | S |
| BR-ACC-17 | Markdown editors (task description, gate reason, extensions) with Expand and an optional Vim mode (`dtech-aidlc.vim`); the gate reason editor has no ex commands, so no Vim command approves or rejects | C |
| BR-ACC-18 | The sidebar shows the logo of `.github/logo.svg` beside the hub name on every page, in both themes and in the mobile drawer. It is drawn as inline SVG, so the CSP does not change; a test keeps the two the same | S |

BR-ACC-11 (CLI equivalents) moved to [BR-PAR-01](../cli/06-hub-commands-parity.md).

## 8. Non-functional requirements

- Token only in the `Authorization` header after first open; kept in memory, never in browser storage, links (except the same-origin fragment), titles or logs.
- Body size limit on every write (512 KiB, 413 `body_too_large`); long fields have their own limits, named in the refusal; 401/403/405/413/415/421 for bad requests.
- CSP with a per-response nonce; only `theme.rs` may use browser storage, for two fixed keys (enforced by a test).

## 9. Data

| File | Content |
|---|---|
| `~/.dtech-aidlc/token` | Access token |
| `~/.dtech-aidlc/dtech-aidlc.db` | `app` table: saved port; `audit` table: settings audit (scope `machine` for registry, port, token; the hub's key for hub settings) |
| `<hub>/.dtech-aidlc/config.json` | `name`, `description`, `gates`, `max_parallel`, `stage_timeout`, `ci_auto_back`, `agents`, `ai`, `github` |

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-ACC-01 | Restarting `dtech-aidlc-web` keeps the same URL and token |
| AC-ACC-02 | After rotate, the old token gets 401 immediately |
| AC-ACC-03 | `/settings` shows the grouped sections, one panel at a time |
| AC-ACC-04 | The audit has one row per change and no secret values |
| AC-ACC-06 | "Update Rust to stable" is refused while a runner session runs |
| AC-ACC-07 | At 375 px no page scrolls sideways |

AC-ACC-05 moved to [AC-PAR-01](../cli/06-hub-commands-parity.md).

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| Token stays in the URL fragment for in-app navigation; reloading after rotate gives 401 | Minor |
| A PUT body (≤ 512 KiB) is read before the auth check | Minor |
| Vim mode checked in Chrome only | Minor |
| Tools has no CLI command | By decision |

## 12. Risks, dependencies, open questions

- **Risk:** a long-lived token leaks. Mitigation: 0600, rotate, localhost only.
- **Open:** should Machine → Tools manage more than Rust (node, gh, claude) outside the Docker image?
