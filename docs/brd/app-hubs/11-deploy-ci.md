# BRD App-11 — CI at the deploy gate

| Field | Value |
|---|---|
| Area | CI |
| Component | Hub (Board, runner, CLI) |
| Document version | 1.0 · 2026-12-21 · Final |
| Delivered in | 2.28.0 (failure note fixes 2.28.1, 2.28.2) |
| Related | [App-05 Gate approval](05-gate-approval.md), [App-06 Runner](06-runner.md), [App-08 GitHub](08-github.md), [App-03 Hub and tasks](03-hub-tasks.md) |

## 1. Summary

The deploy gate knows each PR's CI. The decision card shows failing and running checks and the release decision; a failing CI can be sent back to Build with the failure as the note, by a person or automatically up to a limit. Approving over a red or running CI needs an explicit override reason. A PR merged while CI fails can start a follow-up intent.

## 2. Problem

A person approving Deploy could not see CI without leaving the Board, and sending a failure back to Build meant copying logs by hand. Approvals over red CI left no trace of why.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| CI visible at the decision | Deploy decisions taken without the CI state on screen | 0 |
| Cheap rework | Steps to send a CI failure back to Build | 1 click + send |
| Traceable overrides | Deploy approvals over failing or running CI without a reason (Board) | 0 |

## 4. Scope

**In:** CI and release decision on the intent page, "Back to Build with the CI failure", "Approve anyway", runner CI watch, `ci_auto_back`, follow-up intent, CI failure note extraction, releaser and operator CI duties.
**Out:** re-running CI jobs, merging.

## 5. Users

Hub owner, reviewer; releaser and operator agents.

## 6. Process

```mermaid
flowchart TD
    R["Deploy ready: review.md + PRs"] --> W["awaiting_approval"]
    W --> C{"CI per PR"}
    C -->|"pending"| P["Card reloads every 30 s;<br/>runner shows CI as run reason"]
    C -->|"fail"| F{"ci_auto_back left?"}
    F -->|"yes"| AB["Back to Build with failure note (auto)"]
    F -->|"no"| H["Person: Back to Build with the CI failure,<br/>or Approve anyway + reason"]
    C -->|"pass"| A["Approve"]
    A --> M["Person merges PR"]
    M -->|"CI fails after merge"| FU["Start follow-up intent<br/>(ci-failure.md)"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-CI-01 | The intent detail lists each PR's failing and pending checks (name, link) and the review's `release_decision` (`ready`, `ready-with-risks`, `not-ready`) read from `## Release decision` in `review.md` | M |
| BR-CI-02 | The deploy decision card shows CI and the release decision; while CI runs it reloads every 30 s until the person types a reason | S |
| BR-CI-03 | "Back to Build with the CI failure" loads the failing checks and the error lines of one failed job log per repo (`gh run view --log-failed`) into the reason, ready to send | M |
| BR-CI-04 | Approving a deploy with failing or running CI, or `not-ready`, is "Approve anyway": reason required (BR-GATE-11) | M |
| BR-CI-05 | The runner reads the CI of a deploy that waits on a person once a minute and shows it as the run's reason | S |
| BR-CI-06 | `ci_auto_back` (0–5, default 0) in the hub's `config.json`: a deploy whose CI failed goes back to Build on its own with the failure as the note, at most `n` times per intent | S |
| BR-CI-07 | From Deploy on, an intent whose PR merged while CI fails shows a callout with the failing checks and "Start follow-up intent": a queued child intent in the same task whose `ci-failure.md` holds the failure (`POST /api/intents/<id>/followup`); Plan reads `ci-failure.md` | S |
| BR-CI-08 | The failure note keeps only real failures: ANSI and `^[` colour codes dropped; a line counts when it starts like a failure (`error:`, `error[`, `##[error]`, `left:`, `---- `) or carries a test runner's `FAILED` or a panic; a long log is cut at its start so the first failure stays | M |
| BR-CI-09 | The releaser names failing checks and error lines in `review.md`; the operator checks the CI of merged PRs in Maintain | S |
| BR-CI-10 | "Reload CI" on the intent page drops the cached result and reads GitHub again; the page shows when it was read | S |
| BR-CI-11 | An intent does not close as shipped when a push or a pull request failed; a close records the repos left unpushed (`closed.unpushed`) and the page says "Closed without shipping" | M |

## 8. Non-functional requirements

- `gh` calls stay on the hub's allowlist ([BR-GH-12](08-github.md)); no background polling beyond the waiting deploy.
- The failure note is plain text with no secrets (masked like logs).

## 9. Data

| Data | Location |
|---|---|
| `ci_auto_back` | `<hub>/.dtech-aidlc/config.json` |
| Auto-back count, overrides | intent `state.json` history |
| Follow-up failure | `<child intent>/ci-failure.md` |

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-CI-01 | A deploy with one failing check shows its name and link on the decision card |
| AC-CI-02 | "Back to Build with the CI failure" pre-fills the failing test, its panic and values, without passing tests or colour codes |
| AC-CI-03 | With `ci_auto_back: 1`, a failing deploy goes back to Build once, then waits for a person |
| AC-CI-04 | A follow-up intent is queued in the same task with `ci-failure.md` |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| `ci_auto_back` has no Settings control or CLI flag | Edit `config.json` |
| `dtech-aidlc approve` does not require the override reason | By decision |
| The CI failure read has no CLI command | Use `gh run view --log-failed` |

## 12. Risks, dependencies, open questions

- **Dependency:** GitHub Actions log format; a change can break failure extraction.
- **Risk:** auto-back loops on a flaky test. Mitigation: `ci_auto_back` cap (max 5).
