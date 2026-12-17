# Spec: v3 P0, split the Rust code into a Cargo workspace without changing behavior

## Requirements

Each requirement traces to the intent (P = Problem, O = Outcome, W = Who, S<n> = Signal of success n).

- **R1 Workspace layout.** The root `Cargo.toml` is a virtual workspace with members `crates/core`, `crates/app` and `crates/cli`. `rust-cli/` no longer exists. (P, O, S4)
- **R2 Markdown moves to `assets/`.** `core/{agents,commands,templates}` move to `assets/` as pure renames, and every `include_str!` points at the new path. No `../core/` or `rust-cli/` paths remain in `crates/` or `assets/`. (P: naming clash, S4, S5)
- **R3 New `dtech-aidlc-app` binary.** It has two subcommands. `mcp [--project <dir>]` runs today's stdio MCP server. `serve [--port <n>]` runs today's monitor. Neither adds tools, routes, flags or state. (O, S6, S7)
- **R4 `dtech-aidlc-mcp` alias.** The alias stays for one release, and its behaviour is byte-identical to `dtech-aidlc-app mcp`. The deprecation is recorded in `CHANGELOG.md`. (W: installed repos, O, S6)
- **R5 The CLI does not change.** `dtech-aidlc` keeps every command, including `monitor [--port]`, with byte-identical help text and output. (O, S7, S9)
- **R6 `install` output does not change.** `dtech-aidlc install` writes the same files and the same `.mcp.json` as v2.12.0. (W: installed repos, S8)
- **R7 Tests pass, and their logic does not change.** `cargo test --workspace` runs at least the 108 baseline tests. The diff under `tests/` is limited to crate names in `use` lines. (S1, S2)
- **R8 CI and lint cover the whole workspace.** `ci.yml` runs build, test and clippy with `--workspace`, and CI passes. (S3)
- **R9 Docs point at the new layout.** README, the cheatsheet, the runbook, `.gitignore` and the Tailwind source comment refer to `assets/` and `crates/`. (W: contributors, S5)
- **R10 Version and install command.** The version is 2.13.0 across all crates, with a CHANGELOG entry. The README documents a working `cargo install` command for the virtual workspace. (Open question 5, O)

## Design

### Decisions on the intent's open questions

| # | Question | Decision | Rationale |
|---|---|---|---|
| 1 | `dtech-aidlc monitor` in P0. Does `cli` depend on `app`? | **Keep `dtech-aidlc monitor [--port]` working in-process.** `cli` depends on `core` and on the **library** of `app`, and calls `dtech_aidlc_app::monitor::run(&root, port)` exactly as it does today. `dtech-aidlc-app serve` calls the same function. | This keeps behaviour unchanged. Spawning `dtech-aidlc-app` would require that binary on PATH and could fail where the command works today. The dependency graph cli → app → core has no cycle. P1 can revisit this. |
| 2 | What `install` writes into `.mcp.json` | **No change.** It keeps writing `{"command": "dtech-aidlc-mcp", "args": ["--project", "."]}`. `tests/install.rs:42` stays as it is. | This is the least disruptive option. Install output stays byte-identical (S8), and the alias exists precisely for this case. The release that removes the alias must first switch `install` to `dtech-aidlc-app` with `["mcp", "--project", "."]`. The CHANGELOG records this. |
| 3 | Which package owns `tests/`, given that `CARGO_BIN_EXE_*` is set per package | **`crates/cli` owns `tests/`.** The files stay at the repo root and are declared as 9 `[[test]]` entries with `path = "../../tests/<name>.rs"`. Both `dtech-aidlc` and the alias `dtech-aidlc-mcp` are bins of `crates/cli` (see 4). As a result, `env!("CARGO_BIN_EXE_dtech-aidlc")` and `env!("CARGO_BIN_EXE_dtech-aidlc-mcp")` in `tests/common/mod.rs`, `tests/telemetry.rs` and `tests/session_usage.rs` resolve **without edits**. | No test file is moved or re-plumbed. The only test edits are `use dtech_aidlc::` → `use dtech_aidlc_core::`. No test reads paths relative to the working directory (checked with grep), so the change of package directory is safe. |
| 4 | What the alias looks like | **A second `[[bin]]` in `crates/cli`.** The file is `crates/cli/src/bin/dtech-aidlc-mcp.rs`, a copy of today's `rust-cli/mcp_main.rs` that calls `dtech_aidlc_app::mcp::run(args)`. It is kept through 2.13.x and removed in the next release after 2.13.x, at the earliest. The CHANGELOG 2.13.0 entry marks it deprecated. | `cargo install --path crates/cli` installs the same two binaries as v2.12.0 did, so an upgrade keeps old repos working. It also gives tests the binary locators (see 3). The MCP server name in `initialize` stays `"dtech-aidlc-mcp"`, and so do the error and usage strings. Both entry points therefore give byte-identical output. |
| 5 | Version and install command | **Bump to 2.13.0**, with `[workspace.package] version = "2.13.0"`. Each crate sets `version.workspace = true`, so `CARGO_PKG_VERSION` (from `--version` and the MCP `serverInfo.version`) is the same everywhere. README and cheatsheet: `cargo install --path crates/cli --locked` (installs `dtech-aidlc` and `dtech-aidlc-mcp`) and `cargo install --path crates/app --locked` (installs `dtech-aidlc-app`). | A new binary is additive, so this is a minor version. 3.0.0 is left for the release that removes the alias or brings P1/P2. The `cli` package keeps the name **`dtech-aidlc`**, so `cargo install` replaces the v2.12.0 install record instead of leaving a second one behind. |
| 6 | `app serve` scope in P0 | **Only today's monitor.** It takes the same `--port <n>` flag (validated by `monitor::parse_port`) and uses the current directory as root. It prints the same per-run random token on stderr. It has no board, no fixed token, no `--project` and no registry. | Everything else belongs to P1. Adding `--project` would be a new behaviour. |

