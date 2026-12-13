# Spec: Support repos.json repository dependencies and ensure install creates .dtech-aidlc/config.json

## Requirements

R1. After `dtech-aidlc install`, if `.dtech-aidlc/config.json` was missing, it exists as a JSON object that matches today's missing-file loader semantics (`{}`). Traces to Outcome: missing config is created; Problem: install treated missing as `{}` without writing the file.

R2. After `dtech-aidlc install`, an existing `.dtech-aidlc/config.json` is left byte-for-byte unchanged (not rewritten to `{}` and not merged). Traces to Outcome: existing config is left as the project already had it.

R3. Install still fails early if an existing `config.json` is invalid, the same as `config::load` today. Traces to Outcome independence and current install fail-fast (`config::load` at the start of `install::install`).

R4. Teams can declare related git repositories in `.dtech-aidlc/repos.json` (documented, user-edited). Traces to Problem: no first-class repo-dependency file; Outcome: teams can configure using `repos.json`.

R5. The CLI reads and validates `repos.json` and can list declared repos (`dtech-aidlc repos`). Invalid JSON or schema is an error, never ignored. A missing file is an empty list, not an error. Traces to Outcome: support configuring = documented file + code that reads/validates; CLI list/show is enough.

R6. `dtech-aidlc install` does not create, delete, or rewrite `repos.json`. The two behaviors are independent. Traces to Outcome independence and the constraint that install creates config.json only.

R7. Docs (README Install and/or CLI help, plus cheatsheet/runbook where config.json is already named) mention that missing `config.json` is created on install, and that `.dtech-aidlc/repos.json` holds collaborative repository dependencies. Traces to Signals of success: docs/help.

R8. No clone, fetch, or network use of `url` values. Traces to Out of scope.

## Design

### Resolved questions

- **Location.** `.dtech-aidlc/repos.json`, next to `config.json`. Product convention already puts project machine state under `.dtech-aidlc/` (`config.json`, `intents/`, `lessons.md`). Repo root would mix a product file with application source.
- **Schema (minimal).** JSON object:

```json
{
  "repos": [
    { "name": "payments-api", "url": "https://github.com/org/payments-api.git" }
  ]
}
```

  - `repos` is an array (required if the file exists; may be empty).
  - Each item is an object with `name` (non-empty string, unique in the file) and `url` (non-empty string). No other required fields. Unknown extra keys on an item are ignored.
  - `url` is stored and shown only; it is not fetched. Any git remote-style string is accepted (https, ssh, `git@host:path`).
- **Install vs repos.json.** Install writes `config.json` only when missing. It never writes `repos.json`.
- **Support configuring.** Users edit the file. Cheap CLI: `dtech-aidlc repos` prints the list (JSON array of `{name, url}`). No add/remove subcommands.
- **Default config.json.** Pretty-printed `{}` plus trailing newline, matching `config::load` on a missing file (`Map::new()` / `{}`) so model selection is unchanged.

### Modules and files

| Piece | File | Change |
| --- | --- | --- |
| Create missing config | `rust-cli/install.rs` `install()` | After `config::load`, if `config::path(root)` does not exist, `util::write_atomic` `"{}\n"`. Include the relative path `.dtech-aidlc/config.json` in the existing `written` array when created. Do not call `config::set`. Do not rewrite if the path exists. Ensure `.dtech-aidlc/` exists (already created via `intent::intents_dir`). |
| Config path/load | `rust-cli/config.rs` | Unchanged API. Optional tiny helper `ensure_file` is **not** required; keep create logic in install so only install creates the file. |
| Repos module | **new** `rust-cli/repos.rs` | `path(root)`, `load(root) -> Vec<Repo>` / JSON, `list(root) -> Value`. Missing file → empty `repos` array. Invalid JSON, non-object root, missing/non-array `repos`, empty name/url, duplicate names → `Err(String)` in the same style as `config::load`. |
| Library | `rust-cli/lib.rs` | `pub mod repos;` |
| CLI | `rust-cli/main.rs` | Usage line + match arm `["repos"] => repos::list(&root)`. |
| Tests | `tests/install.rs` | Create-on-missing; leave-existing (including non-empty `agents`); missing `repos.json` still succeeds; existing `repos.json` unchanged. |
| Tests | **new** `tests/repos.rs` | Missing → `[]`; valid list; duplicate name error; not-an-object error. |
| Docs | `README.md` Install + CLI block; `docs/cheatsheet.md` (alongside config.json); `docs/runbook.md` commit list if it names config.json. |

### Install flow (config.json)

1. `config::load(root)?` — invalid existing file still errors; missing file still `{}`.
2. If `!config::path(root).exists()`, write `"{}\n"` atomically and push `.dtech-aidlc/config.json` to `written`.
3. Continue existing harness writes (agents, commands, settings, mcp, intents dir).
4. Do not touch `repos.json`.

