# Plan: v3 P3a: web app on Leptos SSR + hydrate and Tailwind, separate routes, same /api contract (docs/plans/v3-core-app-hub)

From: intent.md, spec.md <!-- spec approved at revision fnv1a64:5e827edb47be9d59:52143; plan written 2026-12-17 on branch feat/v3-p2d-extensions, workspace 2.18.0, rustc 1.100.1 -->

Skills applied: rust-engineering, clean-architecture, clean-code, clean-test (repo `.claude/skills/`). Spec deviations from rust-engineering (no `#[server]` functions, no `cargo fmt --check` gate, no Playwright) stand as the spec records them. New files are formatted with rustfmt; existing files keep their format outside the lines a step changes.

Layers in this change (clean-architecture, scaled to the change): `dtech-aidlc-core` is the domain + application layer and is **not touched** (R12). Everything below is in the `crates/web` adapter crate:
- **transport adapter**: `monitor/server.rs` (axum/hyper, guard, accept loop);
- **/api adapter**: `monitor/http.rs` (`check`, `route`, the existing handlers, which call core);
- **UI adapter**: `app/*` (Leptos components; client half calls `/api` over fetch);
- **wiring**: `main.rs`, `monitor/mod.rs` (`run`, `Ctx` construction, runner thread).

Every commit message names the intent and step, for example `feat(web): axum transport (v3-p3a-web-app-on-leptos-ssr-hydrate-and step 3)`, and ends with the attribution trailer.

## Steps

Done for every step means: the step's tests pass, then `cargo test --workspace --locked`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and (from step 4) `cargo leptos build --release` plus `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` all exit 0. `git diff --stat main -- crates/cli crates/core` stays empty after every step.

### Step 0. Toolchain prerequisites (no commit, no repo change)

On the build machine, once:

1. `rustup target add wasm32-unknown-unknown` (toolchain 1.100; the repo pins `rust-version = "1.100"`).
2. `cargo install cargo-leptos --locked --version 0.3.13` (newest release at plan time, MSRV 1.82; the spec allows "0.2.x or later that supports Leptos 0.8").
3. Tailwind: the **standalone Tailwind CLI v4.3.5**. No manual install: cargo-leptos downloads it when `LEPTOS_TAILWIND_VERSION=v4.3.5` is set in the environment of `cargo leptos build`. No Node, npm or `package.json`.
4. cargo-leptos also downloads `wasm-bindgen-cli` (matching the `wasm-bindgen` version in `Cargo.lock`) and `wasm-opt`. Nothing else is installed.

Check: `rustup target list --installed` shows `wasm32-unknown-unknown`; `cargo leptos --version` prints `0.3.13`.

These two pins (`CARGO_LEPTOS_VERSION=0.3.13`, `LEPTOS_TAILWIND_VERSION=v4.3.5`) are written once in `ci.yml` `env:` and once in README "Install" (step 9).

### Step 1. Scaffold (wiring/build only; no behaviour change)

Crate: workspace root + `crates/web`.

- Workspace `Cargo.toml`: add the `[[workspace.metadata.leptos]]` block exactly as the spec's Files table lists (`name`/`output-name`/`bin-package`/`lib-package` = `dtech-aidlc-web`, `site-root = "target/site"`, `site-pkg-dir = "pkg"`, `tailwind-input-file = "crates/web/style/tailwind.css"`, `bin-features = ["ssr"]`, `bin-default-features = false`, `lib-features = ["hydrate"]`, `lib-default-features = false`, `lib-profile-release = "wasm-release"`, `hash-files = false`) and `[profile.wasm-release]` (`inherits = "release"`, `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`). `rust-version` stays `"1.100"`.
- `crates/web/Cargo.toml`: `[lib] crate-type = ["cdylib", "rlib"]`, `build = "build.rs"`; features `default = ["ssr"]`, `ssr = [...]`, `hydrate = [...]` as in the spec; `dtech-aidlc-core` becomes optional under `ssr`. Pinned versions (newest of each line at plan time; Leptos stays on 0.8 because 0.9 is only `0.9.0-rc2`):
  - `leptos = "0.8.23"`, `leptos_router = "0.8.17"`, optional `leptos_axum = "0.8.10"`;
  - optional `axum = { version = "0.8.9", default-features = false, features = ["tokio", "http1"] }`, `tokio = { version = "1.54.2", features = ["rt-multi-thread", "net", "time", "sync", "macros"] }`, `hyper = { version = "1.13.1", features = ["http1", "server"] }`, `hyper-util = { version = "0.1.22", features = ["tokio", "service"] }`;
  - `wasm-bindgen = "=0.2.130"` (after `cargo update`, confirm with `cargo tree -i wasm-bindgen` that this is the version Leptos resolves; if it differs, pin `=` to the resolved one);
  - optional (hydrate) `web-sys = "0.3.107"` (features: `Window`, `Document`, `Location`, `History`, `Headers`, `Request`, `RequestInit`, `Response`, `HtmlCanvasElement`, `HtmlMetaElement`, `KeyboardEvent`, `Navigator`, `Clipboard`; add a feature only when a component needs it), `js-sys = "0.3.107"`, `wasm-bindgen-futures = "0.4.80"`;
  - `serde_json` (workspace); dev-dependency `tower = { version = "0.5.3", features = ["util"] }`.
- `crates/web/build.rs` (new, std only, about 40 lines): sets `LEPTOS_OUTPUT_NAME=dtech-aidlc-web` when unset; embeds `$DTECH_AIDLC_WEB_SITE` or `<CARGO_MANIFEST_DIR>/../../target/site` `pkg/*.{js,wasm,css}` into `$OUT_DIR/site.rs` as `pub static SITE: &[(&str, &str, &[u8])]` with the spec's content types; empty `SITE` + `cargo:warning=site not built: run cargo leptos build --release before cargo install` when missing; `cargo:rustc-cfg=site_embedded` when present; always `cargo::rustc-check-cfg=cfg(site_embedded)`, `rerun-if-env-changed=DTECH_AIDLC_WEB_SITE`, and `rerun-if-changed` on the `pkg` dir **and on each embedded file**.
- `crates/web/src/lib.rs`: `#[cfg(feature = "ssr")] pub mod monitor;` (the `app` module and `hydrate()` arrive in step 4).
- `crates/web/src/main.rs`: wrap today's body in `#[cfg(feature = "ssr")]`; add `#[cfg(not(feature = "ssr"))] fn main() {}`. No other change.
- Commit `Cargo.lock`.

