# Plan: v3 P1: machine-wide registry + monitor in app serve (docs/plans/v3-core-app-hub)

From: intent.md (fnv1a64:c38bb39b7de81924:8764), spec.md (fnv1a64:c3a84a3fe400dd3c:34207), design-review notes 1-8 of 2026-12-16.

## Steps

Rules for every step:

- Branch `feat/v3-p1-registry-monitor` (never `main`). One commit per step, message `v3-p1-machine-wide-registry-monitor-in-a step N: <what>`, ending with the trailer line `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`.
- Do not stage `.dtech-aidlc/intents/hay-implement-users-ductranhuu-workspace/state.json` (parent intent, uncommitted, not ours).
- All tests use temp dirs. Unit tests pass an explicit temp `home: &Path` and never read the env. Every spawned `dtech-aidlc` / `dtech-aidlc-app` gets `DTECH_AIDLC_HOME=<temp>`.
- After step 1, every cargo command uses `--locked`.
- Test-first (write the failing test, see it fail, then implement) for steps 2, 6 and 8, which carry the file-permission, auth and write-surface risk.

Order: 1 → 2 → 3 → 4 → 5 → 6 → 7 → 8 → 9 → 10. Parallel option: step 9 changes only `assets/*` plus new tests in `http.rs`, so it can be built in a separate worktree once step 6 is merged (the page routes `/monitor` and `/settings` exist from step 6). Rebase it after step 8 and resolve the `http.rs` test module by hand. Steps 2 and 3 do not touch the same files and can also run in parallel worktrees. Everything else is sequential, because each step changes a signature the next one uses.

- [x] **Step 1: version 2.14.0 and lock file.** Set `version = "2.14.0"` under `[workspace.package]` in `Cargo.toml`. Run `cargo build --workspace` once, **without** `--locked`, so `Cargo.lock` picks up the three crate versions. Then run `cargo build --workspace --locked` and check that `git diff Cargo.lock` shows only the three `version = "2.14.0"` lines of `dtech-aidlc`, `dtech-aidlc-app` and `dtech-aidlc-core` (no dependency changes). Commit both files (review note 6).
  - Test: `cargo build --workspace --locked` exits 0; `grep -n '^version = "2.14.0"' Cargo.toml` matches.

- [x] **Step 2: `crates/core/src/home.rs` (R1, R2 core, R3, R4 status, R8 core, R9 core).** New module. Add `pub mod home;` to `crates/core/src/lib.rs`. No new dependencies. Contents, as in the spec:
  - `pub const DEFAULT_PORT: u16 = 7420;`
  - `pub fn dir_from(override_: Option<OsString>, user_home: Option<OsString>) -> Result<PathBuf, String>`: a non-empty override must satisfy `Path::is_absolute`, else `Err("DTECH_AIDLC_HOME must be an absolute path")`, and is returned as is. An empty or `None` override falls back to `<user_home>/.dtech-aidlc`. If both are missing: `Err("cannot find a home directory: set HOME or DTECH_AIDLC_HOME")`.
  - `pub fn dir() -> Result<PathBuf, String>`: `dir_from(var_os("DTECH_AIDLC_HOME"), var_os("HOME").or_else(|| var_os("USERPROFILE")))`.
  - `#[derive(Clone, Debug, PartialEq, Eq)] pub struct Root { pub name: String, pub path: PathBuf }` and `pub fn status(r: &Root) -> &'static str` returning `"ok"` if `r.path.is_dir()`, else `"missing"`.
  - `pub fn roots(home) -> Result<Vec<Root>, String>`, modeled on `repos::load`. A missing `registry.json` gives `[]`. Every error message starts with the full path of `registry.json` (AC3 needs the file named). Errors: not a JSON object, `roots` not an array, an entry that is not an object, `path`/`name` not a non-empty string, a name failing `util::valid_id`, a duplicate name or a duplicate path.
  - `fn ensure_dir(home)`: `create_dir_all`. On Unix it uses `std::os::unix::fs::DirBuilderExt::mode(0o700)` with `recursive(true)`, then `set_permissions(0o700)` on `home` itself, so a home dir that already exists also ends at `0700`. Every write in this module calls it first.
  - `pub fn register(home, root) -> Result<Root, String>`: canonicalize `root`, then `roots(home)?`. If the canonical path is present, return that entry and write nothing. Else take the name `util::slug(basename)` (fall back to `"root"` if there is no basename) and try `-2`, `-3`, ... until no other path uses the name. Append the entry, `ensure_dir`, then `util::write_atomic(home/registry.json, pretty JSON {"roots":[{"path","name"}]})`. Add a `// ponytail: last-write-wins on concurrent installs; re-run install repairs it; add a lock file only if reported` comment.
  - `pub fn remove_missing(home, name) -> Result<Vec<Root>, (u16, &'static str)>`: if `roots()` fails, 503 `registry_unavailable`. Unknown name: 400 `bad_request`. Status `ok`: 409 `root_present`. Otherwise rewrite without the entry and return the new list.
  - `pub fn token(home) -> Result<String, String>`: read `home/token`, trim a trailing `\n`, and require exactly 32 bytes of `[0-9a-f]`.
  - `pub fn token_or_create(home)`: return `token(home)` if the file exists, else create it. A corrupt file is an error, not a silent overwrite.
  - `pub fn rotate_token(home)`: always writes a new token.
  - `fn write_secret(path, text)`: `ensure_dir`, remove `token.tmp` if present, open it with `create_new(true)` plus Unix `OpenOptionsExt::mode(0o600)`, write, `sync_all`, then `rename` over `token`. The token is 16 bytes from `util::os_random`, encoded with `util::hex`.
  - `pub fn masked(token) -> String`: `"…"` plus the last 4 characters.
  - `pub fn saved_port(home) -> Result<Option<u16>, String>`: a missing `app.json` gives `None`. The file must be `{}` or `{"port": 1..=65535}` with no other keys, else an error naming `app.json`.
  - `pub fn set_port(home, Option<u16>)`: writes `{"port":n}`, or `{}` for `None`, atomically.
  - `pub fn effective_port(flag: Option<u16>, home) -> Result<u16, String>`: `flag`, else `saved_port`, else `DEFAULT_PORT`. `saved_port` is only read when `flag` is `None`. (AC16 wants `Some(7600)` to win "regardless", and it still wins with a valid file.)
  - Unit tests in `home.rs` `#[cfg(test)] mod tests`, each using its own `std::env::temp_dir()` subdir:
    - `dir_from_rules` (AC1). The absolute example is `std::env::temp_dir().join("x")`, because `/tmp/x` is not absolute on the Windows CI runner. `"rel/x"` gives Err; `Some("")`/`None` with home `/h` gives `/h/.dtech-aidlc`; both `None` gives Err.
    - `names_are_unique_and_stable` (AC4): `tmp/x/My_Repo` and `tmp/y/my-repo` give `my-repo` and `my-repo-2`, both pass `valid_id`, and re-registering the first returns `my-repo` with `registry.json` bytes unchanged.
    - `invalid_registry_is_an_error_and_untouched`: for `{"roots":5}`, `not json`, a duplicate name and a bad name, `roots` and `register` return Err containing `registry.json`, and the bytes are unchanged.
    - `remove_missing_rules`: unknown 400, ok-status 409, missing root removed.
    - `token_is_0600_reused_and_rotates` (AC10). Mode asserts are `#[cfg(unix)]`: file `& 0o777 == 0o600`, home `& 0o777 == 0o700`, and still `0o600` after rotate.
    - `port_precedence` (AC16, first half).
  - Test: `cargo test -p dtech-aidlc-core --locked home::`.

