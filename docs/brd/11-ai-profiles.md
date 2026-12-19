# BRD 11 — AI profiles

| Field | Value |
|---|---|
| Area | AI |
| Delivered in | P2c · 2.17.0 (masking fix P2d, CLI parity P3b) |
| Related | [08 Runner](08-runner.md), [04 App shell](04-app-access-settings.md) |

## 1. Summary

Settings → AI configures how spawned `claude -p` sessions reach a model: which endpoint, which credential, and which model id each alias maps to. Secrets live in the OS keychain.

## 2. Problem

An unattended session has no one to log in, and teams often route models through a company gateway with different model names.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Unattended runs work | Sessions failing for missing auth after a passing Test | 0 |
| Known cost | Stages without a recorded concrete model id | 0 |
| No key leaks | AI keys in files, logs, telemetry, audit | 0 |

## 4. Scope

**In:** profiles (machine, Claude account token, Anthropic API key, custom endpoint in Anthropic or OpenAI format), keychain or secret-file storage, Sign in with Claude, Fetch models, alias → model mapping, default model, Test, active profile, per-stage record, CLI.
**Out:** Amazon Bedrock, Google Vertex, cost budgets.

## 5. Users

Hub owner; runner (consumer).

## 6. Process

```mermaid
flowchart LR
    P["Active profile<br/>(config.json → ai)"] --> R["Runner"]
    K[("OS keychain<br/>key / token")] --> R
    M["Agents tab: model per agent<br/>(alias or full id)"] --> R
    I["Intent model (Runner card / intent model)<br/>wins over the agent models"] --> R
    R -->|"ANTHROPIC_BASE_URL · ANTHROPIC_AUTH_TOKEN or API_KEY<br/>ANTHROPIC_DEFAULT_*_MODEL"| A["claude -p"]
    A --> L["Anthropic API / gateway"]
    R --> S[("dtech-aidlc.db<br/>runner state: profile + concrete model per stage<br/>AI test results")]
```

| Profile kind | Use when | Env passed | Secret store |
|---|---|---|---|
| machine (default) | The machine is logged in to Claude Code | none extra | Claude Code login |
| oauth (Claude account) | A Claude subscription, signed in from Settings (`claude setup-token`) | `CLAUDE_CODE_OAUTH_TOKEN` | OS keychain or secret file |
| Anthropic API key | Using an Anthropic Console key | `ANTHROPIC_API_KEY` | OS keychain or secret file |
| Custom endpoint, `format: anthropic` | Company gateway or proxy | `ANTHROPIC_BASE_URL` + `ANTHROPIC_AUTH_TOKEN` (bearer) or `ANTHROPIC_API_KEY` | OS keychain or secret file |
| Custom endpoint, `format: openai` | An OpenAI Chat Completions provider | `ANTHROPIC_BASE_URL` = local proxy, `ANTHROPIC_AUTH_TOKEN` = proxy route token (the real key stays in the hub process) | OS keychain or secret file |

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-AI-01 | Profiles of kind machine, API key, custom endpoint; one active profile per hub | M |
| BR-AI-02 | Custom endpoint base URL must be `https://`, except `http://localhost` / `127.0.0.1` | M |
| BR-AI-03 | Secrets go one way into the OS keychain; the API returns the last 4 characters only | M |
| BR-AI-04 | Alias → model id mapping per profile (opus, sonnet, haiku, fable when supported) and a default model for `inherit` | M |
| BR-AI-05 | Test sends one minimal request per mapped model using exactly the runner env; only Test, Fetch models, Sign in with Claude and the OpenAI proxy call the network | M |
| BR-AI-06 | A stage keeps the profile it started with; profile and concrete model recorded per stage | M |
| BR-AI-07 | Profile errors (bad key, unreachable endpoint, unknown model) block the stage with a clear message | M |
| BR-AI-08 | Masked spawn-env preview on the AI tab; Agents tab shows the resolved model | S |
| BR-AI-09 | CLI: `dtech-aidlc ai status\|profile set\|profile delete\|use\|set-key\|remove-key\|test` | M |
| BR-AI-10 | Deleting a profile saves config first, then removes the secret; a failed delete is audited | M |
| BR-AI-11 | Audit records active changes, key replace/remove and model changes, without values | M |
| BR-AI-12 | Sign in with Claude: run `claude setup-token` in a pseudo-terminal, show its sign-in URL, send the pasted code, store the printed token as the `oauth` profile's key; never return or log the token | M |
| BR-AI-14 | Model precedence for a runner session: for the top-level session, the intent's model > the agent's configured model > the agent's default; stage agents use their configured model > their default; `inherit` = the profile's default model; aliases map through the active profile | M |
| BR-AI-13 | Fetch models with the form's key (used once) or the stored key; the ids fill the alias inputs | M |
| BR-AI-14 | `format: openai` endpoints go through a local proxy (127.0.0.1, random per-route token) translating Anthropic Messages to Chat Completions, streaming and tools included | M |
| BR-AI-15 | With `DTECH_AIDLC_SECRET_DIR` (unix), secrets are 0600 files in that folder when there is no keychain (containers) | M |

## 8. Non-functional requirements

- All environment variable names kept in one table in core, checked against Claude Code docs before release.
- Every secret masked in Test output, logs and HTTP responses.
- Fake keychain only in debug builds for tests.

## 9. Data

```json
{"ai": {"active": "corp-gateway", "profiles": {
  "machine": {"kind": "machine"},
  "corp-gateway": {"kind": "endpoint",
    "base_url": "https://llm-gateway.internal.example/anthropic",
    "auth": "bearer",
    "models": {"opus": "claude-opus-5-5", "sonnet": "claude-sonnet-5-5", "haiku": "claude-haiku-5-5"},
    "default_model": "sonnet"}}}}
```

Secret: keychain item `dtech-aidlc-hub/<hub-id>/ai/<profile>`.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-AI-01 | Test passes for the machine profile when Claude Code is logged in, and warns when not |
| AC-AI-02 | A custom-endpoint profile Test reports per-model results |
| AC-AI-03 | No key or token appears in any file, log, telemetry row or audit line after a run |
| AC-AI-04 | The intent page shows the profile and concrete model used per stage |

## 11. Status and known gaps

Done, with the gaps below.

| Gap | Impact |
|---|---|
| Real keychain and real `claude -p` against a gateway not yet tried | Manual check |
| Users relying on an inherited `ANTHROPIC_API_KEY` must log in or add a profile (variable is cleared) | Documented |
| Windows: no keychain by decision (2.19.0); use the machine AI profile and GitHub method A | NFR-COM-01 |
| OpenAI proxy lives in the process that spawned the session; sessions left running across a hub restart lose it | Restart the stage |
| OpenAI proxy drops thinking blocks, images inside tool results and `reasoning_content`; `count_tokens` is an estimate | Documented |
| Sign in with Claude reads `claude setup-token` screen output; a change in Claude Code's wording can break it (paste the token instead) | Manual check per Claude Code upgrade |

## 12. Risks, dependencies, open questions

- **Risk (critical):** agents can read the key in their own env. Mitigation: dedicated hub key with spend and permission limits at the Console or gateway.
- **Risk:** other processes of the same OS user can read the keychain.
- **Open:** require a gateway for unattended runs?
