# Spec: v3 P1, machine-wide registry and one monitor in `dtech-aidlc-app serve`

## Requirements

Each requirement traces to the intent: P = Problem, O = Outcome, W = Who, S<n> = Signal of success n, Q<n> = open question n. RN<n> = reviewer note n from plan approval.

- **R1 Home directory and override.** Every machine-wide file (`registry.json`, `token`, `app.json`) lives in one home dir. It is `$DTECH_AIDLC_HOME` when that is set and not empty, else `$HOME/.dtech-aidlc` (`%USERPROFILE%\.dtech-aidlc` on Windows). A relative `DTECH_AIDLC_HOME` is an error. The CLI, the app and the tests all use the same resolver. (P, Q1, S10)
- **R2 Registry written by install, idempotent.** `dtech-aidlc install` adds `{"path": <canonical absolute path>, "name": <name>}` to `<home>/registry.json` (`{"roots": [...]}`). If the canonical path is already there, nothing is written. The name is fixed when the root is first registered. Repos installed before P1 are added by re-running `install`; there is no separate register command. Invalid registry content is an error and is never overwritten. (P, W, Q2, Q5, S1)
- **R3 Root names are unique and URL-safe.** A name is `util::slug(<directory basename>)`, which matches `util::valid_id` (`[a-z0-9-]`, 1..=64 bytes, no leading `-`). When another path already uses that name, the next free suffix `-2`, `-3`, ... is appended. (Q2, S5)
- **R4 Missing roots are not errors.** A registered root whose path is not a directory has status `missing`. `GET /api/settings/registry` lists it with that status. "All repos" queries skip it and still return 200 with the other roots' data. (P, S2, RN5)
- **R5 Multi-root telemetry.** `telemetry::query` and `telemetry::usage` take `&[home::Root]`. Every event row and every usage row carries `"repo": <name>`. With no `root=`, results from all roots are merged: events are ordered by `ts` and capped at `limit` overall, and usage has one row per (repo, owner). With `root=<name>`, only that root is read. `/api/usage?trace=<id>` with no `root=` returns one row per repo that has that intent id. Rows are never summed across repos, so a shared intent id stays unambiguous. (P, O, S4, RN6)
- **R6 `root` is validated.** `root` must appear at most once, must not be empty, must pass `util::valid_id`, and must name a registered root. Anything else gets 400 `bad_query`. Unknown params and `../` still get 400, as today. (P, S5)
- **R7 No central DB.** Each root is read only through `store::open_existing(root)`. Serve creates no `telemetry.db` (or any other file) under a root that has none, and creates no DB file under the home dir. The home dir holds only `registry.json`, `token` and `app.json`. (O, S3, RN1)
- **R8 Fixed token.** `<home>/token` holds 32 lowercase hex characters (16 bytes from `util::os_random`). It is created once with mode `0600` (and the home dir with `0700`) on Unix. `dtech-aidlc-app token show` prints it, creating it if absent. `dtech-aidlc-app token rotate` writes a new value and prints it. The server reads the token file on every authenticated request, so a rotate from the CLI or the web invalidates the old token at once, with no restart. (P, O, S6, RN3)
- **R9 Port precedence.** The `--port <n>` flag wins over `app.json` `{"port": n}`, which wins over the default `7420`. If the chosen port is busy, serve exits with an error that names the port and suggests `--port`. It does not fall back to a random port, because a fixed port keeps the link stable. Invalid `app.json` is a startup error. (Q7)
- **R10 Serve reads the registry only.** `dtech-aidlc-app serve` shows only registered roots, and it re-reads the registry on every request. When it starts inside a directory that has `.dtech-aidlc/` but is not registered, it prints one stderr hint (`run dtech-aidlc install there`) and does not auto-register. An empty registry still starts; the UI then says "No repos registered". (P, O, Q3)
- **R11 `dtech-aidlc monitor` is an alias.** `dtech-aidlc monitor [--port <n>]` calls the same `monitor::run` as `dtech-aidlc-app serve`, with the registry and the fixed token. The single-repo mode is removed. Help text and CHANGELOG say so. (Q4)
- **R12 Settings write endpoints.** `GET`/`PUT /api/settings/access` and `GET`/`PUT /api/settings/registry` use the same bearer, Host and Origin checks, and PUT additionally requires an `Origin` header. The Access PUT does one of two things: save the port, or rotate after the current token is re-entered. The Registry PUT removes a `missing` root. `GET /api/settings/registry` is the endpoint that feeds the Repo filter and its `missing` status. Any other method on these paths gets 405 with `Allow: GET, PUT`. No audit log in P1. (Q6, S9, RN2, RN3, RN5)
- **R13 UI.** `/`, `/monitor` and `/settings` serve one page. It has a top horizontal nav (Monitor, Settings; no Board, no sidebar) and the **Repo selector in the top bar** ("All repos" plus one option per registered root, with missing roots marked). Under "All repos", the intents and events tables show a **Repo** column; it is hidden when one repo is selected. Settings shows only Access (masked token, Copy, Rotate with current-token field, port with "restart required") and Registry (roots with status, Remove on missing ones). Every existing monitor feature still works: tiles, charts, agents/intents/sessions/events tables, timeline, auto refresh, theme, timezone. (P, S8, S9, S11, RN4, RN7)
- **R14 Rotate UX.** After a rotate, the new token is shown once in that tab, with a Copy button, and that tab keeps working with the new token. Every other open tab gets 401 on its next fetch and shows a "token changed, sign in again" message that points to `dtech-aidlc-app token show`. (RN3)
- **R15 Security kept.** Serve binds only `127.0.0.1`. No token or a wrong token gets 401, a bad Origin 403, and a bad Host 421. Query validation is unchanged. `token_stays_in_the_header` still passes, with an explicit allow-list for the new token lines. In test-captured stderr and HTTP responses, the token appears only in the startup `#token=` line, in `token show`/`token rotate` stdout, and in the one rotate PUT response. (P, O, S7, RN8)
- **R16 Tests never touch the real home.** Unit tests call home functions with an explicit temp `home: &Path`. Every test that spawns `dtech-aidlc` or `dtech-aidlc-app` sets `DTECH_AIDLC_HOME` to a temp dir. `cargo test --workspace --locked` leaves the real `~/.dtech-aidlc` unchanged. (S10)
- **R17 Green build, version, docs.** The workspace version becomes 2.14.0, with a CHANGELOG entry covering the registry, fixed token, port 7420, the `monitor` alias change and the install side effect. README, `docs/cheatsheet.md` and `docs/runbook.md` describe `serve`, `token show|rotate`, `DTECH_AIDLC_HOME` and the settings page. Tests and clippy pass. (S11)

