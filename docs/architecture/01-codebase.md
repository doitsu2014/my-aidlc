# 01 · Codebase

## Workspace

A Cargo workspace (`Cargo.toml`) with three members. Workspace version is 2.43.0, edition 2021, `rust-version` 1.100.

```mermaid
flowchart TB
    subgraph cli["crates/cli"]
        bin1["dtech-aidlc<br/>src/main.rs · admin.rs · settings.rs · task_delete.rs · monitor.rs"]
        bin2["dtech-aidlc-mcp<br/>src/bin/dtech-aidlc-mcp.rs → src/mcp/"]
    end
    subgraph web["crates/web"]
        bin3["dtech-aidlc-web<br/>src/main.rs · src/monitor/ (server)"]
        app["src/app/ (Leptos UI)<br/>SSR + wasm hydrate"]
    end
    core["crates/core<br/>dtech-aidlc-core"]
    assets[("assets/<br/>agents · commands · templates")]
    bin1 --> core
    bin2 --> core
    bin3 --> core
    bin3 --> app
    assets -->|"include_str!"| core
```

**Dependency rule:** apps depend on `core`; `core` depends on no app. The CLI's only dependencies are `dtech-aidlc-core` and `serde_json`, so it has no HTTP client and calls core in-process. The web crate adds axum 0.8, hyper 1, tokio, leptos and leptos_axum behind the `ssr` feature (the default), and web-sys behind `hydrate`.

## Core module map

| Module | Responsibility | Key functions |
|---|---|---|
| `intent` | Intent state machine | `start`, `status`, `next`, `report`, `gate`, `approve`, `reject`, `back`, `skip`, `close`, `agent_review`, `decide`, `detail` |
| `state_file` | The only writer of an intent's `state.json`: compare and save under the state lock | `read`, `change`, `create` |
| `stage_edit` | Saves a stage file that a person edited, and resets the later stages | `status`, `save` |
| `images` | Images of chats and tasks: checks, files, rows, deletion | `inspect`, `store_draft`, `bind_message`, `bind_task`, `delete_owner`, `sweep` |
| `mockups` | The HTML mockups of an intent | `list`, `read` |
| `ai_caps` | Which levels, parameters and images each model takes, with the source of each row | `row`, `works`, `offers`, `image_mark` |
| `stages` | The 6 stages, 7 agents and 9 commands, embedded from `assets/` | `STAGES`, `AGENTS`, `COMMANDS`, `get`, `index`, `default_model` |
| `task` | Hub tasks (Task → Intent) | `new`, `list`, `show`, `done`, `add_intent`, `suggest_done`, `detail` |
| `hub` | Hub creation and hub-wide settings | `init`, `find`, `general`/`set_general`, `workflow`/`set_workflow` |
| `home` | Machine home, registry, board token, port | `dir`, `roots`, `register`, `active_hub`, `token*`, `rotate_token`, `effective_port` |
| `config` | `config.json`: gates, runner limits, models | `load`, `validate`, `gate_policy`, `runner_limits`, `model_for`, `DEFAULT_GATES` |
| `repos` | Repo lists for Mode 1 and the hub; affected repos parsed from `spec.md`; access checks | `load`, `load_hub`, `add_hub`, `edit_hub`, `delete_hub`, `affected`, `check` |
| `artifact` | Required `##` sections in artifacts and extension fragments | `check`, `headings`, `extension_headings` |
| `extension` | Layered agent and template extensions | `resolve`, `template_fragment`, `preview`, `listing`, `detail`, `save_hub` |
| `install` | Projects agents, commands, hooks, deny rules and MCP config into a repo | `install`, `sync_agent`, `with_model` |
| `db` | The machine database `<home>/dtech-aidlc.db` (WAL, 0600, symlink refused): schema, row key, open (runs the pending imports, one process open mutex) | `FILE`, `path`, `key`, `open`, `open_default` |
| `migrate` | One-time import of the old state files into the database; renames them to `<name>.migrated` | `machine`, `pending_roots`, `rename_all` |
| `audit` | Settings, extensions and removals audit (`audit` table) | `record`, `append`, `tail`, `lines` |
| `telemetry` · `store` | Workflow events and token usage: `telemetry` reads, `store` holds the telemetry SQL (one IMMEDIATE transaction each, retried while busy for up to 2 s) | `record`, `query`/`query_with`, `usage`/`usage_with`, `usage_report` · `record_event`, `record_session` |
| `session_usage` | Parses Claude Code transcripts into usage rows | `collect` |
| `parity` | Table of web route ↔ CLI command ↔ core function | `ROWS`, `missing` |
| `runner` · `runner_loop` | Runner state and the hub runner loop (`runner_loop` is `#[cfg(unix)]`) | see [04](04-runner.md) |
| `removal` | Removing a finished intent's worktrees; which intents Monitor hides | `plan`, `remove`, `hidden`, `last`, `events` |
| `task_deletion` | Deleting a task with the worktrees of its intents | `plan`, `delete`, `Confirmed`, `Refusal` |
| `losses` | What a worktree holds besides git's own lists: its folders and the git repositories inside, read without following links | `walk`, `digest_file` |
| `title_suggest` | Prompt, answer check and fallback of an intent title; no I/O | `prompt`, `clean`, `from_task` |
| `host_control` | Setting of host control; rules for folders and command text | `check_folder`, `check_command`, `turn_on`, `set_folders` |
| `host_sandbox` | The port `HostSandbox` and its adapters: `linux` (Landlock, seccomp, limits), `macos` (`sandbox-exec`, not in use yet) and `none`, which refuses everything | `processes` |
| `host_run` | A confirmed host command: start, supervisor, checks from the inside, output, stop, sweep, `tidy` | `Host` |
| `update` | Newer releases, kind of install, hold on new work, download, replacement and rollback | `check`, `Updater`, `Hold`, `journal::at_start` |
| `spawn` · `worktree` · `github` · `pr_status` · `ai` · `keychain` · `device_login` | Session spawn, git worktrees, GitHub access, AI profiles, secrets | see [04](04-runner.md) |
| `util` | Time, ids, `write_atomic`, `fingerprint`, `os_random`, `mask_secrets` | — |

