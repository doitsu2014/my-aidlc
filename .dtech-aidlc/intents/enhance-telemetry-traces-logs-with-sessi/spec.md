# Spec: Enhance telemetry traces/logs with session input, output, and cached token counts

## Requirements

- **R1 — Session-scoped usage visibility.** A telemetry reader can identify cumulative input, output, cache-read, and cache-creation token counts for one Claude Code session using an explicit `session_id`. Preserve existing intent/stage trace identifiers; an intent, stage invocation, and Claude Code session are not interchangeable. Traces to Problem and Outcome; success signal 1.
- **R2 — Documented token meanings.** Input means fresh/uncached input, matching Anthropic usage `input_tokens`; output means reported `output_tokens`, including any thinking tokens already included by the source. Cached means cache reads, reported separately from cache creation. Never add cache writes into the cached/read count. Document that total processed input, when every component is available, is input + cache reads + cache creation. Traces to Outcome and success signal 4.
- **R3 — Correct accumulation and isolation.** Count each recorded model response once within its owning session. Multiple assistant content records, repeated collection, resumed collection, and repeated delivery of a hook must not inflate totals. No cross-session or child-transcript summation. Traces to Outcome and success signal 2.
- **R4 — Honest availability.** Preserve a reported integer zero. Represent an unavailable count as JSON `null`, with a machine-readable reason/coverage status; never manufacture zero from missing, malformed, unsupported, or unreadable data. A partially known sum must not be labeled an exact total. Traces to Outcome and success signal 3.
- **R5 — Practical collection and inspection.** Provide a local CLI collection adapter for explicit invocation and optional user-configured Claude Code Stop/SessionEnd hooks. Emit cumulative snapshots during a session at completed-turn boundaries and at graceful session end. Expose a session filter through the existing event-query interface. Traces to Problem and success signal 1.
- **R6 — Preserve privacy and compatibility.** Retain the current metadata-only, local, git-ignored, best-effort telemetry behavior and `DTECH_AIDLC_TELEMETRY=off`. Do not export conversation content, transcript paths, customer titles, notes, credentials, or arbitrary hook fields. Existing workflow operations, gates, MCP tools, and historical events remain compatible. Traces to Problem's requested telemetry enhancement, bounded by the existing implementation's privacy contract.

## Design

### Existing implementation and constraints

- `rust-cli/telemetry.rs::record` writes version-1 JSONL envelopes to `.dtech-aidlc/telemetry/events-<date>.jsonl`; it is local and best effort. `query` returns events from at most the newest 31 daily files and at most 5,000 events (default 1,000), oldest first within the returned window.
- `rust-cli/intent.rs::traced` emits workflow-operation events. `trace_id` is the intent ID and `span_id` is `<intent>/<stage>`. It does not launch models, own Claude sessions, or receive usage records. Model configuration is a model preference, not authoritative observed usage.
- `rust-cli/main.rs` implements the CLI with the existing `Args` parser. `rust-cli/mcp/mod.rs` exposes exactly four workflow tools; `rust-cli/monitor/http.rs` already serves `telemetry::query` at the authenticated `/api/events` endpoint.
- `rust-cli/install.rs` merges permissions and MCP configuration but installs no telemetry hooks. Preserve that behavior. This feature must not silently add transcript readers to project or global settings.
- `Cargo.toml` has only `serde_json` as a dependency. Keep the implementation in Rust with the standard library and that dependency; do not add an SDK, collector service, database, OTLP exporter, or model call.
- No repository `CLAUDE.md`, `.dtech-aidlc/lessons.md`, or repository-specific organization skill files were present. Supplied global instructions apply. The stage brief confirms Design is open and this document is its sole file output.

### Decisions resolving the intent's open questions

