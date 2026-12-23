# BRD CLI-06 — Hub commands and CLI ↔ web parity

| Field | Value |
|---|---|
| Area | PAR |
| Component | CLI `dtech-aidlc` |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | 2.19.0 (parity), 2.24.0 (`intent model`), 2.25.0 (task edit/delete, pause/resume), 2.27.0 (answer, WIP), 2.35.0 (`intent remove`), 2.37.0 (`task delete` with a plan) |
| Related | [App-01 App shell and settings](../app-hubs/01-app-shell-settings.md), [App-03 Hub and tasks](../app-hubs/03-hub-tasks.md), [App-06 Runner](../app-hubs/06-runner.md), [CLI runbook § Hub mode](../../cli-runbook.md#74-hub-mode-from-the-terminal) |

## 1. Summary

Everything a person can do on the Board and in Settings can also be done from the terminal, by a CLI command that calls the same core function. A test fails the build when a web route has no CLI command or the reverse. This BRD lists the CLI side; the behaviour itself is specified in the [app-hubs BRDs](../app-hubs/README.md).

## 2. Problem

Hubs run on servers and in containers where a browser is not at hand, and scripts need the same actions. Two code paths for one action drift apart.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Full terminal control | Board actions without a CLI command (except listed exemptions) | 0 |
| One behaviour | Same change on CLI and Board giving different state or audit (other than `via`) | 0 |

## 4. Scope

**In:** the hub and machine command groups below, `--hub <name>` selection, exit codes, the parity table.
**Out:** the meaning of each setting (in the linked BRDs).

## 5. Users

Hub owner, scripts and CI.

## 6. Process

```mermaid
flowchart LR
    CLI["dtech-aidlc &lt;command&gt;<br/>Via::Cli"] --> F["core function"]
    WEB["dtech-aidlc-web route<br/>Via::Board"] --> F
    F --> ST[("state + audit row<br/>via: cli | board")]
    PT["core::parity::ROWS"] -.->|"tests/parity.rs"| CLI
    PT -.-> WEB
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-PAR-01 | Every Settings section has a CLI equivalent calling the same core function: `settings general\|workflow`, `repos add\|edit\|delete\|check`, `registry [remove]`, `port [<n>\|default]`, `token show\|rotate`, `github …`, `ai …`, `extensions list\|show\|save` (was BR-ACC-11) | M |
| BR-PAR-02 | Tasks: `task new "<title>" [--type] [--description] [--hints]`, `task list`, `task show`, `task done`, `task edit`; `start "<idea>" --task <id> [--hints]`. `task delete <id>` shows the plan, deletes nothing and prints the next command; `--confirm <code>` deletes, and unsaved work needs `--discard-unsaved <code>` too. It is for people only, like `intent remove`. Exit code 1 if it was refused, needs the second code or is incomplete | M |
| BR-PAR-03 | Runner control: `intent run\|retry\|pause\|resume <id>`, `intent model <id> <model\|default>`, `intent answer <id>` (JSON on stdin), `hub run [--hub <name>]` | M |
| BR-PAR-04 | Work in progress: `intent commit <id> [--message]`, `intent pr <id> [--message]`, `intent ship <id> --reason [--message]` | S |
| BR-PAR-05 | Gates: `approve`, `reject`, `back` call the same core function as `POST /api/intents/<id>/gate` (BR-GATE-03) | M |
| BR-PAR-06 | `core::parity::ROWS` maps each web route to its CLI command and core function; `tests/parity.rs` fails on any gap. Exemptions are marked `none`: Admin Tools (`/api/settings/tools*`), the CI failure read (`/api/intents/<id>/ci-failure`), Suggest title (`/api/tasks/<id>/suggest-title`) | M |
| BR-PAR-07 | Hub commands find the hub from the working folder, or `--hub <name>` where offered; outside a hub they fail with "not a hub: run dtech-aidlc init --hub <dir>, then run this inside it" | M |
| BR-PAR-08 | Secrets come from stdin, never arguments (`github set-token`, `github test --stdin`, `ai set-key`, `ai profile set`) | M |
| BR-PAR-09 | Every setter audits itself, so CLI and Board record the same line with `via: cli` or `via: board`; a failed audit append prints `audit: append failed for <group>` and does not fail the command | M |
| BR-PAR-10 | Exit codes: 0 done, 1 refused by core, 2 bad usage; `--json` prints the raw core result | M |
| BR-PAR-11 | `intent remove <id>... [--yes] [--hub <name>]`: without `--yes` it prints what would be deleted and deletes nothing; with it, it removes the finished intents as Monitor does. One refusal does not stop the others, and the exit code is 1 if any was refused or incomplete. It is for people only: with `CLAUDECODE` or `DTECH_AIDLC_INTENT` set it refuses before it reads anything | M |

## 8. Non-functional requirements

- Text and JSON output contain no stray lines.
- The empty-hub warning goes to stderr only.

## 9. Data

No own data; see each linked BRD.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-PAR-01 | A change made on the CLI and the same change on the Board give the same state and audit line, except `via` (was AC-ACC-05) |
| AC-PAR-02 | Adding a web route without a CLI command (or a `none` exemption) fails `cargo test` |
| AC-PAR-03 | `github set-token` reads the token from one stdin line; it never appears in argv, output or audit |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| Admin Tools ("Update Rust to stable") and the CI-failure read have no CLI command | By decision; run `rustup` or `gh run view --log-failed` directly |
| Suggest title has no CLI command | By decision; in a terminal a person has `claude` itself |
| `ci_auto_back` has no `settings workflow` flag and no Settings control; edit the hub's `config.json` | Minor |
| `approve` on the CLI does not enforce the deploy "Approve anyway" reason that the Board requires | By decision (2.28.0) |

## 12. Risks, dependencies, open questions

- **Open:** add `ci_auto_back` to `settings workflow` and Settings → Workflow?
