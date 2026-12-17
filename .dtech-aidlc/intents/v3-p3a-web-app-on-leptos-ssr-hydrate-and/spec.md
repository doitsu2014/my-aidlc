# Spec: v3 P3a: web app on Leptos SSR + hydrate and Tailwind, separate routes, same /api contract (docs/plans/v3-core-app-hub)

## Requirements

Each requirement traces to the intent: Problem items 1–3 (P1, P2, P3), "Contract that must not break" (CON), "Security that must not break" (SEC), "Toolchain gap" (TOOL), or an Outcome bullet (O1–O5).

- **R1. Standard transport (P3, O1, SEC).** `dtech-aidlc-web` serves HTTP/1.1 with axum on hyper. The hand-written server (`serve`, `handle`, `drain`, `read_head`, `process`, `body_len`, `write_response`, `Slot` in `crates/web/src/monitor/http.rs`) is removed. These limits stay: bind `127.0.0.1` only; at most 16 concurrent connections, extra ones get 503 `busy`; an 8 KiB request head; a 5 s deadline for the head and body; bodies capped at 4 KiB, or 64 KiB on `/api/extensions/*`, with 413 when the cap is exceeded; one request per connection (`Connection: close`).
- **R2. Same `/api` contract (CON, O2).** Every route listed under CON keeps its method table (`allowed`), path rules (`hub_api`, `ext_api`, `board_page`), query rules, status codes, JSON bodies, `Allow` header on 405 and `WWW-Authenticate: Bearer` on 401. Each request reads the token file again, so a rotate takes effect at once. The handler functions (`get_*`, `put_*`, `post_*`, `delete_login`, `post_gate`) are reused unchanged. No route is renamed, removed or added.
- **R3. One guard for every request (SEC, O4).** Every response comes through one shared guard: `/api`, pages and static assets alike. The guard applies today's rows 3–7: ASCII-only head, method table → 405, a single Host header, no Transfer-Encoding, no body on a GET → 400, exact Host → 421, Origin and Sec-Fetch-Site → 403, and exactly one Origin (ours) on PUT, POST and DELETE → 403. It also applies the row 8 rule that a page or asset with a query string → 404. Every response carries today's security headers: `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Cross-Origin-Resource-Policy: same-origin` and the CSP from R8.
- **R4. One screen per route (P1, O3).** The UI is a Leptos app, rendered on the server (SSR) and then hydrated in the browser. Each page route renders only its own view root:

  | Route | Mode 1 (repo) | Mode 2 (hub) | View root id |
  |---|---|---|---|
  | `/` | Monitor | Board; the client then replaces the URL with `/board` + hash, as `app.js` does today | `view-monitor` / `view-board` |
  | `/monitor`, `/settings` | yes | yes | `view-monitor`, `view-settings` |
  | `/extensions` | yes | 404 | `view-extensions` |
  | `/board`, `/board/task/<id>`, `/board/intent/<id>`, `/board/extensions` | 404 | yes (`<id>` must pass `util::valid_id`) | `view-board`, `view-task`, `view-intent`, `view-extensions` |

  Any other non-`/api` path → 404 `{"error":"not_found"}`, as today.
- **R5. Feature parity (O2).** Every feature today's JS provides keeps working, in both modes:
  - Monitor: tiles, sparklines, the sessions, intents and events tables (the Repo column shows only under "All repos"), filters, timeline, 5 s auto refresh, theme, timezone and the Repo picker.
  - Board: task list, New, Active and Done columns, Mark Done, intents per task, gate approve and reject with revision and stale handling, retry, run, artifacts, per-stage extensions, runner state and log tail, the usage table, and the empty-hub banner.
  - Extensions: read-only in Mode 1. In Mode 2, the hub layer can be edited with dry run, Save and revision, plus the wizard.
  - Settings: every tab.
  - The 401 sign-in message.

  The user-visible strings the old tests pin (for example "Mark Done?", "waiting for Design", "Affected repos: chosen at Design", "Add a repo in Settings → Repos", "read-only in Mode 1", "Saved · rev ") keep their exact wording.
- **R6. Settings tabs (P1, O3).** `/settings` renders a WAI-ARIA tablist with exactly one tab panel. Mode 1 tabs: Access, Registry. Mode 2 adds General, Repos, Workflow, GitHub, AI and Agents. ArrowLeft and ArrowRight move between tabs, wrapping at the ends, and Home and End go to the first and last tab. The selected tab has `aria-selected="true"` and `tabindex="0"`. Today's `/settings#hub-repos` deep link opens the Repos tab.
- **R7. Mockup look (P2, O3, NFR-USE-01).**
  - Dark theme by default.
  - A single top bar with Board · Monitor · Extensions · Settings, the Repo picker, and the Mode, GitHub and connection pills. Board appears only in Mode 2.
  - Task cards show hint chips and stage-progress dots.
  - The stylesheet is Tailwind CSS built from the Rust sources, so every class a component uses (including `items-start`) is in the output.
- **R8. CSP without unsafe sources (SEC, signal 6).** Page responses get `default-src 'none'; script-src 'self' 'nonce-<n>' 'wasm-unsafe-eval'; style-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types 'none'`. `<n>` is a fresh random value per response. Every other response keeps today's CSP byte for byte. Only two sources are added:
  - `'nonce-<n>'`: the Leptos hydration bootstrap is one inline `<script type="module">` that imports `/pkg/dtech-aidlc-web.js` and calls `hydrate()`, and a nonce allows it without `'unsafe-inline'`.
  - `'wasm-unsafe-eval'`: browsers need it to compile `/pkg/dtech-aidlc-web.wasm` when `script-src` is set. It does not allow JS `eval`.

  There is no `'unsafe-inline'`, no `'unsafe-eval'`, no `style=` attribute and no `inner_html`.
- **R9. Token rule (SEC, NFR-SEC-02).**
  - The client reads `#token=` from `location.hash` once, at hydrate, and keeps it only in memory, in a context signal.
  - It sends the token only as `Authorization: Bearer`.
  - Client-side navigation keeps `location.hash`, so a reload still works.
  - No storage, no `console`/`leptos::logging`, no token in the page title, SSR HTML, server logs or any URL except the first-open fragment.
  - The SSR path never reads the token.
- **R10. Startup and runner unchanged (O2, signal 8).**
  - The `dtech-aidlc-web [--port <n>] [--hub <name>]` arguments, the usage text and exit codes stay the same.
  - Every stderr line `monitor::run` prints today stays, in the same order, and the busy-port error is unchanged.
  - The hub runner still starts on a std thread through `core::runner_loop::lock` / `run_forever`.
  - A second process still gets "another process already runs this hub's queue".
- **R11. Self-contained build and install (TOOL, O5, signal 9).**
  - The built site (wasm, JS glue, CSS) is embedded in the `dtech-aidlc-web` binary at compile time.
  - The installed binary serves the full UI from any working directory.
  - The toolchain (cargo-leptos, `wasm32-unknown-unknown`, Tailwind) is pinned and documented in README "Install", and CI builds the site.
  - CHANGELOG "Unreleased" lists every behaviour change a user can notice.
