# Plan: Central SQLite database for machine-local state

From: intent.md, spec.md (revision fnv1a64:498a0ac1b6f6d843:34297, approved). Code read at commit 042a427 on branch `docs/v4-ui-redesign`.

Conventions for every step:

- Layer: all logic stays in `crates/core` (`db` and `migrate` are adapters behind the existing use-case functions). `crates/cli` and `crates/web` change only at call sites and in tests. No port trait: one store, and tests use real SQLite (clean-architecture, scaled down as the spec says).
- Errors stay `String` and `(u16, code)`. No `unwrap`/`expect` outside tests, except the existing `expect("json")` on `serde_json::to_string_pretty`.
- Each step ends with: `cargo fmt --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and the narrowest `cargo test` named in the step, then one commit `central-sqlite-database-for-machine-loca: step N <title>`.
- Each step that moves a store also moves its importer into `migrate` and rewrites every existing test that reads that old file, so every commit stays green.
- Two rules that every DB step follows:
  - **(T1) No nested connections inside a write transaction.** While a connection holds an `IMMEDIATE` transaction, the same thread never calls a function that opens another connection (`audit::record`, `db::open`, `telemetry::record`). A nested call would wait on its own lock until the busy timeout ran out. `remove_missing` and `set_port` commit first and audit after. `migrate` writes its own audit rows with SQL on the transaction it already holds.
  - **(T2) The process open mutex is never re-entered.** `db::open` holds `OPEN_LOCK` (it replaces `store::write_lock`) for the whole of steps 1–7. Nothing inside `migrate` calls `db::open`.
- Test home split. In-process code uses `db::open_default()`, which is `target/test-home` in tests. Spawned binaries use the `DTECH_AIDLC_HOME` the test passes them. A test that reads root-scoped data written by a child must read the child's database through the test helpers (`common::db_json` and `common::audit_lines` from step 1, `common::query_home` and `common::usage_home` from step 7). It must never read it through the in-process API.

## Steps

1. **Test home isolation and helpers (R10). Layer: test infra, `.cargo`.**
   - `.cargo/config.toml` `[env]`: add `DTECH_AIDLC_HOME = { value = "target/test-home", relative = true, force = true }`.
   - Uniquify every unit-test temp root helper that today uses only the pid. Rows keyed by a temp path now outlive the run in `target/test-home`, so a reused pid would see stale tasks or runner rows. Append `now_ms` and an `AtomicUsize` counter, as `tests/common::tmp` already does. Helpers:
     - `tmp(name)` in `home.rs:377`, `audit.rs:74`, `task.rs:242`, `intent.rs:1505`, `ai.rs:564`, `repos.rs:512`, `hub.rs:159`, `extension.rs:890`, `config.rs:347`, `spawn.rs:290`, `keychain.rs:297`, `worktree.rs:280` (`pub(crate)`).
     - `runner.rs:332` `hub(name)` (folder `dtech-aidlc-runner-{name}-{pid}`). Its hub's `runner` and `tasks` rows persist after step 5, so it needs the same change.
     - `github.rs:748` `fake_gh(name)` (folder `dtech-aidlc-github-{name}-{pid}`). It needs the change: `repos.rs:805` and `pr_status.rs:249` build a hub at `<dir>/hub`, whose hub audit rows persist after step 3.
     - No change for: the `outside` folders in `extension.rs:933/975/1023` (never a db key), `session_usage.rs:854` and `http.rs:1282` `fixture` (they already add `now_ms`), and `tests/common::tmp` (already unique).
   - `tests/common/mod.rs`: add these helpers.
     - `db_json(home, sql, args) -> Vec<Value>` (rusqlite on `<home>/dtech-aidlc.db`; parses column 0 as JSON).
     - `audit_lines(home, scope_key, log) -> Vec<Value>`, oldest first.

     `rusqlite` is already a dev-dependency of `crates/cli`. Both helpers use plain rusqlite and the file name, so they compile before `db` exists. `query_home`/`usage_home` need `query_with`, so step 7 adds them.
   - Test: `cargo test --locked --workspace --no-fail-fast` stays green. Run the AC16 command and see `$H/.dtech-aidlc` absent.

2. **`db` module, machine migration, registry and port (R1, R2 registry/app/machine audit, R5 machine, R6 machine, R7 registry). Layer: core adapter + core `home`/`audit`. TEST-FIRST (migration and lock gap).**
   - First write the failing tests in the new `tests/central_db.rs`, plus this entry in `crates/cli/Cargo.toml`, in the same form as the others:
     ```toml
     [[test]]
     name = "central_db"
     path = "../../tests/central_db.rs"
     ```
     The tests:
     - The child-process harness. `#[test] fn child()` returns at once unless `CENTRAL_DB_CHILD` is set. When it is set, it runs one op from `CENTRAL_DB_ARGS` (JSON). Before the op it waits for a `go` barrier file, so all children start together. It prints JSON results and its elapsed ms to stdout.
     - The parent spawns `std::env::current_exe()` with `child --exact --nocapture --test-threads=1`, and with `DTECH_AIDLC_HOME`, `HOME` and `DTECH_AIDLC_FAKE_KEYCHAIN` set explicitly. Each child writes a `ready-<i>` file. Once all of them exist, the parent creates `go`.
     - Ops: `register`, `runner_bump`, `record_test`, `task_new`, `record_event`, and `dump`. `dump` prints `home::roots`, `runner::view`, `ai::status`, `task::list`, `extension::listing` audit, and `audit::tail`, read through the public APIs under the child's home.
     - Tests for **AC1**, **AC2**, **AC3**, **AC7** (both `registry.json` and `app.json`) and **AC9** (8 children × `home::register`, 20 rounds inside the test, as the existing "20 rounds" tests do). AC9 and AC3 fail on the old code.
   - `crates/core/src/db.rs` (new): `FILE`, `path(home)`, `key(root)` (canonical path, else the path as given, `to_string_lossy`) and `SCHEMA` (the spec table set, `PRAGMA user_version = 1`).
     - `SCHEMA` uses `CREATE TABLE IF NOT EXISTS` / `CREATE INDEX IF NOT EXISTS` for every object, so running it again is a no-op.
     - `open(home)` does these steps, in this order:
       1. `home::ensure_dir`.
       2. Refuse a symlinked db file. The error names the full path.
       3. `Connection::open`, then `set_permissions(0o600)` on Unix. SQLite gives the `-wal` and `-shm` files the same mode.
       4. `busy_timeout(5 s)`.
       5. `PRAGMA journal_mode=WAL`, then `execute_batch(SCHEMA)` in its own short IMMEDIATE transaction, committed before step 6. The schema is created **before** the migration transaction. So after a rolled-back migration the tables exist and `roots` is empty (AC7 as written), and the step 6 read of `meta.machine_imported` never meets a missing table. No missing-table check is needed.
       6. If `meta.machine_imported` is absent: in an IMMEDIATE transaction, re-check the marker, run `migrate::machine`, insert the marker, commit, then rename the returned files. An `Err` rolls back only the imported rows and the marker. The empty tables stay.
       7. `migrate::pending_roots(&mut conn)`.

       All seven run under `static OPEN_LOCK: Mutex<()>`, moved from `store::write_lock`.
     - `open_default()` is `open(&home::dir()?)`.
     - `lib.rs`: `pub mod db; mod migrate;`.
   - `crates/core/src/migrate.rs` (new): `machine(home, &Transaction) -> Result<Vec<PathBuf>, String>`.
     - It parses `registry.json` with the exact rules now in `home::roots`, moved here: object, `roots` array, non-empty `path`/`name`, `valid_id`, no duplicate name or path, `kind` absent/`repo`/`hub`. It parses `app.json` with the rules now in `saved_port`.
     - It inserts the roots in file order, the port (`app(key='port')`), and every valid line of `<home>/settings-audit.jsonl` as `audit(scope='machine', log='settings', json)`.
     - It returns the existing files to rename. Every error is `"<full path>: …"`, and the caller rolls back.
     - `pub(crate) fn pending_roots(_conn: &mut Connection) -> Result<(), String> { Ok(()) }` is added here as a no-op stub, so `db::open` compiles and step 2 is green. Step 3 replaces the body.
   - `crates/core/src/home.rs`:
     - `roots` is `SELECT … FROM roots ORDER BY id`.
     - `register` runs in one IMMEDIATE transaction: same canonical path → the existing row; hub-on-repo → error; name suffixing → insert.
     - `remove_missing` runs its transaction (DELETE), commits, and then calls `audit::record` (T1).
     - `saved_port` reads `app`. `set_port` does an upsert or delete, commits, then audits.
     - Remove `registry_path`, `write_roots`, `app_path` and the `ponytail: last-write-wins` comment. `ensure_dir` becomes `pub(crate)`.
     - Update the module doc (lines 1–3).
   - `crates/core/src/audit.rs`: `record(Scope::Machine(home), …)` inserts rows through `db::open(home)` in one IMMEDIATE transaction. A failure prints `audit: append failed for <group>` as today. `Scope::Hub` stays on the file until step 3.
   - Rewrite these existing tests.
     - `home.rs` unit tests:
       - `names_are_unique_and_stable` and `hub_on_a_repo_path_fails` compare `roots()` before and after, not file bytes.
       - `invalid_registry_is_an_error_and_untouched`, `bad_kind_is_an_error`, `p1_registry_loads_as_repos_and_round_trips` and `port_precedence` use a fresh home per case, because each case is now a first-open migration.
       - `hub_entry_writes_kind` asserts `roots()[0].hub`.
     - `audit.rs`: the machine-file reads use `audit::tail(Scope::Machine(&home), "settings", n)`, added here as a machine-only read and generalized in step 3. `record_unwritable_returns` makes `<t>/dtech-aidlc.db` a directory.
     - `tests/registry.rs`: `registry(home)` uses `home::roots(&home)` (explicit home, in-process). The byte comparison at lines 161/170 compares roots. Line 55 (`{"roots": 5}`) stays as it is and now proves AC7 on the CLI.
     - `tests/admin.rs:121` and `crates/web/tests/serve.rs` `hubs()`/`invalid_home_files_are_startup_errors` keep writing `registry.json`/`app.json` into a fresh home. They now exercise migration. No change unless the run shows one is needed.
     - `crates/web/src/monitor/http.rs` tests:
       - `reads_create_no_db_under_roots_or_home` asserts that no `.dtech-aidlc/telemetry` exists under the roots, and that the home holds only `token` and `dtech-aidlc.db*`.
       - `invalid_registry_or_token_is_503` replaces the garbage `registry.json` with a garbage `dtech-aidlc.db` (after removing `-wal`/`-shm`) → 503. It then deletes it → 200 with an empty registry.
       - `settings_put_writes_files` uses `home::saved_port` and `home::roots`.
       - `invalid_app_json_is_503` is unchanged: `fixture(&[])` creates no db, so this is a first-open migration.
       - Line 1798: `saved_port(&ctx.home) == None`.
       - Lines 2654/2675: machine audit through `audit::tail(Scope::Machine)`.
     - `tests/hub.rs:607` and `tests/parity.rs:464-476`: machine audit, registry and port through `audit::tail(Scope::Machine(&home))`, `home::roots`, `home::saved_port` (explicit home).
   - Test: `cargo test --locked -p dtech-aidlc-core home audit`, `cargo test --locked --test central_db`, `--test registry`, `-p dtech-aidlc-web`, then the workspace.