- [x] **Step 3: tests never touch the real home (R16).** This lands before any code writes the home, so no later step can leak into `~/.dtech-aidlc`.
  - `tests/common/mod.rs`: add `pub fn test_home(root: &Path) -> PathBuf` returning `root.parent()/<root file name>.home`. `cli()` and `mcp()` call `.env("DTECH_AIDLC_HOME", test_home(root))`.
  - `tests/session_usage.rs` `Synthetic::command`: add the same `.env("DTECH_AIDLC_HOME", ...)`.
  - `tests/telemetry.rs`: the `telemetry_off_creates_no_folder` spawn and the local `cli()` helper get the same `.env`.
  - Test: `cargo test --workspace --locked` passes. `grep -n "DTECH_AIDLC_HOME" tests/common/mod.rs tests/session_usage.rs tests/telemetry.rs` shows each spawn site.

- [x] **Step 4: `dtech-aidlc install` registers the root (R2, review note 3).** In `crates/cli/src/main.rs`, `["install"]`:
  1. `let home = home::dir()?;` then `home::roots(&home)?;`. Both run **before** `install::install`, so a missing HOME or an invalid `registry.json` fails with the repo untouched.
  2. `let mut out = install::install(&root, harness)?;`
  3. `let r = home::register(&home, &root)?;` and `out["registry"] = json!({"name": r.name, "path": r.path})`.

  Per the spec, install still fails when no home can be resolved. A warn-only mode would widen scope. Add `home` to the `use dtech_aidlc_core::{..}` list.
  - New `tests/registry.rs` (`mod common; use common::*;`), plus a `[[test]] name = "registry" path = "../../tests/registry.rs"` entry in `crates/cli/Cargo.toml`. Tests:
    - `install_registers_root_once_and_second_repo_adds_one` (AC2): repos `tmp()/a` and `tmp()/b` share one home. Use `Command` with `DTECH_AIDLC_HOME` set explicitly, because `common::cli` derives a different home per root. Install A twice, then B, then parse `registry.json`: first one entry with the canonical path of A and a name starting with `a`, then two entries.
    - `invalid_registry_is_an_error_and_untouched` (AC3): `{"roots": 5}` makes install exit non-zero, stderr contains `registry.json`, the bytes are unchanged, and the repo has no `.claude/` dir (proves the ordering).
    - `install_without_home_fails_and_leaves_repo_untouched`: `env_remove` of `HOME`, `USERPROFILE` and `DTECH_AIDLC_HOME`. Install exits non-zero, stderr mentions `DTECH_AIDLC_HOME`, and there is no `.claude/`.
  - Test: `cargo test --locked -p dtech-aidlc --test registry --test e2e --test install`.

