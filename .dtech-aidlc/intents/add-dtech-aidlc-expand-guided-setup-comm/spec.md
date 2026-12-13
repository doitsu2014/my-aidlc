# Spec: Add /dtech-aidlc-expand guided setup command

## Requirements

- **R1 — Discover and invoke** (Problem, Outcome): Make `/dtech-aidlc-expand` discoverable and available through the existing installed slash-command mechanism.
- **R2 — Guided setup** (Problem, Outcome): Guide users in choosing, writing, and checking either or both released project-local agent and stage-template extensions, or choosing no extension when standard guidance suffices.
- **R3 — Safe coexistence** (Outcome): Preserve existing extension files and standard stages, requirements, reports, and human approval gates; surface conflicts for human review.
- **R4 — Compatibility** (Outcome): Projects without extensions retain their existing workflow; setup guidance does not require creating extensions or changing workflow state.

## Design

Scope decisions for the intent's open questions: cover both documented extension types and their combination; the command provides interactive, read-only guidance and example text, not file creation or modification. Users create or edit files themselves. Existing files are inspected only with permission available to the harness, never overwritten; conflicts are reported for human resolution. These choices minimize unintended changes and do not add a workflow stage.

- Add `core/commands/dtech-aidlc-expand.md` with standard command frontmatter and an instructional flow. Ask what project-specific instruction or artifact section is needed; offer agent, template, both, or none. When interactive questions are unavailable, explain the same choices in text without assuming an answer. Identify the active project root and inspect applicable existing extension files before suggesting changes; if a file cannot be read, state that and do not assume it is absent. Provide tailored example Markdown and exact project-relative destination paths, without writing files or running stage decisions.
- Ground guidance in `docs/project-guidance.md`: agent names are `dtech-aidlc-planner`, `dtech-aidlc-designer`, `dtech-aidlc-builder`, `dtech-aidlc-tester`, `dtech-aidlc-releaser`, `dtech-aidlc-operator`; stage names are `plan`, `design`, `build`, `test`, `deploy`, `maintain`. Template extensions require unique substantive `## ` sections, no preamble or duplicate standard or extension headings, including case-insensitive duplicates. Guidance is not copied automatically into output. Exclude secrets and personal data; explain trust and precedence. Do not propose overriding mandatory instructions or approval gates.
- Describe checking the relevant normal `/dtech-aidlc-<stage>` brief for the extension path and added headings, reviewing the artifact, running the usual stage report, refreshing the brief and artifact if a template changed, and making the existing human gate decision. Explain that report validation does not prove semantic compliance. The command itself must not call report, approve, reject, back, skip, or close.
- Register the new embedded command in `rust-cli/stages.rs` `COMMANDS`, updating its array length. Existing `rust-cli/install.rs` iterates this registry to install to `.claude/commands/`; reuse that mechanism, with no new CLI subcommand or stage. Add installation and registry regression coverage in `tests/install.rs` and the existing `rust-cli/stages.rs` tests as appropriate.
- Update `docs/project-guidance.md` and the command discovery section of `README.md` to mention `/dtech-aidlc-expand`, its guidance-only behavior, and `dtech-aidlc install` for refreshing built-in commands after upgrade. Preserve the manual instructions.

## Diagrams

### Use case

```mermaid
flowchart LR
    User -->|invokes| Expand[core/commands/dtech-aidlc-expand.md]
    Expand -->|explains setup and checks| Guidance[docs/project-guidance.md]
    User -->|creates or edits manually| Extensions[project-local agent and template extensions]
    User -->|runs normal stage and decides| Workflow[standard stage report and human gate]
    Extensions --> Workflow
```

### Installation and guided setup sequence

```mermaid
sequenceDiagram
    participant U as User
    participant I as rust-cli/install.rs
    participant C as rust-cli/stages.rs COMMANDS
    participant E as core/commands/dtech-aidlc-expand.md
    participant P as project-local agent and template extensions
    participant W as standard stage report and human gate
    U->>I: dtech-aidlc install
    I->>C: iterate registered commands
    C-->>I: embedded expand command
    I-->>U: install slash command
    U->>E: invoke /dtech-aidlc-expand
    E->>U: ask need and explain choices
    E->>P: inspect relevant existing files
    P-->>E: contents, absent, or unreadable
    E-->>U: tailored examples and verification guidance
    U->>P: optionally create or edit manually
    U->>W: run normal stage, review report, decide gate
```

## Acceptance criteria

- **AC1 (R1):** Given a clean temporary project, when `dtech-aidlc install` runs, then `.claude/commands/dtech-aidlc-expand.md` exists, has valid command frontmatter and the embedded guidance; README and project-guidance documentation identify `/dtech-aidlc-expand` and refresh via install.
- **AC2 (R2):** Given a user describes an agent instruction, a required artifact section, both, or no need, when the command guides them, then it identifies the corresponding supported paths and names or recommends no extension, and gives a relevant example and normal-stage check for each chosen type.
- **AC3 (R2):** Given template guidance, when reviewed against `docs/project-guidance.md`, then it specifies substantive unique `## ` headings, no preamble or duplicate standard or case-insensitive extension headings, and explains that guidance is not automatically copied into artifacts.
- **AC4 (R3):** Given an existing extension or conflicting instruction, when the command is invoked, then it leaves all project files unchanged, identifies the existing content or unreadable file, and directs conflicts to human review rather than suggesting an override of mandatory requirements or gates.
- **AC5 (R3):** Given guidance for checking an extension, when reviewed, then it includes brief, artifact and report review, fresh brief after template changes, validation limitations, and the usual human decision; invoking the command does not invoke a report or decision.
- **AC6 (R4):** Given a project without extensions, when the command is not invoked or the user selects none, then no extension is created and existing stage and approval behavior remains unchanged.
- **AC7 (R1, R4):** `cargo test` exits successfully, including installation/registry tests for the new command and existing stage-command coverage.

## Risks

- **Security — critical, human review:** Project extensions are trusted instructions, not a security boundary. Conflicting or malicious project content must not supersede system/developer instructions, mandatory templates, or approval gates; never include secrets or personal data in examples.
- **Data:** Existing extension content may be valuable or unreadable. Guidance-only behavior avoids overwrite; do not infer absence from read failure. No new telemetry or intent-state storage is introduced.
- **Compatibility:** Installed commands require an install refresh after upgrade; preserve registry-driven installation and all existing stage names and behavior. Report checks headings and substantive content, not instruction fidelity; human review remains necessary.
- **Regulated:** No regulated data processing is introduced or identified; projects remain responsible for their own applicable compliance review.

## Skills applied

- `dtech-aidlc-design` — stage design guidance, constrained here to producing the requested spec without reporting or deciding the gate.
- `claude-api` — loaded for the agent/MCP-shaped context; no API integration or model changes are specified.
- Organization-specific brand, security, compliance, UX, and architecture skills: none were listed as available, and no repository `SKILL.md` files were found; these references are unavailable rather than assumed satisfied. Repository `CLAUDE.md` and `.dtech-aidlc/lessons.md` were not present.
