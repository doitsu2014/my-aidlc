# BRD App-10 — Hub extensions (two layers)

| Field | Value |
|---|---|
| Area | EXT |
| Component | Hub (web app and CLI) |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | 2.18.0 (symlink fix and CLI 2.19.0, v4 editor 2.22.0, Agents / Templates switch and one set of layer tabs 2.38.0) |
| Related | [CLI-05 Project extensions](../cli/05-project-extensions.md), [App-07 Affected repos](07-affected-repos.md), [App-04 Board](04-board.md) |

## 1. Summary

Extensions are Markdown files that add rules to an agent prompt (`agents/<agent>.md`) or sections to a stage template (`templates/<stage>.md`). In a hub they stack in two layers — hub and repo — on top of the standard prompts. The Extensions screen edits the hub layer and previews the result. Mode 1's single project layer is in [CLI-05](../cli/05-project-extensions.md).

## 2. Problem

A hub needs team-wide rules plus each repo's own rules, without letting an agent quietly change the rules for later stages.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Rules apply consistently | Stages run with unresolved heading conflicts | 0 |
| Tamper-evident | Extension changes not reflected as stale on a waiting stage | 0 |
| No Mode 1 change | Mode 1 brief output vs before | Identical |

## 4. Scope

**In:** layer resolution, validation, base-commit reads, revisions and stale, `/board/extensions`, Expand wizard, write API, audit.
**Out:** editing repo-layer files from the hub (done by commit/PR in the repo).

## 5. Users

Hub owner (edits hub layer), repo maintainers (repo layer via PR), AI agents (consume briefs).

## 6. Process

```mermaid
flowchart LR
    S["standard<br/>assets/"] --> H["hub layer<br/>hub/.dtech-aidlc/agents, templates"]
    H --> R["repo layer<br/>each frozen repo, read from base commit"]
    R --> X["core::extension::resolve()"]
    X --> B["stage brief"]
    X --> V{"Valid?"}
    V -->|"duplicate heading, preamble, empty"| E["Validation error<br/>stage does not run"]
    X --> REV["revisions per layer → intent record"]
```

| Stage | Layers used |
|---|---|
| Plan, Design | standard + hub |
| Build, Test, Deploy, Maintain | standard + hub + repo layer of every frozen repo |
| Mode 1 (any stage) | standard + project ([CLI-05](../cli/05-project-extensions.md)) |

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-EXT-01 | One resolver `core::extension::resolve(stage, layers)` used by Mode 1 and hub | M |
| BR-EXT-02 | Plan/Design use the hub layer only; from Build, add the repo layer of every frozen repo | M |
| BR-EXT-03 | Repo layer read with `git show <base>:<path>` from the base commit (`origin/<default_branch>` at Build start), never the working copy; blobs over 64 KiB, symlinks and bad base commits rejected | M |
| BR-EXT-04 | Template validation: unique `## ` headings across layers and repos and vs standard (case-insensitive), no preamble, non-empty; errors block the stage, no automatic winner | M |
| BR-EXT-05 | Brief lists the paths of every layer used | M |
| BR-EXT-06 | Revisions used are recorded per stage; a changed extension marks a waiting stage stale | M |
| BR-EXT-07 | `/board/extensions`: an Agents / Templates switch over the list of 7 agents or 6 templates, with hub (H) and repo (R) presence marks and conflict badges; on a phone the list is one select. An editor card with the tabs Standard, Hub (editable) and Repo (read-only); the repo select is on the Repo tab only, and the chosen repo is kept across tabs. A pane with the resolved brief, which marks hub and repo additions, and the audit. The brief follows the tab: Standard and Hub show the hub's brief, Repo shows the brief of the chosen repo. Live validation, Save disabled on errors | M |
| BR-EXT-08 | Expand wizard: type (agent / template / both / none), layer, target, existing content and example, Save only on click; repo layer offers "Copy suggestion" with the path | S |
| BR-EXT-09 | `PUT /api/extensions/hub/<kind>/<name>` with bearer + Origin, and `dtech-aidlc extensions list\|show\|save`, with the same validation and expected-revision check (409 on conflict); repo-layer writes refused (403) | M |
| BR-EXT-10 | Writes go to the exact `agents/` or `templates/` folder; a symlinked `.dtech-aidlc`, `agents` or `templates` dir is refused before any write (409 `extension_unsafe`) | M |
| BR-EXT-11 | Audit `{layer, kind, name, revision, actor, via, at}` | M |
| BR-EXT-12 | On the intent page, "Brief" in the report header opens the resolved brief in a dialog with the badges `ext: hub · <rev>` / `ext: repo · <rev>`. The warning that extensions changed stays visible outside the dialog | S |
| BR-EXT-13 | The Standard and Repo layers and the resolved brief show as Markdown with a Preview / Source switch | S |

## 8. Non-functional requirements

- Extensions are trusted guidance, below system instructions, mandatory agent rules, standard templates and human gates.
- No secrets or personal data in extensions.
- A hub extension text holds at most 32 KiB; a repo layer file is read up to 64 KiB.

## 9. Data

| Layer | Path |
|---|---|
| Standard | `assets/agents/*.md`, `assets/templates/*.md` (embedded) |
| Hub | `<hub>/.dtech-aidlc/agents/*.md`, `<hub>/.dtech-aidlc/templates/*.md` |
| Repo | `<repo>/.dtech-aidlc/agents/*.md`, `<repo>/.dtech-aidlc/templates/*.md` at the base commit |
| Audit | `audit` table in `~/.dtech-aidlc/dtech-aidlc.db` (log `extensions`, scope = the hub's key) |

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-EXT-01 | Mode 1 brief output is identical to before (golden test) |
| AC-EXT-02 | Duplicate heading in hub and repo layer blocks the stage and shows a conflict badge |
| AC-EXT-03 | Editing a repo-layer file in a worktree does not change later briefs |
| AC-EXT-04 | Editing a hub extension while a stage waits for approval marks it stale |
| AC-EXT-05 | A symlinked `agents/` folder cannot redirect a hub write |

## 11. Status and known gaps

Done, with the accepted gaps below.

| Gap | Impact |
|---|---|
| An agent with shell can overwrite hub extension files; detected via stale and missing audit, not prevented | Accepted risk |
| Repos whose existing extensions clash block Build start | Accepted, error shown |

## 12. Risks, dependencies, open questions

- **Dependency:** [App-07](07-affected-repos.md) (frozen repos and base commit).
- **Open:** should the Board offer a one-click PR for repo-layer suggestions?