- [x] **Step 5: multi-root telemetry (R5, R6 core, R7 reads).** `crates/core/src/telemetry.rs`:
  - Move today's SQL bodies unchanged into private `query_one(path, trace, session, limit) -> Result<Vec<Value>, rusqlite/String>` and `usage_one(path, trace) -> Result<Vec<Value>, ..>`. Both open with `store::open_existing`; `None` gives an empty Vec.
  - `pub fn query(roots: &[home::Root], q: &str)` and `pub fn usage(roots: &[home::Root], q: &str)` parse `trace`/`session`/`limit` as today. They also parse `root`: it may appear at most once (a second one gives 400), must pass `util::valid_id` (an empty value fails), and must equal a `Root.name` in `roots`, else 400 `bad_query`.
  - Selection: with `root=`, only that root. Then for each selected root: status `missing` adds the name to `skipped`. A store error gives 503 `store_unavailable` when `root=` is given; under "All repos" the name goes to `skipped` instead.
  - Every row gets `"repo": name`, inserted into the row's object.
  - Events merge: each root's list is already oldest first. Do a k-way merge by `ts` string (a missing `ts` is `""`; ties go to the earlier root in registry order). Then keep the last `limit`. A plain stable sort by `ts` was rejected: it would reorder rows inside one root that lack `ts` or share it (legacy JSONL), which breaks `session_filters_preserve_snapshots_legacy_order_and_limits`.
  - Usage: rows of each root in owner order, roots sorted by name. No summing across roots.
  - Output: `{"events": [...], "skipped": [...]}` / `{"usage": [...], "skipped": [...]}`.
  - `usage_report(root, id)` keeps its signature and calls `usage_one(root, Some(id))` in place of `usage(root, "trace=..")`.
  - Update the unit test `query_rejects_unknown_keys_and_bad_values` to the new shape, with a nonexistent root giving `skipped`, and add `root=../x`, `root=`, `root=nope` and `root=a&root=a` to its bad list.
  - `tests/common/mod.rs`: add `pub fn one(root: &Path) -> Vec<home::Root>` (name `"r"`), plus `pub fn query(root, q)` and `pub fn usage(root, q)` wrappers. They call the core function with `one(root)`, assert each row's `repo == "r"` and `skipped == []`, and return the value with `repo` and `skipped` stripped. That keeps the existing assertions byte-for-byte. Replace `telemetry::query(&root, ..)` / `telemetry::usage(&root, ..)` call sites in `tests/telemetry.rs` and `tests/session_usage.rs` with these wrappers (AC26: signature and fields only).
  - New tests in `tests/telemetry.rs`:
    - `query_merges_roots_with_repo_name` (AC6): two roots `a` and `b`. Write events with explicit increasing `ts` values through `store::record_event(root, &json)`, interleaved between the roots. Check: the merged order follows `ts` and every `repo` is right; `root=a` returns only a's events; `limit=1` returns the single newest event overall.
    - `usage_same_trace_in_two_repos_is_one_row_per_repo` (AC7): insert `usage_turns` rows for owner `same-id` in both DBs through the existing `db()` helper SQL. Check two rows with different totals, each with its own `repo`.
    - `missing_root_is_skipped`: a missing root under "All repos" goes to `skipped` and the result is 200; with `root=<it>` the rows are empty and the name is skipped.
  - `crates/app/src/monitor/http.rs` must still compile in this step: replace its two calls with a temporary `&[home::Root { name: "r".into(), path: ctx.root.clone() }]` and update the expected `{"usage":[]}` in the existing route test to `{"usage":[],"skipped":[]}`. Step 6 replaces this bridge.
  - Test: `cargo test --locked -p dtech-aidlc-core` and `cargo test --locked -p dtech-aidlc --test telemetry --test session_usage`, then `cargo test --locked -p dtech-aidlc-app`.