## Design

### Decisions on the intent's open questions

| # | Question | Decision | Rationale |
|---|---|---|---|
| Q1 | Home override env var | `DTECH_AIDLC_HOME`, which must be an absolute path. It applies to the CLI, the app and the tests through one resolver, `home::dir()`. Unit tests never read the env: they call the pure `home::dir_from(override, home)` and pass a temp `home: &Path` to every other function. | One switch for everything; no env races in parallel unit tests. |
| Q2 | Root name and collisions | `util::slug(basename)`, then `-2`, `-3`, ... until the name is unused by another path. Stored once; never renamed. | Reuses `slug`; the output always passes `valid_id`, so it is URL-safe without encoding. |
| Q3 | Unregistered cwd in serve | Registry only. One stderr hint if cwd has `.dtech-aidlc/` and is not registered. | Serve never writes the registry; the hint covers the surprise. |
| Q4 | `dtech-aidlc monitor` | Alias of `app serve`: same `monitor::run`, same registry and token. | One code path; the single-repo token flow is what P1 replaces. |
| Q5 | Backfill pre-P1 installs | Re-run `dtech-aidlc install`; it is idempotent. No register command. | YAGNI; install is already the documented upgrade step. |
| Q6 | Settings writes | Yes. Add `PUT /api/settings/access` and `PUT /api/settings/registry` (bearer + Origin required), and keep the CLI `token rotate` for lockouts. | The plan requires rotate and remove on `/settings` (RN2). |
| Q7 | Port precedence and default | `--port` > `app.json` > `7420`. A busy port is an error. | A stable link is the point of the fixed token. |
| RN6 | `/api/usage?trace=` across roots | No `root=` required. Return one row per (repo, owner), each with `repo`. Never sum across repos. | Rows stay unambiguous, and the UI keys intents by `repo/id`. |
| Plan deviation | Plan says "browser keeps the token in `sessionStorage`" | **Not adopted**. The token stays only in the URL fragment and a JS variable, as today. Nav switches views client-side with `history.pushState`, so the fragment survives. | This keeps today's stricter `token_stays_in_the_header` ban on storage. Flagged for human review. |

### Modules and files

**New `crates/core/src/home.rs`** (registered in `crates/core/src/lib.rs` as `pub mod home;`). It contains:

