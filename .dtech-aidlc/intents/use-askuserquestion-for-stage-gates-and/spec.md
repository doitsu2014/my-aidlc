# Spec: Use AskUserQuestion for stage gates and build plan review; add a way to go back to an earlier stage

## Requirements

Each requirement traces to the intent's Problem (P1 to P4) or Outcome (O1 to O6).

- **R1 (P1, O1).** At the gate of each of the 6 stage commands (plan, design, build, test, deploy, maintain), Claude asks the user one AskUserQuestion with fixed choices: Approve, Reject, Go back, Skip or close. The user does not type a gate command.
- **R2 (P1, O1).** A new CLI command `dtech-aidlc decide` runs a gate for Claude after the user answers. It is the only gate entry that Claude may run. The four typed gate verbs and their deny rules stay as they are.
- **R3 (P2, O2).** In the build stage, Claude asks the user about `plan.md` with AskUserQuestion: Accept, Change, or Go back to design. An accepted plan is recorded in `state.json` history and in telemetry.
- **R4 (P3, O3).** A new gate verb `dtech-aidlc back <id> <stage> --note "..."` sends the intent back to an earlier stage. It needs a note. It resets the target stage and every later stage to `pending`. It keeps artifacts on disk.
- **R5 (P3, O4).** After a reset (by `back` or by `reject` of an earlier stage), each later stage that has an artifact on disk is marked `stale`. The `next` brief and `status` list those artifacts. The mark clears when that stage is reported again.
- **R6 (P3, O3).** All 6 stage command files contain a "Go back" step that names how to go back.
- **R7 (P4, O5).** `state.json` history and telemetry show how each gate was decided: `via: "ask"` for a gate run by `decide`, `via: "cli"` for a typed gate verb.
- **R8 (O6).** The rule "only a human decides" stays true and the docs state how: `README.md`, `docs/runbook.md` ("Why Claude cannot approve"), `docs/cheatsheet.md`.
- **R9 (O1, constraint).** Harnesses with no AskUserQuestion tool still work. The typed `!` commands, the 4 MCP tools and all existing tests keep working.

## Design

### Decisions on the open questions

| # | Question | Decision |
|---|---|---|
| D1 | Who runs the gate after the user picks "approve"? | Claude runs `dtech-aidlc decide <id> approve <stage>` through Bash, only after the user answered the question. `decide` is a new entry. It is not in the deny list, because a deny rule cannot allow one form and block another. The typed verbs `approve`, `reject`, `skip`, `close` and the new `back` stay in the deny list. No gate tool is added to MCP. |
| D2 | Is an answer enough proof for regulated teams? | No, not alone. The answer is the human step. Claude Code's own permission prompt for `Bash(dtech-aidlc decide:*)` is the second step, and it stays on by default: `install` does not add an allow rule. A team that wants no second prompt adds the allow rule itself (documented). A regulated team puts `Bash(dtech-aidlc decide:*)` in managed `deny` (typed gates only) or `ask`. The deploy command also asks a second confirm question before it runs `decide ... approve deploy`. |
| D3 | `reject` or a new verb for going back? | New verb `back`. `reject` keeps its meaning and its reset code (tests stay). `back` shares the same private reset function. It differs in 4 ways: the target must be an earlier stage than the open one (else error "use reject"), it logs action `back` and event `gate.back`, the stage note is `back: <note>`, and it is named in every command. A note is required, as for `reject`. |
| D4 | What happens to stale later artifacts? | They stay on disk. The reset marks each later stage that has an artifact with `"stale": true` in `state.json`. `next` returns a `stale` list and adds a sentence to `action`. `report` clears the mark. Nothing is deleted. |
| D5 | Plan decision: gate or history entry? | History entry only. Action `plan-accept`, stage `build`, `via: "ask"`, plus a telemetry event. It does not add a gate or a stage status. The stage order and `current()` do not change. "Change" is not recorded: it reruns pass 1 and the new `plan.md` is the result. |
| D6 | Is `origin: claude-session` for typed `!` commands a bug to fix here? | No. Separate intent. Claude Code sets `CLAUDECODE` for `!` commands too, so the CLI cannot tell them apart. The new `via` value gives the audit trail the split instead: `via: ask` is a `decide` gate, `via: cli` is a typed verb. The deny rules keep Claude from running a typed verb. The docs say what `origin` means. |