### Crates and files

**Root `Cargo.toml`** (virtual workspace). It replaces the single package.
```toml
[workspace]
members = ["crates/core", "crates/app", "crates/cli"]
resolver = "2"

[workspace.package]
version = "2.13.0"
edition = "2021"
license = "MIT"
publish = false
rust-version = "1.100"

[workspace.dependencies]
serde_json = { version = "1.0", features = ["preserve_order"] }
rusqlite = { version = "0.32.1", features = ["bundled"] }
```

**`crates/core`**: package `dtech-aidlc-core`, lib `dtech_aidlc_core`, dependencies `serde_json` and `rusqlite`.
- `git mv rust-cli/{artifact,config,install,intent,repos,session_usage,stages,store,telemetry,util}.rs crates/core/src/`
- `git mv rust-cli/lib.rs crates/core/src/lib.rs`. Remove `pub mod mcp;` and `pub mod monitor;`, and update the header doc comment.
- `crates/core/src/stages.rs` gets mechanical path edits only:
  - `include_str!("../core/…")` → `include_str!("../../../assets/…")` (32 occurrences, including the one in the `expand_command_…` test).
  - `include_str!("../README.md")` → `"../../../README.md"`, and `"../docs/cheatsheet.md"` → `"../../../docs/cheatsheet.md"`.
  - In the module doc comment, `core/` → `assets/`.
- This crate has 29 unit tests (34 minus the 5 monitor tests).

**`crates/app`**: package `dtech-aidlc-app`, lib `dtech_aidlc_app` (`src/lib.rs`), bin `dtech-aidlc-app` (`src/main.rs`), dependencies `dtech-aidlc-core` (path) and `serde_json`.
- `git mv rust-cli/mcp crates/app/src/mcp` and `git mv rust-cli/monitor crates/app/src/monitor`. This includes `monitor/assets/*`, so `include_str!("assets/…")` in `http.rs` stays valid.
- `src/lib.rs` contains `pub mod mcp; pub mod monitor;`.
- In `mcp/` and `monitor/`, the only code edits are `crate::{intent,stages,util,telemetry}` → `dtech_aidlc_core::…`. Any other change to `monitor/http.rs` or `mcp/protocol.rs` is out of scope (see Risks).
- `src/main.rs` (new, about 30 lines) behaves as follows:
  - `mcp …` → `ExitCode::from(mcp::run(rest))`.
  - `serve [--port <n>]` → `monitor::run(Path::new("."), port)`. On `Err(e)` it prints `dtech-aidlc-app: {e}` to stderr and exits 1, as the CLI does.
  - No argument, `help`, `--help` or `-h` → prints usage to stdout and exits 0.
  - Anything else → prints usage to stderr and exits 2.
