# BRD App-08 — GitHub repos and auth

| Field | Value |
|---|---|
| Area | GH |
| Component | Hub (web app and CLI) |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | 2.15.0 (repo list), 2.16.0 (Check access, method A), 2.17.0 (method B, device code), 2.19.0 (CLI parity, PR and CI), 2.23.0 (secret dir, gh in Docker), 2.27.0 (`gh pr create` by the hub), 2.28.0 (`gh run view --log-failed`) |
| Related | [App-07 Affected repos](07-affected-repos.md), [App-06 Runner](06-runner.md), [App-11 Deploy and CI](11-deploy-ci.md) |

## 1. Summary

Every hub repo is a GitHub repo. Settings → Repos manages the list and checks access. Settings → GitHub manages authentication: **method A** uses the machine's `gh` login; **method B** uses a fine-grained PAT kept in the OS keychain. Agents get a GitHub credential to push and open PRs; nobody in the system merges.

## 2. Problem

Unattended agents need GitHub access, but credentials must not leak into files, and people need to know whether the hub can push to each repo.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Know access before running | Repos with unknown access when Build starts | 0 (or blocked) |
| No credential leaks | GitHub tokens in files, worktrees, `.git/config`, logs, audit | 0 |
| Humans merge | PRs merged by the hub or an agent | 0 |

## 4. Scope

**In:** repo list, Check access, method A (status, device-code sign in, switch, sign out), method B (PAT set, test, replace, remove, expiry warning), credential injection, the hub's own `gh` calls, CLI.
**Out:** GitHub App, GitHub Enterprise Server.

## 5. Users

Hub owner; AI agent (uses the credential).

## 6. Process

```mermaid
flowchart LR
    subgraph Repos["Settings → Repos"]
        L["name · owner/repo · local path · default branch · description"]
        CA["Check access → push / read-only / not-found"]
    end
    subgraph Auth["Settings → GitHub"]
        A["Method A: machine gh login"]
        B["Method B: fine-grained PAT"]
    end
    A --> GH1["gh keychain"]
    B --> KC["OS keychain or secret dir"]
    GH1 --> RN["Runner"]
    KC --> RN
    RN -->|"GH_TOKEN + in-process git helper"| AG["claude -p"]
    AG -->|"push aidlc/id, open PR"| G["GitHub"]
    G -->|"merge"| P["Person only"]
```

```mermaid
sequenceDiagram
    actor U as Hub owner
    participant UI as Settings · GitHub
    participant S as dtech-aidlc-web
    participant GH as gh CLI
    U->>UI: Sign in with GitHub
    UI->>S: POST login
    S->>GH: gh auth login --web
    GH-->>S: one-time code
    S-->>UI: Show code + github.com/login/device
    U->>U: Authorize in browser
    S->>GH: poll gh auth status
    S-->>UI: Signed in as @user
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-GH-01 | `repos.json`: `name`, `github` (owner/repo), optional `path`, `default_branch`, `description`; old `{name, url}` still read | M |
| BR-GH-02 | Saving never calls the network; a local `path` must be a git clone whose origin is that repo; `description` is required | M |
| BR-GH-03 | Check access (Settings or `dtech-aidlc repos check`) reports push / read-only / not-found and fills the default branch | M |
| BR-GH-04 | Method A: status, Sign in with device code (code expires after 900 s), Switch account, Sign out | M |
| BR-GH-05 | Method B: PAT stored in the OS keychain (or `DTECH_AIDLC_SECRET_DIR`); Test, Save, Replace, Remove; warning 7 days before expiry; API returns last 4 characters only | S |
| BR-GH-06 | Check access uses the active method's credential | M |
| BR-GH-07 | Runner injects `GH_TOKEN`, an empty `GH_CONFIG_DIR` and an in-process git credential helper (method B); nothing written to worktrees or `.git/config` | M |
| BR-GH-08 | One branch `aidlc/<intent-id>` per repo; Deploy opens one PR per repo; sessions are denied `gh pr merge` | M |
| BR-GH-09 | CLI: `dtech-aidlc github status\|login [--device]\|switch\|test\|logout\|method\|set-token\|remove-token` | M |
| BR-GH-10 | Audit records method changes, account switch, sign-out and token replace/remove, without token values | M |
| BR-GH-11 | The intent page and `dtech-aidlc status <id>` show each frozen repo's PR and CI, read with `gh pr list` at most once a minute per repo; only `https://github.com/` URLs become links | S |
| BR-GH-12 | The hub's own `gh` calls are limited to an allowlist: `pr list`, `pr create` (WIP draft PRs), `run view --log-failed` (CI failure); never merge, edit or close | M |
| BR-GH-13 | A new method A sign-in asks for the `workflow` scope, needed to push changes under `.github/workflows/`. It lets agents change CI files. An older login keeps its scopes until it signs in again. A fine-grained token needs Contents, Pull requests and Workflows: Read and write | M |

## 8. Non-functional requirements

- All `gh`, git network and keychain calls go through seams with test fakes.
- Mask `GH_TOKEN` in every probe, log and HTTP response.
- `DTECH_AIDLC_GH` overrides the `gh` binary.

## 9. Data

| Data | Location |
|---|---|
| Repo list | `<hub>/.dtech-aidlc/repos.json` |
| Method | `config.json → github.method` (`A` or `B`) |
| PAT | OS keychain service `dtech-aidlc-hub/<hub-id>`, account `github-pat`; or a 0600 file in `DTECH_AIDLC_SECRET_DIR` |
| Method A credential | `gh`'s own config and keychain |

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-GH-01 | Check access shows correct status for a pushable, a read-only and a missing repo |
| AC-GH-02 | Device-code sign in completes with real `gh` |
| AC-GH-03 | After a run, the PAT appears nowhere in the hub folder, worktrees or logs |
| AC-GH-04 | A PR is opened per affected repo; none is merged by the hub |

## 11. Status and known gaps

Done, with the gaps below.

| Gap | Impact |
|---|---|
| Real `gh auth login --web`, account switch (`gh` ≥ 2.40) and macOS keychain not yet tried | Manual check |
| Agents may run `git push` and `gh pr create` (needed for Deploy); only merge is denied | By design |

## 12. Risks, dependencies, open questions

- **Risk:** agents can read their own `GH_TOKEN`. Mitigation: method B with a fine-grained PAT limited to hub repos.
- **Dependency:** `gh` and git on PATH (the Docker image carries both).