### Changes by file

**`rust-cli/intent.rs`**
- `approve`, `reject`, `skip`, `close` keep their public signatures. Each becomes a thin wrapper over a private function that takes `via` (today the string `"cli"` is hard-coded in `traced` and `log`). Wrappers pass `"cli"`. About 22 call sites in tests stay unchanged.
- `reject` and the new `back` share one private `send_back(root, via, id, stage, note, action)`. `reject` uses prefix `rejected` and event `gate.rejected`. `back` uses prefix `back` and event `gate.back`, and fails if `idx >= position(st)` with "`<stage>` is the open stage or not reached; use reject".
- `send_back` writes `{"status":"pending"}` for each later stage, plus `"stale": true` when `intent_dir/<artifact>` exists. The target stage gets its note and no stale mark.
- `report` removes the `stale` key of the stage it reports (it already edits `status` in place).
- `brief` adds `"stale": [artifact paths of stages with stale=true]`. When the list is not empty, `action` gets: "Stale, rewrite from the current inputs when the stage runs again: <paths>." `status` shows the same in its `note` column when a stage has no other note.
- New `pub fn decide(root, id, action, stage: Option<&str>, note: Option<&str>)`. Actions: `approve`, `reject`, `back`, `skip`, `close`, `plan-accept`. It calls the private functions with `via = "ask"`. For `skip` and `close` the note is the reason. `plan-accept` needs the open stage to be `build` and `plan.md` on disk. It logs action `plan-accept` and emits event `plan.accepted`. It does not change stage status. An unknown action returns an error that lists the valid actions.
- Module doc comment: list `back` as a gate and `decide` as the Claude-runnable entry.

**`rust-cli/main.rs`**
- Run arms: `["back", id, stage]` (needs `--note`, like `reject`), `["decide", id, "close"]`, `["decide", id, "plan-accept"]`, `["decide", id, action, stage]`. All take `--note` only. `Args::parse` already knows `--note`.
- `HELP`: add `back` under "Gates (people only)" and a new "Gates for Claude after a question" line for `decide`.

**`rust-cli/install.rs`**
- `DENY` goes from 4 to 5 rules: add `Bash(dtech-aidlc back:*)`. `decide` is not added. Update the doc comment. `install` adds no `allow` rule.

**`rust-cli/mcp/mod.rs`**
- No tool change. Only the comment is updated: the gates and `decide` are CLI only. The MCP `next` result now carries `stale` through `brief`.

**`core/commands/dtech-aidlc-{plan,design,build,test,deploy,maintain}.md`** (the 6 files; the generated copies in `.claude/commands/` are refreshed by `dtech-aidlc install`)
Replace the "tell them to run" block of `## Gate` with this shared block:
1. Show the artifact path and a 3-line summary.
2. Call AskUserQuestion, header "<stage> gate", choices: Approve, Reject (revise this stage), Go back (revise an earlier stage; left out at plan), Skip or close. Four choices at most.
3. Act on the answer, and only on it:
   - Approve: `dtech-aidlc decide <id> approve <stage>`.
   - Reject: ask "What must change?" with a second AskUserQuestion; the user's text, word for word, is the note: `decide <id> reject <stage> --note '<text>'`.
   - Go back: ask which earlier stage (earlier stages, newest first, four at most; "Other" takes a stage name) and the note: `decide <id> back <stage> --note '<text>'`.
   - Skip or close: ask which one and the reason: `decide <id> skip <stage> --note '<text>'` or `decide <id> close --note '<text>'`.
4. Never write or change the note. Quote it in single quotes; escape each `'`. Never run `decide` without a matching answer in this session.
5. If AskUserQuestion is not available, or the user gives no answer, run nothing. Show the typed commands: `! dtech-aidlc approve <id> <stage>`, `! dtech-aidlc reject <id> <stage> --note "..."`, `! dtech-aidlc back <id> <earlier stage> --note "..."`.

