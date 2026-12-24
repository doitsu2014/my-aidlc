# BRD App-07 — Affected repos

| Field | Value |
|---|---|
| Area | REPO |
| Component | Hub (core, runner, Board) |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | 2.16.0 (all hub intents from 2.17.0; Repos tab on the intent page 2.38.0) |
| Related | [App-03 Hub and tasks](03-hub-tasks.md), [App-06 Runner](06-runner.md), [App-08 GitHub](08-github.md) |

## 1. Summary

Hub intents do not carry a target repo. During Design the AI picks the affected repos from the hub's repo list and records them in `spec.md`. The Design gate reviews the choice; Build then creates one worktree and branch per repo.

## 2. Problem

People often know what to change but not which repos. A fixed repo per intent also cannot express multi-repo changes.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Repo choice reviewed before code changes | Writes to any repo before Design approval | 0 |
| Multi-repo support | Intents with ≥ 2 repos producing one PR each | Supported |

## 4. Scope

**In:** `## Affected repos` section, validation, freezing, worktrees, back-to-Design on change, per-repo Test and PR.
**Out:** repos outside the hub's list; Mode 1 (the repo is the intent's only repo).

## 5. Users

AI agent (designer, builder), reviewer (Design gate), hub owner (hints).

## 6. Process

```mermaid
flowchart TD
    A["Task / intent with optional repo hints"] --> B["Plan, Design read code read-only<br/>from origin/default_branch"]
    B --> C["spec.md § Affected repos<br/>Repo · Why · Deploy order · vs hints"]
    C --> D{"Core validates on report"}
    D -->|"unknown, read-only, not-found,<br/>duplicate or empty"| E["Report refused"]
    D -->|"valid"| F["Design gate"]
    F -->|"approve"| G["Freeze repos[] with spec revision"]
    G --> H["Build: worktree + branch aidlc/id per repo"]
    H --> I{"Different repo set needed?"}
    I -->|"yes: repos-change.md"| J["Blocked → back to Design (spec stale),<br/>dropped worktrees removed"]
    I -->|"no"| K["Test per repo · Deploy one PR per repo"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-REPO-01 | Every hub intent (with or without a task) requires `## Affected repos` in `spec.md` | M |
| BR-REPO-02 | Section columns: Repo, Why, Deploy order, and a note for each hint not followed or repo not hinted | M |
| BR-REPO-03 | Validation on Design report: repo in `repos.json`, not read-only or not-found when checked, no duplicates, at least one | M |
| BR-REPO-04 | Plan and Design never create worktrees or write to repos; they read `origin/<default_branch>`; edits to base clones are denied | M |
| BR-REPO-05 | The brief lists every hub repo with its description | M |
| BR-REPO-06 | On Design approval, core freezes `repos[]` with the spec revision. The intent page shows the repo hints in its header before that, then the frozen repos; the Repos tab has the details ([BR-BRD-05](04-board.md)) | M |
| BR-REPO-07 | Build start: refuse when no repos are frozen, block repos with `read-only` or `not-found` access, pin each base commit; per repo (by deploy order, name) `git fetch` + `git worktree add -b aidlc/<id> … origin/<default_branch>`; repos without a local path are cloned once into `<hub>/.dtech-aidlc/repos/<name>/` | M |
| BR-REPO-08 | A different repo set during Build sends the intent back to Design; dropped worktrees are removed; branches are never deleted | M |
| BR-REPO-09 | Test reports per repo; Deploy opens one PR per repo in deploy order | M |
| BR-REPO-10 | A person merges or closes every PR; the intent is done when its last stage (Maintain) is approved or skipped | M |
| BR-REPO-11 | Every stage's work is committed on `aidlc/<id>` with the intent and stage in trailers; the Changes tab of the intent page lists the commits per repo from the base commit ([BR-BRD-17](04-board.md)) | M |

## 8. Non-functional requirements

- An agent cannot add a repo that the user has not configured.
- Error messages point to Settings → Repos.

## 9. Data

```markdown
## Affected repos
| Repo | Why | Deploy order |
|---|---|---|
| ledger-core | Add tiered fee API | 1 |
| payments-api | Call the fee API when creating a payment | 2 |
```

Frozen list stored in the intent state as `repos[]` with the spec revision. Worktrees: `<hub>/.dtech-aidlc/worktrees/<id>/<name>`.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-REPO-01 | A spec naming an unknown repo is refused at report |
| AC-REPO-02 | No worktree exists before Design approval |
| AC-REPO-03 | A 2-repo intent gets 2 worktrees on `aidlc/<id>` and 2 PRs |
| AC-REPO-04 | Changing the repo set during Build returns the intent to Design |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| A hub with no repos cannot pass Design (warned early, BR-HUB-08) | By design |
| End-to-end test of back-to-Design is split across three tests | Coverage note |

## 12. Risks, dependencies, open questions

- **Risk:** AI picks too many repos. Mitigation: Design gate review and vs-hints notes.
- **Dependency:** [App-08](08-github.md) (repo list, Check access).