1. **Authority:** use usage blocks on assistant model responses in the explicitly identified main-session Claude Code JSONL transcript, not estimates from text or workflow-operation counts. This is a source adapter contract, not billing reconciliation. Claude Code's documented status-line `context_window.total_input_tokens`, `total_output_tokens`, and `current_usage` describe the most recent context window/response, not cumulative session usage, and must not be substituted.
2. **Boundary:** one main Claude Code `session_id`. A resume with the same ID continues that session; a new or forked ID is separate. Reject/filter ancestor records belonging to another session rather than incorporating inherited context as new usage.
3. **Coverage:** main-conversation model responses present in that session's transcript only. Exclude subagent/sidechain transcripts, independent teammates, and auxiliary/background requests that are not represented there. Do not recursively discover files. Include a retry only when it produced a distinct recorded response with usage; do not infer token usage for unrecorded failed attempts. The snapshot always declares `usage_scope: "main_transcript"`; it is not a complete account/billing total.
4. **Cache:** `cache_read_input_tokens` is the requested cached-token count. Preserve `cache_creation_input_tokens` independently so cache writes cannot be mistaken for hits. Five-minute/one-hour cache-creation breakdowns are not added again to the aggregate cache-creation field.
5. **Timing:** emit a snapshot at Stop and SessionEnd when the user opts into hooks, or whenever the explicit collector is invoked. Stop is a completed-turn checkpoint, not a session end. SessionEnd marks the observation as an end checkpoint, not a guarantee that every possible background request or abrupt crash has been captured. No per-token live updates.
6. **History:** no automatic scan/backfill, no rewriting old workflow events, and no migration of intent state. A retained, supported transcript can be collected explicitly. Missing historical counts stay unavailable; never annotate legacy events with zero.

### Modules and interfaces

| File | Planned change |
| --- | --- |
| `rust-cli/session_usage.rs` (new) | Parse the allowlisted hook envelope, validate source paths/session IDs, stream and normalize the supported transcript records, deduplicate responses, calculate nullable cumulative counts, and construct the allowlisted snapshot. Keep helpers internal except the entry point used by the CLI. |
| `rust-cli/lib.rs` | Export the new `session_usage` module. |
| `rust-cli/main.rs` | Add `dtech-aidlc telemetry collect-session [--hook]` and help text. Accept hook-compatible JSON on stdin. Explicit mode prints the resulting snapshot (JSON with `--json`) or a clear validation error; hook mode is silent and best effort. Reject irrelevant flags. |
| `rust-cli/telemetry.rs` | Add optional validated `session=<session_id>` filtering to `query`, combinable with existing `trace` and `limit`; filters are ANDed. Preserve all existing return shapes, limits, and version-1 event fields. Guard the new write path against symlinked telemetry targets. |
| `tests/telemetry.rs` | Add session filtering, snapshot envelope/privacy, opt-out, symlink-target, and legacy-event regression tests. |
| `tests/session_usage.rs` (new) | Clearly labeled synthetic transcript fixtures for the assumed adapter contract, accumulation/deduplication, availability, source-validation, CLI stdin, hook-mode, and resume tests; reuse `tests/common/mod.rs` conventions. No real transcripts in tests; synthetic fixtures are not evidence of real-version compatibility. |
| `README.md`, `docs/cheatsheet.md` | Document the command, token definitions, snapshot/replacement semantics, query filter, coverage exclusions, null versus zero, and manual collection. |
| `docs/runbook.md` | Document optional Stop/SessionEnd configuration, safe merge/review/removal, the synthetic fixture provenance and assumed adapter shape, the explicit unverified real-transcript compatibility limitation, and failure/retention limitations. |

No changes to `rust-cli/intent.rs`, workflow state, the four MCP tools, `rust-cli/install.rs`, installed stage prompts, monitor HTML/CSS/JavaScript, or actual `.claude/settings*.json` files. The existing monitor remains an operation-oriented view; raw JSONL and the authenticated events API expose these new fields. A session dashboard/redesign is out of scope.

