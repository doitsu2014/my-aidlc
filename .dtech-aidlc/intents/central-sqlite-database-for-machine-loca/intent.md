# Intent: Central SQLite database for machine-local state

## Problem

The requester asked: "Apps should have 1 center database to store all setting, monitor data, tasks management. Database is SQLite."

Today the state that belongs to one machine is spread over many separate files, and several of them are not safe when two processes write at once (`docs/architecture/02-state.md`):

- **Machine home** (`~/.dtech-aidlc`): `registry.json`, `app.json`, `settings-audit.jsonl`.
- **Each hub**: `tasks/t-NNNN/task.json`, `intents/<id>/runner.json`, `ai-tests.json`, `settings-audit.jsonl` and `extensions-audit.jsonl`.
- **Each repo and hub**: its own `telemetry/telemetry.db`.

The Monitor opens one database for every registered root (BRD 03, BR-MON-02). BRD 03 §12 names the risk: "many large databases slow the page. Upgrade path: a central index, only if measured."

The architecture doc lists these gaps as "Not locked":
- "**Registry:** writes are last-write-wins." The code says the same at `crates/core/src/home.rs:177`: "ponytail: last-write-wins on concurrent installs".
- "**`runner.json` and `ai-tests.json`:** their locks are per process only, so the CLI and the web server can race on them." The code says the same at `crates/core/src/runner.rs:89` and `crates/core/src/runner_loop.rs:625`.
- `*-audit.jsonl` files use "`O_APPEND` without a lock", which is only "line-atomic in practice".

The requester already made these decisions:
- One database per machine at `~/.dtech-aidlc/dtech-aidlc.db`, which respects `$DTECH_AIDLC_HOME`.
- It holds all machine-local state: the registry, app settings, the settings and extension audit logs, telemetry for every project, hub tasks, runner state and AI profile test results.
- Existing files are migrated once, on first open. After that the database is the source of truth.
- The current lock gaps close through SQLite transactions.

The idea itself names a solution (proposed by the requester): SQLite, one file for each machine.

**Conflicts with current BRDs:**
- BRD 03 scope says "**Out:** a central telemetry database".
- BR-MON-02 says "Read each root's own `telemetry.db`; no central database".

Both must be revised if this intent is approved.

## Who

- **Affected:** developers on Mode 1 repos and hub owners on Mode 2, who use the CLI, the MCP server and the web app (Board, Monitor, Settings) on one machine. The runner and Claude Code telemetry hooks also write this state.
- **Asked:** the repository owner, who sent the request quoted above and chose the scope, the token handling and delivery as a dtech-aidlc intent.
- **Decides:** the repository owner, at the Plan and Design gates.

## Outcome

- All machine-local state listed under Problem lives in one SQLite database, in the dtech-aidlc home folder.
- The CLI, MCP and web app read and write that state only there.
- Concurrent writers can no longer lose an update to that state.
- On a machine that upgrades, existing files are carried over automatically on the first open, so no registered root, setting, task, runner state, test result, audit entry or telemetry history is lost.
- The Monitor reads telemetry for every registered root from that one database.
- Files that are shared through git, the board token and the keychain secrets work exactly as they do today.

## Signals of success

1. **Migration completeness.** Take a fixture home with these files:
   - `registry.json` with at least 2 roots, one of them a hub
   - `app.json` with a non-default port
   - machine and hub `settings-audit.jsonl`, and `extensions-audit.jsonl`
   - a repo `telemetry.db` and a hub `telemetry.db` with `events` and `usage_turns` rows
   - at least 2 `tasks/t-NNNN/task.json`
   - at least 1 `runner.json`
   - `ai-tests.json`

   After the first command runs, `dtech-aidlc.db` exists. The CLI and web app then show the same roots, port, audit entries, tasks, runner states, AI test results, Monitor totals (event counts and token sums) as before the migration. A test asserts each one.
2. **Migration runs once.** A second start does not import anything again: row counts stay the same. If an old-format file changes after migration, the database does not pick up the change. A test checks this.
3. **Lock gaps closed.** A test uses N ≥ 2 separate processes, for example the CLI and the web server:
   - concurrent registry adds keep every root (none lost)
   - concurrent `runner.json`-equivalent updates keep every update
   - concurrent AI test result merges keep every update

   Today these tests would fail or be flaky. With the change they pass 20 runs out of 20.
4. **Home path is respected.** With `DTECH_AIDLC_HOME=/tmp/x`, the database is created at `/tmp/x/dtech-aidlc.db` and nothing is written to `$HOME/.dtech-aidlc`. A test checks this.
5. **Out-of-scope files are unchanged.** A test compares hub and repo files before and after migration and normal operations:
   - `config.json`, `repos.json`, `intents/<id>/state.json`, the intent markdown and extension files are still read from and written to their current paths
   - `token` is still a mode 0600 file
   - no secret value appears in `dtech-aidlc.db`: a grep for the test key or PAT finds nothing
6. **No data loss on bad input.** An invalid `registry.json` or `app.json` found during migration is reported with its full path and is never silently dropped or overwritten, which keeps the intent of BR-REG-06. A test checks this.
7. **Parity holds.** The existing CLI, MCP and web parity tests and the full `cargo test` suite pass.
8. **Docs match.** `docs/architecture/02-state.md` and BRD 03 (BR-MON-02, scope) describe the central database, and BRDs 02, 05, 08 and 11 are updated wherever they name the old files.

## Out of scope

**Will not do:**
- Moving git-shared files into the database: `config.json`, `repos.json`, `intents/<id>/state.json`, intent markdown and extensions stay files.
- Moving the board token: it stays a 0600 file.
- Moving secrets: AI keys and the GitHub PAT stay in the OS keychain.
- Adding per-intent locks for `state.json`. That is already out of scope in BRD 00 §9.
- A network database, a server-side store, or syncing between machines.

**Open questions (for Design or the requester):**
1. **Are hub tasks git-shared?** Is `<hub>/.dtech-aidlc/tasks/` ever committed or shared between machines? If it is, moving tasks into a machine-only database changes what a hub carries with it.
2. **What happens when a hub or repo moves?** If a hub or repo is moved, copied to another machine or deleted, what happens to its rows (tasks, runner state, telemetry)? Are they keyed by path, by `hub_id`, or by something else?
3. **Run logs and `runner.lock`.** `runs/<stage>-<n>.log` and `runner.lock` are not in the requested list. Do they stay files?
4. **Rollback and downgrade.** After migration, should the old files be left in place, renamed or deleted? What should an older binary do when it finds only the database?
5. **Task id allocation.** Task ids are reserved today through `create_dir` (`t-NNNN`). Must the id format and numbering stay exactly the same?
6. **Hook write load.** The `collect-session` hooks write telemetry from every repo into one shared database. Is a single database's write contention acceptable, or does it need a measured limit (today: a 2 s busy timeout for each database)?
7. **Telemetry opt-out.** Does `DTECH_AIDLC_TELEMETRY=off` keep exactly its current meaning?
