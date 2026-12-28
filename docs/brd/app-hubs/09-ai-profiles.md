# BRD App-09 — AI profiles

| Field | Value |
|---|---|
| Area | AI |
| Component | Hub (web app and CLI) |
| Document version | 2.1 · 2026-12-28 |
| Delivered in | 2.17.0 (masking fix 2.18.0, CLI parity 2.19.0, `oauth` / OpenAI format / Fetch models / secret dir 2.23.0, sign-in fixes 2.26.0, Suggest title 2.35.0); 2.42.0 (reasoning level, parameters, image marks, more in Test) |
| Related | [App-06 Runner](06-runner.md), [App-01 App shell and settings](01-app-shell-settings.md) |

## 1. Summary

Settings → AI profiles configures how spawned `claude -p` sessions reach a model: which endpoint, which credential, and which model id each alias maps to. Secrets live in the OS keychain (or a secret folder on hosts without one).

## 2. Problem

An unattended session has no one to log in, and teams often route models through a company gateway with different model names.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Unattended runs work | Sessions failing for missing auth after a passing Test | 0 |
| Known cost | Stages without a recorded concrete model id | 0 |
| No key leaks | AI keys in files, logs, telemetry, audit | 0 |

## 4. Scope

**In:** profile kinds (machine, Claude account, Anthropic API key, custom endpoint in Anthropic or OpenAI format), keychain or secret-file storage, Sign in with Claude, Fetch models, alias → model mapping, default model, Test, active profile, per-stage record, the one call of Suggest title, CLI.
**Out:** Amazon Bedrock, Google Vertex, cost budgets.

## 5. Users

Hub owner; runner (consumer).

## 6. Process

```mermaid
flowchart LR
    P["Active profile<br/>(config.json → ai)"] --> R["Runner"]
    K[("OS keychain / secret dir<br/>key / token")] --> R
    M["Settings → Agents: model per agent"] --> R
    I["Intent model (Runner card / intent model)"] --> R
    R -->|"ANTHROPIC_BASE_URL · AUTH_TOKEN or API_KEY · CLAUDE_CODE_OAUTH_TOKEN<br/>ANTHROPIC_DEFAULT_*_MODEL"| A["claude -p"]
    A --> L["Anthropic API / gateway / local OpenAI proxy"]
    R --> S[("dtech-aidlc.db<br/>profile + concrete model per stage<br/>AI test results")]
```