3. **Hub audits in the database and the per-root migration framework (R3 audits, R5 roots, R7 audit appends). Layer: core `audit`, `extension`, `migrate`.**
   - Test first:
     - `audit.rs` unit test `append_and_tail_newest_first`: 3 appends, then `tail(…, 2)` returns the last two, newest first.
     - In `central_db.rs`, the AC4 audit parts: a fixture hub with a 2-line `settings-audit.jsonl` and a 2-line `extensions-audit.jsonl`. The `dump` op shows both, and both `.migrated` files exist.
   - `migrate::pending_roots(&mut Connection)` (replaces the step 2 stub): for each `roots` row not in `imported_roots` whose folder exists, it opens its own IMMEDIATE transaction, re-checks, runs `root(tx, path)`, inserts `imported_roots(path, at)` and commits. After the commit it renames the files. A failed rename prints to stderr and is not fatal.
   - `root()` imports `<root>/.dtech-aidlc/settings-audit.jsonl` and `extensions-audit.jsonl` here, one row per valid line. Steps 4–7 each add one more importer.
   - The invalid-file report is `report_invalid(tx, path)`: stderr, plus a machine audit row inserted with SQL on `tx` (T1/T2). The row is `{group:"migration", key:<full path>, old:null, new:"invalid, kept", actor:"local", via:"migration", at}`.
   - `audit.rs`:
     - `record` for `Scope::Hub(hub)` inserts `audit(scope=db::key(hub), log='settings')` through `db::open_default()`.
     - New `pub fn append(scope, log, line: &Value)` and `pub fn tail(scope, log, n) -> Vec<Value>` (`ORDER BY id DESC LIMIT n`; a db error returns `[]`).
     - Update the module doc.
   - `extension.rs`: `save_hub` appends through `audit::append(Scope::Hub(hub), "extensions", &line)`, keeping today's stderr message on failure. `audit_tail` becomes `audit::tail(Scope::Hub(hub), "extensions", 50)`. Remove the `AUDIT` const. `EXT_LOCK` stays.
   - `hub.rs:3` doc comment (reviewer nit): "recorded in the machine database (`audit::record`)".
   - Rewrite these existing tests.
     - `audit.rs` `every_setter_audits_once` and `no_op_write_adds_no_line` read through `tail`. The secret check byte-searches `fx.home`'s `dtech-aidlc.db*` (machine rows) and asserts that no hub or extensions audit row returned by `tail` contains a secret. It does not byte-search the shared test db, because other tests write to it.
     - `repos.rs:815` (reviewer nit): count with `audit::tail(Scope::Hub(&hub), "settings", 1000).len()`.
     - `github.rs:1152/1181`, `device_login.rs:307/330`: `tail` (empty instead of "file absent").
     - `extension.rs:966/999`: no extensions audit row for the hub, and no new file outside.
     - `http.rs` 2415, 2678, 4680, 4881, 5060, 5896: `audit::tail(Scope::Hub(..), "settings"|"extensions", 1000)`, reversed where the test expects file order.
     - `tests/parity.rs` 91/297/401/571 and `tests/admin.rs` 180/321/430: these read a child's hub audit, so they use `common::audit_lines(&home, &db::key(&hub), "settings"|"extensions")`.
     - `tests/hub.rs:596-621`: the board line count goes through `audit_lines`. The "failing append" case installs `CREATE TRIGGER fail BEFORE INSERT ON audit BEGIN SELECT RAISE(ABORT,'x'); END` on the server's home db with rusqlite, in place of turning the file into a directory. It still expects `audit: append failed for general` and no values on stderr.
   - Test: `cargo test --locked -p dtech-aidlc-core audit extension repos github device_login`, `--test central_db`, `--test parity`, `--test admin`, `--test hub`, `-p dtech-aidlc-web`.

