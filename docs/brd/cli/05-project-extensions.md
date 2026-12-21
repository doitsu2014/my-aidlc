# BRD CLI-05 — Project extensions (Mode 1)

| Field | Value |
|---|---|
| Area | PEXT |
| Component | CLI `dtech-aidlc` |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | v2 (project layer), 2.18.0 (shared resolver), 2.22.0 (read-only Extensions page in Mode 1) |
| Related | [CLI-01 Workflow](01-workflow.md), [App-10 Extensions](../app-hubs/10-extensions.md), [CLI runbook § Project extensions](../../cli-runbook.md#73-project-extensions) |

## 1. Summary

A repo adds its own rules to an agent prompt (`.dtech-aidlc/agents/<agent>.md`) or its own sections to a stage template (`.dtech-aidlc/templates/<stage>.md`). They are appended to the standard prompts in one layer, `project`, and checked on every brief. `/dtech-aidlc-expand` guides a person through writing one. Hubs stack two layers; see [App-10](../app-hubs/10-extensions.md).

## 2. Problem

Each team has conventions (test commands, review checklists, required spec sections) that the standard prompts cannot know. Editing the installed agent files is lost on the next `install`.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Project rules reach every stage | Briefs missing an existing extension | 0 |
| Extensions never replace the standard | Standard sections removed or overridden by an extension | 0 |
| Conflicts are visible | Stages run with a duplicate heading | 0 |

## 4. Scope

**In:** the `project` layer under `.dtech-aidlc/agents/` and `.dtech-aidlc/templates/`, validation, revision and stale marking, `/dtech-aidlc-expand`, read-only view on `/extensions`.
**Out:** hub and repo layers, the hub Extensions editor and `dtech-aidlc extensions save` (hub only).

## 5. Users

Developer, repo maintainer; AI agents (consume the briefs).

## 6. Process

```mermaid
flowchart LR
    S["standard<br/>assets/ (embedded)"] --> X["core::extension::resolve()"]
    P["project layer<br/>.dtech-aidlc/agents, templates"] --> X
    X --> V{"Valid?"}
    V -->|"duplicate heading, preamble, empty section"| E["Error: next / report fail"]
    V -->|"yes"| B["Brief: standard + project, paths listed, revision recorded"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-PEXT-01 | The project layer is read from `.dtech-aidlc/agents/<agent>.md` and `.dtech-aidlc/templates/<stage>.md` and appended after the standard text; it never replaces it | M |
| BR-PEXT-02 | Mode 1 and hubs use the same resolver (`core::extension::resolve`, BR-EXT-01) | M |
| BR-PEXT-03 | Template fragments: no top-level title, no content before the first `##`, no empty section, and no `##` heading that repeats the standard template or another fragment (case-insensitive); an error names the file and blocks the brief | M |
| BR-PEXT-04 | Template extension headings become required sections for `report` | M |
| BR-PEXT-05 | The brief lists the extension paths used; the combined revision (`ext:fnv1a64…`) is recorded per stage, and a change after report marks the stage `ext_stale` so approval is refused until it reports again | M |
| BR-PEXT-06 | `/dtech-aidlc-expand` asks for the type (agent, template, both, none) and target, shows existing content and an example, and writes only after the person confirms | S |
| BR-PEXT-07 | `dtech-aidlc-web` in Mode 1 shows the project layer and resolved brief at `/extensions`, read-only | C |

## 8. Non-functional requirements

- Extensions are trusted guidance, below system instructions, mandatory agent rules, standard templates and human gates.
- No secrets or personal data in extensions; they are committed with the repo.

## 9. Data

| Layer | Path |
|---|---|
| Standard | `assets/agents/*.md`, `assets/templates/*.md` (embedded) |
| Project | `<repo>/.dtech-aidlc/agents/*.md`, `<repo>/.dtech-aidlc/templates/*.md` |

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-PEXT-01 | Mode 1 brief output with no extensions is identical to the standard (golden test) |
| AC-PEXT-02 | A template extension adding `## Rollback` makes `report` require it |
| AC-PEXT-03 | An extension repeating a standard heading makes `next` fail with the file named |
| AC-PEXT-04 | Editing an extension after `report` makes `approve` fail until the stage reports again |

## 11. Status and known gaps

Done. No open gaps.

## 12. Risks, dependencies, open questions

- **Risk:** an agent edits an extension to loosen later stages. Mitigation: stale marking, git history; extensions are reviewed like code.