- `pub const DEFAULT_PORT: u16 = 7420;`
- `pub fn dir_from(override_: Option<OsString>, user_home: Option<OsString>) -> Result<PathBuf, String>` is pure: it applies the override rules. `pub fn dir() -> Result<PathBuf, String>` reads `DTECH_AIDLC_HOME`, then `HOME` or `USERPROFILE`, and calls it.
- `pub struct Root { pub name: String, pub path: PathBuf }` and `pub fn status(r: &Root) -> &'static str`, which returns `"ok"` or `"missing"` (`!path.is_dir()`).
- `pub fn roots(home: &Path) -> Result<Vec<Root>, String>` treats a missing file as `[]`. Invalid JSON, a non-array `roots`, a non-string or empty `path`/`name`, a name that fails `valid_id`, or a duplicate name or path is an error. It is modeled on `repos::load`.
- `pub fn register(home: &Path, root: &Path) -> Result<Root, String>` canonicalizes the path. It returns the existing entry unchanged, or appends a new entry with a unique name and writes the file with `util::write_atomic`.
- `pub fn remove_missing(home: &Path, name: &str) -> Result<Vec<Root>, (u16, &'static str)>` returns 400 `bad_request` for an unknown name and 409 `root_present` when the root's status is `ok`.
- `pub fn token(home: &Path) -> Result<String, String>` reads and validates 32 lowercase hex characters (a missing or corrupt file is an error). `pub fn token_or_create(home) -> Result<String, String>`. `pub fn rotate_token(home) -> Result<String, String>`. `fn write_secret(path, text)` writes a temp file opened with `mode(0o600)` (Unix `OpenOptionsExt`), then renames it; the home dir is created with `DirBuilderExt::mode(0o700)` on Unix. `pub fn masked(token) -> String` returns `"…" + last 4`.
- `pub fn saved_port(home) -> Result<Option<u16>, String>` reads `app.json` (a missing file is `None`; anything else must be `{"port": 1..=65535}` or `{}`). `pub fn set_port(home, Option<u16>) -> Result<(), String>`. `pub fn effective_port(flag: Option<u16>, home) -> Result<u16, String>`.

**`crates/core/src/telemetry.rs`**

- `pub fn query(roots: &[home::Root], q: &str)` and `pub fn usage(roots: &[home::Root], q: &str)` parse `root=` (R6) alongside the existing keys. They loop over the selected roots with private helpers `query_one(path, trace, session, limit)` and `usage_one(path, trace)`, which hold today's SQL unchanged.
- Each row gets `"repo"`. Events are merged with a stable sort on `ts` (a missing `ts` sorts as `""`) and keep the newest `limit` overall, oldest first. Usage is ordered by repo, then owner.
- Output is `{"events": [...], "skipped": [names]}` or `{"usage": [...], "skipped": [names]}`. `skipped` lists missing roots and, under "All repos" only, roots whose store failed. With `root=<name>`, a store failure still returns 503 `store_unavailable`, and a missing root returns 200 with empty rows and `skipped: [name]`.
- `usage_report(root, id)` keeps its signature and calls `usage_one`.

**`crates/cli/src/main.rs`**

- `["install"]` calls `install::install`, then `home::register(&home::dir()?, &root)`. The output object gains `"registry": {"name", "path"}`.
- `["monitor"]` (line 139) becomes `monitor::run(a.flag("--port"))`. The help line becomes `dtech-aidlc monitor [--port <n>]  same as dtech-aidlc-app serve (all registered repos)`.

**`crates/app/src/main.rs`**: `serve [--port <n>]` calls `monitor::run(port)`. The new `token show` and `token rotate` call `home::token_or_create` and `home::rotate_token` and print the token on stdout. USAGE adds these lines.

**`crates/app/src/monitor/mod.rs`**: `run(port: Option<&str>)` resolves `home::dir()`, `token_or_create`, and `effective_port(flag.map(parse_port))`. It binds `("127.0.0.1", port)`, prints `monitor: http://127.0.0.1:{port}/monitor#token={token}  (Ctrl+C to stop)`, prints the R10 hint if needed, and calls `http::serve(listener, home)`. The token is not passed on; the server reads it per request.

**`crates/app/src/monitor/http.rs`**