4. **Tasks in the database (R3 tasks, R5, R6 hub file, R7 task ids). Layer: core `task`, `migrate`. TEST-FIRST.**
   - Test first, in `central_db.rs`:
     - **AC11 task part**: 4 children × `task::new` × 10 on one hub, 20 rounds; `task list` shows `t-0001`…`t-0040`. The old `create_dir` allocation may already pass this; the test guards the new code.
     - **AC8**: one valid and one `not json` `task.json`. The valid task is listed. stderr and the `migration` audit row name the full path. The bad file is byte-identical under `tasks.migrated/`.
     - **AC4 task part**: 2 tasks → `task list --json` equals the fixture.
     - **AC6 task part**: a new `tasks/t-0099/task.json` written after migration is ignored.
     - **AC18**: delete the hub folder, run `registry remove`, and the `tasks` row count for that hub is still 2. Re-create the folder, run `init --hub`, and `task list` shows both tasks.
   - `task.rs`:
     - `load` reads the `tasks` row: missing → 404 as today; a non-object → 500 `task {id} is not a valid task`.
     - `write` is an upsert written as `INSERT … ON CONFLICT(hub, id) DO UPDATE SET n = excluded.n, json = excluded.json`. It is not `INSERT OR REPLACE`: the AC19 test in step 5 relies on the update path firing `UPDATE` triggers, and REPLACE deletes and inserts instead.
     - `new` checks the hints, then in one IMMEDIATE transaction runs `SELECT COALESCE(MAX(n),0)+1 … WHERE hub=?` and inserts `t-{n:04}`.
     - `list` is `ORDER BY n IS NULL, n, id`.
     - Remove `tasks_dir` and `file`. Update the module doc.
   - `migrate::root` imports `tasks/*/task.json`. The id is the folder name and `n` is `number(id)`, so `number` becomes `pub(crate)`. Invalid files go to `report_invalid`. Rename `tasks/` → `tasks.migrated/`.
   - Rewrite these existing tests.
     - `task.rs` `next_id_skips_existing`: write the `t-0007` row with `write`, and assert `t-0009` is not listed.
     - `tests/hub.rs:170` `task_file`: `common::db_json(test_home(root), "SELECT json FROM tasks WHERE hub=?1 AND id=?2", …)`.
   - Test: `cargo test --locked -p dtech-aidlc-core task`, `--test central_db`, `--test hub`.

5. **Runner state in the database (R3 runner, R7 runner updates, BR-HUB-09). Layer: core `runner`, `task`, `migrate`. TEST-FIRST.**
   - Test first:
     - `central_db.rs` **AC10**: 4 children × 25 `runner::update(|r| r.spawns += 1)`, 20 rounds, then `spawns == 100`. This is red on the old per-process `LOCK`.
     - `task.rs` unit test **AC19** `add_intent_rollback_forgets_runner_state`: `add_intent_with` with an enqueue that succeeds and a task write that fails. Then the intent folder is gone and `runner::load` returns `Ok(None)`.
       - Arrange: `root = tmp("rollback-runner")`, `new(&root, "a", "", vec![])`. Open a direct connection with `db::open_default()` and install a trigger scoped to this test's hub, because `target/test-home` is shared: `CREATE TRIGGER fail_task_write_<pid>_<now_ms> BEFORE UPDATE ON tasks WHEN OLD.hub = '<db::key(&root)>' BEGIN SELECT RAISE(ABORT, 'injected'); END` (single quotes in the key doubled).
       - Act: `add_intent_with(&root, "cli", "t-0001", "one", None, runner::enqueue)`. The real enqueue writes the `runner` row. The task row already exists (loaded at `task.rs:161`), so `write` (`task.rs:186`) takes the `ON CONFLICT DO UPDATE` path, and the trigger aborts it. Then drop the trigger on the same connection, before any assert.
       - Assert: the call returns `Err((500, …))` naming `injected`; the intent folder count is unchanged; `runner::load(&root, "one")` is `Ok(None)`. The id is `"one"` because `intent::start_in_task` uses `util::slug(title)` and the fresh root has no other intent.
       - Why it can fail: deleting the task row would not work, because the upsert would recreate it. The trigger makes the write fail every time. Without the new `runner::forget` in the rollback, the `runner` row stays and the last assert fails. Check this red state first by running the test before adding `forget`.
       - `sqlite3` check done while planning: `INSERT … ON CONFLICT DO UPDATE` fires a `BEFORE UPDATE` trigger, and `RAISE(ABORT)` fails the statement.
     - **AC4 runner part**: `intents/x/runner.json` (blocked, with an `ai` record) → `runner::view(hub,"x")` equals the fixture.
   - `runner.rs`:
     - `load` is `SELECT json FROM runner WHERE hub=key AND intent=id`, then `Run::from_json`. `from_json` is unchanged, as the spec says.
     - `update` opens with `db::open_default()` and runs `load_in(&tx) → f → write-if-changed` inside `transaction_with_behavior(Immediate)`. The closure must not open the database (T1); today's closures in `runner_loop` are pure.
     - `all` is `SELECT intent, json … ORDER BY intent`, filtered by `exists` (state.json).
     - New `pub fn forget(hub, id)`.
     - Remove `file`, `static LOCK` and its ponytail comment. Error strings say "runner state" in place of the file name. Update the module doc.
   - `task.rs` `add_intent_with` rollback also calls `runner::forget(root, &id)`.
   - `migrate::root` imports `intents/*/runner.json`. A file `Run::from_json` rejects goes to `report_invalid`. Rename each to `runner.json.migrated`.
   - Rewrite these existing tests.
     - `intent.rs:2305`: `runner::load(&hub,"x")?.to_json()` does not contain `extensions`.
     - `tests/hub.rs:665/680`: `db_json` on the `runner` table (row present: queued/plan/0; row absent for B).
     - `tests/runner.rs:981-1014` `awaiting_is_stable`: assert that the whole `Run` is equal across the 6 ticks. The inode/mtime check goes away; see Risks.
     - `crates/web/src/app/board.rs:872` doc comment: "runner state `ai`".
   - Test: `cargo test --locked -p dtech-aidlc-core runner task intent`, `--test central_db`, `--test runner`, `--test hub`.