- Usage text:
  ```
  dtech-aidlc-app mcp [--project <dir>]   stdio MCP server for one Claude Code session
  dtech-aidlc-app serve [--port <n>]      read-only dashboard on 127.0.0.1
  ```
- Edit the Tailwind source comment in `monitor/assets/tailwind.css` (lines 1-3): `rust-cli/monitor/assets/` → `crates/app/src/monitor/assets/`. `app.css` does not need a rebuild because the comment is not compiled.
- This crate has 5 unit tests, all in `monitor/http.rs`: `authenticated_session_queries_preserve_route_protections`, `assets_are_csp_safe`, `chart_js_is_served`, `intents_table_shows_usage` and `token_stays_in_the_header`.

**`crates/cli`**: package `dtech-aidlc`, `default-run = "dtech-aidlc"`, dependencies `dtech-aidlc-core`, `dtech-aidlc-app` and `serde_json`.
- `git mv rust-cli/main.rs crates/cli/src/main.rs`. Change only the imports: `use dtech_aidlc_core::{config, install, intent, repos, session_usage, telemetry, util}; use dtech_aidlc_app::monitor;`. `HELP` and the dispatch stay byte-identical.
- `git mv rust-cli/mcp_main.rs crates/cli/src/bin/dtech-aidlc-mcp.rs` and change `dtech_aidlc::mcp::run` to `dtech_aidlc_app::mcp::run`.
- The manifest declares two `[[bin]]` entries: `dtech-aidlc` (`src/main.rs`) and `dtech-aidlc-mcp` (`src/bin/dtech-aidlc-mcp.rs`). It also declares nine `[[test]]` entries for `artifact`, `config`, `e2e`, `install`, `intent_flow`, `mcp`, `repos`, `session_usage` and `telemetry`, each with `path = "../../tests/<name>.rs"`.

**`assets/`**: `git mv core assets`. File contents do not change.

**`tests/`**: the only edit is `dtech_aidlc::` → `dtech_aidlc_core::` in `use` lines and inline paths. Affected files: `artifact.rs`, `config.rs`, `install.rs`, `intent_flow.rs`, `repos.rs`, `session_usage.rs`, `telemetry.rs`, `e2e.rs` and `common/mod.rs`. No assertion, expected value or `CARGO_BIN_EXE_*` changes.

**Other files**:
- `Cargo.lock`: regenerate once, with no dependency version changes.
- `.github/workflows/ci.yml`: add `--workspace` to all three steps, which become `cargo build --locked --workspace`, `cargo test --locked --workspace --no-fail-fast` and `cargo clippy --locked --workspace --all-targets -- -D warnings`. The PATH line `$GITHUB_WORKSPACE/target/debug` stays valid, because the workspace target dir is still `target/`.
- `README.md`:
  - Line 96: replace the install line with the two `cargo install --path crates/{cli,app} --locked` lines.
  - Line 244: `rust-cli/monitor/assets/tailwind.css` → `crates/app/src/monitor/assets/tailwind.css`.
  - Line 246: `` [`core/`](core) `` → `` [`assets/`](assets) ``, and add a sentence on the layout: `crates/core` (library), `crates/app` (`dtech-aidlc-app`) and `crates/cli` (`dtech-aidlc`).
  - Keep the phrases the `loop_command_preserves_human_gates_and_test_boundary` test requires.
