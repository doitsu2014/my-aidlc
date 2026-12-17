# Intent: v3 P1, machine-wide registry and one monitor in `dtech-aidlc-app serve`

## Problem

Plan `docs/plans/v3-core-app-hub/v3-core-app-hub.md` (status "ready", decided 2026-12-16), phase "P1: Mode 1 + monitor chung cho cả máy" ("one monitor for the whole machine"). The plan's Mode 1 says: "Monitor/telemetry dùng chung cho cả máy: một `dtech-aidlc-app serve` xem được mọi repo đã cài" ("one `dtech-aidlc-app serve` sees every installed repo").

What the code does today, after P0 (parent intent `hay-implement-users-ductranhuu-workspace`, version 2.13.0):

- Telemetry is stored per repo in `.dtech-aidlc/telemetry/telemetry.db` (`crates/core/src/store.rs`, `db_path`, `open_existing`). No state is shared across the machine ("Chưa có chỗ lưu state chung cho cả máy").
- `dtech-aidlc-app serve` reads only the current directory: `monitor::run(Path::new("."), port)` in `crates/app/src/main.rs`. To see another repo you have to start another monitor in that repo.
- `telemetry::query(root: &Path, ..)` and `telemetry::usage(root: &Path, ..)` (`crates/core/src/telemetry.rs:42,93`) take one root.
- The access token is new on every run: 16 bytes from `util::os_random`, printed as `http://127.0.0.1:{port}/#token=...` (`crates/app/src/monitor/mod.rs:19-27`). Each restart needs a new link.
- Security we must keep: bind to `127.0.0.1` only, bearer token, Host/Origin checks, strict query validation (unknown params and `../` get 400), and the `token_stays_in_the_header` test (`crates/app/src/monitor/http.rs:508`).

What P1 asks for (plan, P1, "Monitor trong app" and the Mode 1 parts of "Settings"):

- `~/.dtech-aidlc/registry.json` shaped as `{"roots": [{"path", "name"}]}`. `dtech-aidlc install` adds its root and skips it if already there. A root that no longer exists shows as "missing", with no error.
- `app serve` reads the registry and opens each root's `telemetry.db` with `store::open_existing`. **No central DB and no migration.** `telemetry::query`/`usage` take a list of roots.
- `/monitor` is today's monitor UI, all of it kept: stat tiles, charts, agents/intents/sessions/events tables, timeline, auto refresh, theme, timezone. Add a **Repo** filter ("All repos" or one root) and a **Repo** column in the intents and events tables when the filter is "All repos". `/api/events` and `/api/usage` accept `root=<name>`, validated like the other params.
- A fixed token in `~/.dtech-aidlc/token` (mode `0600`), created once with `os_random`, plus `dtech-aidlc-app token show|rotate`.
- A top horizontal menu (no sidebar). In Mode 1 it shows Monitor and Settings; Board is hidden. `/settings` holds only the Mode 1 groups: Access (token shown masked, copy, rotate after re-entering the current token; port saved to `~/.dtech-aidlc/app.json`, applied on restart) and Registry (list roots, remove "missing" ones).

Open questions for Design (not answered here):

1. **Home override for tests.** Which env var moves `~/.dtech-aidlc` (for example `DTECH_AIDLC_HOME`)? Does it apply to the CLI, the app and the tests alike?
2. **Root `name`.** How is it derived (directory basename?), and what happens when two roots share a basename? `root=<name>` has to be unique and safe to put in a URL.
3. **Where serve runs.** Started inside a repo that is not registered, does `serve` also show that repo, or only the registry?
4. **`dtech-aidlc monitor`.** `crates/cli/src/main.rs:137` still runs `monitor::run(&root, ..)`. Does it become an alias for `app serve` with the registry, or stay single-repo?
5. **Registering existing repos.** Repos installed before P1 are not in the registry. Is re-running `install` enough, or do we need a separate register command?
6. **Token rotate on the web.** Rotating on `/settings` needs `PUT /api/settings/<group>`. Today the monitor is GET-only, and a POST gets 405. Does P1 add that write endpoint, guarded by bearer token and Origin, or does P1 ship rotate in the CLI only and show the token read-only on the web?
7. **Port precedence.** `--port` flag or `app.json` `port`, which wins? The plan's example default is `7420`. Today the default is a random port.