6. **AI test results in the database (R3 ai-tests, R7 ai writes). Layer: core `ai`, `runner_loop`, `migrate`. TEST-FIRST.**
   - Test first:
     - `central_db.rs` **AC11 ai part**: 4 children × `ai::record_test(hub, "p<i>", …)`, 20 rounds. `ai::status` shows `last_test` for all 4.
     - **AC4 ai part**: `ai-tests.json` with 2 profiles → `last_test` equals the fixture.
   - `ai.rs`:
     - New `pub fn record_test(hub, profile, v) -> Result<(), String>`, a single `INSERT OR REPLACE INTO ai_tests`.
     - `status` builds `last_test` from `SELECT profile, json … WHERE hub=?`. A db error reads as `null`, as a bad file does today.
   - `runner_loop.rs`: `ai_test_inner` calls `ai::record_test(hub, profile, &json!({"at":…, "results":[…]}))`. Remove `AI_TESTS` and its ponytail comment. Update the doc on line 653.
   - `migrate::root` imports `ai-tests.json`, one row per profile key. A non-object goes to `report_invalid`. Rename the file.
   - Rewrite these existing tests.
     - `ai.rs:1001`: `record_test(&root, "machine", …)`.
     - `tests/runner.rs:1403` and `1686-1701`: read `ai::status(&fx.hub, …)["profiles"][*].last_test`. These runs are in-process.
   - Test: `cargo test --locked -p dtech-aidlc-core ai runner_loop`, `--test central_db`, `--test runner`. Then run AC17's grep, which must print nothing.