- `Ctx { home: PathBuf, port: u16 }`.
- `read_head` returns the head plus any bytes already read past `\r\n\r\n`. `process` reads the PUT body up to `Content-Length` (max `MAX_BODY = 4096`) within `HEAD_DEADLINE`. `route(head, body, ctx)`.
- Method table: `/api/settings/access` and `/api/settings/registry` accept GET and PUT, and anything else gets 405 with `Allow: GET, PUT`. All other paths accept GET only, and anything else gets 405 with `Allow: GET` (as today). `Response.allow` becomes `Option<&'static str>`.
- PUT rules: exactly one `Origin` equal to `http://127.0.0.1:{port}`, else 403. `Content-Type: application/json`, else 415. `Content-Length` 1..=4096: missing or 0 gets 400, larger gets 413. `Transfer-Encoding` gets 400. The body must be a JSON object with only the listed keys, else 400. Add 413 and 415 to `reason()`.
- Auth: per request, `home::token(&ctx.home)` (a read failure gets 503 `token_unavailable`), then `ct_eq` as today.
- Pages: `/`, `/monitor` and `/settings` with no query serve `INDEX` without auth; the assets are unchanged.
- APIs (all behind bearer auth):

| Route | Method | Request | 200 response | Errors |
|---|---|---|---|---|
| `/api/events` | GET | `trace`, `session`, `limit`, `root` | `{"events":[{..,"repo"}],"skipped":[..]}` | 400 `bad_query`, 503 |
| `/api/usage` | GET | `trace`, `root` | `{"usage":[{"repo","owner",..}],"skipped":[..]}` | 400 `bad_query`, 503 |
| `/api/settings/access` | GET | no query | `{"token_masked","port_saved","port_listening","port_default"}` | 400 if a query is present |
| `/api/settings/access` | PUT | `{"port": n\|null}` | `{"port_saved": n\|null, "restart_required": true}` | 400 |
| `/api/settings/access` | PUT | `{"rotate": true, "current": "<token>"}` | `{"token": "<new>"}` (the only response that carries a full token) | 403 `confirm_failed` if `current` does not match (`ct_eq`) |
| `/api/settings/registry` | GET | no query | `{"roots":[{"name","path","status"}]}` | 400 if a query is present |
| `/api/settings/registry` | PUT | `{"remove": "<name>"}` | same shape as GET, after removal | 400 unknown name, 409 `root_present` |

**`crates/app/src/monitor/assets/index.html`, `app.js`** (plus `app.css`, rebuilt from `tailwind.css` only if new utility classes are used)

- Remove the `<nav id="side">` sidebar. Intent selection stays in the existing `#trace` select, and a click on an Intents row sets `#trace`.
- Add `<header id="topbar">` with `<nav aria-label="Screens">` holding `<a href="/monitor">Monitor</a>` and `<a href="/settings">Settings</a>` (no Board), plus `<select id="repo">` in the top bar. The select's first option is `<option value="">All repos</option>`; the other options come from `GET /api/settings/registry`, and missing roots render as `name (missing)` and are disabled.
- Nav clicks call `history.pushState(null, '', a.pathname + location.hash)` and switch between `<main id="view-monitor">` and `<main id="view-settings">` based on `location.pathname`.
- Repo column: add `<th id="intents-repo" hidden>Repo</th>` and `<th id="events-repo" hidden>Repo</th>`. Their row cells get the same toggle in `app.js`: `$('intents-repo').hidden = repo !== '';` and `$('events-repo').hidden = repo !== '';`.
- Fetches add `&root=` + the selected name when one repo is selected. Under "All repos", intents, the `#trace` options and the usage join are keyed by `repo + '/' + trace_id`.
- Settings view: an Access card (`#token-masked`, a Copy button calling `navigator.clipboard.writeText(token)`, `#port` input with Save and a "restart required" note, a `#rotate-current` password input with Rotate, and a one-time `#rotate-new` read-only output with Copy) and a Registry card (table of name/path/status, with a Remove button on missing rows).
- Rotate success sets `token = body.token` (`token` becomes `let`).
- Any 401 shows `#msg`: "Token changed or missing. Open the link printed by dtech-aidlc-app serve, or run dtech-aidlc-app token show." The token is never put in DOM text, except the `#rotate-new` value right after a rotate.
- The `token_stays_in_the_header` allow-list gains exactly these lines: `let token = ...` (replacing `const`), `token = body.token;`, `navigator.clipboard.writeText(token)`, and the rotate body `JSON.stringify({ rotate: true, current: $('rotate-current').value })`, which does not contain the word `token`.

**Tests and support files**

