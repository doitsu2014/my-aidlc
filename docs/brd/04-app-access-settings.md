# BRD 04 — App shell, access and settings

| Field | Value |
|---|---|
| Area | ACC |
| Delivered in | P1 (token, port, menu), P2a–P2c (Settings tabs), P3a (Leptos shell), P3b (CLI parity) |
| Related | [10 GitHub](10-github.md), [11 AI profiles](11-ai-profiles.md), [07 Gate approval](07-gate-approval.md) |

## 1. Summary

One local web app (`dtech-aidlc-web`) with a single horizontal top bar, a fixed access token, a fixed port, and a Settings screen split into tabs. Every settings change is audited.

## 2. Problem

The v2 monitor used a new random token and random port each run, and all configuration meant editing JSON by hand.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Stable access | Same URL and token across restarts | Yes |
| Configure without JSON | Settings editable in the UI | All listed below |
| Traceable changes | Settings changes without an audit line | 0 |

## 4. Scope

**In:** top bar, token file and rotation, port, Settings tabs shell, General, Access, Registry, Workflow, Agents tabs, settings audit.
**Out:** login, multiple users, binding beyond localhost. GitHub and AI tabs are specified in BRD 10 and 11.

## 5. Users

Hub owner (all tabs), developer in Mode 1 (Access, Registry, Agents read-only).

## 6. Process

```mermaid
flowchart TB
    Bar["Top bar: logo · hub name · Board · Monitor · Extensions · Settings · Repos · GitHub status · localhost:7420 token ok"]
    Bar --> Board["/board (hub only)"]
    Bar --> Mon["/monitor"]
    Bar --> Ext["/board/extensions"]
    Bar --> Set["/settings"]
    Set --> T1["General (hub)"]
    Set --> T2["Access"]
    Set --> T3["Repos (hub)"]
    Set --> T4["GitHub (hub)"]
    Set --> T5["AI (hub)"]
    Set --> T6["Registry"]
    Set --> T7["Workflow (hub)"]
    Set --> T8["Agents"]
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
| BR-ACC-01 | Single horizontal top bar as in the mockup; Board hidden in Mode 1 | M |
| BR-ACC-02 | Each route shows only its own screen | M |
| BR-ACC-03 | Fixed access token in `~/.dtech-aidlc/token` (0600), created from the OS random source | M |
| BR-ACC-04 | Rotate on Settings (requires current token) and `dtech-aidlc token show\|rotate`; new token shown once | M |
| BR-ACC-05 | Fixed default port 7420, editable on Settings or with `dtech-aidlc port`, applied after restart (no auto restart) | S |
| BR-ACC-06 | Settings tabs: General · Access · Repos · GitHub · AI · Registry · Workflow · Agents. Mode 1: Access, Registry, Agents (read-only) | M |
| BR-ACC-07 | General: hub name and description; name shown in the top bar and browser title | S |
| BR-ACC-08 | Agents: model per agent (alias or full id) and resolved model | S |
| BR-ACC-09 | All writes via `PUT /api/settings/<group>` with bearer + Origin and core validation | M |
| BR-ACC-10 | Every change appends `{group, key, old, new, actor, via, at}` (`via`: `cli` or `board`) as a row in the `audit` table of `~/.dtech-aidlc/dtech-aidlc.db` (log `settings`, scope `machine` or the hub); secret values never recorded | M |
| BR-ACC-11 | Every Settings tab has a CLI equivalent that calls the same core function (`settings`, `repos`, `registry`, `port`, `token`, `github`, `ai`, `extensions`) | M |

## 8. Non-functional requirements

- Token only in the `Authorization` header after first open; never in links, titles or logs.
- Body size limit on every write; 401/403/405/413/415/421 for bad requests.

## 9. Data

| File | Content |
|---|---|
| `~/.dtech-aidlc/token` | Access token |
| `~/.dtech-aidlc/dtech-aidlc.db` | `app` table: saved port (`7420`); `audit` table: settings audit (scope `machine` for registry, port, token; the hub's key for hub settings) |
| `<hub>/.dtech-aidlc/config.json` | `name`, `description`, `gates`, `max_parallel`, `stage_timeout`, `agents`, `ai`, `github` |

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-ACC-01 | Restarting `dtech-aidlc-web` keeps the same URL and token |
| AC-ACC-02 | After rotate, the old token gets 401 immediately |
| AC-ACC-03 | `/settings` shows tabs, one panel at a time, matching the mockup |
| AC-ACC-04 | Audit file has one line per change and no secret values |
| AC-ACC-05 | A change made on the CLI and the same change on the board give the same state and audit line, except `via` |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| Token stays in the URL fragment (plan said session storage); reloading after rotate gives 401 | Minor |
| A PUT body (≤ 4 KiB) is read before the auth check | Minor |

## 12. Risks, dependencies, open questions

- **Risk:** a long-lived token leaks. Mitigation: 0600, rotate, localhost only.