- `docs/cheatsheet.md:29`: use the same install lines as the README.
- `docs/runbook.md:295,299`: `rust-cli/…` → `crates/app/src/monitor/assets/…` and `crates/core/src/session_usage.rs`.
- `.gitignore` comment: "from core/" → "from assets/".
- `CHANGELOG.md`: add a new `## 2.13.0` entry with the new `dtech-aidlc-app mcp|serve`, the deprecation of `dtech-aidlc-mcp` (and that `install` still writes it until removal), the new install commands, and the `core/` → `assets/` move.
- Delete the untracked test leftover `rust-cli/monitor/.dtech-aidlc/`, so that `rust-cli/` is gone.
- Historical CHANGELOG lines and `docs/plans/**` stay as they are.

**Data, state and formats**: no change. The telemetry schema, `.dtech-aidlc/` state, the MCP tool list (`start`, `status`, `next`, `report`; no gate tool) and the HTTP routes stay as they are.

## Diagrams

Crate dependencies and binaries:

```mermaid
flowchart LR
  subgraph cli["crates/cli (package dtech-aidlc)"]
    CLIBIN["bin dtech-aidlc<br/>src/main.rs"]
    ALIAS["bin dtech-aidlc-mcp (alias, deprecated)<br/>src/bin/dtech-aidlc-mcp.rs"]
  end
  subgraph app["crates/app (package dtech-aidlc-app)"]
    APPBIN["bin dtech-aidlc-app<br/>src/main.rs: mcp | serve"]
    APPLIB["lib dtech_aidlc_app<br/>mcp/, monitor/"]
  end
  subgraph core["crates/core (package dtech-aidlc-core)"]
    CORELIB["lib dtech_aidlc_core<br/>intent, stages, artifact, config, store,<br/>telemetry, repos, session_usage, install, util"]
  end
  ASSETS[("assets/<br/>agents, commands, templates")]
  TESTS["tests/*.rs<br/>[[test]] of crates/cli"]
  CLIBIN --> CORELIB
  CLIBIN -- "monitor::run" --> APPLIB
  ALIAS -- "mcp::run" --> APPLIB
  APPBIN --> APPLIB
  APPLIB --> CORELIB
  CORELIB -. "include_str! ../../../assets" .-> ASSETS
  TESTS --> CORELIB
  TESTS -. "CARGO_BIN_EXE" .-> CLIBIN
  TESTS -. "CARGO_BIN_EXE" .-> ALIAS
```

MCP and monitor entry flows (new and kept paths reach the same functions):

```mermaid
sequenceDiagram
  participant CC as Claude Code (.mcp.json)
  participant U as User shell
  participant ALIAS as dtech-aidlc-mcp
  participant APP as dtech-aidlc-app
  participant CLI as dtech-aidlc
  participant MCP as dtech_aidlc_app::mcp::run
  participant MON as dtech_aidlc_app::monitor::run
  participant CORE as dtech_aidlc_core
  CC->>ALIAS: spawn --project . (install output unchanged)
  ALIAS->>MCP: args
  U->>APP: mcp --project <dir>
  APP->>MCP: args after "mcp"
  MCP->>CORE: intent::start/status/next/report
  U->>CLI: monitor [--port n]
  CLI->>MON: run(".", port)
  U->>APP: serve [--port n]
  APP->>MON: run(".", port)
  MON->>CORE: telemetry::query/usage
  MON-->>U: stderr "monitor: http://127.0.0.1:PORT/#token=..."
```

Use case, class, ER and state diagrams: none. There are no new actors or goals, and no type, data or state changes.

## Acceptance criteria

`OLD` is a v2.12.0 build, made with `git worktree add "$S/v212" main && cargo build --locked --manifest-path "$S/v212/Cargo.toml" --target-dir "$S/v212-target"` and then `OLD="$S/v212-target/debug"`. `NEW=target/debug` after `cargo build --locked --workspace`. `$S` is any scratch dir.

- **AC1 (R1, R2; S4)**
  - `test -f crates/core/src/lib.rs && test -f crates/app/src/main.rs && test -f crates/app/src/lib.rs && test -f crates/cli/src/main.rs && test ! -e rust-cli && test ! -e core && echo ok` prints `ok`.
  - `cargo metadata --no-deps --format-version 1 | jq -r '.workspace_members|length'` prints `3`.