- `tests/common/mod.rs`: `cli()` and `mcp()` set `DTECH_AIDLC_HOME` to `<root>/../<root-name>.home`, a temp dir next to the test root.
- `tests/session_usage.rs` and `tests/telemetry.rs` spawns set it too.
- `tests/telemetry.rs`: update to the `&[Root]` signature and add the multi-root tests.
- New `tests/registry.rs`, declared as a `[[test]]` in `crates/cli/Cargo.toml`.
- New `crates/app/tests/serve.rs`, which uses `CARGO_BIN_EXE_dtech-aidlc-app`.

**Docs and version**: `Cargo.toml` `version = "2.14.0"`, `CHANGELOG.md`, `README.md`, `docs/cheatsheet.md`, `docs/runbook.md`.

### Out of scope (P2 and later)

Hub, `init --hub`, tasks, `/board*`, the runner, `repos.json` GitHub flows, the GitHub and AI settings, the settings audit log, and the deny rules for spawned sessions. A central DB or migration, non-localhost binding, and more than one token are also out of scope.

## Diagrams

```mermaid
flowchart LR
  subgraph CLI["crates/cli/src/main.rs"]
    INSTALL["install"] -->|"home::register"| HOME
    MONALIAS["monitor (alias)"] --> RUN
  end
  subgraph APP["crates/app"]
    MAIN["main.rs: serve, token show/rotate"] --> RUN["monitor::run"]
    MAIN -->|"token_or_create / rotate_token"| HOME
    RUN -->|"bind 127.0.0.1:port"| HTTP["monitor/http.rs route()"]
  end
  subgraph CORE["crates/core"]
    HOME["home.rs: dir, roots, register, remove_missing, token, effective_port"]
    TEL["telemetry.rs: query(&[Root]), usage(&[Root])"]
    STORE["store.rs: open_existing(root)"]
  end
  HOME --- FILES[("DTECH_AIDLC_HOME or ~/.dtech-aidlc: registry.json, token 0600, app.json")]
  HTTP -->|"per request: token(), roots()"| HOME
  HTTP -->|"/api/events, /api/usage"| TEL
  HTTP -->|"/api/settings/access, /api/settings/registry"| HOME
  TEL --> STORE
  STORE --- DBS[("root A/.dtech-aidlc/telemetry/telemetry.db, root B ...")]
```

```mermaid
sequenceDiagram
  participant B as Browser tab (app.js)
  participant H as http.rs route()
  participant HM as core home.rs
  participant T as core telemetry.rs
  participant S as store::open_existing
  B->>H: GET /api/settings/registry (Bearer)
  H->>HM: token(home), roots(home)
  H-->>B: {"roots":[{name,path,status}]}
  B->>H: GET /api/events?limit=1000[&root=a] (Bearer)
  H->>HM: token(home) then ct_eq, roots(home)
  H->>T: query(roots, q)
  loop each selected root with status ok
    T->>S: open_existing(path)
    S-->>T: Some(conn) or None (no file created)
  end
  T-->>H: events with repo, skipped
  H-->>B: 200 JSON
  B->>H: PUT /api/settings/access {"rotate":true,"current":...} (Bearer, Origin)
  H->>HM: token(home) ct_eq current, rotate_token(home)
  H-->>B: {"token": new} shown once
  Note over B,H: another tab with the old token: next fetch gets 401 and shows the sign-in-again message
```

## Acceptance criteria

All tests use temp dirs. Commands run from the repo root.