- [x] **Step 6: serve reads home, registry and token per request (R4, R6 route, R7, R8 serve, R9 bind, R10, R11, R15).**
  - `crates/app/src/monitor/mod.rs` `pub fn run(port: Option<&str>) -> Result<u8, String>`:
    1. `let flag = port.map(parse_port).transpose()?;`
    2. `let home = home::dir()?;` and `let roots = home::roots(&home)?;` (an invalid registry is a startup error).
    3. `let token = home::token_or_create(&home)?;` and `let port = home::effective_port(flag, &home)?;` (an invalid `app.json` is a startup error).
    4. The bind error message is exactly `cannot bind 127.0.0.1:{port} (port in use or not permitted); start with --port <n> to pick another`. There is no random-port fallback.
    5. `eprintln!("monitor: http://127.0.0.1:{port}/monitor#token={token}  (Ctrl+C to stop)")`.
    6. Hint (review note 4): `let cwd = std::env::current_dir().and_then(|d| d.canonicalize())`. If `cwd/.dtech-aidlc` is a dir, is not `home` itself (so running from `$HOME` does not misfire), and no root path equals `cwd`, print once: `monitor: {cwd} is not registered; run dtech-aidlc install there`. The line has no token.
    7. `http::serve(listener, home)`.

    Exactly one `TcpListener::bind(("127.0.0.1", port))` (AC23). Update the module doc comment.
  - `crates/app/src/monitor/http.rs`:
    - `struct Ctx { home: PathBuf, port: u16 }` and `pub fn serve(listener, home: PathBuf) -> !`.
    - Auth reads `home::token(&ctx.home)` per request. A read failure gives 503 `token_unavailable`; then `ct_eq` as today.
    - `/api/events` and `/api/usage` call `home::roots(&ctx.home)`. A failure gives 503 `registry_unavailable` (review note 2). Pass the roots to `telemetry::query`/`usage`, removing the step-5 bridge.
    - Pages: `("/" | "/monitor" | "/settings", None)` serve `INDEX`; with any query they get 404 as today.
    - Update the top doc comment: no longer "read-only" once step 8 lands. Write it in step 8.
  - Callers: `crates/app/src/main.rs` `serve` calls `monitor::run(port)`. `crates/cli/src/main.rs` `["monitor"]` calls `monitor::run(a.flag("--port"))`, and its help line becomes `dtech-aidlc monitor [--port <n>]             same as dtech-aidlc-app serve (all registered repos)`. Drop the unused `Path` import.
  - Rework `http::tests` onto a shared fixture `fn fixture(names: &[&str]) -> (Ctx, PathBuf /*parent*/, String /*token*/)`. It makes `parent/home` and `parent/<name>` dirs, calls `home::register` for each, and calls `home::token_or_create` (the token is now 32 hex characters, so the literal `"synthetic-token"` goes). `chart_js_is_served` uses the fixture too.
    - `authenticated_session_queries_preserve_route_protections`: the legacy-JSONL root becomes registered root `a`. Every existing row keeps its old status. Add the AC8 rows: `/api/events?root=../x`, `?root=nope`, `?root=a&root=a`, `?root=`, `/api/usage?root=../x` and `?root=` each get 400; `/api/events?root=a` and `/api/usage?root=a` get 200.
    - `missing_root_is_listed_and_all_repos_still_ok` (AC5, events/usage half). The `/api/settings/registry` assertion is added to this test in step 8.
    - `reads_create_no_db_under_roots_or_home` (AC9): root `r` with `.dtech-aidlc/` only, and a home with only `registry.json` + `token`. Take a recursive file listing of `parent` before and after `/api/events`, `/api/usage` and `/api/events?root=r`. The listings are equal and contain no `telemetry.db`, `*.db`, `*.db-wal` or `*.db-shm`.
    - `rotate_invalidates_old_token_at_once` (AC12, CLI half): T1 gives 200; after `home::rotate_token`, T1 gives 401 and T2 gives 200, on the same `Ctx`.
    - `invalid_registry_or_token_is_503`: garbage `registry.json` makes `/api/events` 503; a corrupt `token` file makes it 503.
  - Test: `cargo test --locked -p dtech-aidlc-app` and `cargo build --workspace --locked`. `grep -n "TcpListener::bind" crates/app/src/monitor/mod.rs` gives one match; `grep -rn "0.0.0.0\|\"::\"" crates/app/src` gives none.

- [x] **Step 7: binaries, `token show|rotate`, spawn tests (R8 CLI, R9 busy port, R10 hint, R11 alias, R15 stderr).**
  - `crates/app/src/main.rs`: `["token", "show"]` prints `home::token_or_create(&home::dir()?)` on stdout; `["token", "rotate"]` prints `home::rotate_token(..)`. Errors exit 1 with `dtech-aidlc-app: <msg>`. Add the USAGE lines `dtech-aidlc-app serve [--port <n>]      dashboard for all registered repos on 127.0.0.1 (default port 7420)` and `dtech-aidlc-app token show|rotate      print or replace the fixed access token`.
  - New `crates/app/tests/serve.rs` (std only, `env!("CARGO_BIN_EXE_dtech-aidlc-app")`, every spawn sets `DTECH_AIDLC_HOME` to its own temp dir). Free port: bind `127.0.0.1:0`, read the port, drop the listener. The child is always killed, with a guard struct whose `Drop` calls `kill` + `wait`. Startup line reads go through a reader thread with a 10 s timeout.
    - `token_show_and_rotate` (AC11).
    - `busy_port_is_an_error` (AC16, second half): hold a listener on P and spawn `serve --port P`. It exits non-zero and stderr contains `127.0.0.1:P` and `--port`.
    - `startup_prints_token_once_and_hint` (AC17): cwd is a temp dir with `.dtech-aidlc/`. Read stderr lines until the startup line. Check exactly one line matches `monitor: http://127.0.0.1:P/monitor#token=<32 hex>`, and there is one hint line containing `dtech-aidlc install` and no token. Raw `TcpStream` `GET /monitor`, `/settings` and `/` with `Host: 127.0.0.1:P` each return 200, and the token is not in the bodies. Kill the child, read the rest of stderr, and check the token occurs exactly once in all of it.
    - `invalid_home_files_are_startup_errors`: a garbage `registry.json`, then a garbage `app.json`. Serve exits non-zero within the timeout, and stderr names the file.
  - `tests/registry.rs`: add `monitor_is_alias_of_serve` (AC18). Spawn `dtech-aidlc monitor --port P` with `DTECH_AIDLC_HOME=<tmp>`. The startup line has the AC17 format, and its token equals the trimmed `<tmp>/token`. Kill it.
  - Test: `cargo test --locked -p dtech-aidlc-app --test serve` and `cargo test --locked -p dtech-aidlc --test registry`.

