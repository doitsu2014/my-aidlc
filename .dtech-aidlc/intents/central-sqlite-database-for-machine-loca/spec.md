# Spec: Central SQLite database for machine-local state

## Requirements

Each requirement traces to the intent's Problem (P) or Outcome (O) and its signals of success (S1–S8).

- **R1 One database per machine.** All machine-local state lives in one SQLite file, `<home>/dtech-aidlc.db`. `<home>` is `home::dir()`: `$DTECH_AIDLC_HOME` when set, else `~/.dtech-aidlc`. The file has mode 0600 on Unix and uses WAL. The process refuses to open it when it is a symlink. Traces to: O1, S4.
- **R2 Machine state in the database.** The registry (`registry.json`), the app port (`app.json`) and the machine settings audit (`settings-audit.jsonl`) are read from and written to the database only. Traces to: P (machine home), O1, O2.
- **R3 Hub state in the database.** These are read from and written to the database only, keyed by the canonical hub path:
  - hub tasks (`tasks/t-NNNN/task.json`)
  - runner state (`intents/<id>/runner.json`)
  - AI profile test results (`ai-tests.json`)
  - the hub settings audit and the extensions audit (`settings-audit.jsonl`, `extensions-audit.jsonl`)

  Task ids keep the `t-NNNN` format and the "highest + 1" numbering. Traces to: P (each hub), O1, O2.
- **R4 Telemetry for every root in the database.**
  - Events and token usage for every repo and hub go into the database, keyed by the canonical root path.
  - The Monitor (`/api/events`, `/api/usage`), `dtech-aidlc monitor` and `dtech-aidlc usage` read them from there.
  - `DTECH_AIDLC_TELEMETRY=off` keeps its meaning: no event and no usage row is written.
  - Concurrent `collect-session` hooks finish within their 5 s limit.

  Traces to: P (each repo and hub), O1, O5.
- **R5 One-time migration on first open.** The first open of the database imports the existing files. The database is then the source of truth.
  - Each imported file or folder is renamed to `<name>.migrated` and is never deleted.
  - A second open imports nothing.
  - A changed or re-created old-format file is ignored once its root has been imported.

  Traces to: P (requester decisions), O4, S1, S2.
- **R6 No data loss on bad input.**
  - An invalid `registry.json` or `app.json` stops the migration with an error that names its full path. Nothing is imported and the file stays as it is (BR-REG-06).
  - An invalid hub or telemetry file is reported with its full path and is kept, never dropped.

  Traces to: O4, S6.
- **R7 Lock gaps closed.** Registry adds and removes, runner updates, AI test result writes, task id allocation and audit appends each run in one SQLite `IMMEDIATE` transaction. The per-process mutexes `runner::LOCK` and `runner_loop::AI_TESTS` are removed. Traces to: P ("Not locked"), O3, S3.
- **R8 Out-of-scope files unchanged.**
  - `config.json`, `repos.json`, `intents/<id>/state.json`, the intent markdown and the extension files keep their paths and formats.
  - The board token stays a 0600 file. Secrets stay in the keychain.
  - `runs/<stage>-<n>.log`, `runs/settings.json` and `runner.lock` stay files.
  - The database contains no secret value.

  Traces to: O6, S5.
- **R9 Sessions cannot edit the database by tool.** Spawned stage sessions get an `Edit` deny on the database files, in place of today's denies on `runner.json` and the audit files. Traces to: O6 (hub state is protected as today).
- **R10 Tests never touch the real home.** In-process tests resolve `home::dir()` to a folder under `target/`, so no test reads or writes `~/.dtech-aidlc` (BRD 02 NFR, AC-REG-03). Traces to: S4, S7.
- **R11 Docs match.**
  - BRD 03 is revised: the scope line "**Out:** a central telemetry database" and BR-MON-02 ("Read each root's own `telemetry.db`; no central database"), plus its §6 diagram, §9 Data and §12 risk.
  - The BRDs and architecture docs that name the old files are updated (see the doc list in Design).
  - `CHANGELOG.md` gets the upgrade and rollback notes.

  Traces to: S8, P ("Conflicts with current BRDs").
- **R12 Behaviour and parity hold.** CLI, MCP and web outputs keep their current shapes and error codes. `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --workspace` pass, including the parity tests. Traces to: O2, S7.

## Design

### Approach

