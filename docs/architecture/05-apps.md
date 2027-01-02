# 05 · Apps

Three binaries sit on one core: `dtech-aidlc` (CLI), `dtech-aidlc-mcp` (MCP server) and `dtech-aidlc-web` (web app). None of them holds workflow logic.

## CLI · `dtech-aidlc`

- Calls core in-process; there is no HTTP and no daemon. `--json` prints the raw core result for any command.
- **Command groups:** Setup, Loop, Tasks (hubs), Gates (people only), Gates for Claude (`decide`), Hub runner, Monitor (text), Telemetry, Hub settings, and machine and hub Settings.
- **Routing:**
  - `admin.rs` handles `token`, `github` and `ai`.
  - `settings.rs` handles settings, repos, extensions, `intent retry|run|remove`, the registry and the port, through the same core functions the Board calls (with `Via::Cli`).
  - `task_delete.rs` is `task delete`: the plan, the confirmed deletion and their text. `main` sends it there before it looks for the hub, so an agent session is refused first.
  - `monitor.rs` prints the Monitor's data as plain text (at most 5000 events).
- `claude -p` sessions use the CLI to report (`report`, `review`). The gate commands are denied to them.

## MCP server · `dtech-aidlc-mcp`

- **Protocol:** a hand-written JSON-RPC 2.0 server over **stdio**, one line per message, 1 MiB cap per line. It was written by hand on purpose (ADR-001 in `crates/core/src/mcp_protocol.rs`). Protocol versions: 2025-11-25 and 2025-06-18 via `initialize`; 2026-07-28 via per-request `_meta`.
- **Tools:** exactly five, `start`, `status`, `next`, `report` (each mapped to `intent::*`) and `ask` (questions for a person, see `ask.rs`). Gates and `decide` are **deliberately left out**.
- **Launch:** installed into a repo's `.mcp.json` as `dtech-aidlc-mcp --project .`. Hub runner sessions load **no** MCP (`--strict-mcp-config`).

## Web app · `dtech-aidlc-web`

```mermaid
flowchart LR
    B["Browser"] -->|"HTTP/1.1, 127.0.0.1:port"| S["hyper accept loop<br/>16 conns · 8 KiB head · 5 s deadline"]
    S --> C["http::check<br/>Host · Origin · Sec-Fetch-Site · method · headers"]
    C -->|"/api/*"| A["Bearer token (constant-time)<br/>JSON ≤ 4 KiB / 64 KiB ext"]
    A --> CORE["core"]
    C -->|"pages"| L["leptos_axum SSR<br/>per-response CSP nonce"]
    C -->|"/pkg/*, /chart.umd.min.js, /editor.min.js"| ST["embedded static assets"]
    S -.-> RT["runner thread"]
```

### Server

- **Startup:** `dtech-aidlc-web [--port n] [--hub name] [--no-run]`. The port comes from `--port`, else the port saved in `dtech-aidlc.db` (`app` table), else 7420; a busy port is an error. The server binds **`127.0.0.1` only**. It prints a one-time URL `…/board#token=…` (or `/monitor`) to the terminal. Hidden commands for the Assistant: `claude` (the launcher), `assistant-hook`, `assistant-link` and `assistant-tools`; they work only inside Terminal view.
- **Stack:** axum 0.8 over hyper 1 with a custom `http1` accept loop. Limits are 16 connections (a raw 503 beyond that), an 8 KiB request head, a 5 s deadline for head and body, and a limit for blocked writes: a write that stays blocked for 1 s ends the connection, unless one of 8 permits is free; then it may stay blocked for 30 s in all. Any progress gives the permit back.
- **Request checks** (`http::check`):
  - `Host` must be exactly `127.0.0.1:{port}`, else 421.
  - Any `Origin` must equal `http://127.0.0.1:{port}` and `Sec-Fetch-Site` must be `same-origin` or `none`, else 403. PUT, POST and DELETE must carry exactly one `Origin`.
  - No `Transfer-Encoding`, and no duplicate `Host`.
