# Plan: Support repos.json repository dependencies and ensure install creates .dtech-aidlc/config.json

## Steps

**Current baseline.** The primary worktree is on `main` at `16fc564`. The implementation is present as uncommitted changes: seven tracked files are modified and `rust-cli/repos.rs` and `tests/repos.rs` are untracked. It is not in the current branch's committed snapshot; the intent's artifacts are also untracked. Preserve these existing changes rather than recreate or overwrite them. The previous test and review artifacts are stale and are outside this pass; do not stage them as evidence of current verification.

1. **Inventory and preserve the implementation.** Inspect `git status`, the tracked diff and both untracked Rust files; compare them with R1–R8 and AC1–AC10. Identify any unrelated edits before staging, and do not discard or overwrite user changes. Verify the implementation is in the primary worktree, not merely a separate worktree. **Files:** `rust-cli/install.rs`, `rust-cli/repos.rs`, `rust-cli/lib.rs`, `rust-cli/main.rs`, `tests/install.rs`, `tests/repos.rs`, `README.md`, `docs/cheatsheet.md`, `docs/runbook.md`. **Verify:** `git diff --check` and inspect `git status --short --untracked-files=all`; distinguish working-tree content from `HEAD`.

2. **Verify and, only where needed, complete install behavior.** Retain fail-fast config loading, create missing config as `{}\n` using the existing atomic writer, report it in `written`, and leave existing config and `repos.json` untouched. Add or adjust regression tests first for any uncovered or failing requirement, including both existing and absent `.dtech-aidlc/` directories. **Files:** `tests/install.rs`, `rust-cli/install.rs` only if a fix is needed. **Verify:** `cargo test --test install` and `cargo test --test config`.

3. **Verify and, only where needed, complete repos validation and CLI.** Preserve the specified object/array schema, nonempty unique names, nonempty URLs, ignored extra item fields, missing-file empty list, error handling, and no network or git operations. Add tests for malformed JSON, missing/non-array `repos`, invalid item/field types and extra item fields, plus a subprocess check of `dtech-aidlc repos` output and failure behavior. Fix only demonstrated gaps. **Files:** `tests/repos.rs`, `rust-cli/repos.rs`, `rust-cli/lib.rs`, `rust-cli/main.rs` only as needed. **Verify:** `cargo test --test repos`.

4. **Make the user-edited schema discoverable.** Check existing docs and add a minimal `repos.json` example documenting required `repos`, `name` and `url` fields and listing with `dtech-aidlc repos`; retain the documented missing-config behavior and no-cloning scope. **Files:** `README.md`, and `docs/cheatsheet.md` or `docs/runbook.md` only if corrections are needed. **Verify:** inspect the rendered Markdown source and CLI help; check the example against the `repos` parser using an automated test or CLI invocation.

5. **Acceptance and publication readiness.** Map AC1–AC10 to current test results and source/docs checks, including checking `rust-cli/repos.rs` and `rust-cli/install.rs` for git or HTTP use of repository URLs. Run the narrow suites and `cargo clippy --all-targets -- -D warnings`; inspect the final diff and untracked files. With explicit authorization to commit and subject to the repository's branch policy, make reviewable intent-and-step-named commits containing only verified implementation, tests and documentation, including the two new Rust files. Do not include stale `test-report.md` or `review.md`; do not commit unrelated intent artifacts or user changes. Confirm the commits actually contain the intended files and are reachable from the primary working branch using `git status`, `git log` and `git show --stat`. Do not push, open a PR, or claim publication without separate authorization and evidence. **Files:** the verified implementation, tests and docs above; this plan only if updated to reflect deviations. **Verify:** rerun `cargo test --test install`, `cargo test --test repos`, `cargo test --test config`, `cargo clippy --all-targets -- -D warnings`, `git diff --check`, and inspect the committed file list.

**Ordering and parallelism.** Step 1 precedes all changes. Steps 2 and 3 can run in separate worktrees after the existing uncommitted baseline has been safely made available to each worker; otherwise run them serially in the primary worktree. Step 4 may run independently after step 1, but coordinate any shared files. Step 5 follows integration and verification of all changes in the primary worktree. Do not rely on a commit existing solely in a worker worktree.

## Files touched

- `rust-cli/install.rs` — existing config-creation implementation; modify only to address a verified gap.
- `rust-cli/repos.rs` — existing untracked repo loader and validator; ensure it is included in the reviewable change.
- `rust-cli/lib.rs`, `rust-cli/main.rs` — existing module export and CLI wiring; modify only if verification identifies a gap.
- `tests/install.rs`, `tests/repos.rs` — existing tests; add coverage for acceptance and schema boundaries.
- `README.md`, `docs/cheatsheet.md`, `docs/runbook.md` — existing documentation changes; document the user-edited schema and correct only in-scope gaps.
- `.dtech-aidlc/intents/support-repos-json-repository-dependenci/plan.md` — this plan; update only if pass 2 deviates.

## Test approach

- **Step 1:** Read-only status, diff and `HEAD` inspection establishes what is already present and what remains untracked; no tests are claimed as passed from earlier stages.
- **Step 2 / AC1–AC5:** Run install and config integration tests against disposable roots; test missing and existing directories, unchanged existing config and repos bytes, fail-fast invalid config, default model sources and the `written` list.
- **Step 3 / AC6–AC8:** Run repository integration tests for missing, valid and invalid files, duplicates, schema boundaries and actual CLI output/errors. Add tests alongside or before targeted fixes.
- **Step 4 / AC9:** Check README, relevant docs and CLI help; validate the documented example through the parser or CLI.
- **Step 5 / AC10 and release readiness:** Inspect source for forbidden git/network use; run the specified tests and Clippy, review diffs and, only after authorized commits, verify the primary branch includes all intended files. Fresh test and deploy stages must regenerate their own stale artifacts.