- **AC2 (R2; S4)**
  - `git diff main --summary -M -- core assets | grep -c '(100%)'` equals `git ls-tree -r --name-only main core | wc -l`.
  - `git diff main --summary -M -- core assets | grep -v '^ rename'` prints nothing. Every file is a pure rename with no content change.
- **AC3 (R2, R9; S5)**
  - `grep -rn '"\.\./core/\|rust-cli/' crates assets` prints nothing (exit 1).
  - `git grep -n 'rust-cli\|\[`core/`\]' -- README.md docs/cheatsheet.md docs/runbook.md .gitignore` prints nothing.
  - `grep -n 'crates/cli\|crates/app\|assets/' README.md` shows the install lines and the line-244 and line-246 references.
- **AC4 (R7; S1)**
  - `cargo test --workspace --locked --no-fail-fast 2>&1 | grep '^test result'` shows only `ok` lines.
  - The sum of `passed` is at least 108: core unit 29, app unit 5, and integration tests artifact 4, config 4, e2e 6, install 9, intent_flow 8, mcp 4, repos 7, session_usage 15, telemetry 17.
  - `ignored` is 0 everywhere, and `git grep -n '#\[ignore\]' crates tests` prints nothing.
- **AC5 (R7; S2)**
  - `git diff main -M -- tests/ | grep '^[-+][^-+]' | grep -v 'dtech_aidlc_core\|dtech_aidlc::'` prints nothing.
  - `git diff main -- tests/ | grep -c CARGO_BIN_EXE` prints `0`.
- **AC6 (R8; S3)**
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` exits 0.
  - `grep -c -- '--workspace' .github/workflows/ci.yml` prints `3`.
  - The PR's CI run is green on windows-latest and macos-latest. ubuntu-latest is best-effort, as today.
- **AC7 (R3, R4; S6)**: with `T=$(mktemp -d)` and `REQ` set to three newline-delimited lines (the `initialize` from `tests/common/mod.rs::init()`, then `{"jsonrpc":"2.0","method":"notifications/initialized"}`, then `{"jsonrpc":"2.0","id":1,"method":"tools/list"}`):
  - `printf '%s\n' "$REQ" | $NEW/dtech-aidlc-app mcp --project "$T" > a.out` and `printf '%s\n' "$REQ" | $NEW/dtech-aidlc-mcp --project "$T" > b.out` both exit 0, and `diff a.out b.out` is empty.
  - `tail -1 a.out | jq -r '[.result.tools[].name]|sort|join(",")'` prints `next,report,start,status`.
  - `$NEW/dtech-aidlc-mcp --bogus; $NEW/dtech-aidlc-app mcp --bogus` both print `dtech-aidlc-mcp: usage: dtech-aidlc-mcp [--project <dir>]` and exit 1.
  - `tests/mcp.rs` (4 tests, run against the alias) passes as part of AC4.
- **AC8 (R3, R5; S7)**
  - Given `$NEW/dtech-aidlc-app serve` is started in a repo, then stderr shows `monitor: http://127.0.0.1:<port>/#token=<32 hex>`.
  - When `curl -s -o /dev/null -w '%{http_code}'` requests `/` and `/api/…` (as in `http.rs` tests) without a token, with `Authorization: Bearer <token>`, and with a foreign `Host:` header, then the status codes equal those from `$NEW/dtech-aidlc monitor` and from `$OLD/dtech-aidlc monitor` for the same requests.
  - `$NEW/dtech-aidlc-app serve --port 0` prints `dtech-aidlc-app: --port needs a whole number from 1 to 65535` and exits 1.
  - `cargo test -p dtech-aidlc-app` reports 5 passed, including `token_stays_in_the_header`.
  - `$NEW/dtech-aidlc-app` with no args prints usage and exits 0. `$NEW/dtech-aidlc-app foo` exits 2.
- **AC9 (R6; S8)**
  - `A=$(mktemp -d); B=$(mktemp -d); (cd $A && $OLD/dtech-aidlc install); (cd $B && $NEW/dtech-aidlc install); diff -r $A $B` is empty. The stdout of both installs is identical, and `.mcp.json` contains `"command": "dtech-aidlc-mcp"`.
  - With `$NEW` on PATH, piping the AC7 `REQ` to the command and args read from `$B/.mcp.json` (run in `$B`) returns a `tools/list` result.