- [x] **Step 8: settings endpoints with PUT (R12, R14 server, R15). Riskiest step: test-first.** `crates/app/src/monitor/http.rs`:
  - `const MAX_BODY: usize = 4096;`. `read_head` returns `Head::Complete(head, extra)`, where `extra` is the bytes read past `\r\n\r\n`.
  - In `process`, if the request line starts with `PUT ` and the head has exactly one `Content-Length` that parses to `1..=MAX_BODY`, keep reading until `extra.len() == n`, sharing the deadline with the head (`HEAD_DEADLINE` from the start of the request). A timeout gives 408. Otherwise pass an empty body. `route` does the rejecting, so `route` is the single place for the rules and the unit tests can drive it directly.
  - `fn route(head: &[u8], body: &[u8], ctx: &Ctx) -> Response`.
  - `Response.allow: Option<&'static str>`; `write_response` writes `Allow: {v}`. Add `fn not_allowed(allow: &'static str) -> Response` (405 `method_not_allowed`). Add `413 => "Content Too Large"` and `415 => "Unsupported Media Type"` to `reason()`.
  - Method table (review note 7), computed from the target path before row 5: `/api/settings/access` and `/api/settings/registry` allow `GET, PUT`; every other path allows `GET` only. A disallowed method gets `not_allowed(..)`, as row 4 does today, before the host check.
  - Row 5: more than one `Host`, or any `Transfer-Encoding`, gives 400 for every method. For GET, any `Content-Length` other than `0` still gives 400. For PUT, more than one `Content-Length` gives 400.
  - Rows 6-7 (Host 421, Origin/Sec-Fetch-Site 403) unchanged. A PUT must also carry **exactly one** `Origin` equal to `http://127.0.0.1:{port}`, else 403 `origin_rejected`.
  - Route: unknown `/api/settings/<x>` gets 404 (falls through to `not_found`). Then auth (401), then for PUT, in this order: `Content-Type` not exactly `application/json` (an optional `; charset=utf-8` is allowed) gives 415 `unsupported_media_type`; `Content-Length` missing, unparsable or `0` gives 400; over `MAX_BODY` gives 413 `body_too_large`; `body.len() != content-length` gives 400; a body that is not a JSON object gives 400.
  - GET handlers. Any query gives 400 `bad_query`.
    - `GET /api/settings/access` returns `{"token_masked": home::masked(t), "port_saved": saved_port|null, "port_listening": ctx.port, "port_default": 7420}`. A `saved_port` error gives 503 `settings_unavailable`.
    - `GET /api/settings/registry` returns `{"roots":[{"name","path","status"}]}`. A `roots` error gives 503 `registry_unavailable`.
  - PUT handlers (the key sets are exact; anything else gives 400 `bad_request`):
    - Access: `{"port": n|null}` with `n` an integer in `1..=65535` calls `home::set_port` and returns `{"port_saved": n|null, "restart_required": true}`. `{"rotate": true, "current": "<str>"}`: if `ct_eq(current, home::token())` fails, 403 `confirm_failed` with the token file untouched; else `home::rotate_token` and return `{"token": new}`.
    - Registry: `{"remove": "<str>"}` calls `home::remove_missing` and returns the GET shape, or the mapped error.
  - Doc comment at the top of the file: GET everywhere, PUT only on the two settings paths, body capped at 4 KiB.
  - Tests in `http::tests`, written first. The request helper gains a `body` argument; existing rows pass `b""`.
    - Route-table rows (AC14), with `Allow` asserted on every 405 row: PUT with no Origin 403, bad Origin 403, no token 401, wrong token 401, Host `localhost:12345` 421, `Content-Type: text/plain` 415, `Content-Length: 0` 400, `Content-Length: 5000` 413, `Transfer-Encoding: chunked` 400, non-JSON body 400. POST/DELETE/PATCH on both settings paths give 405 + `Allow: GET, PUT`. PUT on `/api/events` and `/api/usage` gives 405 + `Allow: GET`. Existing POST rows get `Allow: GET`. GET `/api/settings/other` 404; GET `/api/settings/access?x=1` 400. A GET with `Content-Length: 5` still gives 400.
    - `settings_put_writes_files` (AC13): every row of the AC13 table, checking `app.json`, `registry.json` and `token` contents after each.
    - `settings_get_shapes` (AC15), plus the `/api/settings/registry` assertion added to `missing_root_is_listed_and_all_repos_still_ok` (AC5).
    - `rotate_invalidates_old_token_at_once` gains the PUT half (AC12): the response is `{"token":T2}`, then T1 gets 401 and T2 gets 200.
    - `invalid_app_json_is_503`: GET `/api/settings/access` gets 503.
    - `token_only_in_rotate_response`: across every GET response body in this module's fixtures, the full token never appears, and only the rotate PUT body contains it (R15).
  - Test: `cargo test --locked -p dtech-aidlc-app http::`.

