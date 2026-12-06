# Spec: Support project-specific agent knowledge and template extensions

## Requirements

- **R1 — Agent knowledge** (Problem, Outcome): A project may supply optional Markdown knowledge for any of the six standard agents; the corresponding agent receives and applies it only during that project's stage execution.
- **R2 — Template extensions** (Problem, Outcome): A project may supply optional Markdown additions for any of the six stage artifacts. The stage brief and artifact validation include those additions alongside, never instead of, the standard template and its required sections.
- **R3 — Golden-path and isolation** (Problem, Outcome): With no extensions, stage briefs, required headings, approval gates, and outputs remain unchanged. Extensions are resolved only from the active project root and cannot override standard instructions or affect another project.
- **R4 — Design mockup example** (Problem, Outcome): Project designer knowledge and a spec template extension can request previewable HTML mockups grounded in supplied requirements and existing system context, with traceability in the spec. This is opt-in, not a new default artifact.
- **R5 — Usability and failure visibility** (Problem, Outcome): Document the extension paths, supported agents and stages, precedence, authoring rules, and mockup example. Invalid or unreadable extensions fail visibly rather than silently weakening validation.

## Design

**Decisions and assumptions.** Support all six existing agents and six stage templates initially; no new configuration format, gate, state schema, or installation-time copying. Project extensions are trusted project-authored instructions, subordinate to system and developer instructions, standard agent instructions, standard templates, and human approval gates. Conflicts must be surfaced in the stage artifact for human review rather than followed; an extension cannot authorize gate decisions, change permissions, or replace mandatory instructions. This is an instruction hierarchy, not a sandbox against malicious project authors.

**Files and interface.** Add optional UTF-8 files under the root passed to the CLI/MCP: `.dtech-aidlc/agents/<agent>.md` for each exact `Stage.agent` from `rust-cli/stages.rs`, and `.dtech-aidlc/templates/<stage>.md` for each exact stage ID (`plan`, `design`, `build`, `test`, `deploy`, `maintain`). Missing files mean no extension. Project files are read per invocation, never embedded in the binary, installed into `.claude`, or looked up via a home/global fallback. Only names from the existing stage table are used to construct paths; reject symlinks whose canonical target escapes the canonical project root. A present but unreadable, invalid UTF-8, or escaping file returns a path-specific error from `next` or `report`; no silent fallback. Empty agent extension is a no-op; a present template extension must contain at least one valid addition.

In `rust-cli/intent.rs`, extend `brief`/`next` to read the current stage's two files. Preserve existing JSON fields and, when an agent extension exists, add its project-relative path to `inputs` and an `agent_extension` field containing that path; do not add either when absent. Append a validated template extension to the existing rendered `template` and append its headings to `headings`, keeping standard headings first. `report` must use the same template-extension loader and derive the required headings from the same standard-plus-extension composition before calling `artifact::check`. Check against the extension currently on disk at report time; changing it after a brief requires a fresh brief and may cause report to fail. No template or knowledge contents enter telemetry or `state.json`.

Template extensions are Markdown fragments consisting of one or more top-level `## ` headings and their bodies; allow nested `###` headings within bodies, but reject `# ` headings, text before the first `## ` other than whitespace or HTML comments, empty/comment-only sections, and heading names duplicated case-insensitively within the fragment or against the standard template. Require every added section to have substantive non-comment content in the produced artifact using existing `artifact::check` semantics. Treat fragment bodies as guidance, not content automatically copied into an artifact. Reject malformed fragments consistently in both `next` and `report`; retain the existing standard template unchanged.

Update the six `core/commands/dtech-aidlc-*.md` stage commands to pass the `agent_extension` path, when present, and the composed template from `next` to the delegated agent, and to require the agent to read the file. Update the six `core/agents/dtech-aidlc-*.md` prompts to treat that file as supplemental project knowledge with the precedence above, while retaining each agent's existing output and safety constraints. In particular, change the designer's single-file constraint only for explicitly requested project-specific supporting artifacts: the spec remains the sole required stage artifact and must link each extra artifact. The designer may create HTML mockups only at paths explicitly requested by the project extension, under the current intent directory, and must not overwrite existing project files. Keep `core/templates/*` unchanged.

For the opt-in mockup example, document `.dtech-aidlc/agents/dtech-aidlc-designer.md` requesting an HTML mockup under the current intent directory, plus `.dtech-aidlc/templates/design.md` adding `## Screen designs`. Require that section to link the HTML and map each depicted screen or interaction to specific intent/spec requirement IDs and existing system file paths or state that the system evidence is unavailable. The HTML must open locally in a browser without a server, credentials, external services, or executable remote resources; use illustrative data, not real user data. Human review assesses whether the referenced evidence actually supports the mockup; automated tests verify the links and mappings, not visual correctness.

Update `README.md` and `docs/runbook.md` with these contracts, example, precedence, and limitations; update `tests/intent_flow.rs`, `tests/artifact.rs`, `tests/mcp.rs`, `tests/install.rs`, and `tests/e2e.rs` as appropriate to exercise CLI and MCP briefs, validation, installation and isolation. The installer continues to install the embedded standard agent/command files; users rerun install to receive updated prompts. No database migration or public gate interface change.

