# 06 · Security

The design keeps three things apart: **people** (who hold the board token and decide human gates), **agents** (who do the work in a restricted session) and **secrets** (which only the runner reads, and only to build a session's environment).

## Trust boundary

```mermaid
flowchart LR
    subgraph Human["Human side: holds the board token"]
        TK["~/.dtech-aidlc/token (0600)"]
        BR["Board (browser)"]
        CL["CLI"]
        GT["core: gate / decide"]
    end
    subgraph Secrets["Secrets: OS keychain"]
        KA["AI key"]
        KG["GitHub PAT (method B)"]
    end
    subgraph Agent["Agent side: no board token"]
        RN["Runner builds a fresh env"]
        AG["claude -p in its worktree"]
    end
    TK --> BR
    TK --> CL
    BR -->|"POST /gate · bearer + Origin"| GT
    CL --> GT
    KA --> RN
    KG --> RN
    RN -->|"AI env + GH_TOKEN"| AG
    TK -.->|"never"| AG
    AG -.->|"denied: approve, reject, back, skip, close, decide,<br/>intent remove, task delete, token, gh pr merge, hub state writes"| GT
```

## Controls by layer

| Threat | Control | Where |
|---|---|---|
| A remote attacker reaches the app | bind `127.0.0.1` only; exact `Host` check (421) | `monitor/mod.rs`, `http::check` |
| A malicious web page drives the API (CSRF, DNS rebinding) | `Origin` must be ours and `Sec-Fetch-Site` same-origin or none (403); writes need exactly one `Origin`; bearer token required | `http::check` |
| Token theft from the browser | token arrives in the URL fragment once, is kept in memory only, and is sent only as a header; `Referrer-Policy: no-referrer`; `no-store`; a test bans browser storage in `src/app` except `theme.rs`, which may store only the keys `dtech-aidlc.theme` and `dtech-aidlc.vim` and cannot reach the session | `client.rs`, `server.rs`, `http.rs` test `token_stays_in_the_header` |
| Script injection in the UI | CSP: `script-src 'self'` + nonce, `style-src 'self'`, `trusted-types 'none'`; Chart configs go through `JSON.parse`; no `eval`; the vendored editor bundle (`/editor.min.js`, pinned, licences in `crates/web/editor/THIRD_PARTY_NOTICES.txt`) mounts in a shadow root and is imported only from the nonce'd loader | `http.rs`, `server.rs`, `chart.rs` |
| Oversized or malformed requests | 16 connections, 8 KiB head, 5 s deadline, 4 KiB / 64 KiB JSON bodies, no `Transfer-Encoding`. A write that stays blocked for 1 s ends the connection, unless one of 8 permits is free; then after 30 s in all. So clients that do not read can hold all 16 slots during the first second; after it at most 8 connections can stay blocked, each for up to 30 s without progress | `server.rs`, `http.rs` |
| Timing attack on the token | constant-time comparison; token re-read per request (rotation is immediate) | `http.rs` |
| An agent decides its own human gate | `agent_review` refuses `human` policy; Board can't decide `delegated`; session permission rules deny gate commands; runner waits at human gates | `intent.rs`, `spawn.rs`, `runner.rs` |
| An agent approves stale or unseen content | every decision is bound to a revision (409 when stale); extension changes mark the stage `ext_stale` | `intent.rs` |
| An agent tampers with hub rules | deny writes to `config.json`, `repos.json`, `state.json`, `runs/settings.json`, the machine database (`Edit(/<home>/dtech-aidlc.db*)`) and the hub `agents/**` and `templates/**`; base clones are read-only during Plan and Design | `spawn.rs` |
| An agent merges code | sessions are denied `gh pr merge`; the hub's own `gh` use is limited to `pr list` | `spawn.rs`, `github.rs` |
| Secret leakage | keychain only; secrets passed over stdin to the keychain tool, never in argv; the session env is built from scratch with an allowlist; parent `ANTHROPIC_*`, `GH_TOKEN` and `GITHUB_TOKEN` are dropped; `mask_secrets` for display; telemetry holds no content | `keychain.rs`, `spawn.rs`, `util.rs`, `telemetry.rs` |
| Path escape via extensions | canonicalized reads under the root; symlinks refused; repo blobs ≤ 64 KiB; base must be a 40-hex commit | `extension.rs` |
| An agent removes worktrees or deletes a task | web: bearer token and our `Origin`, which sessions never get; terminal: `intent remove` and `task delete` refuse when `CLAUDECODE` or `DTECH_AIDLC_INTENT` is set, before they read anything, and are denied in runner sessions and installed projects; no MCP tool | `settings.rs`, `task_delete.rs`, `spawn.rs`, `install.rs`, `http.rs` |
| A removal deletes work or another folder | two full checks in all repos, rename before deletion, one function that may delete (`delete_folder`: one entry of a `delete-<ms>` folder); links are removed, never followed; a failed check always refuses | `removal.rs`, `worktree.rs` |
| A deleted task loses work that nobody saw | the loss code covers the content of every unsaved file, hidden edits, commits and what makes a loss unlistable; it is computed again after the move, and any difference puts the worktrees back and asks again; links are never followed, only regular files are read. Not covered: the autostash of a stopped rebase or merge, and commits on no branch that are not at `HEAD` ([runbook 7.6](../cli-runbook.md#76-delete-a-task)) | `task_deletion.rs`, `losses.rs`, `changes.rs` |
| Task text steers the model of Suggest title (prompt injection) | the text is one JSON object the fixed prompt calls data; no tools, one turn, no MCP, no hooks; the answer must be one plain line of at most 200 characters, is shown as text and is used only when a person clicks | `title_suggest.rs`, `runner_loop.rs` |
| Hostile text in a task, log or document steers the Assistant | its process has no built-in tools, so no Bash and no files; the hub serves a closed list of nine tools that take ids and fixed names; the reply counts only when `claude` reports exactly that list; results are masked and cut at 40,000 characters | `assistant_run.rs`, `assistant_tools.rs` |
| The Assistant acts by itself | it can only store a proposal of a typed kind (create or change a task; start, run, retry or pause an intent; answer, approve, reject or go back, but never a deploy). A person confirms the stored text once, within 15 minutes and while its target is unchanged, through a route that needs the token and our `Origin`. A deploy approval, merge, delete, resume and settings cannot be expressed | `assistant.rs`, `http.rs` |
| A damaged or bad install file | `https` and a checksum that the person compares; a published file that is bad is not noticed ([below](#install-files)) | `release-assets.yml` |
| A planted lasting instruction | a person confirms each proposed memory entry; at most 100 of 500 characters | `assistant.rs` |
| Half-written state | atomic writes (tmp + rename) | `util::write_atomic` |
| Mode 1 interactive sessions run gates | `install` adds `permissions.deny` for approve, reject, back, skip, close, `intent remove` and `task delete` to `.claude/settings.json`; the MCP server exposes no gate tool | `install.rs`, `mcp/mod.rs` |

## What enforces what

Some boundaries are **code checks** that hold no matter what the agent does. Others are **Claude Code permission rules**, which hold only as long as the session runs under those settings.

| Boundary | Code check | Permission rule |
|---|---|---|
| Human gates decided only by people | ✓ (`agent_review` refuses `human`; runner waits) | ✓ |
| Board can't decide delegated gates | ✓ | — |
| No merge | ✓ for hub `gh` calls | ✓ for sessions |
| Agents can't read the board token | ✓ (env scrub) | ✓ (deny read) |
| Agents can't edit hub state or extensions | — | ✓ |
| Only people remove intents | ✓ (token; terminal check of the session variables) | ✓ |
| The Assistant only proposes | ✓ (no tools; typed proposals; token) | — |
| Decisions bound to revisions | ✓ | — |
| Repair limit (max 2 per stage) | — | prompt text only |

## Images and mockups

- **Uploads:** only `POST /api/images/chat` and `/api/images/task` take up to 5 MiB; every other route keeps 512 KiB. Host, Origin and token are checked before the body is read, at most 2 uploads run at once, and each has 30 s. The type comes from the first bytes: PNG, JPEG or WebP.
- **Mockups** run in two sandboxed frames without the page's origin. The outer page, `/mockup-frame`, allows no address (`default-src 'none'`), so the inner one cannot load, send or move anywhere. It gets no token. `browser-check/mockup.mjs` attacks it with a control that must be caught.

## A hub that others can reach

If others can reach your hub, for example through a tunnel or a proxy, put a login in front of it. Otherwise the token alone guards it: a proxy that makes the hub public has to rewrite `Host` and `Origin`, so the checks of both do not help there.

### Review before a release

A person, not an agent, reviews the guards of the Assistant before a release that changes them. The review names its commit. It stays valid for the head of the pull request when this prints nothing, or when the later changes were reviewed too:

```sh
git diff <reviewed commit>..<PR head> -- \
  crates/core/src/assistant.rs crates/core/src/assistant_tools.rs \
  crates/core/src/db.rs crates/core/Cargo.toml crates/web/src/main.rs \
  crates/web/src/monitor/assistant.rs \
  crates/web/src/monitor/http.rs crates/web/src/monitor/mod.rs Cargo.lock
```

## Install files

A release has archives and `SHA256SUMS`, and the [installation guide](../installation.md#2-install) compares them. **The sums come from the same release,** so they show damage, not who built the file. A person who can publish releases of the repository can publish a bad one.

## Known gaps

- **Permission rules are the only barrier** against an agent editing hub state files and the machine database. A bug or bypass in the harness rules would expose them, and an agent can still change the database through Bash (`sqlite3`): the denies stop mistakes, not a determined agent.
- **This includes the Assistant's tables.** A stage session with Bash can write a memory entry, or change a proposal before a person confirms it. The card shows the stored text, so read it. The Assistant itself has no Bash.
- **A confirmed proposal can start a stage session, which does have Bash.** Harmful text that a person confirms reaches it. Human gates stay.
- **Chat, memory and hub text go to the AI provider.** Your messages and saved memory go out as they are, with nothing masked. In the hub text that the Assistant reads, known secrets are masked; other secrets and personal data are not detected. The page says what is masked. In a stored reply known secrets are masked too, but only after the provider had it. The masked GitHub token is the hub's own; a machine `gh` login is not known to the tools.
- **Images go to the AI provider unmasked.** Nothing looks for passwords or personal data in them. The Assistant page and the task description say so. Deleting the chat or task deletes the hub's files and Claude Code's local copies, not what the provider holds.
- **A stage file can still be edited on disk.** The hub cannot stop that. The report then says that the file changed after its approval.
- **`git push` and `gh pr create` are allowed** for sessions, because Deploy needs them. Only merging is denied. Branch protection on GitHub is the real guard against an unreviewed change landing.
- **Reviewer identity is not authenticated** (`identity_authenticated: false`). "Separate reviewer" is a process convention.
- **The terminal check of `intent remove` and `task delete` stops mistakes,** not an agent that clears its environment. This is the same limit as for `close`.
- **Suggest title sends task text to the AI provider,** with any secret or personal data in it. The form says so.
- **The token sits in the URL fragment** of the first-open link, of in-app navigation and of the Board "Review" and "Open Settings" links (`Session::link`, same-origin paths only; visible on hover and in copied link addresses, revoked with `token rotate`), so it can end up in browser history on the local machine (BRD 04 accepts this as minor).
- **Real-machine paths are untested by CI:** real `claude -p`, `gh` device login, the keychain and LLM gateways all use fakes in tests (NFR-TST-01).