- [x] **Step 9: UI, top nav, Repo filter, settings view (R13, R14 client, AC19-AC22, AC26).** Files: `crates/app/src/monitor/assets/index.html`, `app.js`, and the tests in `http.rs`.
  - `index.html`:
    - Remove the `<aside>` holding `<nav id="side">`. Keep the logo and title inside a new `<header id="topbar">` together with `<nav aria-label="Screens">` (`<a href="/monitor">Monitor</a>` `<a href="/settings">Settings</a>`), `<select id="repo" aria-label="Repo"><option value="">All repos</option></select>`, and the existing range/msg/tz/auto/theme/refresh controls. The "Charts: Chart.js (MIT)." note moves to a footer line.
    - Wrap the existing monitor content in `<main id="view-monitor">`. Add `<main id="view-settings" hidden>` holding:
      - an Access card: `#token-masked`, a `#copy-access` button, `#port` (`type="number" min="1" max="65535"`) with `#port-save` and the note `Port changes apply after a restart (restart required).`, `#rotate-current` (`type="password"`) with `#rotate`, and `#rotate-new` (`readonly`, hidden until a rotate) with `#copy-new`.
      - a Registry card: `<table id="registry">` with Name/Path/Status and a Remove button on missing rows.
    - Intents header: `<th id="intents-repo" hidden>Repo</th>` first. Events header: `<th id="events-repo" hidden>Repo</th>` first.
    - Grid classes change from `lg:grid-cols-[264px_minmax(0,1fr)]` to a single column. Reuse only utility classes already present in `app.css`, and check each new class with `grep -c` against `app.css`. If a needed class is absent, rebuild `app.css` with the README command (Tailwind CLI 4.3.5) and commit it.
  - `app.js`:
    - `let token = ...` (was `const`).
    - `const SIGNIN = 'Token changed or missing. Open the link printed by dtech-aidlc-app serve, or run dtech-aidlc-app token show.';`
    - `function auth()` returns `{ Authorization: 'Bearer ' + token }`, used by every fetch.
    - Every fetch: `if (res.status === 401) { $('msg').textContent = SIGNIN; return; }`.
    - `let repo = ''`, read from `$('repo').value`. `loadRepos()` GETs `/api/settings/registry` and fills `#repo` (missing roots `name (missing)` and `disabled`, keeping the current selection). When `roots` is empty, `#msg` says `No repos registered. Run dtech-aidlc install in a repo.`
    - `load()` appends `'&root=' + repo` to `/api/events` and `'?root=' + repo` to `/api/usage` when `repo !== ''`.
    - `const key = (e) => repo === '' ? e.repo + '/' + e.trace_id : e.trace_id;` is used for `byTrace`, the `#trace` options, `matches()` and the usage map (`u.repo + '/' + u.owner` under All repos; the owners `(unattributed)` and `(shared)` keep one row per repo).
    - In `render()`: `$('intents-repo').hidden = repo !== '';` and `$('events-repo').hidden = repo !== '';`, and the intents/events rows prepend `e.repo` only when `repo === ''`.
    - Sidebar code removed (`$('side')`, `sideItem`). Clicking an intents row sets `$('trace').value` and calls `render()` (review note 5).
    - Nav: a click on `#topbar nav a` calls `preventDefault()`, then `history.pushState(null, '', a.pathname + location.hash)`, then `show()`. `show()` sets `view-monitor`/`view-settings` hidden from `location.pathname` and loads settings on `/settings`. Also add a `popstate` listener.
    - Settings: GET `/api/settings/access` sets `$('token-masked').textContent = a.token_masked;` and `#port`. Copy: `navigator.clipboard.writeText(token)`. Port save PUTs `{port}`. Rotate PUTs `JSON.stringify({ rotate: true, current: $('rotate-current').value })`; on 200: `token = body.token;`, `$('rotate-new').value = body.token;`, unhide, clear `#rotate-current`. `#copy-new` copies `$('rotate-new').value`. Registry Remove PUTs `{remove: name}`, then refreshes `#registry` and `#repo`. PUTs send `Content-Type: application/json`; the browser adds `Origin` itself.
  - `token_stays_in_the_header` allow-list, besides `//` comments and the `'Bearer ' + token` single-use rule, accepts exactly:
    - `let token = new URLSearchParams(location.hash.slice(1)).get('token') || '';`
    - `token = body.token;`
    - `$('rotate-new').value = body.token;` (review note 1)
    - a line whose only `token` word is in `navigator.clipboard.writeText(token)`
    - `$('token-masked').textContent = a.token_masked;` (the id splits into the word `token`)
    - the `const SIGNIN = ...` line above (its text contains `token show`)

    The last two lines are not in the spec's list. They carry no token value, but the whole-word test would flag them. This is a plan deviation for the human to accept. `console.`, `localStorage` and `sessionStorage` stay banned.
  - New or updated tests in `http::tests`:
    - `pages_and_top_nav` (AC19): `/`, `/monitor` and `/settings` give 200 `text/html` with no auth; `/monitor?x=1` gives 404. `INDEX` has `id="topbar"`, `href="/monitor"` and `href="/settings"`, no `/board` and no `id="side"`. `<select id="repo"` comes after `id="topbar"` and before its `</header>`, followed by `<option value="">All repos</option>`. `APP_JS` contains `/api/settings/registry` and not `$('side')`.
    - `repo_column_only_under_all_repos` (AC20).
    - `settings_view_is_mode1_subset` (AC21): `#view-settings` contains the required ids, `restart required` and `id="registry"`, and none of `GitHub`, `AI profile`, `Workflow`, `Hub name`, `Repos.json`.
    - `unauthorized_shows_sign_in_again` (AC22): `APP_JS` contains `401` and `dtech-aidlc-app token show`.
    - `intents_table_shows_usage`: header count 9 becomes 10 (AC26).
    - `assets_are_csp_safe` unchanged and passing.
  - Test: `cargo test --locked -p dtech-aidlc-app http::`. Manual (AC20/AC26), recorded for the Test stage: start `dtech-aidlc-app serve` with a temp `DTECH_AIDLC_HOME` and two installed temp repos, then check tiles, charts, tables, timeline, auto refresh, theme, timezone, the Repo filter and column, the nav, settings Copy/Save/Rotate/Remove, and that a second tab gets the sign-in message after a rotate.