Existing `config::set` already creates the file when a user sets a model; that path stays.

### Repos load flow

1. Read `.dtech-aidlc/repos.json`.
2. Not found → success, empty list.
3. Parse JSON object; require `repos` array of `{name, url}` strings.
4. Validate uniqueness of `name`.
5. `dtech-aidlc repos` prints that array as JSON (same CLI JSON style as `config model` list).

### Non-goals (explicit)

- No MCP tools for repos.
- No six-stage / gate / model-selection changes.
- No `dtech-aidlc repos add`.
- No git clone at install or later.

## Diagrams

```mermaid
flowchart TD
  installCmd["dtech-aidlc install"] --> installFn["install::install"]
  installFn --> loadCfg["config::load"]
  loadCfg -->|invalid file| err["Err, no writes for config"]
  loadCfg -->|ok missing or valid| maybeWrite{"config::path exists?"}
  maybeWrite -->|no| writeEmpty["util::write_atomic {}"]
  maybeWrite -->|yes| skipCfg["leave file unchanged"]
  writeEmpty --> harness["agents, commands, settings, mcp"]
  skipCfg --> harness
  harness --> intents["create .dtech-aidlc/intents"]
  harness -.-> reposFile[".dtech-aidlc/repos.json untouched"]
```

```mermaid
flowchart TD
  reposCmd["dtech-aidlc repos"] --> listFn["repos::list"]
  listFn --> loadRepos["repos::load"]
  loadRepos -->|missing| empty["JSON array empty"]
  loadRepos -->|valid| rows["JSON array of name, url"]
  loadRepos -->|invalid| errRepos["Err String"]
```

## Acceptance criteria

AC1 (R1). Given a project with `.dtech-aidlc/` present or absent and no `.dtech-aidlc/config.json`, when `dtech-aidlc install` (or `install::install(root, "claude")`) succeeds, then `.dtech-aidlc/config.json` exists, parses as a JSON object, and equals `{}` (pretty-print with trailing newline is allowed). `config::list` still returns six rows with `source` `default`.

AC2 (R2). Given `.dtech-aidlc/config.json` containing a non-empty `agents` object (for example `{"agents":{"dtech-aidlc-tester":"haiku"}}`), when install succeeds, then the file contents are identical to before and `config::model_for` for that agent is unchanged.

AC3 (R3). Given a broken `config.json` (not a JSON object), when install runs, then it errors with the existing `config::load` message and does not replace the file.

AC4 (R6, R1). Given no `repos.json`, when install creates `config.json`, then `repos.json` is still absent.

AC5 (R6). Given a valid `.dtech-aidlc/repos.json`, when install runs, then `repos.json` bytes are unchanged.

AC6 (R5). Given no `repos.json`, when `dtech-aidlc repos` / `repos::list` runs, then stdout / return value is a JSON array `[]`.

AC7 (R4, R5). Given

```json
{"repos":[{"name":"other","url":"git@github.com:org/other.git"}]}
```

when `repos::list` runs, then the result is a one-element array with those `name` and `url` values.

AC8 (R5). Given duplicate `name` values or a non-object file, when `repos::list` runs, then it returns `Err` mentioning `repos.json` and does not panic.

AC9 (R7). README Install (or CLI usage) states that missing `.dtech-aidlc/config.json` is created as `{}`. Cheatsheet or README names `.dtech-aidlc/repos.json` as the repository-dependency list. Command `dtech-aidlc --help` or the usage block in `main.rs` includes `repos`.

AC10 (R8). Source of `repos.rs` and `install.rs` contains no `Command::new("git")` and no HTTP client using repo URLs.

## Risks

- **Compatibility.** Creating `{}` on disk is equivalent to today's missing-file load. **critical** if someone later writes a non-empty default `agents` object: that would change model selection. This spec forbids that.
- **Data.** Existing `config.json` must not be truncated. Tests must cover a non-empty file, not only absence.
- **Security.** `url` is untrusted project-local data. Listing it is fine; cloning or requesting it would be SSRF/credential risk. Out of scope; do not add. Not **regulated**.
- **Commit noise.** New empty `config.json` will appear in git after first install. Same class of file as today's `config::set` output; cheatsheet already says commit `config.json`. Empty `{}` is expected.
- **Invalid repos.json.** Fail closed on parse (like config). Teams with a typo see an error on `dtech-aidlc repos` only; install does not load repos, so a bad `repos.json` does not block install.

## Skills applied

- dtech-aidlc-design (this stage: requirements + design in one pass, real modules, testable ACs).
- plugin-authoring: loaded; not applied (no Claude Code mod, pane, or hook).
- cowork-plugin-management:cowork-plugin-customizer: loaded; not applied (no plugin customization / install UI).
