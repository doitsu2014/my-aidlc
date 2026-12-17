# Intent: v3 P3a: web app on Leptos SSR + hydrate and Tailwind, separate routes, same /api contract (docs/plans/v3-core-app-hub)

## Problem

Source: the user's request, "đầu tiên refactor webapp sử dụng leptos + tailwindcss, sau đó filling the gap các tính năng đầy đủ trên CLI và Web App" (first refactor the web app to Leptos + Tailwind CSS, then fill the feature gaps in the CLI and the web app). The user chose Leptos SSR + hydrate and asked for two intents. This intent is the first one. Plan: `docs/plans/v3-core-app-hub/v3-core-app-hub.md`, sections "Monitor trong app", "Settings" and "Board". Parent: P2d (`v3-p2d-p2c-fixes-empty-hub-guidance-two`, workspace version 2.18.0).

**1. Every route shows every screen.** The BRD lists the same defect three times:

- `docs/brd/03-monitor.md`: "CSS lacks `[hidden]{display:none}`: Settings and Board render below Monitor on every route". This blocks AC-MON-04 ("`/monitor` shows only the Monitor view").
- `docs/brd/04-app-access-settings.md`: "Settings renders as one long page with every section visible (no tabs; `[hidden]` CSS missing)". This blocks AC-ACC-03 ("`/settings` shows tabs, one panel at a time, matching the mockup").
- `docs/brd/06-board.md`: "Board renders below Monitor and Settings on every route". This blocks AC-BRD-04 ("Each Board route shows only its own screen and matches the mockup").

**2. The UI does not match the mockup (NFR-USE-01: "dark theme, single top bar, Settings tabs, keyboard usable").** The BRD lists these gaps:
- "Visual style still the v2 monitor (light theme)" (03).
- "Top bar is two rows, no Mode, GitHub or connection pills" (04, 10).
- "Plain light styling; cards and panels simpler than the mockup" (06).
- "Board task cards lack hint chips and stage-progress dots" (05).
- "`items-start` CSS class missing from the built stylesheet" (12).

The plan asks for "một thanh ngang ở trên cùng" (one horizontal bar at the top) with Board · Monitor · Extensions · Settings, a Repo picker and the connection status.

**3. The web app is hand-built and hard to change.** `crates/web/Cargo.toml` depends only on `dtech-aidlc-core` and `serde_json`. `crates/web/src/monitor/http.rs` has 3,933 lines. About 1,470 of them, before `#[cfg(test)]` at line 1471, are a hand-written HTTP/1.1 server: request parsing, routing, Host/Origin/bearer checks and response headers. The UI is hand-written JS embedded with `include_str!`: `app.js` (708 lines), `hub.js` (732), `ext.js` (302), `index.html` (149), a prebuilt `tailwind.css` (169) and a vendored `chart.umd.min.js`. Problems 1 and 2 come from this JS and CSS. They show up only in a browser, and no test catches them.

**Contract that must not break.** The CLI, the runner and the tests use the `/api/*` routes:
- `/api/events`, `/api/usage`, `/api/app`, `/api/tasks`, `/api/tasks/<t>/intents`;
- `/api/intents/<id>` with `/gate`, `/retry`, `/run`, `/artifacts/<stage>` and `/extensions/<stage>`;
- `/api/extensions/<layer>/<kind>/<name>`;
- `/api/settings/{general,workflow,access,agents,ai,ai/test,github,github/login,github/test,repos,repos/check,registry,other}`.

`http.rs` has 84 `#[test]` functions and `crates/web/tests/serve.rs` has 6. The runner runs inside the web process: `core::runner_loop` allows one runner per hub through `<hub>/.dtech-aidlc/runner.lock`.

**Security that must not break.**
- Bind to 127.0.0.1 only.
- One `Authorization: Bearer` token, checked against the token file.
- An exact Host check. Every PUT, POST and DELETE must carry exactly one Origin, ours.
- The response headers, including the CSP `default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types 'none'`.

Proposed by the requester:
- Leptos SSR + hydrate on axum, with server functions, built by cargo-leptos;
- Tailwind CSS;
- Leptos components that replace the hand-written server in `http.rs` and the JS assets.

**Toolchain gap on this machine.**
- cargo-leptos, trunk and tailwindcss are not installed.
- The only Rust targets installed are `aarch64-apple-darwin` and `x86_64-apple-darwin`, so `wasm32-unknown-unknown` is missing.
- Today the app installs with `cargo install --path crates/web --locked` (README "Install").

**Correction to the input text.** `dtech-aidlc monitor` no longer runs `dtech-aidlc-web`. Since commit bed1cb5 it prints the Monitor data as text (`crates/cli/src/monitor.rs`: "No server and no UI; the charts live in `dtech-aidlc-web` only"). The CLI still sends users to `dtech-aidlc-web` by name (`core::repos::EMPTY_HUB`, the `runner_loop` lock error).

## Who

- **Affected:** people who use `dtech-aidlc-web` for Monitor, Board, Extensions and Settings, in Mode 1 (repo) and Mode 2 (hub). Also people who build and install from source.
- **Asked by:** the repo owner, in the request quoted above.
- **Decides:** the repo owner, at the dtech-aidlc gates.

## Outcome

