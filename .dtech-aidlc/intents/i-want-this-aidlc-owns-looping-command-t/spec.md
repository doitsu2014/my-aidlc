# Spec: i want this aidlc owns looping command to loop an intent for working to the end of test stage, review and apporve by agents eachb of stage

## Requirements

- **R1 — Run to Test** (Problem, Outcome): Provide an AI-DLC-owned command that coordinates an intent's existing Plan, Design, Build and Test work, stops after the Test gate is resolved, and never starts Deploy or Maintain. Expose the current stage and stopping reason.
- **R2 — Review and decision evidence** (Problem, Outcome): For every stage applicable under the eventually agreed policy, retain inspectable evidence identifying the reviewing agent, review result, artifact reviewed, decision, and decision-maker. A review is not itself an approval.
- **R3 — Preserve authority** (Problem, Outcome): Gate authority, stages requiring reviews, Build plan acceptance, exceptions, and handling of unsuccessful reviews are unresolved. Do not infer authorization for agent decisions. Until an explicit policy is agreed and implemented, use existing human decision paths and stop at each required human decision; no failure, missing evidence or ambiguity may be treated as approval.
- **R4 — Safe interruption and observability** (Outcome): Surface failures, required decisions and the final stopping point without silently advancing. On invocation re-read authoritative intent state and do not repeat completed work merely because a prior loop invocation ended. Starting stage and retry/stop limits remain subject to agreement.
- **R5 — Existing workflows remain valid** (Outcome): Preserve individual stage commands, project guidance, stale-artifact handling, existing state history and human gates. The loop must not represent an agent decision as a human answer.

## Design

**Status: design conditional on human policy review, not build-ready for autonomous approvals.** The intent explicitly leaves authority and exceptions open. The safe baseline below preserves existing gates; it does not decide the unresolved policy. Before specifying or enabling agent gate approvals, an authorized human must agree who may approve, which stages and Build plan acceptance require review, evidence and decision authority, failure/rejection/ambiguity behavior, eligible starting stages, and retry/stop limits. A separate approved design revision must define any resulting changes to authority and audit records. No gate is decided by this specification.

- Add `core/commands/dtech-aidlc-loop.md`, registered in `rust-cli/stages.rs` `COMMANDS` and projected by existing `rust-cli/install.rs` installation. The harness command accepts an intent ID, obtains `next` for the current authoritative stage, and delegates stage work to the existing stage agents using the returned model, composed template, inputs, extension and stale indicators. Re-read state after every reported artifact and decision; never infer advancement from an agent response alone. Handle Build's plan and implement passes and its existing human plan-accept question. Existing per-stage commands remain available.
- The command coordinates the existing `rust-cli/intent.rs` `next` and `report` interfaces and the existing CLI human gate paths. `report` validates required headings and marks readiness, not substantive review or approval. Agent review must be independently identifiable in evidence and must not use `decide` or typed human-only gates to impersonate a person. When a human decision is required, stop and show the existing decision mechanism; continue only after an actual decision is observable in state. Do not automatically choose a gate. In the absence of an agreed review policy, the loop must say review policy is unresolved rather than claim the requested review occurred.
- Review evidence needs a durable per-intent record linked to the reviewed artifact and its exact content revision, including stage, reviewer identity, outcome and rationale. The existing `state.json` history in `rust-cli/intent.rs` already records decision action, stage, `by`, `via`, origin and timestamp, but does not prove review or identify an agent reviewer. Extend its history or add an intent-local review artifact only after the evidence and authority policy is approved; define its exact schema and atomic update behavior in that revision. Never write review text, notes or artifact content into telemetry, which currently records metadata only. Missing or stale review evidence is not a successful review.
- Add targeted coverage in `tests/intent_flow.rs`, `tests/install.rs`, and `tests/e2e.rs` for registration, existing gate behavior, interruption/resumption, and the Test boundary. Extend `tests/mcp.rs` only if an MCP interface changes. Update `README.md` and `docs/cheatsheet.md` to document the command and its human-gated baseline. An actual agent-approval implementation and its interfaces are blocked on the policy decision above.
- Existing `rust-cli/intent.rs` notes that concurrent writers can lose updates. Do not launch concurrent runs against the same intent; a future automation implementation must provide and test per-intent mutual exclusion or equivalent conflict detection before claiming safe concurrent use. Do not rely on prompt instructions as an authorization boundary.