Add one small database module and one migration module to `crates/core`. Re-point the existing store functions at them, and keep every public core signature the CLI, MCP and web call today. JSON documents (task, runner state, AI test results, audit lines) are stored whole in a `json TEXT` column. This keeps `Run::to_json`/`from_json` and the task `Value` code unchanged and keeps the change small. The project keeps its existing error style (`String` and `(u16, code)`), not `thiserror`, so the code stays consistent.

### Which home a call opens

- `db::open(home)` always takes the home folder.
- Functions that already take `home` (`home::roots`, `register`, `remove_missing`, `saved_port`, `set_port`, `audit::record(Scope::Machine(home), …)`) pass it.
- Root-only functions (telemetry, tasks, runner, AI tests, hub audits) call `db::open_default()`, which is `db::open(&home::dir()?)`.
- At runtime this is the same file: the CLI, MCP and `dtech-aidlc-web` (`crates/web/src/monitor/mod.rs:26`) all use `home::dir()`. Runner sessions inherit `DTECH_AIDLC_HOME` (`spawn.rs:51`).
- In tests, `.cargo/config.toml` forces `DTECH_AIDLC_HOME` to `target/test-home` (R10). Registry tests keep their own explicit temp homes. Root-scoped rows are keyed by unique temp paths, so parallel tests do not collide.

### Files changed