## Who

- A developer on one machine with several repos that have dtech-aidlc installed (Mode 1). Today they run one monitor per repo and paste a fresh token link after every restart.
- The maintainer of this repo, who needs P1 in place before P2 (hub) can build on the registry, the multi-root telemetry and the fixed token.

## Outcome

One long-running `dtech-aidlc-app serve` on `127.0.0.1` shows telemetry from every registered repo. You can filter by repo, and the link keeps working after a restart because the token is fixed. The security guarantees do not get weaker. Telemetry stays in each repo's own DB.

## Signals of success

1. **Registry is written by install and stays idempotent.** With the home override set to a temp dir, running `dtech-aidlc install` twice in the same repo leaves `registry.json` with exactly one entry `{"path": <abs path>, "name": <name>}` for that repo. Installing a second repo adds a second entry. Checked by an integration test.
2. **A missing root is not an error.** With a registry entry whose path has been deleted, `serve` starts, and the registry API and Repo filter list that root with status `missing`. `/api/events` and `/api/usage` for "All repos" return 200 with the other roots' data. Checked by a test.
3. **No central DB.** Each root is read through `store::open_existing(root)`, which never creates a DB. After serve queries a root that has no `telemetry.db`, no new file exists under that root or under the home dir. Checked by a test.
4. **Multi-root aggregation.** `telemetry::query` and `telemetry::usage` take a list of roots. A unit test with two temp roots, each holding known events, shows: the "All repos" result contains both roots' events and each row has its repo name; `root=<a>` returns only root a's events.
5. **`root` is validated.** `/api/events?root=../x`, `root=<name not in registry>`, and a repeated or empty `root` return 400. A valid name returns 200. These are added to the existing route test table in `crates/app/src/monitor/http.rs`, and the existing rows still pass.
6. **Fixed token.** The first `serve` (or `token show`) creates `~/.dtech-aidlc/token` with mode `0600` (test checks the permission bits on Unix). A second start reuses the same token. `token rotate` writes a different value, and after that the old token gets 401 while the new one gets 200.
7. **Security kept.** The listener binds only `127.0.0.1`. Requests with no token or a wrong token get 401. A bad Origin gets 403. A wrong Host is rejected. `token_stays_in_the_header` still passes, and the token appears in no served HTML, title, URL path or log line other than the one startup `#token=` line.
8. **UI.** `GET /monitor` serves the monitor page with a top horizontal nav holding Monitor and Settings, and no Board link. The page has a Repo selector with "All repos" plus one option per registered root. Checked by a route or asset test and by one manual look in a browser.
9. **Settings subset.** `/settings` shows the Access group (masked token, copy, rotate, port with a "restart required" note) and the Registry group (lists roots, can remove a `missing` root). It shows no GitHub, AI, Repos, Workflow or Hub-name groups. A test confirms that removing a root updates `registry.json`.
10. **Tests never touch the real home.** The location of the registry, token and `app.json` can be overridden (an env var), and every test that reads or writes them uses a temp dir. Running `cargo test --workspace` leaves the real `~/.dtech-aidlc/` unchanged (its existence and mtime are the same before and after).
11. **Green build.** `cargo test --workspace` and `cargo clippy --workspace` pass. Today's monitor features (tiles, charts, tables, timeline, auto refresh, theme, timezone) still work for a single repo.

## Out of scope

- **P2 / Mode 2 hub, a follow-up intent:** `dtech-aidlc init --hub`, tasks (`task.json`, `dtech-aidlc task ...`), `/board*` screens, approve/reject on the board, the `claude -p` runner and runner state, `repos.json` with GitHub repos, worktrees and per-repo PRs, GitHub auth, AI profiles, hub `config.json` settings (hub name, Workflow gates, Agents models), the settings audit log, the `/board/extensions` UI, and the Board ↔ Monitor links (Telemetry tab, usage per task).
- Deny rules for spawned sessions (`Read(~/.dtech-aidlc/token)`, `Bash(dtech-aidlc-app token:*)`). They only matter once the P2 runner exists.
- A central telemetry DB or any data migration.
- Binding outside localhost, network sharing, more than one token or user (plan, "Settings → Ngoài phạm vi").
- Removing the `dtech-aidlc-mcp` alias. P0 owns that timeline.