7. **Telemetry in the database (R4, Q6, Q7). Layer: core `store`, `telemetry`, `migrate`; cli `collect_session`. TEST-FIRST (concurrency).**
   - Test first, in `central_db.rs`:
     - **AC12**: 8 children × 100 `store::record_event(home, root_i, …)` on 8 roots. Then `events` holds 800 rows (`db::open(home)` + `query_with` per root), and every child reports under 5 s from `go`.
     - **AC5**: a repo `telemetry.db` (E1/U1), a hub `telemetry.db` (E2/U2) and a third repo with only `events-2026-01-01.jsonl` (E3). Before the first command, compute the expected counts and the token sums per (repo, owner) with rusqlite from the fixtures. Then compare event counts per repo, the per-root id order, the sums and turns, and the `telemetry.migrated/` folders.
     - **AC13**: with `DTECH_AIDLC_TELEMETRY=off`, `start "x"` and `telemetry collect-session --hook` (valid envelope) leave the `events` and `usage_turns` counts unchanged, and `monitor --json` exits 0.
   - `store.rs`:
     - Keep `insert_event` with a `root` parameter, `record_event(home, root, event)` and `record_session(home, root, event, session, rows)`. Each one does `db::open(home)`, then `busy_timeout(2 s)`, then one IMMEDIATE transaction. Every row carries `root = db::key(root)`, and `DELETE FROM usage_turns WHERE root=? AND session_id=?`.
     - Delete `SCHEMA`, `open`, `open_existing`, `check_links`, `legacy_files`, `import_legacy`, `db_path` and `write_lock`. `legacy_files`/`import_legacy` move to `migrate`. No `.gitignore` is created any more.
     - Update the module doc.
   - `telemetry.rs`:
     - `record` keeps its early return, then calls `store::record_event(&home::dir()?, …)` (errors ignored).
     - `query`/`usage` open `db::open_default()` (failure → `(503, "store_unavailable")`) and delegate to the new `pub fn query_with(&Connection, roots, q)` and `usage_with(&Connection, roots, q)`.
     - `query_one`/`usage_one` take the connection and add `root = ?` to every SQL. `per_root` keeps "missing → skipped".
     - `usage_report` uses `db::key(root)`.
     - Remove `dir()`. Update the module doc.
   - `migrate::root` imports `.dtech-aidlc/telemetry/telemetry.db`. It opens a separate read-only connection, because ATTACH is not allowed inside a transaction. It copies `events` in `id` order with `root` added, and copies `usage_turns`, then closes the source connection before the rename. If there is no `telemetry.db`, it imports `events-*.jsonl` (today's rules, symlinks skipped). An unreadable db goes to `report_invalid`. Rename `telemetry/` → `telemetry.migrated/`.
   - `crates/cli/src/main.rs` `collect_session`: `record_session(&home::dir()?, &root, …)`.
   - Rewrite these existing tests.
     - `tests/common/mod.rs` (spec file table: `query`, `usage`). Today `common::query`/`common::usage` (lines 160-166) call `telemetry::query`/`usage` in-process. After this step that reads `target/test-home`, while spawned children write to `test_home(root)`. So:
       - They are **replaced** by `query_home(home, root, q)` and `usage_home(home, root, q)`. These keep the `strip` wrapper and call `telemetry::query_with`/`usage_with` on `db::open(home)`.
       - The old `query`/`usage` are deleted, so the compiler lists every call site (24 call lines: 22 in `tests/telemetry.rs` (two of them inside the `events` and `owner_usage` helpers, which more tests call), 2 in `tests/session_usage.rs`; no other test file uses them). Each call site names the home its data was written to:
         - **Child home `test_home(root)`**, for data written by a spawned binary:
           - `tests/session_usage.rs`: `Synthetic::events` (line 97) and line 302. Every write in this file is a spawned `collect-session`.
           - `tests/telemetry.rs` `missing_intent_records_no_event` (751-770): `events` reads `test_home(&root)`. The in-process `start` event goes to `target/test-home`, so `n` is 0 and only the CLI `reject` adds one. The assertions stay as they are.
           - `tests/telemetry.rs` `usage_report_matches_api_and_sql` (516-596): the child's `usage` reads `test_home(&root)`, so everything it compares must be there. `put_usage` writes there. The failing `intent::approve` at line 522 becomes `cli(&root, &["approve", &id, "plan"])`, asserted to fail, so its error event lands in the child home. `owner_usage` (554) and `query` (574) read `test_home(&root)`. The SQL sum (555) runs on that home's db with `AND root = db::key(root)`.
           - `tests/telemetry.rs` `usage_text_says_unknown_never_zero` (599-628): `put_usage` writes to `test_home(&root)`. Nothing else reads.
         - **In-process home `home::dir().unwrap()`** (`target/test-home`), for data written in-process: the `events` helper calls at lines 26 and 317, `query_reads_sqlite_and_keeps_contract` (167-193), `a_fresh_folder_reads_empty_and_creates_nothing` (225), `query_filters_by_trace_and_limits` (294/296), `usage_query_keeps_the_guards` (499/502), and `owner_usage` (404) in `unknown_stays_unknown` and `partial_status_for_mixed_rows`.
         - **Own temp home**: `session_filters_preserve_snapshots_legacy_order_and_limits` (90-145) writes legacy `events-*.jsonl` and relied on the import at first read. It now registers the root in a fresh temp home `h` (`home::register(&h, &root, …)`). Then `db::open(&h)` imports the root, and its 8 calls use `query_home(&h, &root, …)`.
       - The helpers `events(root)`, `owner_usage(root, …)` and `put_usage(root, …)` in `tests/telemetry.rs` take the home as their first argument. `put_usage` inserts through `db::open(home)` with `root = db::key(root)`. The two-root tests (684-731) pass `home::dir().unwrap()`, because they read with the in-process `telemetry::usage`.
     - `tests/telemetry.rs`:
       - Line 46: assert "titles and notes never reach telemetry" on the event JSON returned for the root, not on raw db bytes, because other tests write titles to the shared db.
       - The `.gitignore` check is deleted.
       - `writer_rejects_symlink_destinations…` is replaced by AC2.
       - `a_fresh_folder_reads_empty_and_creates_nothing` asserts that the root has no `.dtech-aidlc/telemetry`.
       - `telemetry_off_creates_no_folder` asserts no rows.
       - `concurrent_writers_do_not_lose_events` writes in-process threads to the default db.
       - `store_failures_never_fail_a_stage_command` makes the child home's `dtech-aidlc.db` a directory.
       - `legacy_jsonl_is_imported_once_and_kept` becomes a migration test on a registered root in a temp home: imported once, renamed `.migrated`.
       - The `db()` helper (line 341) becomes `db(home)` on `db::path(home)`. Its queries (`writes_go_to_sqlite_not_jsonl`, `concurrent_writers_do_not_lose_events`, line 555) add `WHERE root = db::key(root)`. Lines 334-338 check the event JSON from `query_home`, as for line 46.
       - Line 652: `record_event(&home::dir().unwrap(), …)`.
     - `tests/session_usage.rs`:
       - Lines 332-340: store failure through a directory at `test_home(root)/dtech-aidlc.db`.
       - Lines 420/489: no `usage_turns` row for the root.
       - Line 569 `db()`: the child home db with `WHERE root=?`.
       - Lines 833/889: byte search of the child home's `dtech-aidlc.db*`. That home is unique per test.
     - `http.rs:1448` (legacy jsonl fixture): insert the same two event objects with `store::record_event(&home::dir().unwrap(), &root, …)`. `http.rs:1810`: the new signature with `home::dir()`.
   - Test: `cargo test --locked -p dtech-aidlc-core telemetry`, `--test central_db`, `--test telemetry`, `--test session_usage`, `-p dtech-aidlc-web`.

8. **Spawn deny rules (R9). Layer: core `spawn`. Can run in parallel with steps 3–7.**
   - In `settings_json`, drop `settings-audit.jsonl`, `intents/*/runner.json` and `extensions-audit.jsonl` from `state`, and push `format!("Edit(/{}/dtech-aidlc.db*)", home.display())`.
   - Test (**AC15**): update the `settings_denies` unit test. The deny list contains `Edit(//<home>/dtech-aidlc.db*)` and no `runner.json` or `-audit.jsonl` entry. Run `cargo test --locked -p dtech-aidlc-core spawn`.

9. **Out-of-scope files and cross-cutting acceptance tests (R8, R5, AC4/AC6/AC14 in full). Layer: tests.**
   - `central_db.rs`:
     - **AC4** with the full fixture in one home.
     - **AC6**: a second command leaves every table's row count unchanged. A new `registry.json` with a third root, plus `t-0099`, are both ignored.
     - **AC14**: hash `config.json`, `repos.json`, every `state.json`, the intent markdown, `agents/**` and `templates/**`. Run `start`, `report`, `approve`, `task new`, `intent run`, `ai set-key` (fake keychain, `sk-test-SECRET-5678`) and `github set-token` (`github_pat_TEST_SECRET_9877`). Then:
       - every path still exists, and the hash is unchanged where expected
       - there is no `tasks/` folder and no `runner.json`
       - `token` is 0600
       - neither secret is in the home's `dtech-aidlc.db`, `-wal` or `-shm`
   - `tests/runner.rs`: in an existing spawn test, add the AC14 runner part. After a fake session runs, `runs/<stage>-1.log` and `.dtech-aidlc/runner.lock` are files and no `runner.json` exists. A CLI-only test cannot start a session.
   - Test: `cargo test --locked --test central_db --test runner`.

10. **BRDs (R11). Layer: docs. Can run in parallel with steps 2–9.**
    - `docs/brd/03-monitor.md`:
      - §4: move "a central telemetry database" from Out to In.
      - BR-MON-02 becomes: "Read every registered root's telemetry from the machine database `~/.dtech-aidlc/dtech-aidlc.db`, rows keyed by root path; a missing root is skipped".
      - The §6 diagram shows one database node.
      - §9 Data: `events`/`usage_turns` keyed by `root` in `dtech-aidlc.db`.
      - The §12 risk about many databases is replaced by the one-file risk.
    - `02-machine-registry.md`: §1, the §6 diagram, §9, BR-REG-06 (an invalid `registry.json` stops the migration and names its path) and the §12 moved-root note (rows keyed by path, no relink yet).
    - `04-app-access-settings.md`: BR-ACC-10 and the §9 table.
    - `05-hub-tasks.md`: §9 "Stored at".
    - `06-board.md`: §9 runner state.
    - `08-runner.md`: §9 (runner state in the database; `runs/` and `runner.lock` stay files).
    - `11-ai-profiles.md`: the §6 label.
    - `12-extensions.md`: the Audit row.
    - `00-overview.md`: the Store node (line 70).
    - Proof: AC20's two greps.

11. **Architecture docs (R11). Layer: docs. Can run in parallel.**
    - `docs/architecture/02-state.md`: the machine home table, the hub tree, the Telemetry store, "Atomic writes and locks" and "Not locked".
    - `01-codebase.md`: module rows `db`, `migrate`, `store`.
    - `04-runner.md`: Persistence and AI test.
    - `06-security.md`: the deny list; the per-process lock gap is removed.
    - `README.md`: the diagram, the "Files are the database" principle and the gap row.
    - `05-apps.md:36`: `app.json` → the database. This file names an old file, so it falls under R11's "architecture docs that name the old files", although the spec's list omits it.
    - `docs/architecture/` was added on this branch (commit 042a427, before this intent). Editing it is intentional spec work for R11, not drift.

12. **CHANGELOG (R11, Q4). Layer: docs.** Add a `## Unreleased` section above 2.19.0. It names:
    - the one database `<home>/dtech-aidlc.db`, its 0600 mode and WAL
    - the one-time import and the `<name>.migrated` / `tasks.migrated/` / `telemetry.migrated/` renames (never deleted)
    - "stop `dtech-aidlc-web` and `hub run` before upgrading"
    - that invalid `registry.json`/`app.json` now block every command until fixed
    - a git-tracked `tasks/` or audit file showing as renamed
    - that moved hubs lose their tasks and runner state in the view until a relink exists
    - the backup advice: copy the file while no process runs
    - the rollback: stop every process, delete `dtech-aidlc.db*`, rename the `.migrated` files back, and lose the changes made since
    - the new `Edit` deny rule, and that a db open failure is now 503 `store_unavailable` for the whole Monitor request

13. **Final gates (R12).** Run the Proof gate list, AC16, AC17 and AC20. Then run these old-filename checks (the reviewer-nit evidence):
    - `grep -n "settings-audit" crates/core/src/hub.rs crates/core/src/repos.rs`: no output. This covers the `hub.rs:3` doc comment (step 3) and the `repos.rs:815` test (step 3).
    - `grep -rnE 'registry\.json|app\.json|settings-audit|extensions-audit|task\.json|runner\.json|ai-tests\.json|telemetry\.db|telemetry::dir|store::open' tests crates/web/tests` (every integration test: `crates/web/tests` is the only `crates/*/tests` folder). Every hit must be a migration input fixture, meaning a test that **writes** an old file before the first open: `tests/central_db.rs`, `tests/registry.rs:55`, `tests/admin.rs:121`, `crates/web/tests/serve.rs` (`hubs()`, `invalid_home_files_are_startup_errors`), and the `legacy_jsonl_is_imported_once_and_kept` and `session_filters_…` fixtures in `tests/telemetry.rs`. A hit that **reads** an old file is a missed rewrite: fix it in its step.
    - `grep -rnE` with the same pattern and `--include='*.rs'` over `crates/*/src`: hits only in `migrate.rs`, in `db.rs` doc comments, and in the `spawn.rs` test that asserts the old denies are gone.

    If any check or test fails, fix it in the step that owns it and amend the plan if the fix deviates.

14. **(Needs acceptance; not done by default) User docs outside R11.** `README.md` (lines 102, 118, 250), `docs/runbook.md` (lines 306, 338, 340, 400 — the Python snippet opens `telemetry.db` — and 475), `docs/cheatsheet.md` (lines 68, 98, 206, 210) and `docs/project-guidance.md:56` all name the old files. R11 covers only BRDs, architecture docs and the CHANGELOG. See Risks.

Parallel work, in separate worktrees:
- Steps 10, 11 and 12 (docs) are independent of the code.
- Step 8 is independent once step 2 has landed.
- Steps 4–7 each touch `migrate::root` and `tests/central_db.rs`, so they can run in parallel only with a small merge of one importer call and one test block each. Sequential order (3 → 4 → 5 → 6 → 7) is recommended.

## Files touched

- `.cargo/config.toml`: force `DTECH_AIDLC_HOME=target/test-home` for in-process tests (R10).
- `crates/core/src/db.rs` (new): the connection, schema, key, open steps and open mutex (R1).
- `crates/core/src/migrate.rs` (new): the machine and per-root one-time import, renames and invalid-file reports (R5, R6).
- `crates/core/src/lib.rs`: `pub mod db; mod migrate;`.
- `crates/core/src/home.rs`: registry and port on the database; transactional `register`; dead helpers and the ponytail comment removed; unit tests rewritten (R2, R7).
- `crates/core/src/audit.rs`: rows in `audit`; `append`/`tail`; unit tests (R2, R3, R7).
- `crates/core/src/extension.rs`: audit through `audit::append`/`tail`; `AUDIT` const removed; tests (R3).
- `crates/core/src/task.rs`: the `tasks` table, transactional id allocation, rollback `forget`; tests including AC19 (R3, R7).
- `crates/core/src/runner.rs`: the `runner` table, transactional `update`, `forget`, `LOCK` removed; test `hub(name)` unique (R3, R7).
- `crates/core/src/runner_loop.rs`: `ai::record_test`, `AI_TESTS` removed (R7).
- `crates/core/src/ai.rs`: `record_test`; `status` reads `ai_tests`; test at line 1001 (R3).
- `crates/core/src/store.rs`: telemetry SQL only, keyed by root, central db (R4).
- `crates/core/src/telemetry.rs`: `query_with`/`usage_with`, central db, `dir()` removed (R4).
- `crates/core/src/spawn.rs`: deny rules; `settings_denies` test (R9).
- `crates/core/src/hub.rs`: doc comment line 3 (reviewer nit); test `tmp`.
- `crates/core/src/repos.rs`: test at line 815 (reviewer nit); test `tmp`.
- `crates/core/src/intent.rs`: test at line 2305; test `tmp`.
- `crates/core/src/github.rs`, `device_login.rs`: tests read hub audit via `tail`; `github::fake_gh` folder name unique.
- `crates/core/src/config.rs`, `keychain.rs`, `worktree.rs`: unique test `tmp` names only.
- `crates/cli/src/main.rs`: `collect_session` passes the home (R4).
- `crates/cli/Cargo.toml`: `[[test]] central_db`.
- `crates/web/src/monitor/http.rs`: tests only (registry/port/audit/telemetry fixtures and asserts).
- `crates/web/src/monitor/mod.rs`: doc comments at lines 3 and 22 name `app.json`; they now say "saved port".
- `crates/web/src/app/board.rs`: doc comment line 872.
- `tests/central_db.rs` (new): AC1–AC14, AC18 and the child-process harness.
- `tests/common/mod.rs`: `db_json`, `audit_lines`; `query`/`usage` replaced by `query_home`/`usage_home` over `query_with`/`usage_with` (step 7).
- `tests/telemetry.rs`, `tests/session_usage.rs`, `tests/hub.rs`, `tests/registry.rs`, `tests/admin.rs`, `tests/parity.rs`, `tests/runner.rs`: reads of old files switched to the database or the core APIs.
- `crates/web/tests/serve.rs`: expected unchanged (its fixtures now exercise migration); touched only if the run shows a failure.
- `docs/brd/00-overview.md`, `02-machine-registry.md`, `03-monitor.md`, `04-app-access-settings.md`, `05-hub-tasks.md`, `06-board.md`, `08-runner.md`, `11-ai-profiles.md`, `12-extensions.md` (R11).
- `docs/architecture/01-codebase.md`, `02-state.md`, `04-runner.md`, `05-apps.md`, `06-security.md`, `README.md` (R11).
- `CHANGELOG.md`: the Unreleased upgrade and rollback notes (R11, Q4).
- `.dtech-aidlc/intents/central-sqlite-database-for-machine-loca/plan.md`: this plan.

## Risks

**What this change could break**

- **Every command depends on `db::open`.** A bug in the open steps or the migration breaks the CLI, MCP, web and the hook at once. An invalid `registry.json` or `app.json` blocks every command until fixed. This is spec behaviour, and it is in the CHANGELOG.
- **One-way data migration.** It renames user files. A wrong importer loses data from view, though the files are kept as `.migrated`. Covered by AC3–AC8 with fixture-computed expectations.
- **Deadlocks from nested connections or a re-entered open mutex.** A write transaction that calls `audit::record`, or a `migrate` that calls `db::open`, would hang until the busy timeout ran out, or deadlock on the mutex. Rules T1/T2 and the code review guard this, and AC3/AC8 exercise the migrate audit path.
- **Telemetry events dropped under load.** The hook keeps its 2 s busy timeout on a database every process now shares. AC12 measures this. In the test suite, the shared `target/test-home` db could drop an in-process event if a long transaction held the lock. Mitigation: all migration fixtures use their own homes, and no test holds a transaction.
- **Performance.** Each core call opens a connection: one mutex, a pragma and two small reads. The board's intent list calls `runner::view` per intent. Ceiling: pass a connection through `intent::listing` if the board feels slow.
- **Windows.** The WAL setup race is handled by the open mutex, as today. The renames happen only after the source connection is closed.

**Riskiest step**

Step 2. It adds the open path every command uses, the irreversible machine migration, and the first lock-gap closure, and it changes the semantics of many existing registry tests. Step 7 comes second: the largest test rewrite (`tests/telemetry.rs`, `tests/session_usage.rs`) and the hook's time limit.

**Gaps in the spec, decided here and open for review at plan acceptance**

1. **The spec's list of existing tests is incomplete.** These also read old files: `tests/telemetry.rs`, `tests/session_usage.rs`, `tests/hub.rs`, `tests/registry.rs`, `tests/admin.rs`, `tests/parity.rs`, `tests/runner.rs`, many `http.rs` tests, and the unit tests in `home.rs`, `task.rs`, `extension.rs`, `spawn.rs`, `repos.rs`, `github.rs`, `device_login.rs` and `audit.rs`. They are rewritten as part of R12. This adds no behaviour.
2. **Test home split.** The spec's design means in-process root-scoped calls use `target/test-home`, while spawned children use the home the test passes. Tests that cross that line read the child's db with rusqlite (`common::db_json`/`audit_lines`) or `query_with`. The rejected alternatives are listed below.
3. **Stale rows across runs.** `target/test-home` persists, so unit-test temp roots named only by pid can collide with an earlier run. Step 1 makes those names unique, including `runner.rs` `hub(name)` and `github::fake_gh`. The test db grows until `cargo clean`.
4. **Two test assertions cannot survive.**
   - `awaiting_is_stable` loses its "runner.json written once" check (inode/mtime). It keeps "state unchanged across ticks". Watching writes on the shared db would be flaky.
   - The "audit append failed" tests now inject the failure with a SQLite trigger in place of a directory at the file path.
5. **Shape of the migration audit row.** The spec fixes group, key and new. This plan sets `actor:"local"`, `via:"migration"`, because there is no CLI or board actor. Use `via:"cli"` if a strict `cli|board` consumer exists.
6. **`docs/architecture/05-apps.md`** names `app.json`, but the spec's doc list omits it. It is included under R11's general clause.
7. **Not included without acceptance (step 14).** These user-facing docs name the old files and would become stale:
   - `README.md`
   - `docs/runbook.md`, including a Python snippet that opens `telemetry.db`
   - `docs/cheatsheet.md`
   - `docs/project-guidance.md`
8. **Known limits the spec implies, left unchanged.**
   - Old telemetry of a root that was never registered is not imported, because only registered roots migrate.
   - Concurrent `add_intent` on one task can still lose a link in `task.intents`. This is pre-existing and not in R7, and `task::show` repairs it from `state.json`.
   - Intermediate commits mark roots imported before every importer exists. Do not `cargo install` an intermediate commit against a real home. `cargo run` is safe because it is forced to `target/test-home`.
9. **CI does not run `cargo fmt --check`.** The gate below runs it locally, as R12 and AC21 require.
10. **Schema before the migration transaction.** The spec's open step (6) says "create the schema" inside the migration transaction. Yet its own meta read and AC7 ("`roots` is empty") need the tables to exist after a rollback. The plan runs the idempotent `SCHEMA` at the end of step (5), in its own transaction. Step (6) then holds only the import and the marker. Behaviour is otherwise as the spec states.
11. **AC19 failure injection.** The test makes the task write fail with a trigger scoped to its own hub key on the shared test db, dropped after the call. `task::write` stays an upsert (`ON CONFLICT DO UPDATE`). The rejected alternative was to make `write` UPDATE-only with a 404 when no row changes. It would change `write`'s contract beyond the spec, and `next_id_skips_existing` uses `write` to create a row.

**Options considered and rejected**

- **ATTACH the old `telemetry.db` for import.** ATTACH is not allowed inside the import transaction, so a separate connection copies the rows.
- **Pass `home` into every root-scoped core function.** This would change public signatures the CLI, MCP and web use, and the spec keeps them.
- **`std::env::set_var` per test to align homes.** It is process-global and unsafe with parallel test threads.
- **A test-only reset or delete API in core.** It would be production surface for tests only. Unique temp names solve the same problem.
- **Keep the per-process mutexes as belt and braces.** R7 and AC17 require their removal, and SQLite IMMEDIATE covers both threads and processes.
- **Typed columns for task, runner and AI test JSON.** The spec chose whole-JSON columns to keep `Run::to_json`/`from_json` and the task `Value` code unchanged.
- **`thiserror` or a store port trait.** The spec keeps the existing error style, and there is one store implementation (clean-code: no single-implementation interface).
- **Run the AC9–AC12 rounds through an outer shell loop.** Rejected: the existing "20 rounds" tests loop inside the test, so `cargo test` alone proves 20/20.

## Proof

Gates (R12, AC21), run at step 13 and, scoped down, at each step:
- `cargo fmt --check`
- `cargo build --locked --workspace`
- `cargo test --locked --workspace --no-fail-fast` (includes `parity`, `mcp`, `central_db` and `crates/web/tests/serve.rs`)
- `cargo clippy --locked --workspace --all-targets -- -D warnings`
- Web gates, because `crates/web` source changes (the `http.rs` tests and doc comments), as in the CI web job and the rust-engineering skill:
  - `cargo leptos build --release`
  - `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`
  - `cargo test -p dtech-aidlc-web --locked`

Acceptance criteria → step → test (test-first marked TF):

| AC | Step | Proof |
|---|---|---|
| AC1 | 2 | `central_db::home_path_db_mode_and_no_user_home`: `install` + `registry --json` with `DTECH_AIDLC_HOME=T`, `HOME=H`; `T/dtech-aidlc.db` is 0600 and `H/.dtech-aidlc` is absent (TF) |
| AC2 | 2 | `central_db::symlinked_db_is_refused`: non-zero exit, stderr names the path, target bytes unchanged (TF) |
| AC3 | 2 | `central_db::machine_files_migrate`: registry order/kinds, `port --json` 7555, `tail` of 3 newest first, `.migrated` files (TF) |
| AC4 | 3, 4, 5, 6, 9 | `central_db::hub_files_migrate`: task list, `runner::view`, `last_test`, extension audit through the `dump` op; `tasks.migrated/` and the `*.migrated` files exist (TF per part) |
| AC5 | 7 | `central_db::telemetry_migrates`: E1/E2/E3 counts, per-root id order, sums from fixture rusqlite reads, `telemetry.migrated/` (TF) |
| AC6 | 4, 9 | `central_db::second_open_imports_nothing`: table counts unchanged; a new registry root and `t-0099` are ignored |
| AC7 | 2 | `central_db::invalid_registry_and_app_block_and_keep`: non-zero exit, path in stderr, bytes identical, not renamed, `roots` table present and empty (schema is created before the migration transaction), no `meta.machine_imported`; a fixed file then migrates (also `tests/registry.rs` line 55 and `home.rs` unit tests) (TF) |
| AC8 | 4 | `central_db::invalid_task_is_reported_and_kept`: valid task listed, stderr and the `migration` audit row name the path, file byte-identical under `tasks.migrated/` (TF) |
| AC9 | 2 | `central_db::concurrent_register_keeps_all`: 8 processes, 20 rounds, 8 unique names; red on the old code (TF) |
| AC10 | 5 | `central_db::concurrent_runner_updates_sum`: 4×25, 20 rounds → `spawns == 100`; red on the old code (TF) |
| AC11 | 4, 6 | `central_db::concurrent_ai_tests_keep_all` and `concurrent_task_ids_unique`: 4 profiles; `t-0001`…`t-0040`; 20 rounds (TF) |
| AC12 | 7 | `central_db::concurrent_telemetry_writers`: 800 rows, each child under 5 s (TF) |
| AC13 | 7 | `central_db::telemetry_off_writes_nothing`: counts unchanged, `monitor --json` exits 0 |
| AC14 | 9 | `central_db::out_of_scope_files_unchanged` (hashes, no `tasks/` or `runner.json`, token 0600, no secret bytes in `dtech-aidlc.db*`) + the `tests/runner.rs` assertion for `runs/<stage>-1.log` and `runner.lock` |
| AC15 | 8 | `spawn::tests::settings_denies` |
| AC16 | 1, 13 | `H=$(mktemp -d); CARGO_HOME="$HOME/.cargo" RUSTUP_HOME="$HOME/.rustup" HOME="$H" cargo test --workspace; test ! -e "$H/.dtech-aidlc"`: both exit 0 |
| AC17 | 6, 13 | `grep -nE "last-write-wins\|static LOCK\|AI_TESTS" crates/core/src/home.rs crates/core/src/runner.rs crates/core/src/runner_loop.rs`: no output, exit 1 |
| AC18 | 4 | `central_db::removed_root_keeps_rows`: `tasks` count 2 after `registry remove`; both tasks back after `init --hub` |
| AC19 | 5 | `task::tests::add_intent_rollback_forgets_runner_state`: real `runner::enqueue` succeeds; a `BEFORE UPDATE ON tasks WHEN OLD.hub = <this test's hub key>` trigger raising `ABORT` makes the task upsert fail; it is installed on a direct `db::open_default()` connection and dropped after the call. Then: `Err` naming `injected`, intent folder gone, `runner::load(&root, "one")` → `Ok(None)`. Red without `runner::forget` (TF) |
| AC20 | 10, 11, 12 | `grep -nE "Out:\*\* a central telemetry database\|no central database" docs/brd/03-monitor.md` → no output; `grep -l "dtech-aidlc.db"` over the 8 named files lists all 8; CHANGELOG Unreleased names `.migrated` and the rollback |
| AC21 | 13 | The gate list above, exit 0 |

Requirement coverage: R1 (steps 1–2; AC1, AC2) · R2 (step 2; AC3) · R3 (steps 3–6; AC4, AC18, AC19) · R4 (step 7; AC5, AC12, AC13) · R5 (steps 2–7, 9; AC3–AC6) · R6 (steps 2–4; AC7, AC8) · R7 (steps 2, 4–6; AC9–AC11, AC17) · R8 (step 9; AC14) · R9 (step 8; AC15) · R10 (step 1; AC16) · R11 (steps 10–12; AC20) · R12 (every step, step 13; AC21).

Other evidence for the reviewer nits: the old-filename checks listed in step 13.