The new CLI dispatch calls `session_usage::collect(root, input)` and forwards the returned allowlisted map to `telemetry::record`. The collector returns a normalized snapshot or a sanitized validation error; it never returns raw source content in errors. Main handles stdout specially for `--hook`, rather than letting the generic result renderer emit a hook decision or message. `--hook` takes no values and cannot be combined with `--json`.

### Collector input and safety boundary

The input is a JSON object using documented Claude Code hook fields: `session_id`, `transcript_path`, `cwd`, and `hook_event_name`. Support `hook_event_name` values `Stop` and `SessionEnd` only. Require `cwd` to canonicalize to the CLI project root. Do not infer a project or session from "the latest" transcript, the current intent, a user-supplied title, or an MCP connection. Ignore all other envelope fields, including `last_assistant_message` and `reason`; never log them.

Validate `session_id` as 1–128 ASCII letters, digits, underscores, or hyphens; encode it through `serde_json`, never shell interpolation. Resolve Claude's configuration root from `CLAUDE_CONFIG_DIR`, otherwise `$HOME/.claude`. Accept only a regular, non-symlink main-session file `<config-root>/projects/<single-directory>/<session_id>.jsonl`; validate path components and canonical containment before reading, reject symlink components below the trusted config root, and do not derive the project-directory encoding. Explicit `transcript_path` accommodates Claude's truncated/custom project-directory names. Do not expand arbitrary shell expressions, read subagent files, follow a directory recursively, or execute source content.

Bound stdin to 64 KiB and transcript lines to 4 MiB; process the transcript incrementally rather than loading the whole file. An over-limit line makes the observation incomplete, never an exact total. Deduplication memory is proportional to unique model-response IDs. Avoid new network operations. In hook mode, invalid input, absent files, unreadable files, collection limits, and storage failure cannot block Claude: exit 0 with empty stdout and no content-bearing stderr. For a valid session/project envelope with a missing/unreadable/unsupported source, emit an unavailable snapshot when safe storage is possible. Invalid session/project/path envelopes must not open the file or emit an event using the rejected identity. Explicit mode reports sanitized input errors nonzero; a valid unavailable observation returns a snapshot with null counts.

Check telemetry opt-out before opening any transcript or creating any telemetry file. Hook mode exits silently; explicit mode returns a disabled result with no token numbers. Do not imply that unpersisted data was saved: the explicit response describes the observation; persistence retains `record`'s existing best-effort contract.

### Transcript normalization, accumulation, and availability

**Assumed adapter shape for implementation and synthetic-fixture testing; not verified against real Claude Code 2.1.333 transcripts:** top-level assistant records with owning `sessionId`; model response under `message`, with stable `message.id` and `message.usage`. Usage contains independently optional `input_tokens`, `output_tokens`, `cache_read_input_tokens`, and `cache_creation_input_tokens`. Ignore known user/system/progress records; never count their nested text or incidental token-like fields. Exclude assistant records explicitly marked as sidechain/subagent records. Reject assistant records whose owning session is absent or differs from the envelope rather than attributing them by file location alone. Here and below, “supported” means this assumed adapter contract only, not verified support for any real Claude Code version. Synthetic tests establish behavior under that contract, not that a real transcript follows it.