Per command:
- A line "Go back: ..." in each file. At plan it says plan is the first stage and Reject revises `intent.md`.
- `deploy`: before `decide ... approve deploy`, ask a confirm question "Accept the release?" (Yes, No).
- `design`: keep the Work step unchanged.
- `build`: replace step 2 with the plan question (below). Replace step 4 with an AskUserQuestion "The spec is wrong. Go back to design?" and `decide <id> back design --note '<text>'`.
- `test`: replace the typed reject text with the `back build` path.
- `build`, `test`, `deploy`, `maintain`: add "If the brief lists `stale` artifacts, tell the subagent they are out of date: rewrite them from the new inputs. Do not patch them."
- Keep the sentence "You must not run approve, reject, skip, back or close yourself." and add "Run gates only with `dtech-aidlc decide`, after the user answers."

**Build plan question** (`dtech-aidlc-build.md` step 2): show `plan.md`, then AskUserQuestion with: Accept plan and implement; Change the plan; Go back to design. On Accept run `dtech-aidlc decide <id> plan-accept`, then pass 2. On Change take the user's text (Other), rerun pass 1 with it, and ask again. On Go back follow the step 4 path.

**`core/commands/dtech-aidlc-status.md`**: the "next action" sentence mentions that the gate is an AskUserQuestion and names `back`.

**Docs**
- `README.md`: "Humans decide" bullet and the "Who approves" table: add the `decide` row and the permission prompt. Update the 4 deny rules to 5.
- `docs/runbook.md`: "Gates" gets a **Go back** paragraph. "Why Claude cannot approve" explains `decide`, `via`, D2 and D6, and the managed-settings option for `decide`.
- `docs/cheatsheet.md`: commands table (`back`, `decide`), the four-step block, "Stage status" (`stale`), "Common errors" (`use reject`).
- `CHANGELOG.md`: a new release entry. `Cargo.toml` version bumps to 2.1.0 (new commands). Follow how releases 2.0.x bumped `Cargo.lock` and `.github/badges/version.svg`.

### Data changes

`state.json` changes, all optional keys (old files stay valid):
- `stages.<stage>.stale: true`.
- `history[].action` gains `back` and `plan-accept`. `history[].via` gains `ask`.
- No new top-level key.

Telemetry: new events `gate.back` and `plan.accepted`. Field `via` gains the value `ask`. Events still carry no notes or text. The monitor page needs no change.

## Diagrams

Use case:

```mermaid
flowchart LR
    Human([Human: engineer / owner])
    Claude([Claude in session])
    Human -->|answers AskUserQuestion| G1[Decide a stage gate]
    Human -->|answers AskUserQuestion| G2[Accept or change the build plan]
    Human -->|answers AskUserQuestion| G3[Go back to an earlier stage]
    Human -->|types ! command, fallback| G4[Typed gate verbs]
    Claude -->|decide, after an answer| G1
    Claude -->|decide plan-accept| G2
    Claude -->|decide back| G3
    Claude -.->|blocked by deny rules| G4
```

Sequence, stage gate decided by question:

```mermaid
sequenceDiagram
    actor H as Human
    participant C as Claude (stage command)
    participant P as Claude Code permission prompt
    participant CLI as dtech-aidlc decide
    participant S as state.json + telemetry
    C->>CLI: report <id> <stage> (MCP report)
    C->>H: AskUserQuestion: Approve / Reject / Go back / Skip or close
    H-->>C: Approve
    C->>P: Bash dtech-aidlc decide <id> approve <stage>
    P->>H: Allow? (unless an allow rule exists)
    H-->>P: Yes
    P->>CLI: run
    CLI->>S: stage approved, history via=ask, event gate.approved via=ask
    CLI-->>C: next stage and action
    C->>H: show result and next command
```

Sequence, build plan review:

```mermaid
sequenceDiagram
    actor H as Human
    participant C as Claude (build command)
    participant B as builder subagent
    participant CLI as dtech-aidlc decide
    C->>B: pass 1: plan
    B-->>C: plan.md
    C->>H: AskUserQuestion: Accept / Change / Go back to design
    alt Accept
        H-->>C: Accept
        C->>CLI: decide <id> plan-accept
        CLI-->>C: history plan-accept via=ask, event plan.accepted
        C->>B: pass 2: implement
    else Change
        H-->>C: Change + text
        C->>B: pass 1 again with the text
    else Go back to design
        H-->>C: Go back + note
        C->>CLI: decide <id> back design --note
    end
```

