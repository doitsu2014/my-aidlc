# Intent: v3 P0, split the Rust code into a Cargo workspace without changing behavior

## Problem

The v3 plan (`docs/plans/v3-core-app-hub/v3-core-app-hub.md`, status "ready", decided 2026-12-16) adds a machine-wide monitor (P1) and a standalone hub with tasks, a board and a runner (P2). Both need a clean split between a reusable library (`core`), a long-running/stdio orchestration app (`app`) and the thin CLI (`cli`). Today everything is one package:

- `Cargo.toml` is a single package `dtech-aidlc` 2.12.0 with `[lib] path = "rust-cli/lib.rs"` and two bins: `dtech-aidlc` (`rust-cli/main.rs`) and `dtech-aidlc-mcp` (`rust-cli/mcp_main.rs`).
- `rust-cli/mcp/` (about 400 lines, stdio) and `rust-cli/monitor/` (about 550 lines, HTTP on localhost) both live inside the library and call `lib.rs` directly.
- The plan notes a naming clash: `core/` already exists and holds the markdown agents, commands and templates, embedded with `include_str!("../core/templates/...")` in `rust-cli/stages.rs`. A Rust crate called `core` cannot sit next to it (plan, "Hiện trạng" and Decision 1).

P0 in the plan, "Tách workspace, không đổi hành vi" ("split the workspace, change no behavior"), says:

- Move `rust-cli/*.rs` to `crates/core/src/`. Move `rust-cli/mcp` and `rust-cli/monitor` to `crates/app/src/`. Move `rust-cli/main.rs` to `crates/cli/src/`.
- Rename the markdown `core/` to `assets/` and fix the asset embed paths. The plan says `install.rs`; the `include_str!` calls are actually in `stages.rs`.
- Replace the `dtech-aidlc-mcp` binary with `dtech-aidlc-app mcp`. Keep a `dtech-aidlc-mcp` alias for one release so repos that are already installed keep working.
- Done when `cargo test --workspace` passes and the existing e2e/install tests need no logic changes.

The target layout (plan, "Cấu trúc đề xuất"): `crates/core` (lib), `crates/app` (bin `dtech-aidlc-app` with `mcp` = stdio MCP server, `serve` = HTTP monitor + board daemon), `crates/cli` (bin `dtech-aidlc`), `assets/`, and `tests/` kept as they are but pointed at the new crates.

Open questions for Design (not guessed here):

1. **`dtech-aidlc monitor` in P0.** The monitor moves to `crates/app`, and `app serve` is its future home. Should `dtech-aidlc monitor [--port]` keep working in P0, as "no behavior change" suggests (for example the CLI delegates to or execs `dtech-aidlc-app serve`)? Or is `dtech-aidlc-app serve` the only entry from now on? Also, should `cli` depend on `app`, or only on `core`?
2. **What `install` writes into `.mcp.json`.** `rust-cli/install.rs:158` writes `{"command": "dtech-aidlc-mcp", "args": ["--project", "."]}`, and `tests/install.rs:42` asserts `"dtech-aidlc-mcp"`. Should P0 keep writing the alias (the test stays as it is), or switch to `dtech-aidlc-app` with `["mcp", "--project", "."]`? Switching means editing an assertion, which is arguably not a "logic" change.
3. **Where the integration tests live.** `tests/common/mod.rs:52` uses `env!("CARGO_BIN_EXE_dtech-aidlc-mcp")`. Cargo only sets that for bins in the same package as the test. Which package owns `tests/`, and how do the tests find the `dtech-aidlc`, `dtech-aidlc-app` and alias binaries?
4. **What the alias looks like.** Is it a second `[[bin]]` in `crates/app` that behaves like `dtech-aidlc-app mcp`, or something else? Which release removes it, and is that recorded in `CHANGELOG.md`?
5. **Version and install command.** Does P0 bump the version (2.12.0 to 3.0.0, or 2.13.0)? Once the root is a virtual workspace, `cargo install --path . --locked` (README line 96) stops working. What install command do we document?
6. **`app serve` in P0.** Is `serve` just today's monitor, with the same flags, a per-run token and no board? (P1 adds the fixed token, the registry and `/settings`.)

## Who

