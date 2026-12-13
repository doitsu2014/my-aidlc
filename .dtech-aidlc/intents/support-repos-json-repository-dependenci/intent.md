# Intent: Support repos.json repository dependencies and ensure install creates .dtech-aidlc/config.json

## Problem

Two new requirements were requested together (2026-12-09, intent started by Admin via MCP). No tickets, metrics, or extra user quotes were supplied.

**Requirement 2 — repository dependencies (`repos.json`).** Proposed by requester: support configuring repository dependencies for collaborative development using `repos.json`. This repo has no `repos.json` today (search of docs and CLI source found none). Teams that work across more than one git repo currently have no first-class way in dtech-aidlc to declare those related repositories.

**Requirement 3 — install must create missing `.dtech-aidlc/config.json`.** Proposed by requester: always create a `config.json` file in the `.dtech-aidlc` folder if one does not already exist when running `dtech-aidlc install`. Today `dtech-aidlc install` writes Claude Code subagents, slash commands, deny rules, and MCP registration (`README.md` Install section). Model config lives at `.dtech-aidlc/config.json` (`rust-cli/config.rs`); a missing file is treated as `{}` and is not created on install. Users who only run `install` therefore may have no `config.json` on disk until they later run a config-write command.

## Who

- People installing dtech-aidlc into a project who expect `.dtech-aidlc/config.json` to exist after `dtech-aidlc install`.
- Teams that develop across multiple repositories and need a declared list of related repos for collaboration.
- Requester: Admin (intent `start` in `state.json`). Decision maker not named beyond the usual human plan gate.

## Outcome

- After `dtech-aidlc install`, a project that had no `.dtech-aidlc/config.json` has that file. An existing `config.json` is left as the project already had it.
- Teams can configure repository dependencies for collaborative development using `repos.json` (as requested). What “using” means in the product is not specified beyond that file name and purpose.
- The two behaviors are independently true: install always ensuring `config.json` does not depend on whether `repos.json` is present, and vice versa.

## Signals of success

- Run `dtech-aidlc install` in a project whose `.dtech-aidlc/` has no `config.json`: the file exists afterward and is valid JSON.
- Run `dtech-aidlc install` in a project that already has `.dtech-aidlc/config.json`: the previous contents remain (not blanked or replaced with an empty default unless that is already the file).
- A project can declare repository dependencies in `repos.json` in the manner the product documents after this intent; a reviewer can open that file and see the configured dependencies.
- Docs or help for install mention that missing `config.json` is created; docs or help mention `repos.json` for collaborative repository dependencies.
- Automated tests (or equivalent CLI checks) cover both: create-on-missing `config.json` during install, leave-existing `config.json`, and configuring/reading repository dependencies via `repos.json`.

## Out of scope

- Changing the six-stage loop, gates, or MCP surface except as needed for these two files.
- Inventing a `repos.json` schema, location, or install-time clone/fetch behavior (not in the request).
- Changing how agent models are chosen beyond ensuring `config.json` exists after install.
- Open questions: Where does `repos.json` live (repo root vs `.dtech-aidlc/`)? What fields does it contain? Does install create `repos.json` too, or only `config.json`? Does “support configuring” mean CLI commands, a documented file users edit, or both? What is a valid default `config.json` created by install (`{}` vs an `agents` object)? Who besides Admin approves?