- **Auth:** every `/api/*` call needs exactly one `Authorization: Bearer <token>`. The token is compared in constant time against the `token` file, which is re-read per request, so a rotation takes effect immediately.
- **Response headers:** `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, CORP `same-origin`, and a CSP. The default CSP is `default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types 'none'`. Pages add a per-response nonce and `'wasm-unsafe-eval'`.
- **Mode routing:** `/board*` exists only in hub mode, and `/extensions` only in repo mode. With two or more hubs registered, `--hub` picks which one to open.

### API surface

| Area | Routes | Mode |
|---|---|---|
| App | `GET /api/app` | both |
| Telemetry | `GET /api/events` (with `removed`, the intents Monitor hides), `GET /api/usage` (with `GET /api/assistant` and the terminal's output the only routes that take a query string) | both |
| Machine settings | `GET/PUT /api/settings/access`, `/api/settings/registry` | both |
| Extensions | `GET /api/extensions[/<kind>/<name>]`; `PUT /api/extensions/hub/<kind>/<name>` (repo layer: 403) | both / hub |
| Hub settings | `GET/PUT general · repos · workflow · github · ai`; `GET agents`; `POST repos/check · ai/test · github/test`; `GET/POST/DELETE github/login` | hub |
| Tasks | `GET/POST /api/tasks`; `GET/PUT /api/tasks/{id}`; `GET /api/tasks/{id}/deletion` (the plan of a deletion); `POST /api/tasks/{id}/delete` (`{plan, losses?}`, the codes of what was shown; 409 `plan_changed` and `unsaved_work` carry the new plan), `/api/tasks/{id}/intents`, `/api/tasks/{id}/done`, `/api/tasks/{id}/suggest-title` | hub |
| Session | `GET /api/intents/{id}/session`; `POST /api/intents/{id}/compact` | hub |
| Assistant | `GET /api/assistant` (chats, messages, proposals, and why the chat is locked; takes a query string); `POST /api/assistant/messages`, `/stop`, `/actions/{id}` (confirm or dismiss), `/chats/{id}/delete`; `GET/POST /api/assistant/memory`, `PUT …/memory/{id}`, `POST …/memory/{id}/delete`, `…/memory/clear`; `POST /api/assistant/permissions/{id}` (answer a permission prompt or a question) | hub |
| Terminal view | `GET /api/assistant/terminal` (state), `PUT` (turn off; the choice about permission prompts); `POST …/terminal/open`, `/close`, `/input` (type or resize), `/claude` (start or reopen); `GET …/terminal/stream?from=<n>` (output as an event stream, without an end) | hub |
| Resources | `GET /api/resources` (CPU, memory, disk, GPU of the hub's machine; one sample is shared for 2 s) | hub |
| Intents | `GET /api/intents`, `/api/intents/{id}`, `…/artifacts/{stage}`, `…/extensions/{stage}`, `…/removal` (what a removal would delete, or why not); `POST …/gate`, `…/retry`, `…/run`, `…/remove` (one intent; runs on its own thread and goes on without the browser) | hub |

### Front end (`crates/web/src/app`)

Leptos with SSR plus WASM hydrate. The server render never reads the token, so all data loads on the client.

| File | Role |
|---|---|
| `mod.rs` | `App` (sidebar + page column + overlays), routes, shell (the nonce theme script, css, deferred `chart.umd.min.js`, the nonce'd `dtechEditorLoad` loader, hydration scripts); shared `PageBar`, `Card`, `Field`, `Status`, `Tabs`, `Menu`, `Modal` |
| `client.rs` | Session: takes the token from `#token=` once, keeps it **in memory only**, and sends it only as the Bearer header. In-app navigation keeps the hash so a reload still signs in |
| `sidebar.rs` | Sidebar: brand, the nav list of the mode (`pages`), mode / GitHub / connection badges, the theme switch |
| `logo.rs` | The artwork of `.github/logo.svg` as inline SVG, because the CSP allows no image from a URL |
| `theme.rs` | Theme switch, the Vim switch and the pre-hydrate theme script; the only file that uses browser storage, for two keys (`dtech-aidlc.theme`, `dtech-aidlc.vim`) |
| `editor.rs` | `MarkdownEditor`: a plain `<textarea>` first, then the vendored CodeMirror 6 + Vim bundle (`/editor.min.js`, built by hand from `crates/web/editor/`) mounted in a shadow root so `style-src 'self'` holds; loaded only on pages that mount an editor |
| `palette.rs` | `⌘K` / `Ctrl+K` command palette, `?` keyboard shortcuts dialog, the global keys (never inside editable elements) |
| `task_table.rs` · `task_delete.rs` | The Board's table view with filters and pages, and the state that outlives the page · the delete dialog of a task |
| `board.rs` | Board, task and intent pages, with the tabs of the intent page |
| `intent_state.rs` · `intent_status.rs` | What the intent page has loaded, opened and drafted, and every decision it sends · its status panel |
| `stage_cards.rs` · `changes.rs` | The stage row and the report · the Changes tab |
| `monitor.rs` | Four tabs (tiles and charts, intents, events, sessions) under one repo filter; refreshes every 5 s; charts redraw when the theme changes; selecting and removing finished intents |
| `extensions.rs` · `settings.rs` | Extension layers and wizard · settings panels in an ARIA tablist |
| `session_panel.rs` | The Session part of the Run log tab, with Compact |
| `assistant.rs`, `assistant_{rail,log,prompt,notice,composer,icon}.rs` · `resources.rs` | The chat of the Assistant page: its state and the rule of "Try again"; the side column with chats and memory, the conversation with the cards of proposals, permission prompts and questions, the notice that says why the chat is locked or a message came back, the message field, the icons · its resource numbers |
| `terminal.rs` | Terminal view: its states, the switch between the two views, and the closed frame with `xterm.js` (`/terminal-frame`) |
| `chart.rs` | Chart.js through a `wasm_bindgen` extern; configs go through `JSON.parse` (no eval); callbacks are Rust closures |
| `format.rs` | Presentation helpers |

