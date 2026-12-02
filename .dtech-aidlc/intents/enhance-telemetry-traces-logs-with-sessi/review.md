# Review: Enhance telemetry traces/logs with session input, output, and cached token counts

## PR
No PR opened; the working tree is on `main` and includes unrelated staged changes (including deletion of `plans/v2-refactor/plan.md`) as well as unstaged changes. Creating a branch/commit or pushing these changes to open a PR risks including unrelated work; no PR URL exists. Human review required: no — the diff does not touch regulated or critical code, auth, payments, data migration, or infrastructure.

## Findings
- major — `rust-cli/session_usage.rs:96-120` — The collector interprets an assumed transcript shape and excludes subagents only through synthetic `isSidechain`/`isSubagent` markers. The test report explicitly says compatibility with real Claude Code 2.1.333 transcripts is unverified. Real records may be skipped, misclassified, or attributed to the wrong scope; do not rely on or present these figures as real-session counts until the actual supported format and ownership boundaries are validated.
- major — `rust-cli/session_usage.rs:131-172` — An unrelated malformed/unsupported row or a response without usage sets global `incomplete`, and then nulls every total, including fields otherwise completely known. This conflicts with the spec's independently nullable component totals and masks known values. Track uncertainty at the specified response/component coverage level and add regression tests for mixed known and incomplete responses.
- major — `rust-cli/session_usage.rs:123-126` — Repeated message IDs replace prior usage only when a later usage object exists; records without usage retain the earlier value, while the final distinct-response count is by message ID. The approved plan calls for the last usage object as a full replacement but actual repeated-record semantics remain unverified. Confirm the contract and cover repeated updates and missing later usage; otherwise totals/counts may be misleading.
- minor — `rust-cli/telemetry.rs:70-82` — Query parsing takes raw parameter values without URL decoding and silently accepts repeated `trace`, `session`, or `limit` keys by overwriting earlier values. This makes duplicate/encoded query behavior ambiguous and lacks regression coverage; reject duplicates and define/test encoding behavior.

## CI status
pending — no PR exists, so there is no PR CI run or link. Current `main` CI checks are green (macOS, Windows, Ubuntu), but are not checks for this change: [macOS](https://github.com/doitsu2014/my-aidlc/actions/runs/46631345899/job/142586392387), [Windows](https://github.com/doitsu2014/my-aidlc/actions/runs/46631345899/job/142586392138), [Ubuntu](https://github.com/doitsu2014/my-aidlc/actions/runs/46631345899/job/142586391771). Local test report records successful prescribed Cargo tests, Clippy, build and diff check; these do not substitute for PR CI.

## Release decision
not-ready — major correctness/compatibility concerns remain, and there is no isolated PR or PR-specific CI result for human review.