- **AC1 (R1)** Given `home::dir_from`, when the override is `Some("/tmp/x")`, then it returns `/tmp/x`; when the override is `Some("rel/x")`, it returns an error; when the override is empty or `None` and the home is `Some("/h")`, it returns `/h/.dtech-aidlc`; when both are `None`, it returns an error. Test: `home::tests::dir_from_rules`.
- **AC2 (R2, S1)** Given `DTECH_AIDLC_HOME=<tmp>`, when `dtech-aidlc install` runs twice in repo A, then `registry.json` has exactly one entry `{"path": <canonical A>, "name": "a..."}`. When install then runs in repo B, there are two entries. Test: `tests/registry.rs::install_registers_root_once_and_second_repo_adds_one`.
- **AC3 (R2)** Given a `registry.json` holding `{"roots": 5}`, when install runs, then it exits non-zero with a message naming `registry.json`, and the file bytes are unchanged. Test: `tests/registry.rs::invalid_registry_is_an_error_and_untouched`.
- **AC4 (R3)** Given two roots `/t/x/My_Repo` and `/t/y/my-repo`, when both are registered, then their names are `my-repo` and `my-repo-2`, both pass `util::valid_id`, and registering the first again returns `my-repo`. Test: `home::tests::names_are_unique_and_stable`.
- **AC5 (R4, S2)** Given a registry with roots A (with events) and M (path deleted), when `GET /api/settings/registry` is routed, then the response is 200 and lists M with `"status":"missing"`. `GET /api/events` and `GET /api/usage` (no `root`) return 200 with A's rows and `"skipped":["m"]`. Test: `http::tests::missing_root_is_listed_and_all_repos_still_ok`.
- **AC6 (R5, S4)** Given two temp roots `a` and `b` with known events, when `telemetry::query(&[a, b], "")` runs, then it returns both roots' events ordered by `ts`, each with the right `repo`. `query(.., "root=a")` returns only a's events. `query(.., "limit=1")` returns the single newest event across both roots. Test: `tests/telemetry.rs::query_merges_roots_with_repo_name`.
- **AC7 (R5, RN6)** Given roots `a` and `b` that both have usage rows for owner `same-id`, when `telemetry::usage(&[a, b], "trace=same-id")` runs, then it returns two rows, `{repo:"a",owner:"same-id",..}` and `{repo:"b",owner:"same-id",..}`, each with its own totals (not summed). Test: `tests/telemetry.rs::usage_same_trace_in_two_repos_is_one_row_per_repo`.
- **AC8 (R6, S5)** Given the existing route table in `http::tests::authenticated_session_queries_preserve_route_protections`, when the new rows run, then each gets 400: `/api/events?root=../x`, `/api/events?root=nope` (not registered), `/api/events?root=a&root=a`, `/api/events?root=`, `/api/usage?root=../x`, `/api/usage?root=`. The rows `/api/events?root=a` and `/api/usage?root=a` get 200, and every existing row still gets its old status.
- **AC9 (R7, S3, RN1)** Given a registered root R with `.dtech-aidlc/` but no `telemetry/` dir, and a temp home holding only `registry.json` and `token`, when `/api/events`, `/api/usage` and `/api/events?root=r` are routed, then no `telemetry.db` exists anywhere under R, and the home dir contains exactly `{registry.json, token}`, with no `*.db`, `*.db-wal` or `*.db-shm`. The comparison is a recursive file listing taken before and after. Test: `http::tests::reads_create_no_db_under_roots_or_home`.
- **AC10 (R8, S6)** Given a temp home, when `token_or_create` runs twice, then both calls return the same 32-char lowercase hex value, and on Unix the file mode `& 0o777 == 0o600` and the home dir mode `& 0o777 == 0o700`. `rotate_token` returns a different value and keeps the mode at `0o600`. Test: `home::tests::token_is_0600_reused_and_rotates`.
- **AC11 (R8, S6)** Given `DTECH_AIDLC_HOME=<tmp>`, when `dtech-aidlc-app token show` runs twice, then it prints the same token both times and exits 0. `dtech-aidlc-app token rotate` prints a different token, and a later `token show` prints the rotated one. Test: `crates/app/tests/serve.rs::token_show_and_rotate`.
- **AC12 (R8, R14, RN3)** Given a routed server with token T1, when `token rotate` (via `home::rotate_token`) produces T2, then the next `GET /api/events` with T1 gets 401 and the one with T2 gets 200, with no new `Ctx`. The same holds after `PUT /api/settings/access {"rotate":true,"current":"T1"}`: that response is `{"token":"T2"}`, then T1 gets 401 and T2 gets 200. Test: `http::tests::rotate_invalidates_old_token_at_once`.
- **AC13 (R12, RN2)** Given a valid bearer token and Origin, these PUTs return the listed statuses:

  | Request | Expected |
  |---|---|
  | `{"port":7500}` | 200, and `app.json` becomes `{"port":7500}` |
  | `{"port":null}` | 200, and `port` is removed |
  | `{"port":0}` | 400 |
  | `{"port":7500,"x":1}` | 400 |
  | `{"rotate":true,"current":"wrong"}` | 403 `confirm_failed`, token file unchanged |
  | `{"remove":"m"}` (missing root) | 200, and `registry.json` no longer has `m` |
  | `{"remove":"a"}` (present root) | 409 |
  | `{"remove":"nope"}` | 400 |

  Test: `http::tests::settings_put_writes_files`.