- **AC10 (R5; S9)**
  - `diff <($OLD/dtech-aidlc --help) <($NEW/dtech-aidlc --help)` is empty.
  - In two fresh temp repos (one per build, both after `install`), run the same sequence: `start "sample idea"`, `status`, `next`, write a valid `intent.md` from the template, `report plan`, `reject <id> plan --note x`, `report plan`, `approve <id> plan`.
  - The outputs, compared with `diff` after `sed -E 's/[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z?//g'` removes timestamps, are empty.
  - `$NEW/dtech-aidlc --version` prints `dtech-aidlc 2.13.0`. This is the only expected difference.
- **AC11 (R10)**
  - `grep -m1 '^## ' CHANGELOG.md` prints `## 2.13.0`. That section mentions `dtech-aidlc-app`, the `dtech-aidlc-mcp` deprecation, and `cargo install --path crates/cli`.
  - `cargo install --path crates/cli --locked --root "$S/inst" && cargo install --path crates/app --locked --root "$S/inst" && ls "$S/inst/bin"` lists `dtech-aidlc`, `dtech-aidlc-app` and `dtech-aidlc-mcp`.
- **AC12 (R1, R10)**
  - `git diff main -- Cargo.lock` changes only entries for `dtech-aidlc`, `dtech-aidlc-app` and `dtech-aidlc-core`. No third-party `version =` line changes.

## Risks

- **critical: monitor security must not regress.** `monitor/http.rs` and `monitor/mod.rs` move verbatim: the bearer token, Host/Origin checks, CSP-safe assets, loopback-only bind and the per-run random token. The reviewer must confirm that `git diff main -M -- crates/app/src/monitor` has only `crate::` → `dtech_aidlc_core::` edits and the `tailwind.css` comment edit. Any other change sends this intent back to Design.
- **critical: no gate tool over MCP.** `mcp/mod.rs` moves verbatim (only the `crate::` path edits). The `tools/list` check in AC7 must show exactly `next,report,start,status`.
- **Compatibility: installed repos.** `.mcp.json` still runs `dtech-aidlc-mcp`, so the alias is required. Users who only run `cargo install --path crates/app` would lose the alias. The README makes `crates/cli` the primary install command, and that command installs the alias. When the alias is removed later, `install` must switch first, and users must re-run `install` or edit `.mcp.json`. This is recorded in the CHANGELOG. **critical** for the future removal release, not for P0.
- **Compatibility: install command.** `cargo install --path .` fails on a virtual workspace. The README, cheatsheet and CHANGELOG are updated. The `cli` package keeps the name `dtech-aidlc`, so cargo's install record replaces the old one instead of duplicating it.
- **Build: `include_str!` paths that leave the crate (`../../../assets`, `../../../README.md`).** This works for path and workspace builds. The crates are `publish = false`, so packaging is not affected. Windows CI resolves `/` paths in `include_str!`, and LF is kept by the existing `core.autocrlf false` step.
- **Build: `Cargo.lock` churn under `--locked`.** The builder regenerates the lock once (`cargo build --workspace` without `--locked`) and commits it. AC12 guards against dependency drift.
- **Tests: package directory changes.** Integration tests now run with their working directory set to `crates/cli`. A grep found no paths relative to the working directory in `tests/`. If any appear, fix them by locating files relative to `CARGO_MANIFEST_DIR`, as a path-only change.
- **Data:** no schema or state changes. There is no regulated data in scope.
- **Scope creep:** P1 and P2 items (registry, fixed token, `/settings`, `--project` on `serve`, board) are out of scope. A diff that touches them is rejected at review.

## Skills applied

- ponytail (session mode, level full). It constrained the design to the shortest diff:
  - The alias is placed in `crates/cli`, so test binary locators need no edits.
  - The monitor stays in-process, with no exec or IPC.
  - `serve` gets no new flags.
- No organization brand, security, compliance, UX or architecture skills are available in this environment. Monitor and MCP security constraints come from the existing code and are listed under Risks.
