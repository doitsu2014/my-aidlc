# Intent: Guided setup for project guidance extensions

## Problem

The requester says the expansion feature is released, but “user does not know how to use” it. They propose a new `/dtech-aidlc-expand` command to guide users through setting up and using it. No usage metrics or additional user reports were supplied.

The existing [project guidance documentation](../../../docs/project-guidance.md) describes optional project-local agent and stage-template extensions and how to add and check them, but users must currently follow those instructions themselves.

## Who

Project users who want agents to apply local conventions or produce additional project-specific artifact sections, especially those unfamiliar with extension setup. The decision maker is not specified.

## Outcome

Users can discover and invoke `/dtech-aidlc-expand` and receive guidance that helps them configure and use the released project-specific extension feature while retaining the standard workflow and approval gates.

## Signals of success

- A user can invoke `/dtech-aidlc-expand` and receive guidance for setting up project-specific extensions.
- A user following the guidance can configure a relevant agent or stage-template extension and check its use in the corresponding stage, consistent with the documented extension rules.
- The guidance distinguishes optional project extensions from the standard workflow and does not suggest overriding standard requirements or approval gates.
- A project without extensions can continue using the standard workflow without invoking the new command.

## Out of scope

- Replacing the existing extension feature, standard workflow, or approval gates.
- Open questions: Which extension types and setup scenarios must the guidance cover initially? Should the command create or modify files, or only provide instructions? How should existing extensions and conflicts be handled? Who approves the intent?