| Profile kind | Use when | Env passed | Secret store |
|---|---|---|---|
| `machine` (default) | The machine is logged in to Claude Code | none extra | Claude Code login |
| `oauth` (Claude account) | A Claude subscription, signed in from Settings (`claude setup-token`) | `CLAUDE_CODE_OAUTH_TOKEN` | OS keychain or secret file |
| `apikey` | An Anthropic Console key | `ANTHROPIC_API_KEY` | OS keychain or secret file |
| `endpoint`, `format: anthropic` | Company gateway or proxy | `ANTHROPIC_BASE_URL` + `ANTHROPIC_AUTH_TOKEN` (bearer) or `ANTHROPIC_API_KEY` | OS keychain or secret file |
| `endpoint`, `format: openai` | An OpenAI Chat Completions provider | `ANTHROPIC_BASE_URL` = local proxy, `ANTHROPIC_AUTH_TOKEN` = proxy route token (the real key stays in the hub process) | OS keychain or secret file |

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-AI-01 | Profiles of kind `machine`, `oauth`, `apikey`, `endpoint`; one active profile per hub | M |
| BR-AI-02 | Endpoint base URL must be `https://`, except `http://localhost` / `127.0.0.1` | M |
| BR-AI-03 | Secrets go one way into the keychain; the API returns the last 4 characters only | M |
| BR-AI-04 | Alias → model id mapping per profile (opus, sonnet, haiku, fable when supported) and a default model for `inherit` | M |
| BR-AI-05 | Test sends one minimal request per mapped model using exactly the runner env, all tools denied; only Test, Fetch models, Sign in with Claude, Suggest title (one request, only when a person clicks Suggest in the Add intent form) and the OpenAI proxy call the network | M |
| BR-AI-06 | A stage keeps the profile it started with; profile, concrete model and model source recorded per stage | M |
| BR-AI-07 | Profile errors (bad key, unreachable endpoint, unknown model) block the stage with a clear message | M |
| BR-AI-08 | Masked spawn-env preview on the AI tab; Agents shows the resolved model | S |
| BR-AI-09 | CLI: `dtech-aidlc ai status\|profile set\|profile delete\|use\|set-key\|remove-key\|test\|models` | M |
| BR-AI-10 | Deleting a profile saves config first, then removes the secret; a failed delete is audited | M |
| BR-AI-11 | Audit records active changes, key replace/remove and model changes, without values | M |
| BR-AI-12 | Sign in with Claude: run `claude setup-token` in a pseudo-terminal, show its sign-in link (button and copyable text), send the pasted code, store the printed token as the `oauth` profile's key; a new sign-in replaces one still waiting; never return or log the token | M |
| BR-AI-13 | Fetch models (`GET /v1/models` for Anthropic, `GET /models` for OpenAI) with the form's key (used once, not stored) or the stored key; the ids fill the alias inputs | M |
| BR-AI-14 | Model precedence for a runner session: top-level session — intent model > the agent's configured model > the agent's default; stage agents — configured model > default; `inherit` = the profile's default; aliases map through the active profile | M |
| BR-AI-15 | With `DTECH_AIDLC_SECRET_DIR` (Unix), secrets are 0600 files in that 0700 folder when there is no keychain (containers) | M |
| BR-AI-16 | `format: openai` endpoints go through a local proxy (127.0.0.1, random per-route token) translating Anthropic Messages to Chat Completions, streaming and tools included; an unmapped `claude-*` id goes upstream as the default model (was a second BR-AI-14) | M |
| BR-AI-17 | Suggest title: one click makes one `claude -p` call through the active profile (its `haiku` mapping, else `haiku`, or an endpoint's default model), with no tools, one turn, hooks off and at most 30 s. The task's title, type and first 4,000 description characters go on stdin as data, never in arguments. User settings are read only for a `machine` profile, whose login can be there. The answer is used only as one plain line of at most 200 characters; otherwise the title comes from the task text, with the reason (`profile`, `failed`, `timeout`, `unusable`, `unsupported`). Each click writes one `title.suggested` event without any text. The form is in [BR-BRD-20](04-board.md) | S |
| BR-AI-18 | A profile can set a reasoning level (`low`, `medium`, `high`, `xhigh`, `max`), thinking off, maximum output tokens (1,000 to 128,000), temperature and top_p. Not set means Default, and then sessions start as before 2.42.0. They beat the person's own Claude Code settings | M |
| BR-AI-19 | Only values that work on every model of the profile are offered and can be saved; otherwise the page names the model that blocks one. For a model that the hub does not know, a value is offered only after a Test accepted it | M |
| BR-AI-20 | Each model has an image mark, yes, no or unknown, with its source: a person, a Test, or the hub's table, in this order. Images are only sent to a model marked yes ([App-12](12-assistant.md)) | M |
| BR-AI-21 | Test also shows each model a small picture and asks for its colours, and can try one value (`ai test <profile> --try reasoning=max`). A result counts only for the same model, address and format. Test runs only when a person starts it, costs tokens and is audited | M |

## 8. Non-functional requirements

- All environment variable names kept in one table in core, checked against Claude Code docs before release.
- Every secret masked in Test output, logs and HTTP responses.
- Outbound calls for Fetch models and the proxy use `curl` with URL, headers and body on stdin, never in arguments.
- Fake keychain only in debug builds for tests.

## 9. Data

```json
{"ai": {"active": "corp-gateway", "profiles": {
  "machine": {"kind": "machine"},
  "corp-gateway": {"kind": "endpoint", "format": "anthropic",
    "base_url": "https://llm-gateway.internal.example/anthropic",
    "auth": "bearer",
    "models": {"opus": "claude-opus-5-5", "sonnet": "claude-sonnet-5-5", "haiku": "claude-haiku-5-5"},
    "default_model": "sonnet"}}}}
```

Secret: keychain item `dtech-aidlc-hub/<hub-id>/ai/<profile>`. Test results: `ai_tests` table.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-AI-01 | Test passes for the machine profile when Claude Code is logged in, and warns when not |
| AC-AI-02 | An endpoint profile Test reports per-model results |
| AC-AI-03 | No key or token appears in any file, log, telemetry row or audit line after a run |
| AC-AI-04 | The intent page shows the profile and concrete model used per stage |
| AC-AI-05 | Opening the Add intent form and typing makes no AI call; one click on Suggest makes exactly one, and a failed one still offers a title |

## 11. Status and known gaps

Done, with the gaps below.

| Gap | Impact |
|---|---|
| Real keychain and real `claude -p` against a gateway not yet tried | Manual check |
| Users relying on an inherited `ANTHROPIC_API_KEY` must log in or add a profile (variable is cleared) | Documented |
| Suggest title with a `machine` profile still follows the user's `~/.claude/settings.json`, `env` block included; sessions and Test read it for every profile kind | By design: it is part of that login |
| A program before 2.42.0 refuses a config with the new keys | Set the values back to Default before going back |
| Images and values with a real provider are checked by a person | Manual check |
| An older Claude Code may not know `--tools` or `--setting-sources`; Suggest title then uses the task text and shows the error | Update Claude Code |
| Windows: no keychain; use the machine AI profile and GitHub method A | NFR-COM-01 |
| OpenAI proxy lives in the process that spawned the session; sessions left running across a hub restart lose it | Restart the stage |
| OpenAI proxy drops thinking blocks and `reasoning_content`; `count_tokens` is an estimate | Documented |
| Sign in with Claude reads `claude setup-token` screen output; a wording change can break it (paste the token instead) | Manual check per Claude Code upgrade |

## 12. Risks, dependencies, open questions

- **Risk (critical):** agents can read the key in their own env. Mitigation: dedicated hub key with spend and permission limits at the Console or gateway.
- **Risk:** other processes of the same OS user can read the keychain.
- **Open:** require a gateway for unattended runs?