- Use `(sessionId, message.id)` as the response identity, not the JSONL row UUID or content-block ID. Multiple assistant blocks may describe one response. Select the last record for that response carrying a usage object as its authoritative replacement; never add successive copies or streaming snapshots. Later missing/invalid component fields on that selected object remain unavailable, not inherited from earlier copies. Distinct response IDs count independently, regardless of model switches.
- A count is valid only when it is a nonnegative JSON integer representable as `u64`. Reject negative, fractional, string, boolean, and overflowing values. Sum with checked arithmetic; overflow makes that count unavailable.
- For each component, emit a numeric total only if every eligible response has a valid value for that component. If any component is missing/invalid for one response, its session total is `null`; other fully observed components may remain numeric. No fallback `unwrap_or(0)` and no estimate from characters, cost, context size, or another token category.
- An assistant response without a stable ID or without any usage object cannot be counted exactly: declare incomplete coverage and set all four totals to `null`, because its missing contribution is unknown. A malformed JSON line likewise invalidates exact totals for that observation; a truncated final line is not evidence of zero. Known non-assistant record types can be ignored; unsupported assistant shapes cannot be silently ignored.
- A readable transcript with no eligible usage responses yields all-null counts, not zero. Known zero requires at least one eligible response explicitly reporting zero for the relevant component.
- Set `usage_status` to `available` when all four totals are exact for the supported main-transcript scope, `partial` when some data was observed but one or more totals are unknown, and `unavailable` when there is no usable usage data. `available` never claims that subagents or billing-only requests were included.
- `usage_reason` is an allowlisted code: `complete`, `no_usage`, `missing_fields`, `invalid_usage`, `missing_identity`, `malformed_transcript`, `unsupported_transcript`, `source_unavailable`, `collection_limit`, or `overflow`. When several apply, choose the first applicable in this fixed priority: source unavailable, collection limit, malformed transcript, unsupported transcript, missing identity, overflow, invalid usage, missing fields, no usage, complete. No source text or OS path in the value.
- The collector rescans only the supplied main transcript and recomputes a snapshot each time. No cursor, ledger, lock, or additive token cache is required. A resumed session with its retained full transcript produces the same totals plus newly recorded distinct responses. Retention, rewriting, or truncation that removes previously recorded usage can make a later snapshot lower; totals are exact for the observed supported transcript, not recoverable lost history. Document this explicitly rather than claiming durable reconstruction.

### Snapshot envelope and query behavior

Use an additive version-1 event with these fields, written through the existing `record` envelope:

| Field | Value/meaning |
| --- | --- |
| `v`, `ts` | Existing envelope version and collection timestamp. |
| `event` | `session.usage`. |
| `session_id` | Validated Claude Code main-session ID. |
| `via`, `origin` | `via: "cli"`; existing `util::origin()` metadata. |
| `outcome`, `ms` | Observation succeeds or is unavailable/partial without making the workflow fail; `outcome: "ok"` for available, otherwise `"error"`; duration of local collection, not model latency. |
| `checkpoint` | `turn` for Stop, `session_end` for SessionEnd. |
| `usage_kind`, `usage_source`, `usage_scope` | `snapshot`, `claude_code_transcript`, `main_transcript`. |
| `usage_status`, `usage_reason` | Values defined above. |
| `usage_record_count` | Number of unique eligible response identities considered, not number of JSONL blocks or collection runs. |
| `input_tokens` | Nullable sum of fresh/uncached source `input_tokens`. Excludes cache reads and cache creation. |
| `output_tokens` | Nullable sum of source output counts; do not add thinking again. |
| `cache_read_input_tokens` | Nullable sum of source cache reads: the cached-token count. |
| `cache_creation_input_tokens` | Nullable sum of aggregate source cache writes. |

Do not attach a fake intent `trace_id`, stage `span_id`, `agent`, or configured `model` to a whole-session snapshot: one session can span several intents, agents, and models. Session correlation is by `session_id`; existing intent/stage traces remain untouched. New `session.usage` records without `trace_id` do not create fake intent rows in the monitor. There is no attempt to apportion whole-session tokens to stages.

Snapshots are replacements, not deltas. A reader selects the newest observation for a session using `ts` and returned file order for ties; it must not sum `session.usage` events. An unavailable newer observation must remain visible as unavailable, not silently reuse an older available count. Repeated identical snapshots may exist in the append-only log; each contains the same recomputed totals. The session filter is applied before the existing `limit`, skips legacy events without `session_id`, and never changes existing `trace` behavior. API/raw-log retention limits still apply; absence of a snapshot is unavailable, not zero. No new query-time totals over the bounded event window.

