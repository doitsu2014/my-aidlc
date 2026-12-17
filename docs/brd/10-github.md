# BRD 10 — GitHub repos and auth

| Field | Value |
|---|---|
| Area | GH |
| Delivered in | P2a (repo list), P2b (Check access, method A), P2c (method B, device code) |
| Related | [09 Affected repos](09-affected-repos.md), [08 Runner](08-runner.md), [04 App shell](04-app-access-settings.md) |

## 1. Summary

Every hub repo is a GitHub repo. Settings → Repos manages the list and checks access. Settings → GitHub manages authentication: **method A** uses the machine's `gh` login; **method B** uses a fine-grained PAT kept in the OS keychain. Agents get a GitHub credential to push and open PRs; the hub never merges.

## 2. Problem

Unattended agents need GitHub access, but credentials must not leak into files, and people need to know whether the hub can push to each repo.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Know access before running | Repos with unknown access when an intent starts | 0 (or warned) |
| No credential leaks | GitHub tokens in files, worktrees, `.git/config`, logs, audit | 0 |
| Humans merge | PRs merged by the hub | 0 |

## 4. Scope

**In:** repo list, Check access, method A (status, device-code sign in, switch, sign out), method B (PAT set, test, replace, remove, expiry warning), credential injection, CLI.
**Out:** GitHub App, GitHub Enterprise Server.

## 5. Users

Hub owner; AI agent (uses the credential).

## 6. Process

```mermaid
flowchart LR
    subgraph Repos["Settings → Repos"]
        L["owner/repo · local path · default branch · description"]
        CA["Check access → push / read-only / not-found"]
    end
    subgraph Auth["Settings → GitHub"]
        A["Method A: machine gh login"]
        B["Method B: fine-grained PAT"]
    end
    A --> GH1["gh keychain"]
    B --> KC["OS keychain"]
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
    participant S as app serve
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
| BR-GH-02 | Saving never calls the network; a local `path` must be a git clone whose origin is that repo | M |
| BR-GH-03 | Check access (only network call) reports push / read-only / not-found and fills the default branch | M |
| BR-GH-04 | Method A: status, Sign in with device code on the UI, Switch account, Sign out | M |
| BR-GH-05 | Method B: PAT stored in the OS keychain; Test, Save, Replace, Remove; warning 7 days before expiry; API returns last 4 characters only | S |
| BR-GH-06 | Check access uses the active method's credential | M |
| BR-GH-07 | Runner injects `GH_TOKEN` and an in-process git credential helper; nothing written to worktrees or `.git/config` | M |
| BR-GH-08 | One branch `aidlc/<intent-id>` per repo; Deploy opens one PR per repo; the hub never merges | M |
| BR-GH-09 | CLI: `dtech-aidlc-app github status\|login\|logout\|method\|set-token\|remove-token` | M |
| BR-GH-10 | Audit records method changes, sign-out and token replace/remove, without token values | M |

## 8. Non-functional requirements

- All `gh`, git network and keychain calls go through seams with test fakes.
- Mask `GH_TOKEN` in every probe, log and HTTP response.

## 9. Data

| Data | Location |
|---|---|
| Repo list | `<hub>/.dtech-aidlc/repos.json` |
| Method | `config.json → github.method` (`A` or `B`) |
| PAT | OS keychain, `dtech-aidlc-hub/<hub-id>/…` |
| Method A credential | `gh`'s own keychain |

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-GH-01 | Check access shows correct status for a pushable, a read-only and a missing repo |
| AC-GH-02 | Device-code sign in completes with real `gh` |
| AC-GH-03 | After a run, the PAT appears nowhere in the hub folder, worktrees or logs |
| AC-GH-04 | A PR is opened per affected repo; none is merged by the hub |

## 11. Status and known gaps

Delivered P2a–P2c; `GH_TOKEN` masking fixed in P2d.

| Gap | Impact |
|---|---|
| Real `gh auth login --web`, account switch (`gh` ≥ 2.40) and macOS keychain not yet tried | Manual check |
| GitHub status pill in the top bar: deferred; `github status` and Settings show the state | NFR-USE-01 |
| Device login from the CLI (`github login --device`) and read-only PR/CI per repo (`gh pr list`) added in v3 P3b; the hub never merges | — |

## 12. Risks, dependencies, open questions

- **Risk:** agents can read their own `GH_TOKEN`. Mitigation: method B with a fine-grained PAT limited to hub repos.
- **Dependency:** `gh` and git on PATH (`DTECH_AIDLC_GH` overrides `gh`).