Test: no new test. Proof is that all 90 existing tests pass unchanged (`cargo test --workspace --locked`), `cargo build --locked --workspace` prints the "site not built" warning, and `cargo check -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown` compiles (proves core/rusqlite stay out of wasm).

### Step 2. Split `route` into `check` + `route(&Request)` (/api adapter; no behaviour change)

Crate: `crates/web`, file `monitor/http.rs` only.

- Add `pub(crate) struct Request { method, path, query: Option<String>, headers: Vec<(String, String)>, body: Vec<u8> }` (names lowercased, values OWS-trimmed, exactly as today).
- Move today's head-parse lines (row 3 ASCII check, request-line split, header split) into `fn parse(head: &[u8], body: &[u8]) -> Result<Request, Response>`. It is used only by the socket path in this step and is deleted in step 3.
- `pub(crate) fn check(r: &Request, port: u16) -> Result<(), Response>`: rows 4–7 moved verbatim, plus the row-3 byte rule applied to the method, path, query and header names/values (so it still holds once hyper does the parsing).
- `pub(crate) fn route(r: &Request, ctx: &Ctx) -> Response`: row 8, row 9 and dispatch moved verbatim. **Row 8 keeps its page and asset arms in this step and in step 3** (they move to Leptos in step 4); see Risks, "Deviation".
- `json_body` and `body_len` read the header list instead of `&impl Fn`/raw head. `body_len(method, path, headers)`.
- `process` becomes `read_head` → `parse` → `check` → `route`.
- Test helpers: `request(...)` builds the same raw head string, then `parse` → `check(.., ctx.port)` → `route`. `chart_js_is_served` calls `route(raw, ...)` directly today; switch its local `get` closure to `request(&ctx, "GET", target, "127.0.0.1:12345", "", b"")` (same request, same asserts; listed in the PR as a mechanical edit).

Test: all 84 `http.rs` + 6 `serve.rs` tests green with unchanged bodies (except the `chart_js_is_served` closure). This proves the split kept every status/JSON/`Allow` answer.

### Step 3. axum transport (transport adapter + wiring; riskiest step)

Crate: `crates/web`; files `monitor/server.rs` (new), `monitor/http.rs`, `monitor/mod.rs`.

