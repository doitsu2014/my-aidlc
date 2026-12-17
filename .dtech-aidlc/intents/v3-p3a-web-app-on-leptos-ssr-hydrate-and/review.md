# Review: v3 P3a: web app on Leptos SSR + hydrate and Tailwind, separate routes, same /api contract (docs/plans/v3-core-app-hub)

## PR

https://github.com/doitsu2014/my-aidlc/pull/18 (base `feat/v3-p2d-extensions`, head `feat/v3-p3a-leptos`, 9 commits ad8dba2..ca3a65a). Stacked on P2d: P2d has no PR of its own, and after it merges this PR must be rebased onto `main` and retargeted. The description links the intent directory, lists the behaviour changes (CHANGELOG), the known defect, AC12/AC13/AC15 status and the items below.

Human review required: **yes**. The change touches the transport and the security guard (`crates/web/src/monitor/server.rs`, `crates/web/src/monitor/http.rs`: Host, Origin, bearer token, body limits, connection cap, CSP), a CSP relaxation (nonce + `'wasm-unsafe-eval'`), a Trusted Types workaround (`ui!`), about 206 new crates and a 35.4 MB binary (over the 25 MB soft budget).

Intent artifacts: only `plan.md` is committed. `intent.md`, `spec.md`, `test-report.md`, `state.json`, `screens/` and this file are untracked on the branch, as are the P1 to P2d intent directories. The repo does track intent files (for example the `hay-implement-...` intent and this intent's `plan.md`), so the owner may want to commit them in a separate commit before merge. I did not commit them.

## Findings

Method: read spec and test-report; read `server.rs`, the `check`/`route`/`body_len`/`Request` parts of `http.rs`, `build.rs`, `lib.rs`, `app/mod.rs` and the token paths of `app/client.rs`; probed the release binary (site embedded) with raw sockets on a temp HOME. Probe results that passed: page CSP carries a fresh 16-byte nonce per response; every non-page response carries the five headers and the old CSP; bad Host 421; POST and HEAD on a page 405 with `Allow: GET`; `/pkg/...?x=1`, unknown `/pkg/` file, `/app.js` and `/pkg/../../etc/passwd` all 404 JSON; `/api/app` without token 401 with `WWW-Authenticate`; stalled head closed at 5 s; the 17th connection gets 503 `busy` with headers; a stalled PUT body gets 408 at 5.0 s. No blocker found.

- major — `crates/web/src/monitor/server.rs:240-249` — No write timeout on connections. The old server set a 1 s write timeout (`WRITE_TIMEOUT`, `set_write_timeout` in the old `http.rs`); the hyper builder here sets only `header_read_timeout`. Probed: 16 clients that request `/pkg/dtech-aidlc-web.wasm` (2 MB) and never read hold all 16 slots for at least 8 s (the 17th request gets 503 `busy`), and nothing frees them. Any local process can make the dashboard unavailable until it disconnects. Availability only, loopback only, no data exposure. Fix: wrap the connection future in `tokio::time::timeout` for a total deadline (or a per-write timeout), and add a test. Not in the spec's R1 list, so the build stage did not regress a stated requirement, but it removes a guard that existed.
- minor — `crates/web/src/monitor/server.rs:242-249` — Responses that hyper writes itself (unparsable head, head over 8 KiB) are `400`/`431` with `Content-Length: 0` and none of the security headers (probed). R3 says every response carries them, so this deviates; the body is empty and the CHANGELOG already lists the empty-body 400/431, but not the missing headers. Either say so in the CHANGELOG and R3 or serve those two replies through `secure()`. No test pins this.
- minor — `crates/web/src/monitor/server.rs:230-232` — Over-cap connections each get their own `tokio::spawn(write_busy)` (up to 1 s each) with no bound, and the 503 is written without reading the request (the old code drained). In my probe the 503 arrived, but a client that has already sent a larger request may see a reset instead. Loopback only.
- minor — `crates/web/build.rs:44-48` — `site_embedded` is set when `pkg/` holds any `.js`, `.wasm` or `.css` file, not when all three exist. A partial `target/site` (an interrupted `cargo leptos build`) embeds a broken site silently and skips the "assets not embedded" warning. Check for all three before setting the cfg.
- minor — `crates/web/src/app/mod.rs:19-26` — The Trusted Types workaround relies on an internal Leptos behaviour: any global `class=` turns off the static-HTML template path (`template.innerHTML`, blocked by `require-trusted-types-for 'script'; trusted-types 'none'`). A Leptos upgrade can change this without a compile error. It is mitigated: every view uses `ui!`, `app_sources_are_csp_safe` and `site_js_has_no_html_sinks` check the sources and the built JS, and the browser console showed no Trusted Types violations in the manual run. Keep the two tests as upgrade gates; the Leptos pin in `Cargo.lock` is what protects it.
- minor — `crates/web/src/app/format.rs:140` — Known defect from the test report: `compact(-0.0)` prints `-0`, so the Monitor Tokens tile shows `-0` with no token events. Normalise `-0.0` and add a unit test.
- minor — `crates/web/Cargo.toml` (web-sys features) — `CssStyleDeclaration` is enabled but not in the spec's feature list, and I found no use of it in `src/app`. The spec bans `.style(`. Remove the feature if unused.
- minor — `.github/workflows/ci.yml` (`site` job) — cargo-leptos downloads the Tailwind CLI, `wasm-bindgen-cli` and `wasm-opt` at build time; the versions are pinned but there is no checksum. Acceptable for CI; worth a note, since the release flow uses the same path.
- minor — scope: AC12 only partly exercised by hand (timezone UTC switch, Repo picker narrowing, wizard Save, artifact dialog, GitHub and AI Test), AC13 visual match is a human call, and the Board gate/runner flows have no automated browser test (the spec's choice). Not a code defect; recorded so the reviewer knows where the evidence is thin.

No scope creep found: `git diff d4e1aa8..HEAD -- crates/core crates/cli` is empty, and the 36 changed files match the spec's file table plus the docs it lists.

## CI status

**fail on two required/best-effort legs, both pre-existing and not caused by P3a; the P3a-specific job passes.** Checked 09:45 UTC.

- `site (macos-latest)`: pass. Runs: https://github.com/doitsu2014/my-aidlc/actions/runs/50017889602/job/154183548059 (PR) and https://github.com/doitsu2014/my-aidlc/actions/runs/50017826150/job/154183336397 (push).
- `site (ubuntu-latest)`: pass. https://github.com/doitsu2014/my-aidlc/actions/runs/50017889602/job/154183548812 and https://github.com/doitsu2014/my-aidlc/actions/runs/50017826150/job/154183336944. The site job printed the wasm at 2,006,058 B.
- `build-test (macos-latest)`: pass. https://github.com/doitsu2014/my-aidlc/actions/runs/50017889602/job/154183548511
- `build-test (windows-latest)`: **fail** at Build. https://github.com/doitsu2014/my-aidlc/actions/runs/50017889602/job/154183548632 . Cause: `dtech-aidlc-core` does not compile on Windows (`std::os::unix` in `crates/core/src/keychain.rs:34`, plus `.mode()` calls). Core is untouched by P3a, and the same job fails on the base commit d4e1aa8 (run 49982286659). This leg is marked required in the workflow, so the PR shows red until core is fixed or the leg is relaxed.
- `build-test (ubuntu-latest)` (experimental): **fail** at Test. https://github.com/doitsu2014/my-aidlc/actions/runs/50017889602/job/154183548556 . One core test, `runner_loop::tests::wait_probe_kills_on_error` ("group ... still alive", `crates/core/src/runner_loop.rs:590`); 143 others pass. Same failure on base d4e1aa8.
- GitGuardian: pass.

Each of these runs twice (push and pull_request triggers); both runs agree.

## Release decision

ready-with-risks: no blocker, the `/api` contract and every guard row held under probing and the P3a `site` jobs pass; before merge fix or accept the missing write timeout (server.rs:240) and the red Windows/Ubuntu `build-test` legs, which come from untouched core code and already fail on P2d, and a human must still judge AC13 and review server.rs and http.rs.