Sequence, go back and stale marks:

```mermaid
sequenceDiagram
    actor H as Human
    participant C as Claude
    participant CLI as dtech-aidlc decide
    participant S as state.json
    H->>C: Go back, stage design, note
    C->>CLI: decide <id> back design --note '...'
    CLI->>S: design pending (note "back: ..."), build/test/... pending
    CLI->>S: stale=true on each later stage whose artifact exists
    CLI->>S: history action back via=ask; event gate.back
    C->>CLI: next <id> (MCP)
    CLI-->>C: brief with note and stale: plan.md, test-report.md
    C->>H: designer revises spec.md; later gate as usual
    Note over S: report on a stage clears its stale mark
```

State, one stage:

```mermaid
stateDiagram-v2
    [*] --> pending
    pending --> ready: report
    ready --> approved: approve (cli or decide)
    ready --> pending: reject
    approved --> pending: back or reject of an earlier stage
    pending --> pending_stale: later stage reset, artifact exists
    pending_stale --> ready: report (clears stale)
    pending --> skipped: skip
```

## Acceptance criteria

- **AC1 (R1).** Given each file `core/commands/dtech-aidlc-{plan,design,build,test,deploy,maintain}.md`, when I run `grep -l AskUserQuestion` on the 6 files, then all 6 are listed. A unit test over `stages::COMMANDS` checks that each stage command contains "AskUserQuestion" and "dtech-aidlc decide". In a test session each gate shows Approve and Reject choices (manual, 6 of 6).
- **AC2 (R1).** Given the deploy command, when the user picks Approve, then Claude asks a second confirm question and runs `decide ... approve deploy` only after Yes (manual; and `grep` finds "Accept the release" in `dtech-aidlc-deploy.md`).
- **AC3 (R2).** Given an intent at design with a reported spec, when I run `dtech-aidlc decide <id> approve design`, then design is `approved`, the open stage is build, and the history entry has `via: "ask"`. A typed `dtech-aidlc approve` has `via: "cli"`.
- **AC4 (R2).** Given `dtech-aidlc decide <id> frob design`, then the command fails and the error lists the valid actions. Given `decide <id> reject design` with no `--note`, then it fails with a message that needs a note.
- **AC5 (R2, R8).** Given `dtech-aidlc install`, then `.claude/settings.json` `permissions.deny` holds the 4 old rules and `Bash(dtech-aidlc back:*)`, does not hold a `decide` rule, and `permissions.allow` is not changed. `tests/install.rs` is updated: the count in the "other settings kept" test goes from 5 to 6.
- **AC6 (R8, R9).** Given the MCP server, when I list tools, then there are exactly four (`start`, `status`, `next`, `report`) and a call to `approve`, `back` or `decide` returns "Unknown tool". `tests/mcp.rs` passes unchanged.
- **AC7 (R3).** Given `dtech-aidlc-build.md`, then step 2 names AskUserQuestion with the choices Accept, Change and Go back, and `grep "decide <id> plan-accept"` finds one match.
- **AC8 (R3).** Given an intent at build with `plan.md` on disk, when I run `decide <id> plan-accept`, then history has an entry with action `plan-accept`, stage `build`, `via: "ask"`, and the telemetry file has event `plan.accepted`. The stage status of build is unchanged. Given an intent at design, or no `plan.md`, then the command fails with a clear message.
- **AC9 (R4).** Given an intent at build, when I run `dtech-aidlc back <id> design --note "spec misses errors"`, then `dtech-aidlc status <id>` shows design as the open stage, build and later stages `pending`, the design note is `back: spec misses errors`, and history has action `back` with that note. A test in `tests/intent_flow.rs` checks this.
- **AC10 (R4).** Given the open stage is build, when I run `back <id> build --note x`, then it fails with "use reject". Given `back <id> test --note x`, then it fails ("not reached"). Given an empty note, then it fails. Given a closed intent, then it fails. State is unchanged after each failure.
- **AC11 (R4, R9).** Given the existing `reject` tests, when I run `cargo test`, then `reject_sends_the_stage_and_every_later_one_back` and `reject_and_skip_validate_their_input` pass unchanged.
- **AC12 (R5).** Given an intent that reached test with `plan.md` and `test-report.md` on disk, when design is sent back, then `state.json` has `stale: true` on build and test, and `next <id> --json` has `stale: ["…/plan.md", "…/test-report.md"]` and an `action` that names both. A test checks the brief text.
- **AC13 (R5).** Given a stale build stage, when its `plan.md` is reported again, then `stale` is gone from `state.json` for build and `next` no longer lists `plan.md`. Given a later stage with no artifact on disk, then it has no `stale` key.
- **AC14 (R5).** Given the same go back done with `reject <id> design --note x`, then the same stale marks appear (shared code).
- **AC15 (R6).** When I run `grep -l "Go back" core/commands/dtech-aidlc-{plan,design,build,test,deploy,maintain}.md`, then all 6 files are listed.
- **AC16 (R7).** Given one gate run with `decide` and one typed gate, when I read `state.json` history and the telemetry JSONL, then the first has `via: "ask"` and the second `via: "cli"`, in both places. A test checks both values. The monitor page shows the `via` column with no code change.
- **AC17 (R8).** When a reviewer reads `README.md`, `docs/runbook.md` ("Why Claude cannot approve") and `docs/cheatsheet.md`, then each states that `decide` is the Claude-run entry, that the harness permission prompt stays by default, how a regulated team puts `decide` in managed `ask` or `deny`, and what `origin` and `via` mean.
- **AC18 (R9).** Given a harness with no AskUserQuestion, the command text tells Claude to run nothing and to print the typed commands. `! dtech-aidlc approve <id> <stage>` still works (`tests/e2e.rs` passes).
- **AC19 (R9).** When I run `cargo test`, then all tests pass, including the new ones.