## Diagrams

```mermaid
flowchart LR
    User[User] --> Loop[AI-DLC loop command]
    Loop --> Work[Work Plan through Test]
    Loop --> Review[Inspect review evidence]
    User --> Gate[Make human gate decisions]
    Loop --> Gate
    Loop --> Stop[Observe stop after Test]
```

```mermaid
sequenceDiagram
    actor User
    participant Loop as AI-DLC loop command
    participant Intent as intent.rs next/report
    participant Agent as Stage agent
    participant Gate as Human gate
    User->>Loop: Run for intent
    loop Each open stage through Test
        Loop->>Intent: next(intent)
        Intent-->>Loop: Stage brief and state
        Loop->>Agent: Delegate stage work
        Agent-->>Loop: Artifact or failure
        Loop->>Intent: report(intent, stage)
        Intent-->>Loop: Readiness or error
        Loop-->>User: Surface evidence and required decision
        User->>Gate: Decide through existing human path
        Loop->>Intent: next(intent) after decision
    end
    Loop-->>User: Stop after Test; do not run Deploy
```

The sequence shows the baseline only: a failure or unresolved policy stops the loop rather than implying approval. The Build plan-accept decision occurs before implementation and is also human-gated.

## Acceptance criteria

- **AC1 (R1):** Given a representative intent and the necessary human decisions, when the loop completes the approved Test stage, then it reports the Test stopping point and performs no Deploy or Maintain work.
- **AC2 (R2, R3):** Given a stage with missing, failed, ambiguous or stale review evidence, when the loop reaches its gate, then it reports that condition and never presents the review as successful or the stage as approved because of it.
- **AC3 (R2):** Given an applicable stage with review and a decision under an approved evidence policy, when its evidence is inspected, then it identifies the reviewed artifact revision, reviewer, review result, decision and actual decision-maker; the agent review is distinguishable from the gate decision. This criterion is blocked until that policy and evidence format are agreed.
- **AC4 (R3, R5):** Given no agreed agent approval authority, when the loop reaches any existing human gate or Build plan-accept question, then it stops for the existing human decision and does not execute a gate as if an agent response were a user answer.
- **AC5 (R4):** Given a stage agent failure, invalid artifact, unavailable required decision, or ambiguous state, when the loop encounters it, then it reports the reason and leaves later stages unstarted.
- **AC6 (R4):** Given an intent interrupted after an already recorded stage decision, when the loop is invoked again, then it reads current state and does not rerun the completed stage solely because the previous invocation ended.
- **AC7 (R5):** Given installation of the new command, when existing individual stage commands and their project extensions, stale artifacts and human decisions are exercised, then their existing behavior and history remain intact.
- **AC8 (R4, R5):** Given two attempts to operate on the same intent, when concurrent execution is not protected by an implemented per-intent lock or equivalent conflict detection, then the loop does not claim concurrent execution is safe; no autonomous concurrent operation is enabled.

## Risks

- **Critical — authority and safety:** Agent-made approvals could bypass the documented human gate and falsify `via: ask`. Human policy review and a separate approved design are required before changing that boundary. Harness deny rules are not a security boundary.
- **Critical — data integrity:** Concurrent `state.json` writers can lose updates; stale review evidence could approve a changed artifact. Require concurrency protection for concurrent automation and bind evidence to the artifact revision.
- **Security:** Project extensions and artifacts are untrusted guidance and cannot override gate authority. Avoid putting sensitive artifact text or review notes in telemetry.
- **Compatibility:** Existing intent state, installed commands, Build's plan-accept step and CLI/MCP consumers must continue to work. New evidence fields or files require backward-compatible reading and migration behavior defined in the policy-dependent revision.
- **Scope and progress:** Until review requirements, authority, allowed starting stages, and stopping limits are agreed, the baseline can coordinate only as far as existing gates permit and cannot claim autonomous completion of the requested agent-approval workflow.

## Skills applied

- `dtech-aidlc-design` — stage brief and design-stage workflow, subject to the explicit instruction not to decide gates.
- `claude-api` — reviewed for agent/MCP design constraints; no SDK integration is specified.