- [x] **Step 10: docs and changelog (R17).**
  - `CHANGELOG.md` `## 2.14.0`: the machine-wide registry (`install` now writes the absolute repo path to `~/.dtech-aidlc/registry.json`; re-run install for existing repos), the fixed token (`~/.dtech-aidlc/token`, `0600`, `dtech-aidlc-app token show|rotate`), the default port 7420 with no random fallback (`--port` > `app.json` > 7420), `dtech-aidlc monitor` now being an alias of `dtech-aidlc-app serve` (single-repo mode removed), the Repo filter, the settings page with PUT endpoints, and `DTECH_AIDLC_HOME`.
  - `README.md`, `docs/cheatsheet.md`, `docs/runbook.md`: replace the single-repo monitor text (README lines ~80, 166, 214; cheatsheet line 63; runbook from line 293 on, including the sidebar mention and the line-362 instruction to run monitor "in the disposable project", which becomes: install the disposable project with a temp `DTECH_AIDLC_HOME`, then `serve`). Describe `serve`, `token show|rotate`, `DTECH_AIDLC_HOME` and `/settings`.
  - Test: `grep -n "2.14.0" CHANGELOG.md` matches; `grep -ln "DTECH_AIDLC_HOME" README.md docs/cheatsheet.md docs/runbook.md` lists all three; then the full Proof commands.

Spec coverage: R1 (2, 3) · R2 (2, 4) · R3 (2) · R4 (2, 5, 6, 8) · R5 (5) · R6 (5, 6) · R7 (5, 6) · R8 (2, 6, 7, 8) · R9 (2, 6, 7) · R10 (6, 7, 9) · R11 (6, 7) · R12 (8) · R13 (6, 9) · R14 (8, 9) · R15 (6, 7, 8, 9) · R16 (2, 3, 7) · R17 (1, 10). AC1 2 · AC2 4 · AC3 2, 4 · AC4 2 · AC5 6, 8 · AC6 5 · AC7 5 · AC8 6 · AC9 6 · AC10 2 · AC11 7 · AC12 6, 8 · AC13 8 · AC14 8 · AC15 8 · AC16 2, 7 · AC17 7 · AC18 7 · AC19 9 · AC20 9 · AC21 9 · AC22 9 · AC23 6 · AC24 Test stage (shell check, run once; review note 8) · AC25 1, 10 · AC26 5, 9.

## Files touched

- `Cargo.toml`: version 2.14.0.
- `Cargo.lock`: three crate version lines from one unlocked build.
- `crates/core/src/lib.rs`: `pub mod home;`.
- `crates/core/src/home.rs` (new): home dir resolver, registry, token, `app.json` port, with unit tests.
- `crates/core/src/telemetry.rs`: `query`/`usage` over `&[home::Root]`, `root=` validation, `repo`/`skipped`, k-way merge; `usage_report` through `usage_one`.
- `crates/cli/src/main.rs`: install registers (validate first); `monitor` becomes an alias of serve; help text.
- `crates/cli/Cargo.toml`: `[[test]] registry`.
- `crates/app/src/main.rs`: `serve` with no root; `token show|rotate`; USAGE.
- `crates/app/src/monitor/mod.rs`: `run(port)` with home, fixed token, port precedence, bind error, unregistered hint.
- `crates/app/src/monitor/http.rs`: `Ctx{home,port}`, per-request token and registry reads, `/monitor` and `/settings` pages, settings GET/PUT, body reading, method table with `Allow`, 413/415, tests.
- `crates/app/src/monitor/assets/index.html`: top bar, nav, Repo select, views, Repo `<th>`s, settings view, no sidebar.
- `crates/app/src/monitor/assets/app.js`: Repo filter and keys, 401 message, nav, settings actions, rotate, no sidebar.
- `crates/app/src/monitor/assets/app.css`: only if a new utility class is needed (rebuilt with Tailwind CLI 4.3.5 per README).
- `crates/app/tests/serve.rs` (new): spawn tests for `dtech-aidlc-app`.
- `tests/common/mod.rs`: `DTECH_AIDLC_HOME` on `cli()`/`mcp()`, `test_home`, `one`, and the `query`/`usage` wrappers.
- `tests/registry.rs` (new): install registration, invalid registry, no home, monitor alias.
- `tests/telemetry.rs`: wrappers, `DTECH_AIDLC_HOME` on spawns, multi-root tests.
- `tests/session_usage.rs`: wrappers, `DTECH_AIDLC_HOME` on spawn.
- `CHANGELOG.md`, `README.md`, `docs/cheatsheet.md`, `docs/runbook.md`: 2.14.0 docs.

## Risks

**What could break**