## Risks

- **Human-only rule moves (critical, needs owner review).** Before, Claude could not run any gate. Now Claude can run `decide`, so the human step is the AskUserQuestion answer. A Claude that skips the question can still run `decide`. Controls: the command text; the default Claude Code permission prompt for `decide` (no allow rule from `install`); `via: ask` in history and telemetry, and the AskUserQuestion answer in the session transcript; the typed verbs stay denied; managed `deny` or `ask` for `decide` in regulated teams. The owner must accept this trade (D1, D2).
- **Deploy approve (regulated).** Approving deploy is the release decision. It has a second confirm question. A regulated team uses the managed-settings option and may keep typed `!` gates only.
- **Allow rule opt-in.** If a team adds `Bash(dtech-aidlc decide:*)` to `allow`, the question answer is the only human step. The docs say so.
- **`origin` stays ambiguous (data).** `claude-session` still shows for typed `!` gates (D6). Only `via` separates the paths. Old history entries have `via: cli` for all gates, whoever ran them.
- **Note quoting.** The note is the user's text put in a Bash command. A wrong quote can break the command or run extra shell text. The command file tells Claude to single-quote and escape `'`. The note is user text, never Claude text. Medium.
- **Compatibility.** Public `intent::approve|reject|skip|close` signatures stay. `state.json` and telemetry only gain optional keys and values. The `DENY` list grows by one: existing projects must rerun `dtech-aidlc install` to get the `back` deny rule; until then Claude could run typed `back`. Callers that compare the deny count (one test) change. The generated `.claude/commands/` are gitignored and also need `install`.
- **Monitor limit.** `rust-cli/monitor/assets/app.js` takes the intent position from the highest stage seen in events. After a go back it still shows the later stage. `reject` already has this limit. Not in scope. Note it in the CHANGELOG.
- **AskUserQuestion limits.** Four choices at most. The Skip or close choice and the "Other" text cover the rest. The tool is for the main session; the commands call it from the main session, not from a subagent.
- **No file lock.** The existing `ponytail` note in `intent.rs` stands. `decide` and the CLI write the same `state.json` and do not run at the same time in normal use.

## Skills applied

none. The repo has no organization skills folder, no `CLAUDE.md` and no `.dtech-aidlc/lessons.md`, and `.dtech-aidlc/config.json` only sets agent models. None of the installed skills (orca, reverse-engineer, plugin-authoring and similar) match brand, security, compliance, UX or architecture rules for this change. The ponytail rule (smallest change, no new abstraction without need) guided the design: shared reset code, wrappers instead of new signatures, derived `stale` flag, history entry instead of a new gate state.