- **AC14 (R12, R15, RN2)** Given the route table, when these rows run, then they get the listed statuses:

  | Request | Expected |
  |---|---|
  | PUT `/api/settings/access` with no Origin | 403 |
  | PUT with a bad Origin | 403 |
  | PUT with no token | 401 |
  | PUT with a wrong token | 401 |
  | PUT with Host `localhost:12345` | 421 |
  | PUT with `Content-Type: text/plain` | 415 |
  | PUT with `Content-Length: 0` | 400 |
  | PUT with `Content-Length: 5000` | 413 |
  | PUT with `Transfer-Encoding: chunked` | 400 |
  | PUT with a non-JSON body | 400 |
  | POST, DELETE or PATCH on `/api/settings/access` and `/api/settings/registry` | 405 with header `Allow: GET, PUT` |
  | PUT on `/api/events` and `/api/usage` | 405 with `Allow: GET` |
  | GET `/api/settings/other` | 404 |
  | GET `/api/settings/access?x=1` | 400 |

  Test: rows in `http::tests::authenticated_session_queries_preserve_route_protections`, with the `Allow` header asserted.
- **AC15 (R12, RN5)** Given a registry with roots `a` (ok) and `m` (missing), when `GET /api/settings/registry` is routed with a valid token, then the body is `{"roots":[{"name":"a","path":..,"status":"ok"},{"name":"m","path":..,"status":"missing"}]}`. `GET /api/settings/access` returns a `token_masked` that ends with the token's last 4 characters, does not contain the full token, and has `port_default` 7420. Test: `http::tests::settings_get_shapes`.
- **AC16 (R9)** Given a temp home: with no `app.json`, `effective_port(None, home)` is 7420; with `{"port":7500}` it is 7500; `effective_port(Some(7600), home)` is 7600 regardless; with `{"port":"x"}` it is an error. Test: `home::tests::port_precedence`. In addition, when port P is held by another listener and serve starts with `--port P`, it exits non-zero with stderr containing `127.0.0.1:P` and `--port`. Test: `crates/app/tests/serve.rs::busy_port_is_an_error`.
- **AC17 (R10, R15, RN8)** Given `DTECH_AIDLC_HOME=<tmp>` and a free port P, when `dtech-aidlc-app serve --port P` is spawned from a temp dir containing `.dtech-aidlc/` that is not registered, then captured stderr has exactly one line matching `monitor: http://127.0.0.1:P/monitor#token=<32 hex>`. It also has one hint line containing `dtech-aidlc install` and no token. The token string occurs once in all captured stderr. Fetching `/monitor`, `/settings` and `/` returns bodies that do not contain the token. The process is then killed. Test: `crates/app/tests/serve.rs::startup_prints_token_once_and_hint`.
- **AC18 (R11)** Given `DTECH_AIDLC_HOME=<tmp>` and a free port P, when `dtech-aidlc monitor --port P` is spawned, then its stderr startup line has the same format as AC17 and uses the token stored in `<tmp>/token`. Test: `tests/registry.rs::monitor_is_alias_of_serve`.
- **AC19 (R13, S8, RN7)** Given `INDEX`, then `/`, `/monitor` and `/settings` route to 200 `text/html` without auth, while `/monitor?x=1` gets 404. `INDEX` contains `id="topbar"` with links to `/monitor` and `/settings`. It contains no `/board` and no `id="side"`. `<select id="repo">` appears inside the `#topbar` element with first option `<option value="">All repos</option>`. `app.js` fetches `/api/settings/registry`. Test: `http::tests::pages_and_top_nav`.
- **AC20 (R13, RN4)** Given `INDEX` and `APP_JS`, then the intents table header contains `<th id="intents-repo" hidden>Repo</th>`, the events table header contains `<th id="events-repo" hidden>Repo</th>`, and `APP_JS` contains `$('intents-repo').hidden = repo !== '';` and `$('events-repo').hidden = repo !== '';`. So the Repo column shows only under "All repos" (value `""`). Test: `http::tests::repo_column_only_under_all_repos`. Manual: in a browser with two registered repos, the column shows under All repos and hides after selecting one repo.
- **AC21 (R13, S9)** Given `INDEX`, then `#view-settings` contains `#token-masked`, `#port`, a "restart required" note, `#rotate-current`, `#rotate-new` and a registry table. It contains none of the strings `GitHub`, `AI profile`, `Workflow`, `Hub name`, `Repos.json`. Test: `http::tests::settings_view_is_mode1_subset`.
- **AC22 (R14, R15)** Given `APP_JS`, then `token_stays_in_the_header` passes with only the allow-listed token lines listed in Design, `console.`, `localStorage` and `sessionStorage` are still absent, `APP_JS` contains the 401 message text `dtech-aidlc-app token show`, and `assets_are_csp_safe` still passes. Tests: `http::tests::token_stays_in_the_header`, `http::tests::assets_are_csp_safe`, `http::tests::unauthorized_shows_sign_in_again`.
- **AC23 (R15, S7)** Command: `grep -n "TcpListener::bind" crates/app/src/monitor/mod.rs`. Expected: exactly one match, binding `("127.0.0.1", port)`. `grep -rn "0.0.0.0\|\"::\"" crates/app/src` returns nothing. The existing 401, 403 and 421 rows in the route table still pass.
- **AC24 (R16, S10)** Command:
  ```sh
  m=$(mktemp); e1=$(test -e ~/.dtech-aidlc && echo y || echo n); cargo test --workspace --locked; e2=$(test -e ~/.dtech-aidlc && echo y || echo n); [ "$e1" = "$e2" ] && [ -z "$(find ~/.dtech-aidlc -newer "$m" 2>/dev/null)" ] && echo HOME-UNCHANGED
  ```
  Expected: the tests pass and the last line printed is `HOME-UNCHANGED`. Run it with no other dtech-aidlc process using the real home. In addition, `grep -n "DTECH_AIDLC_HOME" tests/common/mod.rs crates/app/tests/serve.rs tests/registry.rs` shows that each spawn helper sets it.