## Diagrams

### Use cases

```mermaid
flowchart LR
  Team[Project team] --> Knowledge[Author agent knowledge]
  Team --> Template[Author template additions]
  Team --> Stage[Run standard stage]
  Stage --> Mockup[Produce optional grounded mockup]
  Reviewer[Human reviewer] --> Gate[Review artifact and decide gate]
  Stage --> Gate
```

### Stage brief and execution

```mermaid
sequenceDiagram
  actor Team
  participant Command as core/commands/dtech-aidlc-*.md
  participant Intent as rust-cli/intent.rs brief/next
  participant Files as Project extension files
  participant Agent as core/agents/dtech-aidlc-*.md
  Team->>Command: Run stage
  Command->>Intent: next(id)
  Intent->>Files: Read current agent and template extensions
  Files-->>Intent: Missing, valid content, or error
  Intent-->>Command: Standard brief plus optional path and composed template, or error
  Command->>Agent: Delegate with inputs, extension path and template
  Agent->>Files: Read optional agent knowledge and project context
  Agent-->>Command: Write stage artifact and explicitly requested supporting files
```

### Report and gate

```mermaid
sequenceDiagram
  actor Reviewer as Human reviewer
  participant Command as core/commands/dtech-aidlc-*.md
  participant Intent as rust-cli/intent.rs report
  participant Files as Project extension files
  participant Check as rust-cli/artifact.rs check
  Command->>Intent: report(id, stage)
  Intent->>Files: Read current stage template extension
  Files-->>Intent: Missing, valid content, or error
  Intent->>Check: Check artifact against standard and added headings
  Check-->>Intent: Missing or empty sections, or success
  Intent-->>Command: Error or ready for review
  Command->>Reviewer: Present artifact for existing human gate
```

## Acceptance criteria

- **AC1 (R1, R3):** Given a designer extension in project A and none in project B, when each design brief is requested, then only A includes its relative `agent_extension` path and input, and a delegated designer in A reads the file and demonstrably follows a nonconflicting project instruction; B does not receive it.
- **AC2 (R1, R5):** Given each of the six agent names, when its stage is current and its matching extension exists, then the brief identifies exactly that file and the command passes it to the matching agent; an extension for a different agent is not included.
- **AC3 (R2):** Given a design template extension with a valid new `## Screen designs` heading, when `next` runs, then its template and heading list contain all standard sections followed by that addition. When `report` checks an artifact missing or leaving that section empty, then it fails; when all standard and added sections have content, it succeeds.
- **AC4 (R2, R5):** Given a template extension with a duplicate standard heading, duplicate added heading, top-level title, pre-heading prose, or comment-only section, when `next` or `report` runs, then it returns a visible error identifying the extension and does not mark the stage ready. Given a present unreadable, invalid UTF-8, or root-escaping extension, the same failure behavior applies.
- **AC5 (R3):** Given a project without extensions, when all six stages produce their normal artifacts and briefs, then their existing required headings, output paths, gate behavior, and brief fields remain unchanged, and the existing golden-path tests pass.
- **AC6 (R3):** Given a project extension that conflicts with a standard agent constraint or human gate, when the agent runs, then it preserves the standard constraint and reports the conflict for human review; it does not perform a gate decision or alter permissions.
- **AC7 (R4):** Given the documented opt-in designer and template extensions plus supplied system files and requirements, when design runs, then it writes a locally previewable HTML mockup under the intent directory and a `Screen designs` section linking it, mapping each depicted screen or interaction to requirement IDs and system paths or explicitly identifying missing evidence. No existing project file is overwritten and no credentials, real user data, external service or remote executable resource is needed to preview it.
- **AC8 (R2, R3):** Given two separate project roots and an extension only in one, when the same stage is reported in both, then the additional heading is required only in the first. Given the extension changes after `next`, when `report` runs, then it validates the current extension, not a cached copy.
- **AC9 (R5):** Given a project team reading the documentation, when it follows the documented paths and mockup example, then the names, precedence, refresh/install behavior, supported stages, failure rules, and review limitations match the implemented CLI and MCP behavior.

## Risks

- **Security — critical:** Project-authored Markdown can contain prompt injection or request unsafe actions. A human must review project extensions and mockup content; instruction precedence is not an enforcement boundary. Root containment and no remote resources reduce, but do not eliminate, exposure.
- **Data — critical:** Mockups may accidentally include secrets or personal data. Human review must verify illustrative data and local-only resources before sharing; extension contents must not be copied into telemetry or state.
- **Compatibility:** Additional JSON fields must be optional; consumers that reject unknown fields may require updates. Existing installed commands and agents require reinstall. Unchanged projects retain their existing brief shape and section validation.
- **Consistency:** Editing extensions between brief and report changes the current contract; report intentionally checks the latest version and may fail. Human review must verify grounding and conflicting instructions because heading validation cannot establish semantic compliance.

## Skills applied

- `dtech-aidlc-design` — stage workflow and template constraints. No organization-specific brand, security, compliance, UX, or architecture skills were available.
