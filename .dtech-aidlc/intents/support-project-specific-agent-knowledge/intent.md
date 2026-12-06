# Intent: Support project-specific agent knowledge and template extensions

## Problem

Projects using my-aidlc need agents to apply project-specific knowledge and produce project-specific artifacts without changing the AIDLC golden path. The requester proposes Markdown extensions for each agent and optional template extensions. As an example, a team wants its designer to create screen designs and mockups grounded in the existing system and requirements, saved as previewable HTML.

The repository currently documents that agent prompts and artifact templates live in `core/` and are embedded at build time; required artifact sections are defined by template headings ([README](../../../README.md#-develop)). No usage metrics or additional user reports were supplied.

## Who

- Project teams using my-aidlc, including teams whose design work requires screen mockups.
- Requester: the person who supplied this intent. Decision maker: not specified.

## Outcome

Teams can add project-specific knowledge for agents and optionally extend templates while retaining the standard AIDLC golden path. Project-specific design needs can be reflected in outputs grounded in the project's existing system and requirements.

## Signals of success

- A project can define a Markdown knowledge extension for a chosen agent, and an execution of that agent demonstrably reflects it.
- A project can optionally extend a template, and the resulting artifact includes both the standard required sections and the project-specific additions.
- In the requester's example, a designer produces previewable HTML screen designs and mockups traceable to supplied system context and requirements.
- A project without extensions can complete the standard AIDLC golden path with its existing required artifact sections unchanged.
- An extension defined for one project does not affect another project without that extension.

## Out of scope

- Replacing or weakening the standard AIDLC golden path.
- Open questions: Who approves this intent? Which agents and templates must be supported initially? How should conflicting project and standard instructions be resolved? What evidence is sufficient to establish that mockups are grounded in the existing system and requirements?
