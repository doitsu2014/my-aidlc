# v3 manual checklist (real tools)

Run on branch `feat/v3-p2d-extensions` (contains P0 → P2d). Automated tests use fakes for keychain, `claude`, `gh` and the network; this list covers what only a real machine can check.

Use a throwaway home so your real `~/.dtech-aidlc` stays clean:

```sh
cargo build --workspace --locked
export PATH="$PWD/target/debug:$PATH"
export DTECH_AIDLC_HOME="$(mktemp -d)/aidlc-home"
```

Tick each box; note anything odd next to it.

## 1. Mode 1 + monitor (P1)

- [ ] In a scratch git repo: `dtech-aidlc install` → `$DTECH_AIDLC_HOME/registry.json` lists it.
- [ ] `dtech-aidlc-app serve` prints `http://127.0.0.1:7420/#token=…`; open it.
- [ ] Top menu is one horizontal bar; Board is hidden (no hub yet).
- [ ] `/monitor`: Repo filter shows the repo; delete the scratch repo folder → it shows as missing, no error.
- [ ] `dtech-aidlc-app token rotate` → the open tab gets 401 until you open the new URL.
- [ ] `ls -l $DTECH_AIDLC_HOME/token` shows `-rw-------`.

## 2. Hub, tasks, board, gate (P2a)

- [ ] `dtech-aidlc init --hub ~/tmp/hub --name "Test Hub"`; restart `serve --hub "Test Hub"`.
- [ ] With no repos: board shows "Add a repo in Settings → Repos"; `dtech-aidlc task new "x"` prints the same warning.
- [ ] Settings → Repos: add a real GitHub repo you can push to (`owner/repo`, optional local path).
- [ ] `/board`: + New task with multi-select repo hints; task appears in New.
- [ ] Add intent → task moves to Active; intent inherits hints.
- [ ] Compare `/board`, `/board/task/<id>`, `/board/intent/<id>` with `mockup.html` (layout, labels, approval panel).

## 3. GitHub (P2b method A, P2c method B + device code)

- [ ] Settings → GitHub, method A: status shows your `gh` account.
- [ ] Sign in with GitHub (device code) shows a code + github.com/login/device link and completes (needs `gh` ≥ 2.40 for account switch).
- [ ] Settings → Repos → Check access: push / read-only / not-found are correct for repos you know.
- [ ] Method B: `echo "$PAT" | dtech-aidlc-app github set-token --hub "Test Hub"` (fine-grained PAT, only the hub's repos).
- [ ] macOS Keychain Access shows the item under `dtech-aidlc-hub/…`; nothing in `~/tmp/hub/.dtech-aidlc` contains the token (`grep -r <last 6 chars> ~/tmp/hub`).
- [ ] Expiry warning appears when the PAT expires within 7 days (if you can create one like that).

## 4. AI profiles (P2c)

- [ ] Settings → AI: `machine` profile Test passes when `claude` is logged in; shows the warning when it is not.
- [ ] Add an API-key or custom-endpoint profile; `dtech-aidlc-app ai test <profile>` passes per mapped model.
- [ ] Test output never shows a full key or `GH_TOKEN` (P2d fix 0a).
- [ ] Settings → Agents shows Resolved model for each agent.

## 5. Runner with real `claude -p` (P2b/P2c)

- [ ] Create a small task in the hub (e.g. "add a README line" on your test repo) and press Run.
- [ ] Plan → Design run; spec.md has `## Affected repos` with your repo; Design gate follows policy.
- [ ] Build creates worktree + branch `aidlc/<intent-id>` in the repo; commits land there.
- [ ] Runner panel shows state, pid, elapsed, AI profile and concrete model id.
- [ ] Deploy waits at `awaiting_approval`; Approve on the board records `via: board` in the audit.
- [ ] The spawned session cannot approve: check its log for denied `dtech-aidlc approve` attempts if any; `env` inside it has no board token.
- [ ] Kill the `claude` process mid-stage → intent goes `blocked`; Retry spawns exactly one new session.
- [ ] Your own unrelated `claude` sessions are never killed by `serve` restarts.

## 6. Extensions (P2d)

- [ ] `/board/extensions`: four columns render; Hub layer editable, Repo layer read-only.
- [ ] Add a duplicate `## ` heading in hub and repo layer → conflict badge, Save disabled, stage blocked.
- [ ] Expand wizard: all five steps; nothing saved until Save; repo layer shows Copy suggestion.
- [ ] Stage badges `ext: hub · <rev>` open the resolved brief.
- [ ] Edit a hub extension while a stage awaits approval → that stage becomes stale.

## 7. Web app on Leptos (P3a)

Build once: `LEPTOS_TAILWIND_VERSION=v4.3.5 cargo leptos build --release && cargo install --path crates/web --locked`. Keep DevTools open on every page; take a screenshot per item.

- [ ] AC12 console: zero Content-Security-Policy or Trusted Types errors on every page, after clicking through every screen below (both modes).
- [ ] AC12 Monitor: tiles and sparklines, the activity chart (Agent/Stage, Agent time/Tokens), filters, timeline on an intent row, Auto-refresh every 5 s, Dark on/off, the time-zone line, the Repo picker (Repo column only under All repos).
- [ ] AC12 Board: + New task, Add intent, Mark Done; on a stage `ready` with policy human: Approve, Reject (reason required); Approve after the artifact changed shows "The artifact changed since this page loaded. Reload to review the new revision."; Retry on a blocked intent; Run on an unmanaged one.
- [ ] AC12 Extensions: Mode 1 `/extensions` read-only; hub `/board/extensions` edit → live validation, Save → "Saved · rev …", the Expand wizard (repo layer: Copy suggestion).
- [ ] AC12 Settings: every tab loads and saves in a hub (General, Repos, Workflow, GitHub, AI, Agents) and in Mode 1 (Access, Registry).
- [ ] AC12 sign-in: `dtech-aidlc token rotate` → the open tab shows "Token changed or missing. Open the link printed by dtech-aidlc-web, or run dtech-aidlc token show." and the connection pill says "signed out".
- [ ] AC13 against `mockup.html`: dark theme; one top bar (Board · Monitor · Extensions · Settings, Repo picker, Mode, GitHub and connection pills); task cards with hint chips and stage dots; Settings tabs switch with ArrowLeft/ArrowRight only (keyboard).
- [ ] AC14 from a clean clone with only the README toolchain: the two install commands exit 0; `cd "$(mktemp -d)" && HOME="$(mktemp -d)" dtech-aidlc-web --port 7599` serves `/pkg/dtech-aidlc-web.wasm` (200, `application/wasm`) and `/monitor` (200).
- [ ] AC11: with `dtech-aidlc-web --hub <h>` running, `dtech-aidlc hub run --hub <h>` exits non-zero with "another process already runs this hub's queue".

## 8. Cleanup

- [ ] Stop `serve`; remove `~/tmp/hub`, `$DTECH_AIDLC_HOME`, test worktrees/branches, the PAT/AI keychain items (`github remove-token`, `ai remove-key`).