- **The security of the monitor (step 8, riskiest).** This is the first request body and the first file writes on a server that was GET-only. A slip in the method table could make GET rows accept bodies, or PUT skip the Origin or Content-Type check. Mitigation: test-first route-table rows for every rejection (AC14), all existing rows kept with their old statuses, the `Allow` header asserted, body read bounded at 4 KiB within the existing 5 s head deadline, `Transfer-Encoding` refused, exact key sets, and `ct_eq` for the rotate confirmation. The spec flags this for human security review.
- **The token leaking.** The token now lives for a long time. Leak paths: a new GET response, HTML, the hint line, or `#msg`. Mitigation: AC17 (stderr and page bodies), `token_only_in_rotate_response`, and the `token_stays_in_the_header` allow-list. File `0600`, dir `0700` (Unix only; Windows relies on the profile ACL).
- **Tests writing the real home.** Step 3 runs before step 4 for this reason. Any later spawn helper that forgets `DTECH_AIDLC_HOME` is caught by AC24 in the Test stage. `cargo test` on a developer machine before step 3 lands never writes the home, because nothing writes it yet.
- **Existing telemetry assertions.** Rows gain `repo` and responses gain `skipped`. The common wrappers strip both, after asserting them, so the old tests stay unchanged in substance. Merge order inside one root is preserved by the k-way merge.
- **Windows CI.** `/tmp/x` is not absolute there (AC1 uses `temp_dir()`). The `0600`/`0700` checks are `#[cfg(unix)]`. `HOME` may be unset, so `USERPROFILE` is the fallback. `rename` over an existing `token` works on Windows with `std::fs::rename`.
- **Port 7420 in use, or flaky port tests.** Spawn tests pick a free port by binding `:0` and releasing it. There is a small race; a failure shows up as the clear "cannot bind" error, not a hang. Child processes are killed by a `Drop` guard so a failing assert leaves no orphan.
- **Behaviour change for users.** `dtech-aidlc monitor` now needs registered repos, and `install` now writes outside the repo and fails without a resolvable home. CHANGELOG and docs say so. The startup hint covers the unregistered case.
- **`app.css` drift.** If new utility classes are used without a rebuild, the layout silently lacks them. Mitigation: grep each new class in `app.css`, and rebuild if one is missing.

**Rejected options**

- A plain stable sort by `ts` for the merge: it reorders legacy rows inside one root. Replaced by a k-way merge.
- Doing body validation in `process` instead of `route`: unit tests drive `route` directly, so one place for the rules keeps the tests honest.
- A warn-and-continue `install` when no home resolves (review note 3): out of spec (the spec says install fails). We keep the failure, but move the home and registry checks **before** `install::install` so a failure leaves the repo untouched.
- `sessionStorage` for the token (plan text): rejected in the spec. The token stays in the fragment and a JS variable.
- A lock file for `registry.json`: YAGNI, noted with a `ponytail:` comment.
- Folding the binaries (step 7) into step 6: too large for one reviewable commit.

**Deviations from spec.md needing acceptance**

1. The `token_stays_in_the_header` allow-list adds the `$('rotate-new').value = body.token;` line (reviewer note 1), the `$('token-masked').textContent = a.token_masked;` line and the `const SIGNIN = ...` line. These are required by the spec's own `#token-masked` id and 401 text, which contain the whole word `token`. None of them carry a token value.
2. `effective_port(Some(flag), home)` does not read `app.json`, so `--port` also wins over an invalid `app.json`. This is a literal reading of AC16's "regardless". `serve` without `--port` still fails at startup on an invalid `app.json`.

## Proof

- Step 1: `cargo build --workspace --locked` exits 0. `Cargo.lock` diff is only the three crate versions.
- Step 2: `cargo test -p dtech-aidlc-core --locked home::` covers `dir_from_rules` (AC1), `names_are_unique_and_stable` (AC4), `invalid_registry_is_an_error_and_untouched`, `remove_missing_rules`, `token_is_0600_reused_and_rotates` (AC10) and `port_precedence` (AC16a). Written before the implementation.
- Step 3: `cargo test --workspace --locked` passes. The `DTECH_AIDLC_HOME` grep shows every spawn site.
- Step 4: `cargo test --locked -p dtech-aidlc --test registry --test e2e --test install` covers AC2, AC3 and the no-home case.
- Step 5: `cargo test --locked -p dtech-aidlc-core` plus `cargo test --locked -p dtech-aidlc --test telemetry --test session_usage` cover AC6, AC7 and the existing cases (AC26).
- Step 6: `cargo test --locked -p dtech-aidlc-app` covers AC5 (events/usage), AC8, AC9, AC12 (CLI half) and the 503 cases. The AC23 greps give one bind on `127.0.0.1` and no `0.0.0.0`/`::`.
- Step 7: `cargo test --locked -p dtech-aidlc-app --test serve` covers AC11, AC16b, AC17 and the startup errors. `cargo test --locked -p dtech-aidlc --test registry` covers AC18.
- Step 8: `cargo test --locked -p dtech-aidlc-app http::` covers AC12 (PUT half), AC13, AC14, AC15, AC5 (registry) and the token-only-in-rotate check. Written before the implementation.
- Step 9: `cargo test --locked -p dtech-aidlc-app http::` covers AC19, AC20, AC21, AC22 and AC26 (`intents_table_shows_usage`, `chart_js_is_served`, `assets_are_csp_safe`). The manual browser check of AC20/AC26 is done in the Test stage against a temp `DTECH_AIDLC_HOME`.
- Step 10 and final gate (AC25):
  - `cargo test --workspace --locked` exits 0.
  - `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0.
  - `grep -n '^version = "2.14.0"' Cargo.toml` and `grep -n "2.14.0" CHANGELOG.md` match.
  - `grep -ln "DTECH_AIDLC_HOME" README.md docs/cheatsheet.md docs/runbook.md` lists all three.
- AC24 (real home unchanged) is the spec's shell check, run once in the Test stage with no other dtech-aidlc process using the real home. Also `grep -n "DTECH_AIDLC_HOME" tests/common/mod.rs crates/app/tests/serve.rs tests/registry.rs`.