## Embedded assets

`assets/agents/` (7 agents), `assets/commands/` (9 slash commands) and `assets/templates/` (stage templates) are compiled into core with `include_str!` in `stages.rs`; no build script is involved. `install` writes them into a repo's `.claude/`, and the runner passes them to `claude -p` directly. A change to a prompt therefore needs a rebuild and a re-install.

## Web build

- UI modules in `crates/web/src/app`:
  - `mod.rs` holds the shared parts, such as `Tabs`, `Menu` and `Modal`; `sidebar.rs`, `palette.rs`, `theme.rs` and `logo.rs` are the shell.
  - `board.rs` holds the Board, task and intent pages; `task_table.rs` and `task_delete.rs` are parts of the first two.
  - The intent page also uses `intent_state.rs` (what is loaded, open and drafted), `intent_status.rs` (status panel), `stage_cards.rs` (stage row and report), `gallery.rs` (images of a stage), `mockup.rs` (closed frame), `artifact_editor.rs` (edit a stage file) and `changes.rs` (Changes tab).
  - `host_card.rs` is the card of a host command; `settings_host.rs` and `settings_update.rs` are the tabs Host control and Updates.
  - `images.rs` adds images to a message or description. `profile_options.rs` holds the level, parameters and image marks of an AI profile.
  - `monitor.rs`, `extensions.rs` and `settings.rs` are the other pages.
  - `format.rs` holds pure rules, for example which actions an intent offers and what a decision may send.
- The UI is built by **cargo-leptos** into `target/site/pkg` (js, wasm, css). Tailwind v4 runs as cargo-leptos's standalone binary; there is no Node.
- `build.rs` embeds `target/site/pkg` into the server binary with `include_bytes!`. `site_check.rs` needs at least one `.js`, one `.wasm` and one `.css`; an incomplete site embeds nothing. `DTECH_AIDLC_WEB_SITE` overrides the site path.
- Chart.js 4.6.2 is vendored with `include_str!` and pinned by sha256.

## Build, test and CI

| Gate | Command |
|---|---|
| Tests | `cargo test --locked --workspace` |
| Lint | `cargo clippy --locked --workspace --all-targets -- -D warnings` |
| Site | `LEPTOS_TAILWIND_VERSION=v4.3.5 cargo leptos build --release` |

- **CI** (`.github/workflows/ci.yml`) runs on pull requests only.
  - `build-test` runs on Windows, macOS and Ubuntu.
  - `host-contract` runs the contract tests of host control, and the update of a real hub, on Linux and macOS. `host-docker` does the same in the image.
  - `site` runs on macOS and Ubuntu. It uses cargo-leptos 0.3.13 and downloads Tailwind, wasm-bindgen and wasm-opt, each checked against a pinned sha256. It also runs a wasm clippy, `cargo test -p dtech-aidlc-web` and a soft size budget (binary 25 MB, wasm 3 MB). It then runs fifteen browser scripts from `crates/web/browser-check/`: `monitor-remove`, `logo`, `suggest`, `task-delete`, `board-table`, `intent`, `check`, `assistant`, `layout`, `images`, `profiles`, `mockup`, `artifacts`, `updates` and `host-control`.
- **Tests:**
  - Unit tests sit inline.
  - Integration tests live in the root `tests/*.rs` (registered as `[[test]]` in `crates/cli/Cargo.toml`), with shared helpers in `tests/common/` and fake `claude` and `gh` scripts in `tests/fixtures/`.
  - `crates/web/tests/serve.rs` starts the real server binary; `update.rs` lets it update itself.
  - `crates/web/tests/host_*.rs` are contract tests of the sandbox on a real Linux kernel. With `HOST_CONTRACT=1` a missing precondition fails them.
  - `tests/docs.rs` compares the documents with the code and the release workflow.
  - `crates/web/browser-check/*.mjs` drive Chrome against a throwaway hub from `fixture.mjs`. `layout.mjs` checks size limits, repeated actions, sideways scroll, contrast, dialogs and the keyboard.
  - All tests are hermetic (NFR-TST-01).
- **Release:** a merge publishes nothing. Publishing a GitHub Release runs `release-assets.yml`, which builds three archives (Linux x86_64, macOS on both processors), installs them on clean machines with the steps of the [installation guide](../installation.md#2-install), and uploads them, `SHA256SUMS` last. `docker-release.yml` publishes the image. The tag must be `v` plus the version in `Cargo.toml`.

## Platform support

The Mode 1 CLI runs on macOS, Linux and Windows. The hub runner (`runner_loop`), process-group kill and keychain access are Unix only (`/usr/bin/security` on macOS, `secret-tool` on Linux).