- **AC25 (R17, S11)** Commands: `cargo test --workspace --locked` exits 0, and `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0. `grep -n '^version = "2.14.0"' Cargo.toml` matches. `grep -n "2.14.0" CHANGELOG.md` matches. `grep -ln "DTECH_AIDLC_HOME" README.md docs/cheatsheet.md docs/runbook.md` lists all three files.
- **AC26 (R13, S11)** Given a single registered repo, the existing monitor features still work: `http::tests::intents_table_shows_usage` (updated only for the extra hidden Repo `<th>`, 10 headers), `chart_js_is_served` and the existing `tests/telemetry.rs` cases (updated only to the `&[Root]` signature and the `repo`/`skipped` fields) pass. Manual: one look in a browser with one repo shows the tiles, charts, tables, timeline, auto refresh, theme and timezone working.

## Risks

- **critical (security): first write surface on the monitor.** PUT `/api/settings/*` adds body parsing and file writes to a server that was GET-only. Mitigations: bearer token plus a required exact Origin, a required `Content-Type: application/json` (which forces a CORS preflight cross-site), a 4 KiB body cap read within the head deadline, `Transfer-Encoding` refused, strict key allow-lists, `ct_eq` for the rotate confirmation, and the AC13/AC14 rows. Needs human security review.
- **critical (security): fixed long-lived token.** A token that never changes on its own raises the impact of a leak. Mitigations: mode `0600`, home dir `0700`, a per-request file read so a rotate takes effect at once, and the token never appearing in HTML, titles, paths, request logs or GET responses. Windows has no mode bits: the file relies on the user-profile ACL. Plan deviation: no `sessionStorage` (stricter than the plan). Human to confirm.
- **regulated (data/privacy): install now writes outside the repo.** `dtech-aidlc install` writes the absolute repo path into `~/.dtech-aidlc/registry.json`. This is a new side effect, noted in the CHANGELOG. Install fails if neither a home dir nor `DTECH_AIDLC_HOME` can be resolved, which may affect CI jobs that run without `HOME`.
- **compatibility: `dtech-aidlc monitor` changes behaviour.** It now shows registered repos only, with a fixed token and default port 7420 instead of a random port. A user running it in an unregistered repo sees no data until they run `install`; the startup hint says this. Old `/#token=` links still work, because `/` serves the page.
- **compatibility: API shape.** `/api/events` and `/api/usage` rows gain `repo`, and responses gain `skipped`. Only the bundled `app.js` consumes them. `install` output gains `registry`.
- **compatibility: port 7420 may be in use.** Serve fails fast with a clear message and does not fall back to a random port.
- **data: registry write race.** Two concurrent installs can lose one entry (last write wins, atomic rename, no lock). `ponytail:` comment in `home::register`; re-running install repairs it. Add a lock only if this is ever reported.
- **data: legacy JSONL roots.** `store::open_existing` still imports legacy `events-*.jsonl` into a new `telemetry.db` on first read, as today. AC9 covers roots with no telemetry at all; this existing behaviour is unchanged.
- **test hygiene.** A spawn helper that forgets `DTECH_AIDLC_HOME` would write the real home. AC24 is the guard.

## Skills applied

none. No brand, security, compliance, UX or architecture skill is installed for this repo. The project constraints applied instead are the existing monitor security rows in `crates/app/src/monitor/http.rs` and the minimal-scope (ponytail) rules: one new core module, no new dependencies, and no audit log or register command in P1.
