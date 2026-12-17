# Project guidance extensions

Use project guidance extensions when a team needs an agent to apply local conventions or produce additional project-specific artifact sections without changing my-aidlc's standard workflow.

Run `/dtech-aidlc-expand` for guidance on choosing, writing, and checking extensions. It is guidance only: you create or edit files yourself, and the normal stage and human gate remain unchanged. The manual instructions below remain available.

## When to use each extension

- Add `.dtech-aidlc/agents/<agent>.md` when one standard agent needs extra project context or instructions. Supported names are `dtech-aidlc-planner`, `dtech-aidlc-designer`, `dtech-aidlc-builder`, `dtech-aidlc-tester`, `dtech-aidlc-releaser`, `dtech-aidlc-operator`, and `dtech-aidlc-loop-manager`.
- Add `.dtech-aidlc/templates/<stage>.md` when that stage's output must include additional required sections. Supported stages are `plan`, `design`, `build`, `test`, `deploy`, and `maintain`.
- Use both when the agent needs instructions and the resulting artifact needs a validated section, as in the optional designer mockup example below.

If standard instructions already meet the need, do not add an extension. Extensions are optional, project-local Markdown—not new stages, approval gates, or replacements for built-in prompts and templates.

## Add and check an extension

1. Choose the exact agent or stage name from the lists above. Create the file under the project's `.dtech-aidlc/agents/` or `.dtech-aidlc/templates/` directory.
2. Write concise, actionable instructions that explain the desired output and any relevant project context. Do not put secrets, credentials, or personal data in extension files.
3. For a template extension, create one or more unique top-level `## ` headings and give each section substantive guidance. Do not duplicate standard headings, repeat an extension heading (case-insensitively), add prose before the first heading, or leave a section empty/comment-only. The heading adds a required section; its guidance is not automatically copied into the artifact.
4. Run the relevant `/dtech-aidlc-<stage>` command. Review the generated brief: it should identify the extension path and include added template headings. The agent should read the Markdown extension and follow it only where it does not conflict with standard requirements.
5. Review the generated artifact and run the stage report. Every standard and added section must contain substantive content. The report reads the current extension from disk, so if the template changes after the brief, get a fresh brief and bring the artifact into agreement before reporting again.
6. Inspect the output and decide the existing human approval gate as usual. Section validation checks presence and content, not whether project instructions were followed correctly or whether an artifact is visually/semantically sound.

Extensions are read from the active project root each time `next` or `report` runs. Missing files mean no extension. Unreadable, invalid UTF-8, malformed, or project-root-escaping files fail visibly; there is no global or home-directory fallback. Extension contents are not persisted in intent state or telemetry. Project extensions are trusted project-authored instructions, not a security boundary. System/developer directions, mandatory standard agent constraints, standard templates, and human approval gates take precedence. Surface conflicts for human review rather than following them.

## Example: optional design mockup

To request a supporting mockup during design, create `.dtech-aidlc/agents/dtech-aidlc-designer.md`:

```markdown
When useful to explain the design, create a supporting HTML mockup at
`mockups/design-preview.html` under the current intent directory. Do not overwrite
an existing file. Keep it self-contained and locally previewable: no network,
CDNs, external fonts, remote scripts, services, credentials, or real personal data.
Use clearly illustrative sample data. In the spec's `## Screen designs` section,
link each depicted screen and interaction to requirement IDs and relevant system
paths; explicitly mark missing system evidence instead of inventing it. The mockup
is supplementary; the spec and human review remain authoritative.
```

Add `.dtech-aidlc/templates/design.md`:

```markdown
## Screen designs
For each screen or interaction in an optional mockup, link the requirement IDs and
system file paths that ground it. State explicitly when evidence is missing. Identify
mockups as illustrative and supplementary.
```

Run `/dtech-aidlc-design <intent-id>`. Check that the spec links the HTML using a relative path and maps every depicted screen and interaction to requirements and system evidence, or explicitly says evidence is unavailable. Open the HTML locally and review its appearance, grounding, illustrative data, local-only behavior, and consistency with the spec before approving design. A passing report cannot prove visual quality or semantic grounding.

## In a hub: two layers

In a hub (`dtech-aidlc init --hub`) the same file names exist in two layers, applied in the order standard → hub → repo:

- **Hub layer:** `<hub>/.dtech-aidlc/agents/` and `<hub>/.dtech-aidlc/templates/`. Edit it on the board at `/board/extensions`; Save validates first and is audited in `extensions-audit.jsonl`. Plan and Design use only this layer.
- **Repo layer:** the same paths inside each affected repo. Change it through a commit or PR in the repo. From Build on, each frozen repo adds its layer in `## Affected repos` order, read from the repo's base commit recorded at Build start, never from the worktree.

The hub brief lists every layer in `extensions.layers`, with agent text inline. A heading in two layers, or one that repeats a standard heading, is a validation error with no automatic winner. An edit after `report` makes the ready stage stale until it is reported again. Mode 1 projects keep the single project layer described above.

## After upgrading my-aidlc

Project extensions are not installed into `.claude`; they remain in the project. To refresh the built-in commands and agent prompts after upgrading the my-aidlc binary, run:

```sh
dtech-aidlc install
```
