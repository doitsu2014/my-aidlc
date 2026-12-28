# 03 · Intent lifecycle

An **intent** is one change. It moves through six stages, and each stage ends in a **gate**. A hub groups intents under **tasks**. All of this logic is in `core::intent`, `core::task` and `core::config`.

## Stages

| # | Stage | Artifact | Agent (default model) |
|---|---|---|---|
| 1 | plan | `intent.md` | dtech-aidlc-planner (opus) |
| 2 | design | `spec.md` | dtech-aidlc-designer (opus) |
| 3 | build | `plan.md` + commits | dtech-aidlc-builder (sonnet) |
| 4 | test | `test-report.md` | dtech-aidlc-tester (sonnet) |
| 5 | deploy | `review.md` + PRs | dtech-aidlc-releaser (sonnet) |
| 6 | maintain | `maintain.md` → next intent | dtech-aidlc-operator (sonnet) |

The intent's **current** position is computed, not stored. It is `closed` when the state has a `closed` object; otherwise it is the first stage that is neither approved nor skipped; and `done` when no such stage remains.

## Stage state machine

```mermaid
stateDiagram-v2
    [*] --> pending: stage opens
    pending --> ready: report (required headings present, revision recorded)
    ready --> approved: approve @revision
    ready --> pending: reject @revision + note (this and later stages reset, artifacts marked stale)
    pending --> skipped: skip + reason
    ready --> skipped: skip + reason
    approved --> pending: back from a later stage
    approved --> [*]
    skipped --> [*]
```

`close` (with a reason) ends the whole intent from any stage.

## Report

`report` (MCP tool, or `dtech-aidlc report <id> <stage>`) only works on the current stage. It checks that every required `##` heading has content:

- the template's headings,
- plus headings added by extensions,
- plus "Affected repos" at a hub's Design stage.

If any is missing it lists them and changes nothing. Otherwise the stage becomes `ready` and records `artifact_revision`, `revision` and, for Build, `review_revision`.

## Gate policy

`config.json → gates.<stage>` is `delegated` or `human`. The defaults (`config::DEFAULT_GATES`) are **delegated for plan to test, human for deploy and maintain**. When `config.json` defines gates (a hub), the policy is snapshotted into `stages.<stage>.policy` when the stage opens, so a later config change can't flip a gate that is already in progress. A broken `config.json` fails closed: the transition errors and nothing is written. When `config.json` defines no gates (a Mode 1 repo by default), there is no snapshot: people decide gates with the CLI, and only `/dtech-aidlc-loop` delegates plan-to-test reviews.

```mermaid
flowchart LR
    R["stage ready @rev"] --> P{policy}
    P -->|human| H["Person decides<br/>Board POST /gate, or CLI approve/reject"]
    P -->|delegated| D["Reviewer agent<br/>dtech-aidlc review … @rev"]
    H --> G["intent::gate"]
    D --> AR["intent::agent_review"]
    G --> C{"revision current?"}
    AR --> C
    C -->|no| S409["409 stale_revision"]
    C -->|yes| OK["approve → next stage opens<br/>reject → reset_from(stage)"]
```

## Gate rules enforced in code (`intent::gate`)

- A decision that names a revision must match the current revision; otherwise it fails with **409 `stale_revision`**.
- The Board cannot decide a `delegated` stage (**409 `policy_delegated`**). The CLI can, as a human override.
- Reject needs a note of at most 2000 characters.
- Approving Design in a hub **freezes `repos`**, the affected repos parsed from `spec.md`.
- `decide` is the gate entry point Claude Code may run after a person answers in the session. It records `via: ask`.

## Delegated review

`intent::agent_review` is only allowed for plan, design, build and test, and is refused when the policy is `human`. It requires all of the following:

- the revision equals both the current and the reported revision;
- the extensions are not stale;
- for Build, a `plan-accept` decision exists for the current `plan.md` revision.

It records `by: delegated-agent-reviewer` and `identity_authenticated: false`: a separate reviewer is a process convention, not an authenticated identity.

The loop manager (`/dtech-aidlc-loop`) coordinates plan to test with these reviews. Its limit of **at most 2 repair attempts per stage** is an instruction in `assets/agents/dtech-aidlc-loop-manager.md`, **not** a code check. Deploy and Maintain always need a human, and the runner waits for one there.

## Back, skip, close

- **reject** and **back** both call `reset_from(stage)`: that stage and every later stage return to `pending`, and existing artifacts are marked `stale`. `back` only targets stages before the open one.
- **skip** and **close** both need a reason.
- **edit**: a person saves a stage file on the intent page (`stage_edit::save`). The stage is `ready` again at the new version and waits for its gate; later stages are reset as by `back`. An edited `plan.md` must be accepted, then Build runs again. A save is refused while a session may work, for a skipped or stale file, for a finished intent, when the file changed since it was opened, and at Test or Deploy with uncommitted code. Nothing already pushed or merged is undone.
- People run approve, reject, back, skip and close from the CLI or the Board. Claude Code is denied these commands by permission rules ([06](06-security.md)).

## Audit trail

Every decision appends to `state.history[]`: `{at, action, stage, by, via, origin, note}`. A gate decision also records `decision`, `actor`, `revision` and `reason`. It also emits a telemetry event such as `gate.approved`. The Board's audit timeline reads `history`.

## Tasks (hub)

```mermaid
stateDiagram-v2
    [*] --> New: task new
    New --> Active: first intent added
    Active --> Done: task done (explicit, final)
    New --> Done: task done
```

`suggest_done` is true when the task is not Done, has at least one intent, and every intent is done or closed with at least one done. The Board shows it as "Mark Done?". The system never closes a task by itself.

## Extensions in the lifecycle

Extensions add Markdown to the standard agent instructions and templates; they never replace them.

- **Mode 1** has one layer, `project`.
- **A hub** has the `hub` layer, plus from Build on one `repo` layer per frozen repo, read from git at the base commit the runner recorded.

Resolution and validation:

- Fragments are concatenated in layer order. A duplicate heading, in any layer or against the standard template, is an error; no layer silently wins.
- Fragments may not have a top-level title, empty sections, or content before the first `##`.
- Repo blobs over 64 KiB, symlinks and bad base commits are rejected.

The combined extension revision is `ext:fnv1a64…`. When it changes after a stage was reported, the stage is flagged `ext_stale`, and approval is refused until the stage reports again.