Styling is Tailwind v4 compiled by cargo-leptos from `crates/web/style/tailwind.css`. The v4 design tokens (`docs/design/tokens.css`) live in `@theme static`, so every token ships in the built CSS; light mode is set with `data-theme="light"` on `<html>`. The sidebar theme switch stores the choice, and an inline script applies it before first paint.

## CLI ↔ web parity

`core::parity::ROWS` maps each web route (method, route, body) to its CLI command and to the core function both call. `parity::missing` is checked against the web's `METHODS` table and in `tests/parity.rs`, so a new route without a CLI command (or the reverse) fails the build's tests. The routes of the Assistant and `GET /api/resources` have the command `none` on purpose: the CLI must not offer agents a way to confirm a proposal. Terminal view has `dtech-aidlc terminal on`, `off` and `status`; only the command can turn it on.

## v4 UI impact

The [v4 UI redesign](../plans/v4-ui-redesign/v4-ui-redesign.md) stays inside the front end. Two points touch this architecture:

1. **`task::list` gains `intents_detail`** (plan gap G1). This is a core change behind `GET /api/tasks` and `task list --json`, so parity is unchanged.
2. **Browser storage.** The test `token_stays_in_the_header` (`crates/web/src/monitor/http.rs`) fails if any file in `src/app/` other than `theme.rs` mentions `localStorage` or `local_storage`. That keeps the token out of browser storage. Plan decision D1 (store the theme and Vim preference) narrowed the test in v4 P1: it allows browser storage in one file (`theme.rs`) and for two fixed keys (`dtech-aidlc.theme` and `dtech-aidlc.vim`); `theme.rs` cannot reach the session, so the token is still never stored. The CSP stays frozen: the saved theme is applied before first paint by an inline script that carries the response's nonce, which the existing CSP already allows.
