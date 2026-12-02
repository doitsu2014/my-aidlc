# Intent: Enhance telemetry traces/logs with session input, output, and cached token counts

## Problem
The requester needs to understand token usage for an individual session from telemetry traces/logs: “I want enhance the traces / logs information on telemetry: I want to know INput / Output Token of session, and cached token”. The unmet need is visibility into session input, output, and cached token counts. No sample telemetry, baseline measurements, or incident evidence was supplied.

## Who
- The requester, inspecting session token usage through telemetry traces/logs.
- Other affected users and the approval owner have not been identified.

## Outcome
A person inspecting a session's telemetry traces/logs can identify that session's input, output, and cached token counts, understand what each count includes, and distinguish recorded zero usage from unavailable usage data.

## Signals of success
- For a session with known usage data, its telemetry traces and logs expose clearly labeled input, output, and cached token counts associated with that session.
- For a session containing multiple usage records, the session counts match the expected totals from those records under documented counting rules, without including another session's usage or counting the same usage twice.
- A session with known zero cached usage is distinguishable from one whose cached usage data is unavailable.
- A reviewer can determine from documented definitions whether input counts include cached tokens and what the cached count represents.

## Out of scope
- Cost estimation, billing, token-usage optimization, and unrelated telemetry or dashboard redesign.
- Selecting a telemetry backend, schema, or collection implementation at this stage.
- Open questions: Which source provides authoritative session usage? What defines session boundaries, and are subagent usage and retries included? Does “cached token” mean cache reads, cache writes, or both? Are counts needed during a running session, after completion, or both? Must historical sessions be covered?