- `http.rs`: delete `serve`, `handle`, `drain`, `is_timeout`, `Head`, `read_head`, `silent`, `process`, `parse`, `write_response`, `Slot`, `MAX_CONNECTIONS`, `WRITE_TIMEOUT`, `DRAIN_*`, `Response.drain`. Keep `reason` (used by the 503 bytes). Make `pub(crate)`: `Response` fields, `Ctx` (add `#[derive(Clone)]`), `allowed`, `board_page`, `ext_api`, `hub_api`, `max_body`, `body_len`, `MAX_BODY`, `EXT_MAX_BODY`, `CSP`, `ct_eq`, `guarded`, `check`, `route`, `CHART_JS`.
- `server.rs`:
  - `pub(crate) fn router(ctx: Arc<Ctx>) -> axum::Router` = `.fallback(api)` + `.layer(middleware::from_fn_with_state(ctx, guard))`. (Pages and `/chart.umd.min.js` still come through `route` row 8 in this step.)
  - `guard`: build `http::Request` (method, `uri.path()`, `uri.query()`, every header via `HeaderMap::iter()` so duplicates survive, values as bytes → the row-3 rule decides non-ASCII), absolute-form (`uri.scheme().is_some()`) → 400 `bad_request`, then `http::check`; on the way out add `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Cross-Origin-Resource-Policy: same-origin`, and `Content-Security-Policy: CSP` only if absent.
  - `api`: read the body only when `body_len` is `Some(n)`, with `axum::body::to_bytes(body, n)` inside `tokio::time::timeout` of the time left of 5 s since accept (the accept `Instant` is a request extension set by `serve`; absent in `oneshot` tests → 5 s from now); timeout → 408 `request_timeout`. Then `spawn_blocking(move || guarded(|| http::route(&r, &ctx)))`, `JoinError` → 500 `internal_error`; `to_axum` maps status, `Content-Type`, body, `Allow`, `WWW-Authenticate: Bearer`.
  - `pub(crate) async fn serve(listener: std::net::TcpListener, ctx: Arc<Ctx>) -> !`: `set_nonblocking(true)`, `tokio::net::TcpListener::from_std`, `Semaphore::new(16)`; on `try_acquire_owned` failure write the precomputed 503 `busy` bytes (status line + today's headers + `{"error":"busy"}`, built once from `Response::err(503,"busy")`) and close; else `hyper::server::conn::http1::Builder::new().timer(hyper_util::rt::TokioTimer::new()).keep_alive(false).header_read_timeout(5 s).max_buf_size(8192).title_case_headers(true).serve_connection(TokioIo::new(stream), TowerToHyperService::new(router))`, holding the permit until the connection ends.
- `mod.rs::run`: keep every step and stderr line in today's order (std bind first, so the busy-port error is unchanged); build `Ctx` with `port` from `listener.local_addr()`; then `tokio::runtime::Builder::new_multi_thread().enable_all().build()` and `rt.block_on(server::serve(listener, Arc::new(ctx)))`. `start_runner`, `parse_port`, `BIND` unchanged.
- Test helpers (only helpers change):
  - `struct Reply { status: u16, content_type: String, body: String, allow: Option<String> }` plus `type Response = Reply;` inside `mod tests`, so the 62 test bodies that name `Response` (for example `Vec<(&str, Response, u16, Option<&str>)>`) compile unchanged; `allow(&r) -> Option<&str>`.
  - `request(ctx, method, target, host, extra, body)`: same signature; parses `extra` lines into headers with `append` (duplicates kept), builds `http::Request<Body>`, runs `server::router(Arc::new(ctx.clone())).oneshot(req)` on a current-thread runtime.
  - `spawn_server(ctx) -> u16`: binds `127.0.0.1:0`, clones `ctx` with `port` set to the bound port, runs `serve` on a background thread with its own runtime. Used by `put_body_is_read_over_a_socket`, `post_body_is_read_over_a_socket` and the `over_socket` helper (same raw bytes, same asserts).
  - `extensions_mode1_read_only`: `(r.status, r.content_type)` → `(r.status, r.content_type.as_str())` (mechanical).
- New tests in `server.rs`: `connection_cap_is_16` (AC3), `absolute_form_is_400` (AC17, raw socket), `oversized_bodies_are_413` (AC4: 5000 on `/api/settings/access` → 413, same without bearer → 401, 65537 on `/api/extensions/hub/<kind>/<name>` → 413, over a socket).

Test: all 90 green, now through the real router; `connection_cap_is_16`, `absolute_form_is_400`, `oversized_bodies_are_413` prove R1 limits. Run `ext_put_caps_and_revision` and `oversized_bodies_are_413` 20 times in a loop (`for i in $(seq 20); do cargo test -p dtech-aidlc-web ext_put_caps || break; done`) to prove the 413-over-socket reply is not lost when the server closes with unread body bytes (see Risks). Manual: `cargo run -p dtech-aidlc-web` serves the old UI exactly as before.

### Step 4. Leptos shell (UI adapter + transport; pages move to Leptos)

Crate: `crates/web`; files `app/mod.rs`, `app/topbar.rs`, `app/client.rs` (Session + `navigate_keep_hash` only; `req` in step 5), `style/tailwind.css`, `lib.rs`, `monitor/server.rs`, `monitor/http.rs`.

- `app/mod.rs`: `pub enum Mode { Repo, Hub }`; `shell(options, mode)` (`<html lang="en" class="dark">`, `<meta name="dtech-mode" content="repo|hub">`, `<title>dtech-aidlc</title>`, stylesheet `/pkg/dtech-aidlc-web.css`, `<script src="/chart.umd.min.js" defer>`, `<HydrationScripts options/>`); `App` with `TopBar`, `Session`, and the R4 `<Routes>` (all declared; `/` renders Monitor or Board by `Mode`); empty view roots `view-monitor`, `view-settings`, `view-board`, `view-task`, `view-intent`, `view-extensions`.
- `app/topbar.rs`: `<header id="topbar">` with nav (Board only in `Mode::Hub`), `RepoPicker` (`<select id="repo">`, first `<option value="">All repos</option>`), `ModePill`, `GitHubPill`, `ConnectionPill` as SSR placeholders that fill after hydrate.
- `lib.rs`: `pub mod app;` and `#[cfg(feature = "hydrate")] #[wasm_bindgen] pub fn hydrate()` (read the meta, provide `Mode`, `leptos::mount::hydrate_body(App)`).
- `style/tailwind.css`: `@import "tailwindcss"; @source "../src/app";`, the `@theme` dark tokens copied from `docs/plans/v3-core-app-hub/mockup.html`, and `@layer components` (`card`, `pill`, `tab`, `subtab`, `chip`, `dot`). No `url(`, no remote `@import`.
- `server.rs`: `LeptosOptions::builder().output_name("dtech-aidlc-web").site_pkg_dir("pkg")` in code; `leptos_routes_with_context(&options, generate_route_list(App), ctx_fn, shell_fn)` where `ctx_fn` provides `Mode` and calls `leptos::nonce::provide_nonce()`, and `shell_fn` writes the R8 page CSP with `use_nonce()` through `ResponseOptions`; `GET /chart.umd.min.js` → `CHART_JS`; `GET /pkg/{file}` → `SITE` lookup or 404 `not_found` (`include!(concat!(env!("OUT_DIR"), "/site.rs"))`). Guard step 2 of the spec: page/asset paths (R4 table for the current mode, `/chart.umd.min.js`, `/pkg/*`) with a query or not allowed in this mode → 404 `not_found`, else `next.run`.
- `http.rs`: delete the row-8 page and asset arms (`INDEX`/`APP_JS`/`APP_CSS`/`HUB_JS`/`EXT_JS` consts stay only until the steps that port their tests); the `/api` arm and the 404 fallback stay.
- `monitor/mod.rs`: after binding, one stderr line `monitor: UI assets not embedded; build with cargo leptos build --release` when `SITE` is empty (after the existing hint lines, per the startup sequence diagram).
- Tests: new `pages_show_only_their_view` (AC6), `topbar_pills_render` (AC13), `security_headers_on_every_response` (AC5), `pages_are_csp_safe` (AC9 incl. nonce ≥ 16 bytes hex and differing across two requests), `app_sources_are_csp_safe`, `site_css_is_csp_safe` (`cfg(site_embedded)`), the Chart.js banner/ban part of `assets_are_csp_safe` kept as its own test; ports of `pages_and_top_nav`, `hub_js_hub_mode_only`, `board_routes_hub_vs_mode1` (page rows assert 200 `text/html; charset=utf-8` + the view root id). `serve.rs`: add `site_assets_served_without_source_tree` under `#[cfg(site_embedded)]` (start the binary with cwd = empty temp dir, `GET /pkg/dtech-aidlc-web.wasm` → 200 `application/wasm`).

Test: the above prove R3, R4, R7 (top bar), R8 and the startup line. Manual: open `/monitor#token=…` in a browser, DevTools console shows zero CSP/Trusted Types violations after hydrate. **If Leptos or wasm-bindgen hits a Trusted Types sink, stop and ask the human** (spec Risks): do not weaken `trusted-types 'none'`.

### Step 5. Settings view (UI adapter)

Files: `app/settings.rs`, `app/client.rs` (`req`, `ApiError`, `classify_status`, `SIGNIN`), `app/format.rs` (created here with `next_tab`), `app/mod.rs` (route wiring).

- `client::req(method, path, body)` with `web_sys` fetch, `Authorization: Bearer`, `Content-Type: application/json` on writes; `#[cfg(feature = "hydrate")]` body, SSR stub returning `Err(ApiError::Network)` (never called on SSR because data loads only in `LocalResource`/`Effect`). `ApiError::{Unauthorized, Status(u16, Value), Network}`; `Display` of `Unauthorized` is today's exact SIGNIN text.
- `SettingsTabs` (WAI-ARIA tablist, exactly one `role="tabpanel"` rendered, `aria-selected`/`tabindex`, ArrowLeft/ArrowRight wrap, Home/End) and one panel component per tab: Mode 1 Access, Registry; Mode 2 adds General, Repos, Workflow, GitHub, AI, Agents. `/settings#hub-repos` opens Repos. Every save calls the same route and body as `app.js`/`hub.js` today; pinned strings keep their wording.
- Tests: `next_tab_keys` (AC7 unit), `settings_has_one_tabpanel` (AC7 SSR, hub: 1 tablist, 8 tabs, 1 tabpanel, 1 `aria-selected="true"`), ports of `settings_view_is_mode1_subset` (render each tab via a `SettingsView` initial-tab prop), `unauthorized_shows_sign_in_again`, and the settings-owned `hub_js_*` string tests (`hub_js_runner_and_github_hooks`, `hub_js_github_b_hooks`, `hub_js_ai_hooks`) asserted on `settings.rs` source with no `inner_html`.

### Step 6. Monitor view (UI adapter)

Files: `app/monitor.rs`, `app/chart.rs` (hydrate only), `app/format.rs` (`compact`, `full`, `dur`, time-zone format, `token_deltas`, `bucket`, `event_columns`).

- `Tiles`, sparklines, `SessionsTable`, `IntentsTable` (10 `<th>` incl. Input, Output, Cache read, Cache write), `EventsTable`, `Filters`, `Timeline`, 5 s auto refresh (`set_interval`, client only), theme, timezone, Repo filter; data from `/api/events` and `/api/usage` through `client::req`. Charts through the wasm-bindgen `Chart` binding; configs as `serde_json::Value` → `js_sys::JSON::parse`.
- Tests: ports of `intents_table_shows_usage`, `repo_column_only_under_all_repos` (unit on `format::event_columns` + SSR headers), `token_stays_in_the_header` (source scan of `src/app/**/*.rs` + SSR bodies fetched with a valid bearer never contain the token); native unit tests for each `format` helper against the values `app.js` produces today.

### Step 7. Board views (UI adapter)

Files: `app/board.rs`, `app/topbar.rs` (title + monitor links), `app/mod.rs`.

- `TaskColumns` (New, Active, Done), `TaskCard` with `HintChips` + `StageDots`, Mark Done, New task, `TaskView`, `IntentView`, `GatePanel` (approve/reject with revision and stale handling), retry, run, artifacts, per-stage extension badges, `RunnerPanel` (state + log tail), usage table, empty-hub banner with the `/settings#hub-repos` link; `/` → `/board` + `location.hash` replace in hub mode; `navigate_keep_hash` for every in-app link.
- Tests: ports of `hub_js_board_strings`, `hub_js_title_and_selector`, `hub_js_monitor_links`, `hub_js_ext_badges`, `hub_js_empty_hub_banner` on the owning file's source (no `inner_html`).

### Step 8. Extensions view + delete old assets (UI adapter)

Files: `app/extensions.rs`, `monitor/http.rs` (drop the asset consts), `monitor/assets/` (delete `index.html`, `app.js`, `hub.js`, `ext.js`, `app.css`, `tailwind.css`; keep `chart.umd.min.js`, same sha256 `3f288f4f…e113`).

- `ExtensionList`, `ExtensionEditor` (dry run, Save, revision, 300 ms debounce, "Saved · rev "), `Wizard`; read-only in Mode 1 at `/extensions`, editable hub layer in Mode 2 at `/board/extensions`.
- Tests: ports of `ext_js_served_and_csp_safe` (`/pkg/dtech-aidlc-web.js` `text/javascript; charset=utf-8` under `site_embedded`; `/pkg/x.js?x=1` → 404; view root in SSR for both modes), `ext_js_mode_gates_save`, `ext_js_wizard_shape` (SSR of `ExtensionsView` with a fixture item in each `Mode`, plus the debounce/"Saved · rev " source check). After this step `cargo test -p dtech-aidlc-web -- --list` must show every name in the spec's mapping table (AC1).

### Step 9. CI, docs, release notes

Files: `.github/workflows/ci.yml`, `README.md`, `CHANGELOG.md`, `docs/plans/v3-core-app-hub/manual-checklist.md`, `docs/brd/03-monitor.md`, `04-app-access-settings.md`, `06-board.md`, `12-extensions.md`.

- CI: `build-test` unchanged. New `site` job (macOS required, Ubuntu `continue-on-error`), `env: CARGO_LEPTOS_VERSION: 0.3.13, LEPTOS_TAILWIND_VERSION: v4.3.5`: install Rust 1.100 + `wasm32-unknown-unknown` + clippy, cache `~/.cargo/bin/cargo-leptos`, `cargo install cargo-leptos --locked --version $CARGO_LEPTOS_VERSION`, `cargo leptos build --release`, wasm clippy, `cargo test -p dtech-aidlc-web --locked`, `cargo install --path crates/web --locked --root "$RUNNER_TEMP/inst"`, print binary + wasm sizes (no gate).
- README "Install": the step-0 toolchain with both pins, the two commands (`cargo leptos build --release` then `cargo install --path crates/web --locked`), what plain `cargo install` gives, Windows = best effort for the site build, soft budgets (binary ≤ 25 MB, wasm ≤ 3 MB, cold `site` job ≤ 15 min).
- CHANGELOG "Unreleased": the new UI, the two-step install, and the socket-level differences (stalled head closed after 5 s instead of a 408 JSON; unparsable head → hyper's empty-body 400; oversize head → hyper's empty-body 431 instead of `{"error":"header_too_large"}`; `Date` header; chunked page responses; post-error drain gone).
- Docs: mark AC-MON-04, AC-ACC-03, AC-BRD-04 and the `items-start` gap closed; add the AC12–AC14 browser rows to the manual checklist.

Test: CI green on the pushed branch (`build-test` Windows/macOS, `site` macOS); AC14 manual run of the README commands from a clean clone.

### As built (deviations from the steps above; each landed in the commit of its step)

- **Step 2.** `Ctx` became `pub(crate)` here (not in step 3): `route(&Request, &Ctx)` is `pub(crate)` and rustc refuses a more private parameter type.
- **Step 3.** The test helper's `Reply` and `type Response = Reply` are as planned. `(r.status, r.content_type)` tuple asserts got the mechanical `.as_str()` in 7 places (`board_routes_hub_vs_mode1` ×2, `pages_and_top_nav` ×3, `ext_js_served_and_csp_safe`, `extensions_mode1_read_only`); of these only `extensions_mode1_read_only` is one of the 62 unchanged route tests. `over_socket`'s unused `parent` parameter is renamed `_parent`. The 413-over-socket loop passed 20/20 (no drain needed).
- **Step 4, Trusted Types.** Leptos's `view!` turns every fully static element subtree into an `InertElement`, which the browser builds with `template.innerHTML = …` on any client-side render after hydration (route change, `Show`, `Suspense` resolve). Under `require-trusted-types-for 'script'; trusted-types 'none'` that assignment throws. The policy is unchanged; instead every view in `src/app` uses `ui!` (`view! { class="ui", … }`): a global class turns the inert shortcut off, so elements are made with `createElement`. Cost: every element carries a `ui` class, and dynamic `class=` attributes are written as `class:name=`. Proof: new test `site_js_has_no_html_sinks` (`cfg(site_embedded)`) finds no `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `eval(` or `new Function` in the wasm-bindgen glue, so the wasm cannot reach an HTML sink; `app_sources_are_csp_safe` also checks that plain `view!` appears only in the `ui!` macro and `shell`. Headless Chrome on `/monitor` showed hydration (connection pill "connected") and zero console messages.
- **Step 4, `LEPTOS_OUTPUT_NAME`.** Leptos reads it with `option_env!` inside the `leptos` crate; `build.rs`'s `rustc-env` reaches only `dtech-aidlc-web`, so a plain `cargo build` rendered `/pkg/dtech-aidlc-web_bg.wasm` (404). Added `.cargo/config.toml` `[env] LEPTOS_OUTPUT_NAME = "dtech-aidlc-web"` (same value cargo-leptos sets). `build.rs` keeps its line for builds outside the repo root.
- **Step 4, nonce.** `leptos_axum` already calls `provide_nonce()` for every page, and its `ResponseOptions` exists before the context function runs, so the page CSP is written in the context function (not in `shell`). The Leptos nonce is 16 OS-random bytes in **base64url** (22 chars), not hex as AC9 words it; `pages_are_csp_safe` checks ≥ 22 base64url chars, fresh per response. The keyword check looks for `'unsafe-eval'` with quotes, since `'wasm-unsafe-eval'` contains `unsafe-eval`.
- **Step 4, client.** `client::Session` (token signal, connection state) with `get`/`send`/`req`, `ApiError`, `classify_status`, `SIGNIN`, `STALE`, `NavLink` and `use_navigate_keep_hash()` (returns the navigate function; `use_navigate` must be called in a component) landed in step 4, because the top bar's Repo picker and pills already call `/api`. `unauthorized_shows_sign_in_again` is ported as a unit test in `app::client::tests`.
- **Step 4, test ports.** `ext_js_served_and_csp_safe` is ported in step 4 (its `/ext.js` route went away with the page arms). `board_routes_hub_vs_mode1`: the `/hub.js` asset rows use `/chart.umd.min.js` (the one static asset left), and `!INDEX.contains("/board")` became "the Mode 1 top bar has no `/board`". `pages_and_top_nav`: the first `<option>` check allows the `ui` class attribute. `assets_are_csp_safe` keeps its name and only the Chart.js part; the page part is `server::tests::pages_are_csp_safe`, the source part `app_sources_are_csp_safe`, the CSS part `site_css_is_csp_safe`.
- **Step 4, guard.** A path under `/board` that `board_page` rejects (for example `/board/task/BAD..`) is 404 before Leptos sees it (`page_or_asset` covers every `/board…` path).

- **Step 5.** `format.rs` holds `STAGES`, `next_tab`, an RFC 3339 parser and the local-time formatter (`fmt`, `fmt_ms`, `tz_label`; the client passes `client::tz_offset_min()`), `dur`, `full`, `compact` and `short` (the AI "Last Test" time needs them already). Shared small components (`Card`, `Field`, `Status`, `Modal`, `or_error`) live in `app/mod.rs`; dialogs are a `role="dialog"` overlay (`Modal`), not `<dialog>.showModal()`, so no extra web-sys feature is needed. `hub_js_ai_hooks` and `hub_js_runner_and_github_hooks` mix settings and board strings, so they are ported in step 7 (they keep passing on `hub.js` until then). Ported string tests read the view file with `include_str!` from `http.rs` tests (a test inside the same file would find its own literals). `settings_view_is_mode1_subset` renders `SettingsView` per tab with `app::render` (SSR to a string). Checked in headless Chrome over CDP: ArrowRight/End/wrap move focus and the panel, every hub tab loads and saves (Workflow Save → "Saved. Stages that already started keep their policy."), the AI profile dialog opens, nav links keep `#token=`, no CSP or Trusted Types error.

- **Step 6.** The range, Auto-refresh, theme and Refresh controls moved from the old top bar into the Monitor's own toolbar (the top bar is now shared by every page, R7). `format.rs` gained `event_columns`/`intent_columns`, `token_deltas`, `buckets`/`slot`/`bucket_label`, `progress` and `change`, all unit-tested. Charts (`chart.rs`, hydrate only): each redraw destroys and recreates the five Chart.js charts from a JSON config; the y-tick and tooltip formatters are the only callbacks (Rust closures). Simplified on purpose: flat translucent fills instead of the old canvas gradient and "glow" plugin. Theme: dark by default, the button toggles `data-theme` (the old "follow the OS until pressed" is gone, R7 says dark by default). A picked intent, event or agent that the new data no longer has resets to "all" (as the old `options()` did). The page route list is computed once per process (`OnceLock`): rendering `App` for every test request made the timing-bound `login_lock_not_held_across_gh` flaky under parallel load. The core/CLI test `method_b_env_and_helper` failed once under the same load and passed alone and in the next full run (no core/CLI change in this intent). Checked over CDP with a hub holding 60 telemetry events: tiles, 5 charts drawn, intents with board links for the hub root, metric/range toggles, timeline on row click, theme, Repo picker, the 5 s refresh.

- **Step 7.** Task cards fetch their task's detail (`/api/tasks/<id>`, one call per card with intents) for the per-intent stage dots, since `/api/tasks` has no stages; no route or JSON changed. `/` in a hub renders the board and replaces the address with `/board` + hash through the router (`HubHome`). The old `hub.js` string tests are ported to Rust equivalents on `board.rs`, `settings.rs`, `topbar.rs`, `monitor.rs`, `client.rs` and `app/mod.rs` (for example `document.title = hub.name` → `set_document_title(&format!("{name} · dtech-aidlc"))`, `d.showModal()` → the `role="dialog"` `Modal`); `hub_js_ai_hooks` and `hub_js_runner_and_github_hooks` are ported here (from step 5). `/settings#hub-repos` reached by an in-app link now opens Repos (the hash is read after the router writes the address). Checked over CDP in a hub: `/` → `/board#token=…`, New task (dialog) → task page, Add intent → intents table, intent page (runner blocked with the missing-claude reason and Retry, affected repos, stage columns), Telemetry tab events, back to the board with 6 stage dots on the card, Mark Done after confirm, the empty-hub banner link opening the Repos tab. Gate approve/reject needs a stage in `ready` with policy human; that flow is left to the AC12 manual check.

- **Step 8.** `ExtensionsView` loads the listing and the selected item; `ExtensionsPage` renders them (so `ext_js_mode_gates_save` renders it with a fixture in each mode), and `Wizard` takes the already-loaded details and optional initial type/layer (so `ext_js_wizard_shape` renders each variant without a fetch). The debounce is `const DEBOUNCE = 300 ms` with `set_timeout`; the one `"PUT"` is in `put_ext`, called by the dry run, Save and the wizard's Save. The old assets are deleted; `chart.umd.min.js` keeps sha256 `3f288f4f…e113`. `cargo test -p dtech-aidlc-web -- --list` lists every name in the spec's mapping table (checked by script: none missing). Checked over CDP: hub `/board/extensions` (validation error disables Save, a valid edit saves as "Saved · rev fec3ded1c8" with an audit line, the wizard's types and "Use the standard workflow"), Mode 1 `/extensions` read-only (no editor, no Save).

- **Step 9.** CI `site` job, README "Install", CHANGELOG "Unreleased" (the socket-level list includes the 431 change), BRD gap lines and checklist section 7 as planned. The `http.rs` module comment now describes the `/api` adapter. AC16 note: `git diff --stat main -- crates/cli crates/core` is **not** empty on this branch, because the branch starts from `feat/v3-p2d-extensions` (P2d, not yet on `main`); against the branch point `d4e1aa8` the diff is empty (0 lines), which is the P3a claim.

### Parallel work

The `/api` path (steps 1–3) is strictly sequential, and step 4 must land before any view. After step 4, steps 5, 6, 7 and 8 touch separate view files and **can run in parallel worktrees**, with these shared spots to merge by hand: `app/mod.rs` route wiring, `app/format.rs` (created in step 5; step 6 adds to it, so step 6's worktree creates the file if it does not exist yet), and the `http.rs` test module (ported tests). Merge order 5 → 6 → 7 → 8 (8 deletes the old assets whose consts steps 5–7 stop using). The README/CHANGELOG draft of step 9 can start in parallel after step 4; the CI job lands last. With one builder, run them in order.

## Files touched

- `Cargo.toml` (workspace) — leptos metadata block, `wasm-release` profile (step 1).
- `Cargo.lock` — new pinned dependency tree (step 1; grows from 47 to about 300 packages).
- `crates/web/Cargo.toml` — `cdylib`+`rlib`, `ssr`/`hydrate` features, pinned dependencies, `tower` dev-dep (step 1).
- `crates/web/build.rs` (new) — `LEPTOS_OUTPUT_NAME` default and `SITE` embedding (step 1).
- `crates/web/src/lib.rs` — feature cfgs, `app` module, `hydrate()` (steps 1, 4).
- `crates/web/src/main.rs` — `cfg(feature = "ssr")` wrap and empty wasm `main` (step 1).
- `crates/web/src/monitor/mod.rs` — `Ctx` built here, tokio runtime, "UI assets not embedded" line (steps 3, 4).
- `crates/web/src/monitor/http.rs` — `Request`, `check`/`route` split, socket code deleted, page arms removed, test helpers ported (steps 2–8).
- `crates/web/src/monitor/server.rs` (new) — router, guard, api fallback, accept loop, Leptos routes, `/pkg`, new transport tests (steps 3, 4).
- `crates/web/src/app/mod.rs`, `topbar.rs`, `client.rs`, `settings.rs`, `format.rs`, `monitor.rs`, `chart.rs`, `board.rs`, `extensions.rs` (new) — the Leptos UI (steps 4–8).
- `crates/web/style/tailwind.css` (new) — Tailwind v4 input with mockup tokens (step 4).
- `crates/web/src/monitor/assets/{index.html,app.js,hub.js,ext.js,app.css,tailwind.css}` — deleted (step 8); `chart.umd.min.js` kept byte for byte.
- `crates/web/tests/serve.rs` — one added test `site_assets_served_without_source_tree`; the 6 existing tests unchanged (step 4).
- `.github/workflows/ci.yml` — `site` job (step 9).
- `README.md`, `CHANGELOG.md`, `docs/plans/v3-core-app-hub/manual-checklist.md`, `docs/brd/03-monitor.md`, `docs/brd/04-app-access-settings.md`, `docs/brd/06-board.md`, `docs/brd/12-extensions.md` — install steps, behaviour changes, closed gaps, checklist rows (step 9).
- `crates/core/**`, `crates/cli/**` — **not touched** (R12).

## Risks

**What this could break**
- The security boundary (Host, Origin, bearer, body caps, 405/`Allow`) moves under axum/hyper. Mitigation: `check` and `route` are moved, not rewritten (step 2 proves it before the transport changes); all 62 route tests run through the real router from step 3; one guard layer covers `/api`, pages and `/pkg`. Human review of `server.rs` and the `http.rs` diff is required before the Build gate.
- The page CSP gains `'nonce-<n>'` and `'wasm-unsafe-eval'`. Leptos out-of-order streaming may emit extra inline scripts; `pages_are_csp_safe` fails if any lacks the nonce (then switch the routes to `SsrMode::Async` or `PartiallyBlocked`, not to a weaker CSP). A Trusted Types violation is a stop-and-ask, not a builder fix.
- Hydration mismatch: SSR and client must render the same first tree. Mode travels in the meta tag; all data loads client-side (`LocalResource`), so SSR shows only Suspense fallbacks. Caught by the AC12 manual check.
- Token handling: every in-app navigation must go through `navigate_keep_hash`, or a reload loses the token. `token_stays_in_the_header` scans the source.
- `cargo install --path crates/web` alone yields a non-interactive UI (loud warning + startup line; README documents both steps).
- Supply chain: about 250 new crates plus binaries cargo-leptos downloads (tailwindcss, wasm-bindgen-cli, wasm-opt). Mitigation: `--locked`, `=` pin on wasm-bindgen, pinned cargo-leptos and Tailwind, no npm; reviewers scan `Cargo.lock` additions.

**Riskiest step: step 3 (axum transport).** It deletes the hand-written server and puts every request behind new code. Specific hazards found while reading the code:
- **Lost 413 reply over a socket.** Today `drain` reads up to 1 MiB/1 s after an error reply so the client sees it. The spec drops the drain. With hyper, closing a connection that still has unread request bytes can send a TCP RST, and the client may lose the 413 (`ext_put_caps_and_revision` sends a 65 KiB body over a socket and asserts `HTTP/1.1 413`). Step 3 runs that test 20 times. If it flakes, the fix inside the spec's intent is a bounded drain in `api` before replying (discard up to 1 MiB within 1 s when `body_len` is `None` on a PUT/POST with a declared body), and the CHANGELOG line about the drain is dropped. That would be a plan change and is reported back for acceptance.
- **Oversize head → 431 with an empty body** from hyper (`max_buf_size(8192)`), not `{"error":"header_too_large"}`. No existing test pins it; the spec's CHANGELOG list misses it, so step 9 adds it.
- `header_read_timeout` needs `.timer(TokioTimer::new())` or hyper panics at the first connection; `connection_cap_is_16` catches it.
- `Ctx` needs `Clone` (test helpers build `Arc<Ctx>` from `&Ctx`) and its `port` must come from the bound listener, or every Host check returns 421.
- Duplicate headers (two `Content-Length`, two `Origin`) must reach `check` intact: build the header list from `HeaderMap::iter()`, and the test helper must `append`, never `insert`.

**Other build risks**
- The binary that `cargo leptos build` produces may embed a stale or empty site, because cargo-leptos can build the server before the front end finishes. The documented install runs `cargo install` afterwards, and CI runs `cargo test` after the site build, both of which re-run `build.rs` (per-file `rerun-if-changed`). Do not ship `target/release/dtech-aidlc-web` from `cargo leptos build` alone.
- `crate-type = ["cdylib", "rlib"]` next to a bin of the same crate gives cargo's "output filename collision" warning for `.pdb` files on Windows MSVC. It is a warning, not an error, and `build-test` on Windows must stay green; if it becomes an error, restrict `cdylib` with a `[lib]` name change only after asking (it changes `main.rs`'s `dtech_aidlc_web::` path).
- Every `app/*` file compiles under both features. Browser-only calls (`web_sys`, `Chart`, `set_interval`) stay behind `#[cfg(feature = "hydrate")]` in `client.rs` and `chart.rs`, so the native `ssr` build and clippy `-D warnings` stay clean.

**Spec corrections found while planning (no change of intent; reported to the caller)**
- The spec says `leptos`, `leptos_router` and `leptos_axum` are "all on the same 0.8.x patch". They version independently: the newest 0.8 releases are `leptos 0.8.23`, `leptos_router 0.8.17`, `leptos_axum 0.8.10`. The plan pins those. Their MSRV is 1.88 (the spec says ≤ 1.80); 1.100 still covers it.
- `chart_js_is_served` is in the "unchanged body" list but calls `route(raw_bytes, …)` directly; its local `get` closure must switch to the `request` helper (same request, same asserts). The `over_socket` helper and the two socket tests change only in how they start the server. `extensions_mode1_read_only` needs one `.as_str()`. The PR lists these edits.
- `Response` is named in several unchanged test bodies; the plan adds `type Response = Reply;` in `mod tests` so they compile unchanged.

**Deviation from the spec's build order (implementation detail, no behaviour change).** In steps 2–3 the page and asset arms stay in `route` row 8 instead of moving to temporary axum routes; they leave `route` in step 4 when Leptos takes the pages. Same responses, fewer temporary lines.

**Options considered and rejected**
- Leptos server functions for data: rejected by the spec (frozen `/api` URLs and JSON; the token lives in the fragment so SSR cannot authenticate).
- Rewriting `check`/`route` as axum extractors and per-route handlers: rejected; moving the same code is the only way to keep 62 tests and every status byte-identical.
- An embed crate (`rust-embed`, `include_dir`) for the site: rejected; 40 lines of std in `build.rs` do it.
- Tailwind via npm/`package.json`: rejected; cargo-leptos downloads the standalone v4 CLI.
- Leptos 0.9: only release candidates exist (`0.9.0-rc2`); the spec fixes 0.8.
- Keeping the drain by default: not taken, because the spec removes it; kept as the contingency above.
- Playwright/`cargo leptos end-to-end`: rejected by the spec (would add Node); browser flows are the recorded manual check.

## Proof

| Step | Proof (test proves behaviour) |
|---|---|
| 0 | `rustup target list --installed` lists `wasm32-unknown-unknown`; `cargo leptos --version` = 0.3.13. |
| 1 | All 90 existing tests pass unchanged (no behaviour change); wasm `cargo check` of the lib with `hydrate` succeeds (core and rusqlite stay out of wasm); `cargo build` prints the "site not built" warning. |
| 2 | All 90 pass with unchanged bodies (except the `chart_js_is_served` closure): the `check`/`route` split keeps every status, JSON and `Allow`. |
| 3 | All 90 pass through `router().oneshot` and the ported socket tests; `connection_cap_is_16` (AC3: 17th connection → 503 `busy`), `oversized_bodies_are_413` (AC4), `absolute_form_is_400` (AC17); 20-run loop of the 413-over-socket tests shows no lost reply; manual `cargo run -p dtech-aidlc-web` shows the old UI working. |
| 4 | `pages_show_only_their_view` (AC6, R4), `security_headers_on_every_response` (AC5, R3), `pages_are_csp_safe` (AC9, R8: nonce per response, no unsafe sources, every script `src=` or nonce'd), `app_sources_are_csp_safe`, `site_css_is_csp_safe`, `topbar_pills_render` (AC13), ported `pages_and_top_nav`, `hub_js_hub_mode_only`, `board_routes_hub_vs_mode1` (AC8); `site_assets_served_without_source_tree` (R11) in a site build; `cargo leptos build --release` + wasm clippy exit 0; browser console has zero CSP/TT violations. |
| 5 | `next_tab_keys` (AC7 keys, wrap, Home/End), `settings_has_one_tabpanel` (AC7), ported `settings_view_is_mode1_subset`, `unauthorized_shows_sign_in_again` (401 → SIGNIN text), settings `hub_js_*` string ports. |
| 6 | Ported `intents_table_shows_usage`, `repo_column_only_under_all_repos`, `token_stays_in_the_header` (AC10, R9); `format` unit tests. |
| 7 | Ported `hub_js_board_strings`, `hub_js_title_and_selector`, `hub_js_monitor_links` (hash kept), `hub_js_ext_badges`, `hub_js_empty_hub_banner`. |
| 8 | Ported `ext_js_served_and_csp_safe`, `ext_js_mode_gates_save`, `ext_js_wizard_shape`; `cargo test -p dtech-aidlc-web -- --list` contains every mapped name (AC1); `git diff main -- crates/web/src/monitor/http.rs \| grep -E '^[-+].*assert'` shows no changed status/JSON literal in the 62 tests (AC2); `sha256sum chart.umd.min.js` unchanged. |
| 9 | CI green: `build-test` (Windows, macOS) incl. workspace clippy, `site` job on macOS with the size line (AC15); `grep -c items-start target/site/pkg/dtech-aidlc-web.css` ≥ 1 (AC13); AC14 clean-clone install run; `git diff --stat main -- crates/cli crates/core` empty and CLI tests pass (AC16). |
| Test stage (manual, recorded in test-report.md) | AC11: with `dtech-aidlc-web --hub h` running, `dtech-aidlc hub run --hub h` exits non-zero with "another process already runs this hub's queue". AC12: browser checklist in both modes with screenshots (Monitor charts/filters/refresh/theme/tz/repo picker; Board create, Mark Done, gate approve/reject with stale revision, retry, run; Extensions read in Mode 1, edit/dry run/Save/wizard in hub; every Settings tab saves; rotated token shows sign-in text; zero console CSP/TT violations). AC13: screenshots against `docs/plans/v3-core-app-hub/mockup.html` (dark theme, single top bar with pills, task cards with hint chips and stage dots, keyboard-only tab switching). |

### Proof as run (builder, 2026-12-17, macOS, rustc 1.100.1, cargo-leptos 0.3.13, Tailwind v4.3.5)

| Step | Commit | Evidence |
|---|---|---|
| 0 | none | `rustup target list --installed` has `wasm32-unknown-unknown`; `cargo leptos --version` = `cargo-leptos 0.3.13`. |
| 1 | `ad8dba2` | workspace tests green (all 90 web tests unchanged); `cargo build` prints `site not built: …`; wasm `cargo check … --features hydrate` ok; `cargo tree` for the wasm lib has no `rusqlite`/`dtech-aidlc-core`; `wasm-bindgen` resolves to 0.2.130 (`=` pin holds); lock 47 → 253 packages. |
| 2 | `604e65c` | 84 `http.rs` + 6 `serve.rs` green; only `chart_js_is_served`'s `get` closure changed. |
| 3 | `78cf14a` | all 90 green through `router().oneshot` and `server::serve`; `connection_cap_is_16`, `absolute_form_is_400`, `oversized_bodies_are_413` green; the 4 socket tests (incl. `ext_put_caps_and_revision`) passed 20/20 in a loop (no drain needed); a manual `curl` against the binary served the old UI and `/api/app` with every security header. |
| 4 | `b5e492f` | 95 lib + 7 serve tests green with the site embedded, 99 without (`DTECH_AIDLC_WEB_SITE=/nonexistent`); `cargo leptos build --release` and wasm clippy exit 0; the glue JS has no `innerHTML`/`eval(`/`new Function`; CSS starts with the Tailwind v4.3.5 banner, no `url(`/`@import`, `items-start` ≥ 1; headless Chrome: `/monitor` hydrated, zero console messages. |
| 5 | `91d8664` | `next_tab_keys`, `settings_has_one_tabpanel`, `settings_view_is_mode1_subset`, `hub_js_github_b_hooks`, `unauthorized_shows_sign_in_again` green; CDP: keyboard tabs, every hub tab loads, Workflow saves. |
| 6 | `bd079fa` | format unit tests, `intents_table_shows_usage`, `repo_column_only_under_all_repos`, `token_stays_in_the_header` green; CDP: tiles, 5 charts, filters, timeline, theme, Repo picker, 5 s refresh. |
| 7 | `e95d3d1` | `hub_js_*` ports green; CDP: `/` → `/board#…`, create task, add intent, intent page, telemetry tab, Mark Done, banner → Repos tab. |
| 8 | `c6ad886` | `ext_js_*` ports green; every mapped test name is listed (AC1, script check: none missing; 109 web tests); AC2: of the 62 unchanged route tests only `chart_js_is_served` (helper closure) and `extensions_mode1_read_only` (`.as_str()`) differ from `d4e1aa8`; `chart.umd.min.js` sha256 `3f288f4f…e113`; CDP: Extensions in both modes, dry run, Save, wizard. |
| 9 | step 9 commit | workspace `cargo clippy --all-targets -D warnings` clean; `cargo test --workspace --locked` 402 passed, 0 failed (web: 102 lib + 7 serve with the site embedded); CI YAML parses; CI itself runs only on push (not pushed). Sizes (printed, no gate): release binary 35.4 MB (over the 25 MB soft budget: a note for the next intent), wasm 2.0 MB. |

Still manual (human): review of `server.rs` and the `http.rs` diff (spec Risks); AC12/AC13 browser click-through with screenshots against `mockup.html` (incl. gate approve/reject with a stale revision on a real `ready` stage, every Settings save, the rotated-token sign-in text); AC14 from a clean clone; AC11 `hub run` lock message; AC15 CI on push.