### Optional hook setup and documentation evidence

Document an opt-in project hook entry for each of Stop and SessionEnd, with a command invoking `dtech-aidlc telemetry collect-session --hook`, a bounded timeout of 5 seconds, and no decision output. Claude provides the envelope on stdin. Installation is a separate human action: merge alongside existing hook entries, preserve every permission and unrelated setting, inspect for duplicate collector commands, validate JSON/schema, and test with sanitized fixtures before enabling. Never overwrite a status line, existing hooks, or global settings. Explain that disabled hooks, timeout, abrupt process exit, or a collector binary not on PATH mean the last observation may be stale or absent. No hook is installed by this design task or automatically by a normal `dtech-aidlc install`.

Public documentation checked for this design:

- [Claude Code hooks](https://code.claude.com/docs/en/hooks): common `session_id`, `transcript_path`, `cwd`; Stop and SessionEnd event shapes and different lifecycle meanings.
- [Claude Code status line](https://code.claude.com/docs/en/statusline): current-context counters are not a cumulative session source; null/empty current usage is possible.
- [Claude Code monitoring](https://code.claude.com/docs/en/monitoring-usage): input excludes cache reads and writes; cache-read and cache-creation are independent categories; no GenAI semantic-convention alias should be claimed for uncached input.
- [Agent SDK sessions](https://code.claude.com/docs/en/agent-sdk/sessions): session persistence, resume/fork boundaries, configurable transcript storage location.

These docs establish hook fields and token meanings, not a stable guarantee of the complete on-disk assistant JSONL schema. The prior design records that local transcript inspection was permission-denied and was not retried through another tool; this revision does not authorize private transcript access. Per the rejection note, implementation and testing may proceed using clearly synthetic fixtures without a human-approved real fixture or a pre-Build compatibility gate. Label the fixture definitions and documented examples as synthetic, record their assumed adapter shape and synthetic provenance in the runbook, and do not describe them as captured or sanitized real transcripts.

**Compatibility with real Claude Code 2.1.333 transcripts is unverified and must not be claimed.** Passing synthetic tests demonstrates only conformance to the assumed adapter contract, including ownership, response identity, repeated assistant blocks, replacement behavior, and optional cache fields. Carry this limitation into the README, cheatsheet, runbook, and implementation/test evidence. The snapshot's `usage_status=available` means all components are observed under that contract, not that real-version compatibility has been verified. Any future real-version compatibility claim requires separate, permissioned evidence; obtaining that evidence is not a prerequisite for this implementation/test plan. Do not quietly guess field aliases if later evidence contradicts the assumptions. Existing human opt-in and hook execution/privacy review requirements remain unchanged.

## Diagrams

### Actors and goals

```mermaid
flowchart LR
    Reader[Telemetry reader]
    Human[Project owner]
    Claude[Claude Code]
    Setup([Review and enable optional Stop/SessionEnd hooks])
    Collect([Collect main-session usage snapshot])
    Inspect([Inspect session counts and availability])
    Human --> Setup
    Claude --> Collect
    Human --> Collect
    Reader --> Inspect
    Collect --> Inspect
```

### Collection at turn/session checkpoints and explicit invocation

```mermaid
sequenceDiagram
    actor Owner as Project owner
    participant Claude as Claude Code
    participant CLI as rust-cli/main.rs
    participant Usage as rust-cli/session_usage.rs
    participant Transcript as Main-session JSONL transcript
    participant Telemetry as rust-cli/telemetry.rs
    participant Log as events-date.jsonl
    opt Human reviewed and enabled hooks
        Claude->>CLI: Stop or SessionEnd envelope on stdin, --hook
    end
    opt Explicit collection instead of a hook
        Owner->>CLI: telemetry collect-session, envelope on stdin
    end
    CLI->>Usage: collect(root, input)
    Usage->>Telemetry: enabled()
    alt Telemetry disabled
        Usage-->>CLI: disabled, no transcript access
    else
        Note over Usage: Telemetry enabled
        Usage->>Usage: Validate identity, project, path and size
        alt Invalid envelope or unsafe path
            Usage-->>CLI: Sanitized validation error no file access
        else Safe envelope
            Usage->>Transcript: Read supported records incrementally
            Transcript-->>Usage: Usage blocks or unavailable source
            Usage->>Usage: Deduplicate responses checked nullable totals
            Usage-->>CLI: Allowlisted cumulative snapshot
            CLI->>Telemetry: record(root, snapshot)
            Telemetry->>Log: Best-effort append, no source content
        end
    end
    CLI-->>Claude: Hook mode always exit 0, empty stdout
    CLI-->>Owner: Explicit mode snapshot/disabled result or sanitized error
```

### Inspection without double counting snapshots

```mermaid
sequenceDiagram
    actor Reader as Telemetry reader
    participant HTTP as rust-cli/monitor/http.rs
    participant Telemetry as rust-cli/telemetry.rs
    participant Log as events-date.jsonl
    Reader->>HTTP: GET /api/events?session=S, valid bearer token
    HTTP->>HTTP: Existing loopback and authentication checks
    HTTP->>Telemetry: query(root, session=S)
    Telemetry->>Log: Read existing bounded daily event window
    Log-->>Telemetry: Legacy events and session snapshots
    Telemetry->>Telemetry: Exact session match, then existing limit
    Telemetry-->>HTTP: events array, existing order
    HTTP-->>Reader: Unchanged JSON response shape
    Note over Reader: Inspect newest snapshot, never sum snapshots
```

No class/ER/state diagram is needed: no workflow state machine or database changes.

## Acceptance criteria

Tests below are implementation obligations, not claims that new tests or commands already exist. Use clearly labeled synthetic fixtures under temporary project/config roots, never a live account transcript. Every test asserts both exit behavior and observable JSONL/JSON results. No human-approved real fixture is required to proceed with implementation or testing. Passing these criteria validates the assumed adapter contract only: compatibility with real Claude Code 2.1.333 transcripts remains unverified and must not be claimed.

- **AC1 (R1, R2, R3)** — Given session A has two distinct assistant response IDs with usage `(input, output, read, creation)` of `(100, 20, 300, 40)` and `(50, 10, 200, 0)`, when collection runs, then its snapshot is `(150, 30, 500, 40)`, `usage_record_count=2`, `usage_status=available`, and `usage_scope=main_transcript`. A reader can derive processed input `690`; input is not incorrectly recorded as `690`, and cached/read is not `540`.
- **AC2 (R3)** — Given repeated assistant blocks for the first response with output 5 followed by output 20, a byte-identical duplicate, a second response, and collection invoked twice (including a new collector process), when logs are inspected, then each snapshot has the AC1 totals, not block sums or twice the session totals. The newest observation is a replacement. Distinct retry response IDs add once; repeated delivery of the same response does not.
- **AC3 (R1, R3, R5)** — Given two sessions, foreign/fork-ancestor records, a sidechain record, and a separate child transcript with large usage, when session A is collected and `/api/events?session=A` is queried with valid authentication, then only A snapshots are returned and totals exclude all foreign/child contributions. The query never opens another transcript. `trace=<existing-intent>&session=A` applies both filters without reinterpreting the session as an intent.
- **AC4 (R4)** — Given one response with all four explicit zeros, when collected, then all counts are numeric `0` and status is available. Given one missing cache-read field, then only the cache-read total is `null`, status is partial, and reason is missing_fields. Given null, negative, fractional, string, boolean, or overflowing component values, then affected counts are `null`, never coerced to zero; valid independent components remain intact.
- **AC5 (R4)** — Given an empty/no-usage transcript or missing/unreadable file with a valid safe envelope, when collected, then all counts are `null`, status is unavailable, and reason is respectively no_usage or source_unavailable. Given a usable record plus a malformed line, missing response identity, unsupported assistant shape, truncated final record, or oversized line, then exact totals are withheld with the specified reason, not presented as a complete lower sum. Verify checked-addition overflow independently.
- **AC6 (R3, R5)** — Given collection after one Stop, a resume with the same session ID and an additional response, and collection at SessionEnd, when the three snapshots are read, then checkpoints are turn/turn/session_end, the retained initial responses count once in each recomputation, and the resumed count adds only the new response. A new session ID starts a separate observation; it does not carry totals from the previous ID.
- **AC7 (R5, R6)** — Given valid and invalid hook envelopes piped into `dtech-aidlc telemetry collect-session --hook`, when the command runs, then it exits 0, emits no stdout or content-bearing stderr, emits a snapshot only when identity/path validation allows it, and emits no hook decision fields. Explicit `--json` mode returns a parseable snapshot or disabled result for valid input, and sanitized errors/nonzero for invalid envelopes. `--hook --json`, unsupported hook names, excess stdin, and irrelevant flags have defined validation coverage without allowing hook-mode failures to block Claude.
- **AC8 (R6)** — Given secret marker strings in conversation content, hook `last_assistant_message`, a path, titles, notes, and unknown fields, when collection runs, then neither generated telemetry nor CLI errors contain the markers or source paths. Given traversal, mismatched project/session, a subagent path, a symlinked source component, symlinked telemetry directory, or symlinked daily output file, then the collector/writer does not read or write the external target. Exercise macOS/Unix symlink tests where supported.
- **AC9 (R6)** — Given `DTECH_AIDLC_TELEMETRY=off` in an isolated CLI subprocess, when collection runs in explicit or hook mode, then no transcript is opened, no telemetry directory/file is created, no token numbers are returned, and hook mode stays silent. Given an unwritable telemetry destination, then hook mode still succeeds and normal workflow-operation behavior remains unchanged.
- **AC10 (R1, R5, R6)** — Given mixed legacy version-1 workflow events and new snapshots, when querying with existing `trace`/`limit` or without filters, then event JSON and ordering remain compatible. A `session` query skips legacy records lacking a session ID, respects limits after filtering, accepts a valid missing session as an empty result, and rejects invalid IDs/unknown keys with `(400, bad_query)`. The authenticated HTTP endpoint retains its existing authentication and route protections.
- **AC11 (R1, R2, R3, R4, R5, R6)** — Given the updated README, cheatsheet, and runbook, when a reviewer follows the documented synthetic stdin example and optional hook instructions in a disposable project with synthetic project/config roots and no live transcript access, then the collector writes the expected event, the reviewer can distinguish zero/null, cache reads/writes, snapshot/delta, main/subagent scope, and Stop/SessionEnd, and normal install does not enable hooks. Existing hooks, permissions, MCP settings, and status-line configuration are preserved. Document how source history loss and the 31-file/event window limit affect observations. Fixture definitions and examples are explicitly labeled synthetic; the runbook records their synthetic provenance and assumed adapter shape. All three documents explicitly state that compatibility with real Claude Code 2.1.333 transcripts is unverified and must not be claimed; they contain no verified real-version support claim or pre-Build real-fixture prerequisite.
- **AC12 (R1–R6)** — From the repository root, `cargo test --test session_usage`, `cargo test --test telemetry`, `cargo test`, and `cargo clippy --all-targets -- -D warnings` all exit 0 after implementation using synthetic fixtures, without a human-approved real fixture, live model requests, or private transcript access. Existing tests continue to assert exactly four MCP tools and preserved installer behavior. Implementation/test evidence identifies fixture-based results as synthetic-contract validation, explicitly states that compatibility with real Claude Code 2.1.333 transcripts is unverified, and makes no real-version compatibility claim.

## Risks

- **Compatibility — Real transcript support is unverified, not a Build/test blocker.** Public hooks documentation does not guarantee the full on-disk schema. The adapter shape is an assumption exercised by clearly synthetic fixtures; compatibility with real Claude Code 2.1.333 transcripts is unverified and must not be claimed. Implementation and testing may proceed without a human-approved real fixture. Synthetic tests alone cannot establish actual ownership fields, stable response identity, repeated-block/final-usage semantics, or cache-field availability in real transcripts; even structurally matching records may differ semantically. Detectable unsupported shapes must fail closed to unavailable counts, not silently produce plausible totals. **critical — Any future claim of verified real-version support requires human review of separately obtained, permissioned compatibility evidence; that review is not a prerequisite for this implementation/test plan.**
- **critical — Transcript privacy and path access require human review.** A collector necessarily opens a sensitive local transcript. Human opt-in is required before enabling hooks or using real transcripts. Limit collection to the supplied main file, validate containment/ownership, prohibit symlink traversal, never persist source text, and never request broadened permissions as part of this change. Do not include personal/project identifiers in external documentation requests. No regulated domain was identified; any organization-specific regulated retention/access requirement must be reviewed before rollout.
- **critical — Hook configuration is an execution boundary.** No automatic settings changes. Human review must approve optional command execution; docs must preserve permission arrays and existing hooks. A hook's exit/output must never change a gate or continue/block a conversation. Test hook mode independently of the ordinary renderer.
- **Data completeness.** Main-transcript scope intentionally excludes subagents, hidden auxiliary requests, and unrecorded retry usage. A truncated/rewritten source or expired telemetry can lose prior observations. Do not label these numbers account-wide, billing-authoritative, or durable lifetime totals. Null and coverage metadata are mandatory.
- **Double counting.** Repeated content blocks and cumulative snapshots are distinct duplication hazards. Deduplicate response identities inside an observation; select rather than sum snapshots between observations. Do not combine parent totals with child files or aggregate cache-write subtotals a second time.
- **Missing versus zero.** Some source versions may omit cache fields for an actual zero. Without explicit evidence, that remains unavailable by design. This favors correctness over a cosmetically complete display.
- **Performance and termination.** Full transcript rescans grow with session history and can exceed hook timeouts. Streaming bounds memory per line, not total history. A timeout/crash may leave the last snapshot stale; no daemon or resumable ledger is included. Existing daily-log append behavior is best effort and not a transactional store.
- **Compatibility and monitor semantics.** Additive fields/events retain envelope version 1 and intent/stage ID meanings. New session observations appear as events without intent attribution; generic event/error counters may include them, but the existing monitor will not render token columns. Extending that UI or assigning session usage to intent/stage traces requires a separate design, not guessed attribution.
- **Security of storage.** Existing `record` directory symlink checks do not protect a symlinked daily event file. Apply targeted destination checks for the collector path and regression-test them; do not claim this removes all pre-existing filesystem race conditions. Standard best-effort checks are not a defense against a malicious same-user process swapping paths concurrently.

## Skills applied

- `dtech-aidlc-design` — loaded for the stage brief/template and human-review boundary. This designer authors only this spec; stage reporting and approval remain the calling workflow's responsibility.
- `claude-api` — loaded for token/cache semantics and observability constraints. Its OpenTelemetry reference explicitly separates Claude Code monitoring from API SDK tracing; the design therefore uses Claude Code's documented hooks/monitoring references, not a new SDK/backend or API call. Rust/raw-HTTP reference was checked, but no model request is needed or proposed.
- `update-config` — loaded because the design documents optional lifecycle hook configuration. Applied read/merge/preserve/deduplication constraints; no settings or permission file is edited.
- Repository-specific organization brand/security/compliance/UX/architecture skills: none found. No chart, dashboard redesign, artifact publication, or executable implementation is part of this Design-stage file.