| File | Change |
|---|---|
| `crates/core/src/db.rs` (new) | `pub const FILE = "dtech-aidlc.db"`; `pub fn path(home) -> PathBuf`; `pub fn open(home) -> Result<Connection, String>`; `pub fn open_default() -> Result<Connection, String>`; `pub fn key(root: &Path) -> String` (canonical path, else the path as given, `to_string_lossy`); `SCHEMA`. `open` does these steps in order: (1) `home::ensure_dir` (0700), (2) refuse a symlinked db file, (3) `Connection::open`, then set mode 0600 on Unix, (4) busy timeout 5 s, (5) `PRAGMA journal_mode=WAL`, (6) when `meta.machine_imported` is absent: in an `IMMEDIATE` transaction, check again, create the schema, run `migrate::machine`, set the marker, commit, then rename the old files, (7) `migrate::pending_roots`. Opening is serialized by a process mutex (the existing `store::write_lock`, moved here) because of the Windows WAL setup race. |
| `crates/core/src/migrate.rs` (new) | `machine(home, &Transaction) -> Result<Vec<PathBuf>, String>` parses `registry.json` with today's rules (moved from `home::roots`) and `app.json` with today's rules (`saved_port`). It inserts the roots in file order, the port and every valid machine audit line, and returns the files to rename. Any invalid registry or app file returns `Err("<full path>: …")` and the transaction rolls back. `pending_roots(&mut Connection)` handles each registered root that is not in `imported_roots` and whose folder exists. For each one, in its own `IMMEDIATE` transaction, it checks again and calls `root(tx, path)`, inserts the `imported_roots` row and commits. After the commit it renames the imported files. `root` imports, when present: `.dtech-aidlc/telemetry/telemetry.db` (opened as a separate connection; `events` copied in `id` order with `root` added, `usage_turns` copied), else `events-*.jsonl` (today's `import_legacy`); `tasks/*/task.json`; `intents/*/runner.json`; `ai-tests.json` (one row per profile); `settings-audit.jsonl` and `extensions-audit.jsonl` (one row per valid line). An invalid task, runner or ai-tests file is reported (stderr and a machine audit row, group `migration`, key = full path, new = `"invalid, kept"`) and is preserved by the rename. Renames: `telemetry/` → `telemetry.migrated/`, `tasks/` → `tasks.migrated/`, and `<file>` → `<file>.migrated` for all the others. A failed rename is reported, not fatal: the marker row is what counts. |
| `crates/core/src/lib.rs` | `pub mod db; mod migrate;` |
| `crates/core/src/home.rs` | `roots`, `register`, `remove_missing`, `saved_port`, `set_port` use `db::open(home)`. `register` does its read-check-insert in one `IMMEDIATE` transaction: same canonical path → return the existing row unchanged, hub-on-repo error unchanged, name suffixing unchanged. `UNIQUE(path)` and `UNIQUE(name)` back this up. The `ponytail: last-write-wins` comment (line 177), `registry_path`, `write_roots` and `app_path` are removed. `ensure_dir` becomes `pub(crate)`. Token functions are unchanged. |
| `crates/core/src/audit.rs` | `record` inserts `{group,key,old,new,actor,via,at}` rows into `audit(scope, log='settings', json)` in one transaction. Scope is `machine` or the `db::key(hub)`. New `pub fn append(scope, log, line: &Value)` and `pub fn tail(scope, log, n) -> Vec<Value>` (newest first). A failed write is still logged without values and never fails the setting write. |
| `crates/core/src/extension.rs` | `save_hub` appends through `audit::append(Scope::Hub(hub), "extensions", …)`. `audit_tail` uses `audit::tail(…, 50)`. The `AUDIT` const is removed. `EXT_LOCK` stays: it guards the extension file, which stays a file. |
| `crates/core/src/task.rs` | `load`, `write`, `list` and `new` use `tasks(hub, id, n, json)`. `new` allocates in one `IMMEDIATE` transaction: `SELECT COALESCE(MAX(n),0)+1 … WHERE hub=?`, then `INSERT` the id `t-{n:04}`. `list` sorts by `n`, then by `id`. `tasks_dir` and `file` are removed. `add_intent_with` rollback also calls `runner::forget(root, &id)` (BR-HUB-09). |
| `crates/core/src/runner.rs` | `load`, `update` and `all` use `runner(hub, intent, json)`. `update` runs `load → f → write-if-changed` inside `transaction_with_behavior(Immediate)`. `all` keeps only ids whose `state.json` exists, as today. New `pub fn forget(hub, id)`. `static LOCK` and its ponytail comment are removed. `log_tail` is unchanged (logs stay files). |
| `crates/core/src/runner_loop.rs` | `ai_test_inner` stores results through `ai::record_test(hub, profile, &results_json)`. `AI_TESTS` and its ponytail comment (line 625) are removed. `lock()` and `runner.lock` are unchanged. |
| `crates/core/src/ai.rs` | `status` reads `last_test` from `ai_tests`. New `pub fn record_test(hub, profile, v) -> Result<(), String>`: a single `INSERT OR REPLACE`, so different profiles never overwrite each other. |
| `crates/core/src/store.rs` | It keeps the telemetry SQL: `insert_event`, `record_event(home, root, event)` and `record_session(home, root, event, session, rows)`. Each writes in one `IMMEDIATE` transaction with a 2 s busy timeout, which fits the hook's 5 s limit. Every row carries `root = db::key(root)`. `open`, `open_existing`, `check_links`, `legacy_files`, `import_legacy` and `db_path` move to `db`/`migrate` or are deleted. The per-root `.gitignore` is no longer created. |
| `crates/core/src/telemetry.rs` | `record` returns before opening anything when telemetry is off (unchanged), then calls `store::record_event(&home::dir()?, root, …)`. `query`, `usage` and `usage_report` keep their signatures and open `db::open_default()`. They delegate to new `query_with(&Connection, roots, q)` and `usage_with(&Connection, roots, q)`, which tests use to read a spawned child's database. `per_root` keeps "missing root → skipped" (AC-MON-02). A database open failure is 503 `store_unavailable` for the request. `usage_report` uses `db::key(root)`, so `.` resolves. `dir()` is removed. |
| `crates/core/src/spawn.rs` | `settings_json` removes the denies for `settings-audit.jsonl`, `intents/*/runner.json` and `extensions-audit.jsonl`, and adds `Edit(/<home>/dtech-aidlc.db*)`. |
| `crates/cli/src/main.rs` | `collect_session` passes `&home::dir()?` to `store::record_session`. Nothing else changes. |
| `.cargo/config.toml` | Adds `DTECH_AIDLC_HOME = { value = "target/test-home", relative = true, force = true }` to `[env]`. |
| `tests/central_db.rs` (new) and `crates/cli/Cargo.toml` (`[[test]]` entry) | Migration, run-once, invalid-input, out-of-scope, home-path and multi-process tests (AC1–AC14). The multi-process tests re-run the test binary itself as N child processes. |
| Existing tests | Tests that read the old files switch to the core read APIs or to `audit::tail`, `query_with` and `usage_with`. These are `audit.rs`, `device_login.rs`, `github.rs`, `intent.rs` (test at line 2305), `ai.rs` (test at line 1001), `runner_loop.rs`, `web/src/monitor/http.rs` and `tests/common/mod.rs` (`query`, `usage`). |
| Docs | `docs/brd/03-monitor.md`: §4 moves "a central telemetry database" from Out to In. BR-MON-02 becomes: "Read every registered root's telemetry from the machine database `~/.dtech-aidlc/dtech-aidlc.db`, rows keyed by root path; a missing root is skipped". The §6 diagram, §9 Data and §12 risk change to match. `docs/brd/02-machine-registry.md`: §1, §6 diagram, §9 Data, BR-REG-06 (an invalid `registry.json` at migration), and the §12 moved-root note. `docs/brd/04-app-access-settings.md`: BR-ACC-10 and the §9 table. `docs/brd/05-hub-tasks.md`: §9 "Stored at". `docs/brd/06-board.md`: §9 (runner state). `docs/brd/08-runner.md`: §9 Data (runner state in the database, `runs/` and `runner.lock` stay files). `docs/brd/11-ai-profiles.md`: §6 diagram label (runner state). `docs/brd/12-extensions.md`: the Audit row. `docs/brd/00-overview.md`: the Store node (line 70). `docs/architecture/02-state.md` (machine home table, hub tree, Telemetry store, Atomic writes and locks, Not locked), `01-codebase.md` (module rows `db`, `migrate`, `store`), `04-runner.md` (Persistence, AI test), `06-security.md` (deny list, per-process lock gap removed) and `README.md` (diagram, the "Files are the database" principle, gap row). `CHANGELOG.md`: an "Unreleased" entry with the upgrade and rollback notes (see Risks). |

### Schema (`PRAGMA user_version = 1`)

```text
meta(key TEXT PRIMARY KEY, value TEXT)                       -- machine_imported
imported_roots(path TEXT PRIMARY KEY, at TEXT NOT NULL)
roots(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, name TEXT NOT NULL UNIQUE, hub INTEGER NOT NULL)
app(key TEXT PRIMARY KEY, value TEXT NOT NULL)               -- 'port'
audit(id INTEGER PRIMARY KEY, scope TEXT NOT NULL, log TEXT NOT NULL, json TEXT NOT NULL)
tasks(hub TEXT NOT NULL, id TEXT NOT NULL, n INTEGER, json TEXT NOT NULL, PRIMARY KEY(hub, id))
runner(hub TEXT NOT NULL, intent TEXT NOT NULL, json TEXT NOT NULL, PRIMARY KEY(hub, intent))
ai_tests(hub TEXT NOT NULL, profile TEXT NOT NULL, json TEXT NOT NULL, PRIMARY KEY(hub, profile))
events(id INTEGER PRIMARY KEY, root TEXT NOT NULL, ts, event, trace_id, span_id, session_id,
       stage, agent, model, via, origin, outcome, ms INTEGER, json TEXT NOT NULL)
  INDEX events_root(root), events_trace(root, trace_id), events_session(root, session_id)
usage_turns(root TEXT NOT NULL, session_id, source, turn, owner, ts, input_tokens, output_tokens,
            cache_read_input_tokens, cache_creation_input_tokens, status, reason,
            PRIMARY KEY(root, session_id, source, turn))
```

Registry order is `roots.id`, which keeps file order on import and appends new roots at the end, as today. There are no foreign keys. Rows are keyed by path text, so removing a root never deletes its data (see Q2).

### Open questions from intent.md: resolved

| # | Question | Resolution |
|---|---|---|
| Q1 | Are hub tasks git-shared? | **No, they are machine-local.** BRD 05 defines a hub as a standalone folder outside any code repo, and dtech-aidlc never commits hub state. The hub's runner, worktrees and base clones are machine-local too. If a user did commit `tasks/`, migration imports it and renames it to `tasks.migrated/`, which git shows as a change; the CHANGELOG says so. Intents keep their `task` field in `state.json`, and `task::show` already merges intents that name the task. |
| Q2 | Hub or repo moved, copied or deleted? | **Rows are keyed by canonical root path**, the same identity the registry uses. The rules are: **Deleted:** the root shows as missing. `registry remove` drops only the registry row, and data rows stay; re-registering the same path shows them again. **Moved:** the new path is a new root, and the old rows stay under the old path until a relink exists. **Copied to another machine:** tasks, runner state and telemetry do not travel; `telemetry.db` was already git-ignored. A relink command (`UPDATE … SET root=new WHERE root=old` in one transaction) is deferred to a follow-up intent. This is a known regression for hubs moved by hand: **critical, needs the requester's acceptance at the Design gate**. |
| Q3 | `runs/*.log` and `runner.lock`? | **They stay files.** Logs are streamed by child processes through stdout redirection. `runner.lock` is an OS lock that the OS releases when the process dies, which a database row cannot do. `runs/settings.json` and `ai-test/settings.json` also stay files. |
| Q4 | Old files after migration, and older binaries? | **They are renamed to `<name>.migrated` after the import commits, never deleted.** An older binary that finds no `registry.json` behaves like a fresh install and never reads the database. Downgrade is unsupported. The documented rollback is: stop every dtech-aidlc process, delete `dtech-aidlc.db*`, and rename the `.migrated` files back. Changes made after the upgrade are lost. **Critical: release note required.** |
| Q5 | Task id format? | **Unchanged:** `t-NNNN` (`{n:04}`), numbered highest + 1 per hub and allocated in an `IMMEDIATE` transaction. Imported ids keep their text. `n` is parsed with today's `number()`, and ids it cannot parse get `n` NULL and sort last. |
| Q6 | Hook write load on one database? | **It is accepted and has a measured limit.** WAL mode lets readers never block. A telemetry write is one short `IMMEDIATE` transaction with a 2 s busy timeout, the same as today, and on failure the event is dropped, also as today. State writes use 5 s. AC12 sets the limit: 8 concurrent writers × 100 events → all 800 rows stored, and each writer finishes in under 5 s. |
| Q7 | `DTECH_AIDLC_TELEMETRY=off`? | **Its meaning is exactly the same:** no event and no usage row is written, and `telemetry::record` and `collect-session` return before opening the database. Reads (Monitor, `usage`) still work. Migration still imports old telemetry, because that moves existing data and records nothing new. |

## Diagrams

Actors and goals:

```mermaid
flowchart LR
    Dev["Developer or hub owner"]
    Runner["Runner and stage sessions"]
    Hook["Claude Code Stop and SessionEnd hook"]
    G1["Register roots, set port, change settings"]
    G2["Create tasks, run and retry intents, test AI profiles"]
    G3["Record events and token usage"]
    G4["View Monitor and usage"]
    DB[("dtech-aidlc.db in the home folder")]
    Dev --> G1
    Dev --> G2
    Dev --> G4
    Runner --> G2
    Runner --> G3
    Hook --> G3
    G1 --> DB
    G2 --> DB
    G3 --> DB
    G4 --> DB
```

First open and one-time migration (`db::open`, `migrate`):

```mermaid
sequenceDiagram
    participant C as "CLI, MCP or web"
    participant D as "db::open"
    participant M as "migrate"
    participant F as "Old files"
    participant S as "dtech-aidlc.db"
    C->>D: open(home)
    D->>S: create file, mode 0600, WAL, busy timeout 5 s
    D->>S: read meta machine_imported
    alt not imported
        D->>S: BEGIN IMMEDIATE and check again
        D->>M: machine(home, tx)
        M->>F: read registry.json, app.json, settings-audit.jsonl
        alt a file is invalid
            M-->>D: Err with the full path
            D->>S: ROLLBACK
            D-->>C: Err, files untouched
        else all valid
            M->>S: insert roots, port, audit rows
            D->>S: set machine_imported and COMMIT
            D->>F: rename each file to .migrated
        end
    end
    D->>M: pending_roots(conn)
    loop each registered root not yet imported whose folder exists
        M->>S: BEGIN IMMEDIATE and check imported_roots again
        M->>F: read telemetry.db or events jsonl, tasks, runner.json, ai-tests.json, audits
        M->>S: insert rows keyed by root path and the imported_roots row, COMMIT
        M->>F: rename imported files and folders to .migrated
    end
    D-->>C: Connection
```

Closed lock gap: two processes update one intent's runner state (`runner::update`):

```mermaid
sequenceDiagram
    participant W as "dtech-aidlc-web runner"
    participant L as "CLI intent retry"
    participant S as "dtech-aidlc.db"
    W->>S: BEGIN IMMEDIATE
    L->>S: BEGIN IMMEDIATE
    Note over L,S: L waits on the busy timeout, up to 5 s
    W->>S: SELECT json FROM runner WHERE hub and intent
    W->>S: UPDATE runner json, then COMMIT
    S-->>L: write lock granted
    L->>S: SELECT json sees the update from W
    L->>S: UPDATE runner json, then COMMIT
    Note over W,L: both updates kept, no lost write
```

Telemetry write from the hook and the Monitor read:

```mermaid
sequenceDiagram
    participant H as "collect-session hook"
    participant T as "store::record_session"
    participant S as "dtech-aidlc.db"
    participant B as "Monitor via telemetry::query"
    H->>H: return early when DTECH_AIDLC_TELEMETRY is off
    H->>T: record_session(home, root, event, session, rows)
    T->>S: BEGIN IMMEDIATE, busy timeout 2 s
    T->>S: insert event, replace usage_turns of root and session, COMMIT
    B->>S: read roots from the registry table
    loop each selected root that is not missing
        B->>S: SELECT events WHERE root ORDER BY id DESC LIMIT n
    end
    B->>B: merge by ts, tag rows with repo, list skipped roots
```

Data model:

```mermaid
erDiagram
    ROOTS {
        integer id PK
        string path UK
        string name UK
        integer hub
    }
    APP {
        string key PK
        string value
    }
    META {
        string key PK
        string value
    }
    IMPORTED_ROOTS {
        string path PK
        string at
    }
    AUDIT {
        integer id PK
        string scope
        string log
        string json
    }
    TASKS {
        string hub PK
        string id PK
        integer n
        string json
    }
    RUNNER {
        string hub PK
        string intent PK
        string json
    }
    AI_TESTS {
        string hub PK
        string profile PK
        string json
    }
    EVENTS {
        integer id PK
        string root
        string trace_id
        string session_id
        string json
    }
    USAGE_TURNS {
        string root PK
        string session_id PK
        string source PK
        integer turn PK
        string owner
    }
    ROOTS ||--o{ EVENTS : "path equals root"
    ROOTS ||--o{ USAGE_TURNS : "path equals root"
    ROOTS ||--o{ TASKS : "path equals hub"
    ROOTS ||--o{ RUNNER : "path equals hub"
    ROOTS ||--o{ AI_TESTS : "path equals hub"
    ROOTS ||--o{ AUDIT : "path equals scope"
    ROOTS ||--o| IMPORTED_ROOTS : "path imported once"
```

## Acceptance criteria

All tests run with `DTECH_AIDLC_HOME` set to a temp dir. Spawned binaries get it explicitly, and in-process tests get it through `.cargo/config.toml`.

- **AC1 (R1).** Given `DTECH_AIDLC_HOME=T` and `HOME=H`, both empty temp dirs, when `dtech-aidlc install` runs in a repo and then `dtech-aidlc registry --json` runs, then `T/dtech-aidlc.db` exists with mode 0600 on Unix, the repo is listed, and `H/.dtech-aidlc` does not exist.
- **AC2 (R1).** Given `T/dtech-aidlc.db` is a symlink to another file, when any command that opens the database runs, then it exits non-zero, stderr names the path, and the symlink target's bytes are unchanged.
- **AC3 (R2, R5).**
  - Given a fixture home with:
    - `registry.json` listing a repo and a hub, in that order
    - `app.json` `{"port": 7555}`
    - a 3-line machine `settings-audit.jsonl`
  - When the first command runs, then:
    - `dtech-aidlc registry --json` lists the same 2 roots, names, kinds and order
    - `dtech-aidlc port --json` returns 7555
    - `audit::tail(Machine, "settings", 10)` returns the 3 entries, newest first
    - `registry.json.migrated`, `app.json.migrated` and `settings-audit.jsonl.migrated` exist, and the original names do not
- **AC4 (R3, R5).**
  - Given the fixture hub has:
    - 2 tasks (`t-0001`, `t-0002`)
    - 1 `intents/x/runner.json` (state `blocked`, with an `ai` record)
    - `ai-tests.json` with 2 profiles
    - a 2-line hub `settings-audit.jsonl`
    - a 2-line `extensions-audit.jsonl`
  - When the first command runs, then the following equal the fixture contents:
    - `dtech-aidlc task list --json`
    - `runner::view(hub, "x")`
    - `ai::status(...)["profiles"][*].last_test`
    - the `audit` field of `extension::listing`

    `tasks.migrated/` and each `*.migrated` file exist.
- **AC5 (R4, R5).**
  - Given the fixture has a repo `telemetry.db` (E1 events, U1 usage rows), a hub `telemetry.db` (E2, U2), and a third repo with only `events-2026-01-01.jsonl` (E3 lines).
  - When the first command runs and `telemetry::query("limit=5000")` and `telemetry::usage("")` are called, then:
    - the event count per repo is E1, E2 and E3
    - each root keeps its old `id` order
    - token sums and turn counts per (repo, owner) equal those that the test computes from the fixture databases with rusqlite before the migration
    - each `telemetry/` folder is now `telemetry.migrated/`
- **AC6 (R5).** Given a migrated home, when a second command runs, then the row counts of every table are unchanged. Then given a new `registry.json` with a third root and a new `tasks/t-0099/task.json` are written at the old paths, when another command runs, then neither the third root nor `t-0099` appears.
- **AC7 (R6).** Given `registry.json` contains `not json`, when `dtech-aidlc registry` runs, then:
  - it exits non-zero, and stderr contains the full path of `registry.json`
  - the file is byte-identical and not renamed
  - `roots` is empty and `meta.machine_imported` is absent

  After the file is fixed, the next command migrates it. The same holds for `app.json` with `{"port": 0}`.
- **AC8 (R6).** Given a hub with one valid and one invalid (`not json`) `task.json`, when migration runs, then:
  - the valid task is listed
  - stderr and a machine audit row (group `migration`) name the invalid file's full path
  - the invalid file is byte-identical under `tasks.migrated/`
- **AC9 (R7).** Given 8 child processes started together, each calling `home::register(home, <own folder>)`, when they finish, then `home::roots` has 8 rows with unique names. This passes 20 out of 20 runs.
- **AC10 (R7).** Given an intent with runner state, when 4 child processes each run `runner::update(hub, id, |r| r.spawns += 1)` 25 times, then `spawns == 100`. This passes 20 out of 20 runs.
- **AC11 (R7).** Given 4 child processes each running `ai::record_test(hub, "p<i>", …)`, then `ai::status` shows `last_test` for all 4 profiles. Given 4 child processes each running `task::new` 10 times on one hub, then `task list` has 40 distinct ids, `t-0001` to `t-0040`. Each passes 20 out of 20 runs.
- **AC12 (R4, Q6).** Given 8 child processes each running `store::record_event` 100 times on 8 different roots, then the `events` table holds 800 rows and every child exits in under 5 s.
- **AC13 (R4, Q7).** Given `DTECH_AIDLC_TELEMETRY=off`, when `dtech-aidlc start "x"` and `dtech-aidlc telemetry collect-session --hook` (with a valid envelope) run, then the `events` and `usage_turns` counts are unchanged, and `dtech-aidlc monitor --json` exits 0.
- **AC14 (R8).**
  - Given a migrated hub and repo, record the sha256 and path of `config.json`, `repos.json`, every `state.json`, the intent markdown, and `agents/**` and `templates/**`.
  - When these run: `start`, `report`, `approve`, `task new`, `intent run`, `ai set-key` with the fake keychain key `sk-test-SECRET-5678`, and `github set-token` with `github_pat_TEST_SECRET_9877`.
  - Then:
    - every recorded file still exists at its path, and unchanged files have the same hash
    - no `tasks/` folder and no `runner.json` is created
    - `token` has mode 0600
    - `runs/<stage>-<n>.log` and `runner.lock` are files
    - a byte search of `dtech-aidlc.db`, `-wal` and `-shm` finds neither secret
- **AC15 (R9).** Given `spawn::settings_json(home, hub, "build", &[])`, then `permissions.deny` contains `Edit(/<home>/dtech-aidlc.db*)` and contains no `runner.json` or `*-audit.jsonl` entry.
- **AC16 (R10).** Command: `H=$(mktemp -d); CARGO_HOME="$HOME/.cargo" RUSTUP_HOME="$HOME/.rustup" HOME="$H" cargo test --workspace; test ! -e "$H/.dtech-aidlc"`. Expected result: both exit 0.
- **AC17 (R7).** Command: `grep -nE "last-write-wins|static LOCK|AI_TESTS" crates/core/src/home.rs crates/core/src/runner.rs crates/core/src/runner_loop.rs`. Expected result: no output, exit 1.
- **AC18 (R3).** Given a registered hub at path P with 2 tasks, when the folder is deleted and `dtech-aidlc registry remove <name>` runs, then `SELECT COUNT(*) FROM tasks WHERE hub=P` is still 2. After the folder is re-created and `dtech-aidlc init --hub P` runs, `task list` shows both tasks.
- **AC19 (R3).** Given `add_intent_with` with an enqueue that succeeds and a task write that fails, when it returns the error, then the intent folder is gone and `runner::load(hub, id)` is `Ok(None)` (BR-HUB-09).
- **AC20 (R11).** Command: `grep -nE "Out:\*\* a central telemetry database|no central database" docs/brd/03-monitor.md`. Expected result: no output. Command: `grep -l "dtech-aidlc.db" docs/brd/02-machine-registry.md docs/brd/03-monitor.md docs/brd/04-app-access-settings.md docs/brd/05-hub-tasks.md docs/brd/08-runner.md docs/brd/11-ai-profiles.md docs/brd/12-extensions.md docs/architecture/02-state.md`. Expected result: all 8 files are listed. `CHANGELOG.md` has an Unreleased entry that names the `.migrated` rename and the rollback steps.
- **AC21 (R12).** Command: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`. Expected result: exit 0, including the `parity` and `mcp` tests and `crates/web/tests/serve.rs`.

## Risks

- **Data, critical: migration is one-way.** Old files are renamed, not deleted, and an older binary ignores the database. Users who switch between versions get two diverging states.
  - Mitigation: CHANGELOG upgrade note ("stop `dtech-aidlc-web` and `hub run` before upgrading") and the documented manual rollback (Q4).
  - Needs the requester's sign-off.
- **Data, critical: moved hubs lose their tasks and runner state in the view.** Rows are keyed by path, and there is no relink yet (Q2). Nothing is deleted, and the old rows stay under the old path. Needs the requester's acceptance, or a request to bring the relink into this intent.
- **Data: invalid machine files block every command** until they are fixed. This matches today's rule for `registry.json` (BR-REG-06) but now also applies to `app.json`. The error names the file. Telemetry writes fail silently in the meantime, as today.
- **Data: one file holds everything.** Corruption or deletion of `dtech-aidlc.db` loses all machine-local state, where today it was spread over many files. WAL and SQLite's crash safety apply. A backup is a plain file copy while no dtech-aidlc process runs, and the docs say so. Orphan rows of removed roots are never pruned. Ceiling: add a prune command if the database size is reported.
- **Data: a migration racing a running old-version process** (for example an old `dtech-aidlc-web`) can lose that process's later writes to the renamed files. Mitigation: the release note.
- **Security:**
  - The database holds paths, task titles and descriptions, and audit metadata. It holds no secrets: audit values are `set`, `replaced` or `removed`, and probe output is masked before it is stored.
  - The file is 0600 inside the 0700 home, and a symlinked database is refused.
  - Agents can still change state through `Bash` (`sqlite3`), exactly as they can edit `runner.json` today. The deny rules stop mistakes, not a determined agent (BRD 08 §12).
- **Security:** in-process tests forced to `target/test-home` (R10) keep test rows out of the real home. With `force = true`, a developer's own `DTECH_AIDLC_HOME` is overridden for `cargo run` and `cargo test` only. Installed binaries are not affected.
- **Compatibility:**
  - Public core signatures used by the CLI, MCP and web stay the same.
  - The HTTP and CLI JSON shapes and error codes are unchanged. One difference: a database open failure now returns 503 `store_unavailable` for the whole Monitor request, where before it skipped one root.
  - A home on a network filesystem may not support WAL. This was already true of every `telemetry.db`.
- **Compatibility:** git-tracked hub files, if a user committed `tasks/`, `ai-tests.json` or the audit logs, show up as renames in git after migration (Q1). The CHANGELOG says so.
- **Performance:** every core call opens a connection and runs two small reads (the marker and the pending roots), and the first open can be slow on a large `telemetry.db`. A hook that starts during migration may drop its event once (2 s busy timeout), which is the same failure mode as today.
- **Regulated:** none. No personal data beyond local paths, and nothing leaves the machine.

## Skills applied

- **rust-engineering.** Workspace layering (`core` holds all logic, and `cli`/`web` stay thin), the fmt/clippy/test gate in AC21, and no `unwrap` outside tests. Deliberate deviations, to fit the existing code: errors stay `String` and `(u16, code)` instead of `thiserror`, and the CLI keeps its hand-written `Args` instead of `clap`.
- **clean-architecture.** Scaled to the change. `db` and `migrate` are adapters inside `core`, behind the existing use-case functions. The CLI, MCP and web call the same core functions, so no rule is duplicated. There is no port trait, because there is one store and tests use real SQLite.
- **clean-code.** Removes dead pieces (per-process locks, file path helpers, ponytail comments that this change resolves). No speculative abstractions.
- **clean-test.** Behaviour tests through public APIs. Multi-process tests prove each closed lock gap 20 out of 20 times. Fixture-based migration tests compare against values computed from the fixture. Tests are deterministic with an injected home and a fake keychain.