- **dtech-aidlc maintainers.** They build P1 and P2 on top of this split and need `core` usable as a library from both `app` and `cli`.
- **Users with repos that already have dtech-aidlc installed.** Their `.mcp.json` runs `dtech-aidlc-mcp`, and their Claude Code sessions must keep connecting after they upgrade.
- **Contributors.** They edit prompts and templates and need to know where they live now (`assets/` instead of `core/`). The README (line 246) and the stage doc comments point at `core/` today.

## Outcome

The repo is a Cargo workspace with `crates/core`, `crates/app` and `crates/cli`, and the markdown lives in `assets/`. Every existing command, MCP tool, install output and monitor behaves exactly as before. The only user-facing difference is the new `dtech-aidlc-app` binary (`mcp`, `serve`), and `dtech-aidlc-mcp` still works as an alias for one release. P1 and P2 can start without any more file moves.

## Signals of success

Each signal can be checked by running a command or reading a file.

1. `cargo test --workspace --locked` exits 0. It runs at least the 108 tests that pass today: 34 unit tests in the lib, plus integration tests artifact 4, config 4, e2e 6, install 9, intent_flow 8, mcp 4, repos 7, session_usage 15, telemetry 17. None are skipped or `#[ignore]`d.
2. `git diff main -- tests/` shows only path or binary-locator changes, such as crate names in `use` lines and `CARGO_BIN_EXE_*`. No assertion is removed and no expected value changes, unless Design resolves open question 2 otherwise and says so explicitly.
3. `cargo clippy --locked --workspace --all-targets -- -D warnings` exits 0, and CI (`.github/workflows/ci.yml`) is green on the PR.
4. Layout: `crates/core/src/lib.rs`, `crates/app/src/main.rs` and `crates/cli/src/main.rs` exist. The root `Cargo.toml` has a `[workspace]` with those three members. `rust-cli/` and the markdown `core/` no longer exist. `assets/agents`, `assets/commands` and `assets/templates` exist with the same files, which `git diff --stat -M` shows as renames.
5. `grep -rn '"\.\./core/\|rust-cli/' crates assets` finds no stale embed or path references. README and contributor notes point at `assets/` and `crates/`.
6. `dtech-aidlc-app mcp --project <dir>` answers the MCP stdio handshake with the same tools as today (`start`, `status`, `next`, `report`) and no gate tool. `dtech-aidlc-mcp --project <dir>` gives identical output. The existing `tests/mcp.rs` suite passes against both, or against the alias at minimum.
7. `dtech-aidlc-app serve` (and `dtech-aidlc monitor`, if open question 1 keeps it) starts the current monitor on 127.0.0.1 with today's security: bearer token, Host/Origin check, `token_stays_in_the_header`. The existing telemetry/monitor tests pass unchanged.
8. `dtech-aidlc install` into a temp dir produces the same files and `.mcp.json` as v2.12.0 (or the agreed new command, per open question 2), and an MCP session started from that `.mcp.json` connects.
9. `dtech-aidlc --help` (usage text) and the outputs of `start`, `status`, `next`, `report`, `approve`, `reject` on a sample intent are byte-identical to a v2.12.0 build. Spot-check this by diffing the output of both builds.

## Out of scope

- **P1, Mode 1 + machine-wide monitor (follow-up intent):** `~/.dtech-aidlc/registry.json` and auto-registration on `install`; `app serve` reading several roots' `telemetry.db`; the `/monitor` Repo filter and `root=` parameter; the fixed token in `~/.dtech-aidlc/token`, `dtech-aidlc-app token show|rotate`; `/settings` (token, port, registry); the top horizontal menu.
- **P2, Mode 2 hub (follow-up intents, likely several):** `init --hub`; tasks (`task.json`, `dtech-aidlc task new|list|show|done`); intent `task`, `repo_hints[]` and `repos[]`; AI-chosen repos and `## Affected repos` validation; the runner spawning `claude -p` with worktrees and `aidlc/<intent-id>` branches; gate policy (`delegated`/`human`), approving on the board, and audit; `max_parallel`, `stage_timeout` and runner states; board routes `/board*`; GitHub repos, `gh`/PAT auth and keychain; AI profiles/endpoint/key settings; two-layer extensions and `core::extension::resolve`.
- Changing any behavior: no new commands beyond `dtech-aidlc-app mcp|serve` and the alias, no telemetry schema or state format changes, no MCP tool changes.
- Removing the `dtech-aidlc-mcp` alias. That happens in a later release.
- The plan's own out-of-scope items: multi-machine sync, per-intent locks, a central telemetry DB.