- **R12. CLI untouched (signal 10).** `crates/cli` and `crates/core` source files do not change. The only shared files that change are the workspace `Cargo.toml`, `Cargo.lock` and CI.
- **R13. Tests (signal 1).** `cargo test --workspace --locked` passes. Every one of the 90 existing tests (84 in `http.rs`, 6 in `tests/serve.rs`) either passes with an unchanged body or has the 1:1 port listed in "Test-port mapping" below.

## Design

### Shape

Core stays the only place for business logic. `crates/web` stays a thin adapter with two halves in one crate:

- **Server half** (cargo feature `ssr`, the default): the axum router, the guard, the `/api` adapter (today's `route` and handler functions) and SSR of pages.
- **Client half** (feature `hydrate`, built to `wasm32-unknown-unknown` by cargo-leptos): Leptos components hydrate the SSR markup. They fetch data from the **existing `/api/*` routes** with the bearer header, just as the JS does today.

**No Leptos server functions in P3a.** Three reasons:
1. Server functions get their own URLs and encoding, but the contract requires today's `/api` paths and JSON byte for byte (open question 5).
2. The token lives in the URL fragment, so the SSR request carries no bearer. Only the hydrated client can authenticate.
3. One transport and one auth path is smaller than two.

This departs from the rust-engineering skill's "server data via server functions" guidance. That guidance assumes the app owns its API. Here the API is a frozen contract.

### Files

| File | Change |
|---|---|
| `Cargo.toml` (workspace) | Add a `[[workspace.metadata.leptos]]` block: `name = "dtech-aidlc-web"`, `output-name = "dtech-aidlc-web"`, `bin-package` and `lib-package = "dtech-aidlc-web"`, `site-root = "target/site"`, `site-pkg-dir = "pkg"`, `tailwind-input-file = "crates/web/style/tailwind.css"`, `bin-features = ["ssr"]`, `bin-default-features = false`, `lib-features = ["hydrate"]`, `lib-default-features = false`, `lib-profile-release = "wasm-release"`, `hash-files = false`. Add `[profile.wasm-release]` (`inherits = "release"`, `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`). `rust-version` stays `1.100`. |
| `crates/web/Cargo.toml` | `[lib] crate-type = ["cdylib", "rlib"]`, `build = "build.rs"`. Features: `default = ["ssr"]`, `ssr = ["dep:dtech-aidlc-core", "dep:axum", "dep:tokio", "dep:hyper", "dep:hyper-util", "dep:leptos_axum", "leptos/ssr", "leptos/nonce", "leptos_router/ssr"]`, `hydrate = ["leptos/hydrate", "dep:web-sys", "dep:js-sys", "dep:wasm-bindgen-futures"]`. Dependencies (see "Versions"): `leptos`, `leptos_router`, `serde_json` (workspace), `wasm-bindgen` (exact `=` pin); optional `leptos_axum`, `axum` (`default-features = false`, features `tokio`, `http1`), `tokio` (`rt-multi-thread`, `net`, `time`, `sync`, `macros`), `hyper` (`http1`, `server`), `hyper-util` (`tokio`, `service`), `web-sys` (only the features the client uses: `Window`, `Document`, `Location`, `History`, `Headers`, `Request`, `RequestInit`, `Response`, `HtmlCanvasElement`, `HtmlMetaElement`, `KeyboardEvent`, `Navigator`, `Clipboard`), `js-sys`, `wasm-bindgen-futures`. `dtech-aidlc-core` becomes optional under `ssr`, so rusqlite never reaches wasm. Dev-dependency: `tower` (`util`) for `ServiceExt::oneshot`. |
| `crates/web/build.rs` (new) | (1) If `LEPTOS_OUTPUT_NAME` is unset, set `cargo:rustc-env=LEPTOS_OUTPUT_NAME=dtech-aidlc-web`, so plain `cargo build`/`test`/`install` compile. (2) Read the site from `DTECH_AIDLC_WEB_SITE`, else `<CARGO_MANIFEST_DIR>/../../target/site`. For each file under `pkg/`, write `$OUT_DIR/site.rs` containing `pub static SITE: &[(&str, &str, &[u8])] = &[("/pkg/<file>", "<content-type>", include_bytes!("<abs path>")), …];`. Content types: `.js` → `text/javascript; charset=utf-8`, `.wasm` → `application/wasm`, `.css` → `text/css; charset=utf-8`; other files are skipped. If the site is missing, write an empty `SITE`, emit `cargo:warning=site not built: run cargo leptos build --release before cargo install` and no cfg. If present, emit `cargo:rustc-cfg=site_embedded`. Always emit `cargo::rustc-check-cfg=cfg(site_embedded)` and `rerun-if-changed`/`rerun-if-env-changed` for the site dir and the env var. No embed crate: about 40 lines of std. |
| `crates/web/style/tailwind.css` (new) | `@import "tailwindcss"; @source "../src/app";`. An `@theme` block holds the mockup's dark tokens (`--color-bg`, `surface`, `surface-2`, `border`, `text`, `muted`, `accent`, `ok`, `warn`, `err`, mono font) copied from `docs/plans/v3-core-app-hub/mockup.html`. A small `@layer components` holds the repeated mockup patterns (`card`, `pill`, `tab`, `subtab`, `chip`, `dot`). No `url(`, no `@import` of remote files. |
| `crates/web/src/lib.rs` | `pub mod app;` (both features). `#[cfg(feature = "ssr")] pub mod monitor;`. `#[cfg(feature = "hydrate")] #[wasm_bindgen] pub fn hydrate()`: reads `<meta name="dtech-mode">`, then calls `leptos::mount::hydrate_body` with `Mode` provided as context. |
| `crates/web/src/main.rs` | The body is unchanged, under `#[cfg(feature = "ssr")]`. Add `#[cfg(not(feature = "ssr"))] fn main() {}` so the wasm build of the bin target compiles. |
| `crates/web/src/monitor/mod.rs` | `run` keeps every step and stderr line in today's order, including binding the std `TcpListener` first, so the busy-port error is unchanged. After binding, it warns once if `server::SITE` is empty ("monitor: UI assets not embedded; build with cargo leptos build --release"). It then builds a multi-thread tokio runtime and calls `rt.block_on(server::serve(listener, ctx))`. `start_runner`, `parse_port` and `BIND` are unchanged. `Ctx` is built here. |
| `crates/web/src/monitor/http.rs` | Becomes the `/api` adapter only (about 1,200 lines, all handler code kept). Removed: `serve`, `handle`, `drain`, `is_timeout`, `Head`, `read_head`, `silent`, `process`, `write_response`, `Slot`, `MAX_CONNECTIONS`, the asset consts `INDEX`/`APP_JS`/`APP_CSS`/`HUB_JS`/`EXT_JS`, and the page/asset arms of row 8. `CHART_JS` and its sha comment stay. Kept and made `pub(crate)`: `Response` (without the `drain` field), `Ctx`, `allowed`, `board_page`, `ext_api`, `hub_api`, `max_body`, `body_len` (now over `&[(String, String)]` headers and the method), `MAX_BODY`, `EXT_MAX_BODY`, `CSP`, `ct_eq`, `guarded`. The head parse is replaced by a struct: `pub(crate) struct Request { method: String, path: String, query: Option<String>, headers: Vec<(String, String)>, body: Vec<u8> }`, with header names lowercased and values OWS-trimmed as today. `route(&[u8], &[u8], &Ctx)` splits into `pub(crate) fn check(r: &Request, port: u16) -> Result<(), Response>` (rows 3–7) and `pub(crate) fn route(r: &Request, ctx: &Ctx) -> Response` (row 8 `/api` arm, row 9 token, dispatch). Both bodies move over as they are. `json_body` reads from `r.headers`. |
| `crates/web/src/monitor/server.rs` (new) | Owns the axum side. See "Server" below. |
| `crates/web/src/app/mod.rs` (new) | `pub enum Mode { Repo, Hub }`. `pub fn shell(options: LeptosOptions, mode: Mode) -> impl IntoView` renders the html/head/body: `<html lang="en" class="dark">`, `<meta name="dtech-mode">`, `<title>dtech-aidlc</title>`, `<link rel="stylesheet" href="/pkg/dtech-aidlc-web.css">`, `<script src="/chart.umd.min.js" defer>`, `<HydrationScripts options/>`. `#[component] App` holds the leptos_router `<Routes>` for R4, a `TopBar`, and a `Session` context. Mode-specific routes are always declared; the server guard enforces which are reachable (R4). |
| `crates/web/src/app/client.rs` (new) | `Session { token: RwSignal<String> }` is provided once in `App`; the token comes from `location.hash` and only on the client. `pub async fn req(method, path, body: Option<&Value>) -> Result<Value, ApiError>` uses `web_sys` fetch with `Authorization: Bearer`, plus `Content-Type: application/json` on writes. The browser adds Origin. `ApiError::{Unauthorized, Status(u16, Value), Network}`; Unauthorized shows today's `SIGNIN` text. `navigate_keep_hash(path)` calls `history.pushState(path + location.hash)` through leptos_router `use_navigate`. On SSR these functions are never called, because data loads only in `LocalResource`/`Effect`. |
| `crates/web/src/app/topbar.rs` (new) | `TopBar`: nav (Board only in `Mode::Hub`), `RepoPicker` (`/api/settings/registry`; "All repos" first option, then rows with `hub_name`/description titles), `ModePill`, `GitHubPill` (`/api/settings/github`, hub only), `ConnectionPill` (last fetch ok, 401 or offline). The document title is set from `/api/app` hub name on the client, as today. |
| `crates/web/src/app/monitor.rs`, `board.rs`, `extensions.rs`, `settings.rs` (new) | One view component per screen, each rooted at the R4 id. Small components named for what they show (`Tiles`, `SessionsTable`, `IntentsTable`, `EventsTable`, `Filters`, `Timeline`; `TaskColumns`, `TaskCard` with `HintChips` + `StageDots`, `TaskView`, `IntentView`, `GatePanel`, `RunnerPanel`; `ExtensionList`, `ExtensionEditor`, `Wizard`; `SettingsTabs` + one panel component per tab). Server data comes from `LocalResource` + `Suspense`, and auto refresh uses `set_interval` on the client. Each button calls `client::req` against the same route and body as the JS does today. |
| `crates/web/src/app/format.rs` (new) | Pure presentation helpers ported from `app.js`: `compact`, `full`, `dur`, the time-zone format, `token_deltas`, `bucket`, `event_columns(repo_filter)`, `next_tab(current, key, tabs)`. They compile under both features and get native unit tests. |
| `crates/web/src/app/chart.rs` (new, `hydrate` only) | A wasm-bindgen binding to the global `Chart` from the vendored `chart.umd.min.js`: `#[wasm_bindgen] extern "C" { type Chart; #[wasm_bindgen(constructor)] fn new(canvas: &HtmlCanvasElement, config: &JsValue) -> Chart; #[wasm_bindgen(method)] fn update(this: &Chart); #[wasm_bindgen(method)] fn destroy(this: &Chart); }`. Configs are built as `serde_json::Value` and passed through `js_sys::JSON::parse`, which is JSON, not eval. |
| `crates/web/src/monitor/assets/` | Delete `index.html`, `app.js`, `hub.js`, `ext.js`, `app.css`, `tailwind.css`. Keep `chart.umd.min.js` (same bytes and sha256). |
| `crates/web/tests/serve.rs` | Unchanged. Add `site_assets_served_without_source_tree` under `#[cfg(site_embedded)]`. |
| `.github/workflows/ci.yml` | `build-test` is unchanged: it builds the `ssr` server natively on Windows, macOS and Linux. A new `site` job runs on macOS (required) and Ubuntu (`continue-on-error`, as today). Steps: install Rust 1.100 with the `wasm32-unknown-unknown` target, `cargo install cargo-leptos --locked --version $CARGO_LEPTOS_VERSION` (cached), `cargo leptos build --release` with `LEPTOS_TAILWIND_VERSION` set, `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`, `cargo test -p dtech-aidlc-web --locked` (now with `site_embedded`), `cargo install --path crates/web --locked --root "$RUNNER_TEMP/inst"`, and a size line for the binary and the wasm, printed but not a gate. |
| `README.md` "Install", `CHANGELOG.md` "Unreleased", `docs/plans/v3-core-app-hub/manual-checklist.md`, `docs/brd/03,04,06,12` gap lines | Update the docs for the two-step install. Mark the closed gaps (AC-MON-04, AC-ACC-03, AC-BRD-04, items-start). Add the browser rows used by AC12–AC14. |

`crates/core` and `crates/cli` are not touched.

### Server (`monitor/server.rs`)

- `pub(crate) fn router(ctx: Arc<Ctx>) -> axum::Router`. This is the single seam that production and the tests both use.
  - `leptos_routes_with_context(&options, generate_route_list(App), ctx_fn, shell_fn)` registers the R4 page paths. The `ctx_fn` provides `Mode` and calls `leptos::nonce::provide_nonce()`.
  - The `shell_fn` reads `use_nonce()` and writes the page CSP with that nonce into `ResponseOptions`.
  - `GET /chart.umd.min.js` serves `CHART_JS`.
  - `GET /pkg/{file}` looks the path up in `SITE`, or returns 404 `not_found`.
  - `.fallback(api)`.
  - `.layer(middleware::from_fn_with_state(ctx, guard))`.
  - `LeptosOptions` is built in code (`output_name("dtech-aidlc-web")`, `site_pkg_dir("pkg")`), so the installed binary never reads `Cargo.toml` or env at runtime.
- `async fn guard(State(ctx), req, next)` handles every request:
  1. Turn method, path, query and headers into `http::Request` and call `http::check(&r, ctx.port)`. A rejection → `to_axum(resp)`. A request in absolute-form (`uri.scheme().is_some()`) → 400 `bad_request`, as today's `!target.starts_with('/')`.
  2. Page or asset path (R4 table for the current mode, `/chart.umd.min.js`, `/pkg/*`): with a query, or not allowed in this mode → 404 `not_found`; otherwise `next.run(req)`.
  3. Anything else → `next.run(req)`, which reaches the `api` fallback.
  4. On the way out, set `Cache-Control`, `X-Content-Type-Options`, `Referrer-Policy` and `Cross-Origin-Resource-Policy`. Insert the default `CSP` only if the handler set none, so pages keep their nonce CSP.
- `async fn api(State(ctx), req)`:
  - Reads the body only when today's `body_len` rule holds: a PUT or POST with exactly one `Content-Length` in `1..=max_body(path)`. `body_len` is kept as a function over the header list.
  - In every other case the body is left unread and `Request.body` is empty. `route`/`json_body` then answer exactly as today and in the same order: 401 before 415, and 415 before 400/413 `body_too_large`.
  - The adapter adds no status of its own except 408.
  - When it does read, it collects with `axum::body::to_bytes(body, n)` inside `tokio::time::timeout(remaining of the 5 s deadline)`, and a timeout → 408 `request_timeout`.
  - Then `spawn_blocking(move || guarded(|| http::route(&r, &ctx)))`. A `JoinError` → 500 `internal_error`.
  - Convert with `to_axum`, which sets status, `Content-Type`, `Allow` and `WWW-Authenticate`.
  - The handlers stay blocking std code (file I/O, `gh`, device-login threads), so `spawn_blocking` keeps them off the async workers.
- `pub(crate) async fn serve(listener: std::net::TcpListener, ctx: Arc<Ctx>) -> !` is the accept loop:
  - Wrap the listener with `tokio::net::TcpListener::from_std`, after `set_nonblocking(true)`.
  - Use a `Semaphore(16)`. When `try_acquire_owned` fails, write the 503 `busy` response bytes (built by the same `to_axum` path, serialized once) and close.
  - Serve each connection with `hyper::server::conn::http1::Builder`: `.keep_alive(false)`, `.header_read_timeout(5 s)`, `.max_buf_size(8192)` (hyper's minimum; matches `MAX_HEAD`) and `.title_case_headers(true)`, through `hyper_util::service::TowerToHyperService`.
  - HTTP/1 only, as today.

### Versions (open question 7)

- Leptos 0.8 line: `leptos`, `leptos_router` and `leptos_axum`, all on the same 0.8.x patch.
- axum 0.8, hyper 1, hyper-util 0.1, tokio 1, tower 0.5 (dev).
- `wasm-bindgen` is pinned with `=` to the version Leptos 0.8 resolves, because cargo-leptos installs the matching `wasm-bindgen-cli` from `Cargo.lock`, and drift breaks the build.
- Exact resolved versions live in the committed `Cargo.lock`, and every build uses `--locked`.
- All of these crates declare MSRVs at or below 1.80, so the workspace `rust-version = "1.100"` and the pinned CI toolchain 1.100 build them, and 1.100 ships the `wasm32-unknown-unknown` target.
- If a newer Leptos minor is current when the builder starts, it stays on 0.8. Moving to a newer minor needs a plan.md note and the same CI job green.

### Answers to the intent's open questions

| # | Question | Decision | Reason |
|---|---|---|---|
| 1 | How do CI and release get the toolchain? | Three pieces:<br>• `rustup target add wasm32-unknown-unknown`.<br>• `cargo install cargo-leptos --locked --version <pinned 0.2.x or later that supports Leptos 0.8>`.<br>• Tailwind: the **standalone Tailwind v4 CLI**, which cargo-leptos downloads itself, with the version pinned by `LEPTOS_TAILWIND_VERSION=v4.x.y`.<br>cargo-leptos also fetches the matching `wasm-bindgen-cli` and `wasm-opt`. Both pins live once in `ci.yml` (`env:`) and in README. | No Node or npm, and no package.json in the repo. One tool (cargo-leptos) owns the front-end build, as the rust-engineering skill prescribes. |
| 2 | Is the site embedded? | Yes. `build.rs` embeds `target/site/pkg/*` with `include_bytes!` into a static table, and `server.rs` serves it. Chart.js stays `include_str!`. | Signal 9 needs one self-contained binary. A std-only build script beats adding an embed crate. |
| 3 | Does `cargo install --path crates/web` still work alone? | It compiles and installs, but without the site. It prints a cargo warning, and the binary prints one stderr line at startup. SSR pages and the whole `/api` work, but nothing is interactive. The documented install is two commands: `cargo leptos build --release` then `cargo install --path crates/web --locked`. | Keeps `cargo build`/`test`/`clippy --workspace` working on every CI OS without the wasm toolchain, while the documented path gives the full UI. |
| 4 | Chart.js and CSP? | Keep the vendored `chart.umd.min.js` 4.6.2, same bytes, same sha, same route, loaded by a `<script src>` in the shell and driven from Rust through `app/chart.rs`. The CSP needs no change for it. | Replacing it is a feature rewrite outside parity. It already passes `script-src 'self'` and Trusted Types. |
| 5 | Who owns `/api/*`? | Plain axum: one `fallback(api)` that calls today's `http::route` with the same handler functions. No server functions. | Byte compatibility comes for free when the code is the same. Server functions use their own URLs and could not authenticate SSR anyway (token in fragment). |
| 6 | Windows? | The server build (`ssr`), its tests and the CLI stay required on Windows in `build-test`, as today. The full `cargo leptos build` is **not** claimed on Windows: CI runs the `site` job on macOS (required) and Ubuntu (best effort). | The runner is already Unix-only (`start_runner` `cfg(unix)`), and the Windows site build adds CI cost for a platform the hub does not support. Windows users can still try the same two commands. |
| 7 | rust-version 1.100? | Compatible. See "Versions". | MSRVs of Leptos 0.8, axum 0.8 and tokio 1 are below 1.100. |
| 8 | Size and build time? | No failing budget. The `site` job prints the release binary and wasm sizes. Soft limits recorded in README: binary ≤ 25 MB, wasm ≤ 3 MB after `wasm-opt`, cold `site` job ≤ 15 min. A breach is a note in the next intent, not a red build. | Today's binary is a few MB, and the new dependencies (about 250 crates) make growth certain. A hard gate would block on noise before we have a baseline. |

### Test-port mapping (R13)

**The helper changes once.** `tests::request(ctx, method, target, host, extra, body)` keeps its signature and builds an `http::Request` from the same strings. It runs `server::router(Arc::new(ctx)).oneshot(req)` on a current-thread tokio runtime and returns `Reply { status: u16, content_type: String, body: String, allow: Option<String> }`. `allow(&r)` returns `r.allow.as_deref()`.

So the 62 route tests now exercise the real guard and `/api` adapter. Their bodies keep the same requests and the same expected status and JSON. The only edits allowed are mechanical type edits (`.as_str()` on `content_type`), and the PR lists them.

A head that `http::Request` cannot represent, such as a malformed header name, moves to a raw-socket test against `server::serve`, where the expected status stays 400. Any such row is added to the table below in plan.md.

| Old test | Status | Port (same request → same expected result) |
|---|---|---|
| 62 route tests, unchanged:<br>• `authenticated_session_queries_preserve_route_protections`, `missing_root_is_listed_and_all_repos_still_ok`, `reads_create_no_db_under_roots_or_home`, `rotate_invalidates_old_token_at_once`, `invalid_registry_or_token_is_503`, `settings_put_writes_files`, `settings_get_shapes`, `invalid_app_json_is_503`, `api_app_root_is_registry_name`, `get_with_body_still_400`, `registry_rows_kind`, `hub_folder_missing_is_503`<br>• `workflow_put_field_errors`, `general_put_and_api_app`, `hub_settings_404_in_mode1`, `audit_three_lines_then_rotate`, `repos_rows_not_checked`, `repos_put_with_access_is_400`, `repos_put_shapes`, `gate_status_table`, `board_approve_history`, `stale_revision_board`, `stale_revision_on_ext_change`, `snapshot_vs_board`<br>• `intent_rows_and_build_revision`, `tasks_api`, `ct_eq_table`, `bind_is_loopback`, `token_only_in_rotate_response`, `chart_js_is_served`, `gate_on_missing_intent_records_nothing`, `retry_route_table`, `run_route`, `retry_respawns_once`, `intent_get_runner_and_log_tail`, `intent_get_repos_before_and_after_freeze`<br>• `repos_check_table`, `github_settings_routes`, `ai_key_routes`, `ai_route_guards`, `ai_audit_lines`, `ai_get_preview_and_warn`, `ai_put_never_spawns`, `intent_get_runner_ai`, `github_b_token_routes`, `github_b_expiry_warning`, `repos_check_uses_method_b`, `github_b_route_guards`<br>• `github_device_login_flow`, `ai_test_route_masks`, `login_lock_not_held_across_gh`, `login_delete_cancels_start`, `extensions_list_hub`, `extensions_mode1_read_only`, `intent_stage_extensions_route`, `intent_get_extension_error`, `ext_put_auth_origin_host`, `ext_put_invalid`, `ext_put_writes_and_audits`, `ext_put_repo_refused`, `ext_put_paths`, `ext_put_caps_and_revision` | unchanged body | Through the new helper. |
| `put_body_is_read_over_a_socket`, `post_body_is_read_over_a_socket` | ported | Same raw bytes over `TcpStream`, body split in two writes. The server is started with `server::serve(listener, ctx)` on a background runtime thread. Expect `HTTP/1.1 200 ` and the same file effect. |
| `board_routes_hub_vs_mode1` | ported | Same rows. Page rows assert 200 `text/html; charset=utf-8` and the view root id instead of `== INDEX`. |
| `assets_are_csp_safe` | split, 4 tests | (a) `pages_are_csp_safe`: for every R4 page, every `<script` in the SSR body has `src="/chart.umd.min.js"`, `src="/pkg/…"` or `nonce="<n>"`, where `<n>` is the nonce in the response CSP. The body has no `style=`, no `http://`/`https://` and no ` on…=` attribute. The CSP equals the R8 string with `<n>`.<br>(b) `app_sources_are_csp_safe`: the text of `src/app/**/*.rs` has none of `inner_html`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `eval(`, `style=`, `.style(`, `http://`, `https://`, `url(`.<br>(c) the Chart.js banner and ban list part stays as it is.<br>(d) `site_css_is_csp_safe` (`cfg(site_embedded)`): the embedded CSS starts with the Tailwind v4 banner and has no `url(` or `@import`. |
| `intents_table_shows_usage` | ported | SSR `/monitor`: the intents table header has 10 `<th>`, including Input, Output, Cache read and Cache write. `app/monitor.rs` fetches `/api/usage`. |
| `pages_and_top_nav` | ported | Same requests: `/`, `/monitor`, `/settings` → 200 html; `/monitor?x=1` → 404; `/extensions` 200 in Mode 1 and 404 in hub; `/board/extensions` 200 in hub. The SSR top bar (`id="topbar"`) has `/monitor` and `/settings` links and no `/board` in Mode 1. `<select id="repo">` has `<option value="">All repos</option>` first. |
| `repo_column_only_under_all_repos` | ported | Unit test of `format::event_columns`: the Repo column (`intents-repo`, `events-repo`) is present for repo filter `""` and absent for `"a"`. SSR `/monitor` (default filter `""`) shows both Repo headers. |
| `settings_view_is_mode1_subset` | ported | SSR `/settings` in Mode 1 has the ids `token-masked`, `port`, `rotate-current`, `rotate-new`, `registry`, `copy-access`, `copy-new` across the Access and Registry tab panels (rendered per tab, checked by selecting each tab via `next_tab` in a component render). It has "restart required" and none of GitHub, AI profile, Workflow, Hub name, Repos.json. |
| `unauthorized_shows_sign_in_again` | ported | Unit test: `client::ApiError::Unauthorized` displays the exact SIGNIN text containing `dtech-aidlc token show`. A 401 maps to it (pure `fn classify_status`). |
| `token_stays_in_the_header` | ported | Source scan of `src/app/**/*.rs`: the token signal is read only in `client::req` (to build the `Bearer ` header), in the rotate handler and in the copy-access handler. Banned anywhere in `src/app`: `local_storage`, `session_storage`, `console`, `leptos::logging`, `log!`. Plus an SSR test: page bodies, fetched with a valid bearer header, never contain the token. |
| `hub_js_board_strings`, `hub_js_runner_and_github_hooks`, `hub_js_github_b_hooks`, `hub_js_ai_hooks`, `hub_js_title_and_selector`, `hub_js_monitor_links`, `hub_js_ext_badges`, `hub_js_empty_hub_banner` | ported | Same string lists, now asserted on the Rust source of the owning view file (`board.rs`, `settings.rs`, `topbar.rs`, `extensions.rs`), with no `inner_html`. `hub_js_monitor_links`: the `/` → `/board` replace and `navigate_keep_hash` keep `location.hash`. `hub_js_empty_hub_banner`: the banner text and the `/settings#hub-repos` link. |
| `hub_js_hub_mode_only` | ported | SSR in Mode 1: no Board link in `#topbar`. SSR in hub mode: exactly one Board link. |
| `ext_js_served_and_csp_safe` | ported | `/pkg/dtech-aidlc-web.js` is served with `text/javascript; charset=utf-8` (`cfg(site_embedded)`); `/pkg/x.js?x=1` → 404. The `view-extensions` root is in SSR for `/extensions` (Mode 1) and `/board/extensions` (hub). |
| `ext_js_mode_gates_save`, `ext_js_wizard_shape` | ported | SSR of `ExtensionsView` with a fixture item in `Mode::Repo`: "read-only in Mode 1" is present and no Save or Expand-wizard button is rendered. In `Mode::Hub`, Save and Expand wizard are rendered. The wizard labels "Agent instruction", "Template section", "Both", "None" and "Use the standard workflow" are rendered, and "Copy suggestion" appears only for the repo layer. The debounce (300 ms) and "Saved · rev " are pinned by a source check of `extensions.rs`. |
| `tests/serve.rs`: `busy_port_is_an_error`, `startup_prints_token_once_and_hint`, `invalid_home_files_are_startup_errors`, `hub_startup_line`, `hub_startup_runner_line`, `two_hubs_prints_several_line` | unchanged | They run the binary. The 200-and-no-token checks on pages now hit Leptos SSR. |

New tests:
- `pages_show_only_their_view` (R4)
- `settings_has_one_tabpanel` (R6)
- `next_tab_keys` (R6)
- `topbar_pills_render` (R7)
- `security_headers_on_every_response` (R3)
- `site_assets_served_without_source_tree` (`serve.rs`, `cfg(site_embedded)`, R11)

### Build order (one commit each)

The `/api` contract stays fully working and tested at every step. Steps 1–3 keep today's UI working. Steps 4–8 port one screen per commit on the branch; the UI is complete again at step 8.

1. **Scaffold.** Workspace leptos metadata and profile, web `Cargo.toml` features and dependencies, `build.rs`, `lib.rs`/`main.rs` cfgs. No behaviour change. `cargo test --workspace` is green.
2. **Split `route`.** Add `http::Request`, `check` and `route(&Request)`. The old socket server parses into `Request`, then calls `check` + `route`. The test helper builds `Request`. All 84 + 6 are green.
3. **axum transport.** Add `server.rs` (router, guard, api fallback, accept loop, headers), with the old `index.html`/JS/CSS served by temporary plain routes, and switch `monitor::run` to tokio. Delete the hand-written socket code. The test helper uses `router().oneshot`, and the two socket tests are ported. All 90 are green, and the app works exactly as before.
4. **Leptos shell.** `App`, `TopBar`, routes, empty view roots, `hydrate()`, nonce CSP, `tailwind.css`, site embedding, `/pkg/*`. Pages now come from Leptos. Add the R4, R7 and R8 tests and port `pages_and_top_nav`, `hub_js_hub_mode_only`, `board_routes_hub_vs_mode1` and `assets_are_csp_safe`.
5. **Settings view** (all tabs, keyboard). Port `settings_view_is_mode1_subset`, the `hub_js_*` settings strings and `unauthorized_shows_sign_in_again`.
6. **Monitor view** plus `chart.rs` and `format.rs`. Port `intents_table_shows_usage`, `repo_column_only_under_all_repos` and `token_stays_in_the_header`.
7. **Board views.** Task list, cards with chips and dots, task, intent, gate, retry, run and runner. Port the remaining `hub_js_*` tests.
8. **Extensions view.** Delete the old assets. Port the `ext_js_*` tests.
9. **CI, docs and release notes.** The `site` CI job, README Install, CHANGELOG, the manual checklist rows and the BRD gap lines.

## Diagrams

Use case: who uses what (unchanged actors, new delivery).

```mermaid
flowchart LR
  user([Browser user])
  dev([Developer installing from source])
  runner([Hub runner thread])
  user -->|open link with #token| pages[Pages: Monitor / Board / Extensions / Settings]
  user -->|actions: gate, retry, run, save settings, edit extension| api[/api/* routes/]
  pages -->|hydrated client fetches with Bearer| api
  dev -->|cargo leptos build --release, then cargo install --path crates/web --locked| bin[dtech-aidlc-web binary with embedded site]
  bin --> pages
  bin --> api
  bin -->|runner_loop::lock + run_forever| runner
  api -->|reads/writes via| core[(dtech-aidlc-core)]
  runner --> core
```

Modules (the Design table, same names):

```mermaid
flowchart TB
  main[main.rs] --> run[monitor::run]
  run -->|std bind 127.0.0.1| serve[server::serve accept loop]
  run -->|std thread| rl[core::runner_loop]
  serve --> router[server::router]
  router --> guard[server::guard]
  guard -->|check rows 3-7| check[http::check]
  guard --> lroutes[leptos_routes: shell + App]
  guard --> assets[/chart.umd.min.js, /pkg/* from SITE/]
  guard --> apifb[server::api fallback]
  apifb -->|spawn_blocking + guarded| route[http::route]
  route --> handlers[http get_/put_/post_ handlers]
  handlers --> core[(dtech-aidlc-core)]
  lroutes --> app[app::App]
  app --> topbar[app::topbar] & mon[app::monitor] & board[app::board] & ext[app::extensions] & set[app::settings]
  mon --> chart[app::chart]
  app --> client[app::client req + Session]
  client -.->|browser fetch, Bearer| apifb
```

Sequence: first open of a page (SSR, then hydrate, then data).

```mermaid
sequenceDiagram
  participant B as Browser
  participant G as server::guard
  participant L as leptos_routes (shell + App)
  participant A as server::api
  participant R as http::route
  B->>G: GET /settings (no token, fragment stays in browser)
  G->>G: http::check (Host, Origin, method, no query)
  G->>L: next
  L->>L: provide Mode + nonce, render view-settings only
  L-->>G: HTML, CSP with nonce-n
  G-->>B: 200 + security headers
  B->>B: run nonce'd module script, load /pkg/*.js + .wasm (wasm-unsafe-eval)
  B->>B: hydrate(): read meta Mode, read #token into Session signal
  B->>G: GET /api/settings/access, Authorization: Bearer
  G->>G: http::check
  G->>A: fallback
  A->>R: spawn_blocking(guarded(route))
  R->>R: token file check (ct_eq), dispatch
  R-->>A: Response
  A-->>B: 200 JSON (same bytes as today)
```

Sequence: a write (for example gate approve).

```mermaid
sequenceDiagram
  participant B as Browser client::req
  participant G as server::guard
  participant A as server::api
  participant R as http::route
  participant C as dtech-aidlc-core
  B->>G: POST /api/intents/<id>/gate, Origin ours, Bearer, JSON
  G->>G: check - one Origin equal to ours else 403, Host else 421
  G->>A: fallback
  A->>A: read body only if one Content-Length in 1..=max_body (to_bytes within deadline else 408)
  A->>R: spawn_blocking(guarded(route))
  R->>R: json_body (415/400), token (401), hub dir (503)
  R->>C: post_gate -> core gate/audit
  C-->>R: result
  R-->>A: Response (status, JSON, Allow?, WWW-Authenticate?)
  A-->>B: same status and JSON as today
```

Sequence: startup (unchanged order of lines).

```mermaid
sequenceDiagram
  participant M as main.rs
  participant Run as monitor::run
  participant H as core::home
  participant RL as core::runner_loop
  participant S as server::serve
  M->>Run: run(port, hub)
  Run->>H: dir, roots, active_hub, token_or_create, effective_port
  Run->>Run: std TcpListener::bind(127.0.0.1, port) (busy -> same error)
  Run->>Run: eprintln monitor: ... #token=… (once)
  Run->>RL: lock(hub) -> std::thread run_forever (or "runner: not started here")
  Run->>Run: hints (several hubs, not registered, UI assets not embedded)
  Run->>S: tokio runtime block_on(serve(listener, ctx))
```

Build and install.

```mermaid
sequenceDiagram
  participant Dev as Developer / CI
  participant CL as cargo-leptos
  participant TW as tailwindcss v4 standalone
  participant BR as crates/web/build.rs
  Dev->>CL: cargo leptos build --release
  CL->>CL: lib --features hydrate -> wasm32 (wasm-release), wasm-bindgen, wasm-opt
  CL->>TW: crates/web/style/tailwind.css, scan src/app
  CL-->>Dev: target/site/pkg/dtech-aidlc-web.{js,wasm,css}
  Dev->>BR: cargo install --path crates/web --locked
  BR->>BR: include_bytes! target/site/pkg/* -> SITE, cfg site_embedded
  BR-->>Dev: one binary dtech-aidlc-web, serves UI from any cwd
```

Settings tab state (new client-side state):

```mermaid
stateDiagram-v2
  [*] --> Access: /settings (hub-repos fragment opens Repos)
  Access --> Registry: ArrowRight
  Registry --> Access: ArrowLeft
  Registry --> General: ArrowRight (hub only)
  Agents --> Access: ArrowRight (wrap)
  Access --> Agents: ArrowLeft / End (wrap, hub)
  note right of Access: exactly one tabpanel rendered, Home and End jump
```

No ER or data diagram: no file format, registry, token or JSON shape changes.

## Acceptance criteria

- **AC1 (R2, R13).** `cargo test --workspace --locked` exits 0. `cargo test -p dtech-aidlc-web -- --list` lists every test name in the mapping table: the 62 unchanged route tests under their old names, the ported tests under the names given, and the 6 `serve.rs` tests.
- **AC2 (R2).** In `git diff main -- crates/web/src/monitor/http.rs`, the bodies of the 62 unchanged route tests change only in the `request` helper and in mechanical `.as_str()` edits, and every `assert` on status or JSON stays the same. Reviewer check: `git diff main -- crates/web/src/monitor/http.rs | grep -E '^[-+].*assert' ` shows no changed status or JSON literal in those tests.
- **AC3 (R1).** Given a running `dtech-aidlc-web`, when a 17th connection opens while 16 stay open (each sending half a head), then it gets `HTTP/1.1 503` with `{"error":"busy"}`. Test: `connection_cap_is_16` in `server.rs` tests.
- **AC4 (R1, R2).** Given a running server, when an authorized PUT to `/api/settings/access` with JSON Content-Type carries `Content-Length: 5000`, then 413 `{"error":"body_too_large"}`, and the same PUT without a bearer → 401, as today. When an authorized PUT to `/api/extensions/hub/<kind>/<name>` carries `Content-Length: 65537`, then 413. When the body arrives in two writes 50 ms apart (port of `put_body_is_read_over_a_socket`), then 200.
- **AC5 (R3).** Given each of `/monitor`, `/settings`, `/api/app` and `/pkg/dtech-aidlc-web.js`:
  - a `Host: localhost:<port>` → 421;
  - an `Origin: https://invalid.example` → 403;
  - a POST to a page → 405 with `Allow: GET`;
  - and every response, including 4xx, has `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Cross-Origin-Resource-Policy: same-origin` and a CSP header.

  Test: `security_headers_on_every_response`.
- **AC6 (R4).** Given Mode 1, GET `/`, `/monitor`, `/settings` and `/extensions` → 200 `text/html; charset=utf-8`. Each body contains its view root id and none of the other ids (`view-monitor`, `view-settings`, `view-board`, `view-task`, `view-intent`, `view-extensions`). `/board`, `/board/task/a` and `/board/intent/a` → 404 `{"error":"not_found"}`. Given hub mode, the board routes → 200 with only their root, `/extensions` → 404, and `/` holds `view-board`. Test: `pages_show_only_their_view`.
- **AC7 (R6).** Given `/settings` SSR in hub mode, the body has exactly one `role="tablist"`, 8 `role="tab"`, exactly one `role="tabpanel"` and exactly one `aria-selected="true"`. `next_tab` unit tests: ArrowRight on the last tab → the first tab; ArrowLeft on the first tab → the last tab; Home → the first tab; End → the last tab; any other key → no change.
- **AC8 (R4, signal 4).** Given Mode 1, the SSR `#topbar` has no `href="/board"`, and `GET /api/tasks` with a valid bearer → 404 (`board_routes_hub_vs_mode1`, `hub_settings_404_in_mode1` pass). Given hub mode, there is exactly one Board link.
- **AC9 (R8).** `pages_are_csp_safe` passes. For each page, the CSP header equals the R8 string with a nonce `<n>` of at least 16 random bytes in hex. `<n>` differs between two requests. Every `<script` in the body is `src=` or `nonce="<n>"`. The header contains neither `unsafe-inline` nor `unsafe-eval`. Non-page responses carry exactly today's `CSP` const.
- **AC10 (R9).** `token_stays_in_the_header` (port) passes. Given a valid token, when each page is fetched with `Authorization: Bearer <token>`, then the body does not contain the token. `startup_prints_token_once_and_hint` passes: the token appears once in stderr and on no page.
- **AC11 (R10).** All 6 `tests/serve.rs` tests pass unchanged, including `hub_startup_runner_line` ("runner: 1 queued, max_parallel 1") and `busy_port_is_an_error`. Manual check: with `dtech-aidlc-web --hub h` running, `dtech-aidlc hub run --hub h` exits non-zero with "another process already runs this hub's queue".
- **AC12 (R5).** Manual browser check recorded in test-report.md against `docs/plans/v3-core-app-hub/manual-checklist.md`, with screenshots, in both modes:
  - Monitor: tiles, charts drawing, filters, timeline, auto refresh, theme, timezone, Repo picker.
  - Board: create a task, Mark Done, gate approve and reject with a stale revision, retry, run.
  - Extensions: read in Mode 1; edit, dry run, Save and wizard in hub mode.
  - Settings: every tab saves.
  - A rotated token shows the sign-in text.
  - The DevTools console shows zero CSP or Trusted Types violations.
- **AC13 (R6, R7).** Manual check against `mockup.html` with screenshots:
  - dark theme;
  - one top bar with Board · Monitor · Extensions · Settings, the Repo picker, and the Mode, GitHub and connection pills;
  - task cards with hint chips and stage-progress dots;
  - Settings tabs switch with ArrowLeft and ArrowRight using only the keyboard.

  `topbar_pills_render` (SSR has the three pill elements) passes. `grep -c 'items-start' target/site/pkg/dtech-aidlc-web.css` ≥ 1 after a site build.
- **AC14 (R11).** On a machine with only the README toolchain added, run from a clean checkout: `rustup target add wasm32-unknown-unknown && cargo install cargo-leptos --locked --version <pinned> && cargo leptos build --release && cargo install --path crates/web --locked`. All exit 0, and `which dtech-aidlc-web` points to one binary. Then, with cwd set to an empty temp dir and `HOME` pointing to a temp dir, `dtech-aidlc-web --port <p>` serves `GET /pkg/dtech-aidlc-web.wasm` → 200 `application/wasm` and `GET /monitor` → 200. `site_assets_served_without_source_tree` passes in the CI `site` job. README "Install" and CHANGELOG "Unreleased" describe the two steps and the behaviour changes.
- **AC15 (R11).** The CI `site` job is green on macOS:
  - `cargo leptos build --release`;
  - `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`;
  - `cargo test -p dtech-aidlc-web --locked` with `site_embedded`;
  - and the printed size line.

  The `build-test` job is green on Windows and macOS, with `cargo clippy --locked --workspace --all-targets -- -D warnings` exiting 0.
- **AC16 (R12).** `git diff --stat main -- crates/cli crates/core` is empty. The CLI integration tests (`tests/*.rs` under `crates/cli`) pass. `dtech-aidlc monitor` prints the same text as before on a fixture home.
- **AC17 (R1, R3).** Given an absolute-form request line (`GET http://127.0.0.1:<p>/api/app HTTP/1.1`) over a raw socket, the reply is 400. Given `Transfer-Encoding: chunked` on a PUT, the reply is 400 (the row in `authenticated_session_queries_preserve_route_protections` passes).

## Risks

- **critical: the security boundary moves.** Host, Origin, bearer and body caps now sit behind axum and hyper instead of hand-written code. Mitigations:
  - `check` and `route` are the same code, moved and not rewritten.
  - All 62 route tests now run through the real router.
  - The guard is a single layer covering every route, including pages and `/pkg`.

  Human review of `server.rs` and the `http.rs` diff is required before the Build gate passes.
- **critical: the CSP changes.** Pages add `'nonce-…'` and `'wasm-unsafe-eval'`. Neither enables JS eval or inline script without the per-response nonce. The nonce comes from the Leptos `nonce` feature, which uses the OS RNG and is fresh on every response, and the nonce'd script is static framework code with no user data. If a browser check finds Leptos or wasm-bindgen hitting a Trusted Types sink, the builder must **stop and ask**: weakening `trusted-types 'none'` to a named policy is a human decision, not a builder fix.
- **critical: supply chain.** The lock file grows from 47 packages to about 300. cargo-leptos downloads binaries at build time: tailwindcss, wasm-bindgen-cli and wasm-opt. Mitigations:
  - `--locked` everywhere, `=` pin on wasm-bindgen, pinned cargo-leptos and Tailwind versions, and the CI cache.
  - No npm.
  - The new crates are server- or build-time only, except leptos, wasm-bindgen, web-sys and js-sys in the wasm.
  - Reviewers should check `Cargo.lock` additions for unexpected publishers.
- **Compatibility: socket-level differences from hyper.** CHANGELOG lists these:
  - A stalled head is closed after 5 s; today it gets a 408 JSON reply.
  - A head hyper cannot parse gets hyper's empty-body 400, not `{"error":"bad_request"}`.
  - Responses gain a `Date` header, and page responses are chunked (no `Content-Length`).
  - The post-error request drain (`DRAIN_BYTES`) is gone; hyper closes the connection.

  No client in this repo calls `/api` over the network: the CLI reads files and the runner runs in-process. Status codes and JSON for every well-formed request stay identical.
- **Compatibility: installing from source.** `cargo install --path crates/web` alone now gives a non-interactive UI. It is loud, with a build warning and a startup line, and README documents the two steps. Windows users of the web UI move to "best effort" for the site build. The runner is already Unix-only.
- **Hydration mismatch.** SSR and client must render the same first tree. Mode travels in `<meta name="dtech-mode">`. Data loads only client-side (`LocalResource`), so SSR shows the same Suspense fallback the client hydrates. Any SSR-only branch is a bug, and the AC12 manual check catches it.
- **Token handling.** Navigation must keep `location.hash` (`navigate_keep_hash`), or a reload loses the token. `Referrer-Policy: no-referrer` stays, and fragments are never sent. Moving the token to sessionStorage stays out of scope, as the intent says.
- **Build time and size.** The new dependencies add several minutes to a cold CI build and several MB to the binary. The size line is printed, and the soft budgets are in README.
- **`LEPTOS_OUTPUT_NAME`.** Leptos reads it at compile time. `build.rs` sets it when cargo-leptos did not, so plain `cargo` builds keep working.
- **Data.** No change to any file format, the token file, `app.json`, the registry, audit lines or hub files. Core is untouched (R12).
- **Not regulated.** No personal data or payment flow changes, so no regulated item.

## Skills applied

- rust-engineering (repo `.claude/skills/rust-engineering`):
  - workspace with core plus thin binaries, and web depends on core only;
  - Leptos SSR + hydrate on axum via cargo-leptos with `ssr`/`hydrate` features, and core behind `ssr` so it never reaches wasm;
  - Tailwind through cargo-leptos;
  - `Resource` + `Suspense` for server data;
  - done means `cargo leptos build --release` plus clippy and test.

  Deliberate deviations: no `#[server]` functions (the frozen `/api` contract and the fragment token; see Design). `cargo fmt --check` is not added to CI, because the repo is not fmt-clean today (`cargo fmt --check` reports 1,230 diffs). New files are formatted with rustfmt.
- clean-architecture: business logic stays in `dtech-aidlc-core`. `http.rs` handlers and `app/*` components are adapters. No new layers, traits or ports (there is no second implementation). The settings audit and device login stay where they are; moving them is P3b.
- clean-code:
  - components named for what they show;
  - `Mode` and `ApiError` enums instead of strings;
  - deleted dead JS/CSS assets and socket code;
  - no embed crate or HTTP client crate where std, web-sys or axum already cover it.
- clean-test:
  - behaviour through the public router (`oneshot`) and SSR output;
  - pure helpers (`format`, `next_tab`) unit-tested natively;
  - a 1:1 test-port table;
  - deterministic fixtures with no real keychain, `gh` or `claude`.

  Deviation: no Playwright or `cargo leptos end-to-end` in P3a. Browser flows are covered by the recorded manual check (AC12, AC13), as the intent's signal 5 asks, to avoid adding a Node toolchain.
