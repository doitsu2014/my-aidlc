# Plan: Add /dtech-aidlc-expand guided setup command

## Steps

1. **Command and registry** — Add the guidance-only command in `core/commands/dtech-aidlc-expand.md` and embed it in `rust-cli/stages.rs`. Write registry tests alongside the change. Cover the four choices, supported names and destinations, active-root inspection and unreadable files, safe conflict handling and precedence, template rules, and the normal-stage verification sequence without running reports or decisions. Verify with `cargo test --lib stages::tests` and the manual command scenarios in Test approach.
2. **Installation regression** — Update `tests/install.rs` to check that a clean install writes the embedded expand command with valid frontmatter and guidance, and that reinstall refreshes the built-in command without damaging existing extension files. Verify with `cargo test --test install`. This can run in a separate worktree in parallel with step 1, but its final test depends on step 1's command and registry being integrated.
3. **Discovery documentation** — Update `docs/project-guidance.md` and `README.md` to introduce the guidance-only command, preserve manual instructions, explain the install refresh, and correct the installed command count. Review the documentation against the command and run `cargo test` after integrating all steps. This documentation work can run in a separate worktree in parallel with steps 1 and 2.

## Files touched

- `core/commands/dtech-aidlc-expand.md` — New slash-command frontmatter and interactive/read-only setup guidance.
- `rust-cli/stages.rs` — Register the embedded command, update the array length, and add registry and command-content regression tests without changing the stage registry.
- `tests/install.rs` — Test clean installation, embedded content/frontmatter, refresh, and preservation of project extensions.
- `docs/project-guidance.md` — Document guided discovery and upgrade refresh while retaining manual setup guidance.
- `README.md` — Advertise the command and refresh procedure and update the command count.

## Test approach

- **Step 1:** Registry tests check that the expand entry is unique, embeds the command, has command frontmatter, and does not disturb existing stage-command coverage. Check the instructions against AC2–AC6, including unique substantive template sections, no preamble or duplicate headings, no automatic copying, root/path and unreadable-file handling, conflict review, human gate and report limitations. Manually exercise or review the four user-need scenarios and the noninteractive fallback; confirm that guidance does not write project files or invoke reports or decisions. Record any behavior that cannot be exercised in the available harness rather than claiming it passed.
- **Step 2:** Use temporary projects and compare installed content to the embedded registry entry. Test the clean install and refresh with existing extension content, including file preservation. Run `cargo test --test install`.
- **Step 3:** Check both documentation locations for discoverability, guidance-only scope, manual alternatives and `dtech-aidlc install`; run the full `cargo test` suite for AC7 and existing compatibility coverage. Document manual scenario evidence separately during implementation.