- `dtech-aidlc-web` serves its UI from Leptos (SSR + hydrate) styled with Tailwind. The hand-written HTTP server and the hand-written JS UI are gone.
- Every feature the web app has today still works, in both modes:
  - Monitor: tiles, charts, filtered tables, timeline, auto refresh, theme, timezone and the Repo filter;
  - Board: tasks, intents, gates, retry and run;
  - Extensions: read in Mode 1; read and edit the hub layer in Mode 2;
  - Settings: every tab;
  - the runner it hosts.
- Every `/api/*` route keeps its method, path, parameters, status codes, JSON shape and auth rules.
- Each route shows only its own screen. Settings shows one tab panel at a time. The look moves to the mockup: dark theme and a single top bar with the Mode, GitHub and connection pills.
- The security properties stay the same or get stronger: loopback bind, bearer token, Host/Origin checks, CSP.
- A developer can build and install the app from a clean checkout by following documented steps.

## Signals of success

1. **API unchanged.** Each of the 90 existing tests (84 in `http.rs`, 6 in `tests/serve.rs`) still passes, or has a 1:1 port listed in a mapping table with the same request and the same expected status and JSON. No `/api/*` route listed in Problem is removed or renamed. `cargo test --workspace` passes.
2. **One screen per route.** For each of `/monitor`, `/board`, `/board/task/<id>`, `/board/intent/<id>`, `/board/extensions` and `/settings`, the SSR HTML holds only that route's view. A test checks that no other view's root element is in the response. This closes AC-MON-04, AC-ACC-03 and AC-BRD-04.
3. **Settings tabs.** `/settings` renders one tab panel at a time, and the tab can be changed with the keyboard. A browser check or a component test shows this.
4. **Mode rules hold.** In Mode 1, Board is hidden from the top bar and the hub-only `/api` routes answer as they do today. A test covers this in each mode.
5. **Mockup look (NFR-USE-01).** A manual check against `docs/plans/v3-core-app-hub/mockup.html`, recorded in the test report with screenshots, shows:
   - dark theme;
   - a single top bar with Board · Monitor · Extensions · Settings, the Repo picker, and the Mode, GitHub and connection pills;
   - task cards with hint chips and stage-progress dots.

   The `items-start` gap is closed.
6. **Security kept.** Existing tests (or their ports) still prove these rejections:
   - a non-loopback bind is refused;
   - a missing or wrong bearer gets 401;
   - a wrong Host is rejected;
   - a write with a missing or foreign Origin is rejected.

   The CSP header has no `unsafe-inline` and no `unsafe-eval`. The only allowed additions are the sources hydration needs (for example `'wasm-unsafe-eval'` or a per-response nonce), each named and justified in the spec.
7. **Token rule kept.** The token never appears in a URL other than the first-open fragment, in a page title, in SSR HTML or in a log (NFR-SEC-02). The `token_stays_in_the_header` test or its port passes.
8. **Runner unchanged.** The web app still starts the hub runner. A second process (`dtech-aidlc hub run` or a second `dtech-aidlc-web`) still gets the "another process already runs this hub's queue" error.
9. **Build and install.**
   - From a clean checkout, on a machine with only the documented toolchain added (cargo-leptos, the `wasm32-unknown-unknown` target, tailwindcss), the documented command builds and installs one binary named `dtech-aidlc-web`.
   - Run with no source tree next to it, that binary serves the full UI. The README "Install" section and CHANGELOG are updated.
10. **CLI untouched.** `dtech-aidlc monitor` and the CLI messages that name `dtech-aidlc-web` work as before. The P2d CLI tests pass.

## Out of scope

- **P3b (a separate follow-up intent).** Feature parity between the CLI and the web app:
  - move the settings audit and GitHub device-code login into core;
  - add the missing CLI commands: settings general/workflow; repos add/edit/delete/check; ai profile upsert/delete; github switch/test; extensions save; intent retry/run; registry remove; port;
  - show the PR link and CI status per repo on the board;
  - close the open BRD gaps AC-RUN-04 (Write deny rules), AC-RUN-05 (serve spawn/stop) and AC-EXT-05 (verify).
- **New features, routes or API fields.** This intent keeps feature parity with today's web app.
- **Token storage.** The token stays in the URL fragment and is not moved to sessionStorage ("reloading after rotate gives 401", 04, marked Minor). This intent does not change it unless Design finds it falls out of the refactor for free.
- **Open questions for Design (not answered here):**
  1. How do release builds and CI get cargo-leptos, the wasm target and tailwindcss? Is the tailwindcss CLI or the Node package used, and which versions are pinned?
  2. Is the built site (wasm, JS glue, CSS) embedded in the binary? If not, how does `cargo install` deliver it? Signal 9 needs one self-contained binary.
  3. Can `cargo install --path crates/web` still work alone, or does install now need `cargo leptos build --release`?
  4. Does the vendored Chart.js stay as a static script, or is it replaced? What does that change in the CSP?
  5. Which crate owns the `/api/*` handlers: plain axum routes that keep today's paths, or Leptos server functions, which use their own URLs? The existing `/api` contract must stay as it is.
  6. Is Windows a target for the new build (cargo-leptos, the wasm target and tailwindcss on Windows)?
  7. Do the Leptos and axum versions work with the workspace `rust-version = "1.100"`?
  8. How much binary size and build time can grow, and does CI need a size or time budget?
