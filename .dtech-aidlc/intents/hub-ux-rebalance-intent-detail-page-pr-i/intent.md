# Intent: Hub UX: rebalance intent detail page (PR info up top), admin menu to install/update tools (gh, claude, Rust, Node SDKs), and clear error display for blocked intents

## Problem

Three related problems in the hub web UI (`crates/web`), reported by the hub's operator.

**1. The intent detail page puts PR details at the bottom.** Requester: "Trang chi tiết Intent, đang không đẹp, chi tiết PR tui phải kéo xuống cuối mới thấy, nói chung bố cục thông tin không cân đối." (The page looks bad; I have to scroll to the end to see PR details; the layout is unbalanced.)
Evidence: `StagesTab` in `crates/web/src/app/board.rs` (lines 1062-1082) puts the questions, decision card and full artifact text in the main column. The right rail holds, in this order, `RunnerPanel` (with the live log), `WipPanel`, then `AffectedRepos` (the PR number, state and CI table), then `Audit`. Below the `lg` breakpoint the grid is one column, so the PR table comes after the whole artifact text. The header (`IntentHeader`, lines 1019-1056) shows the task, repos and AI profile, but no PR link or CI state.

**2. Tools can only be installed or updated by rebuilding the Docker image.** Requester: "Docker build đang phải install thêm các tools như github, ai claude, hay tới các SDKs như rust, nodejs... tôi mong rằng mình sẽ có menu admin để hỗ trợ cài đặt update tool liên quan khi nhấn vào." (The Docker build has to install gh, the Claude CLI, and SDKs such as Rust and Node.js. I want an admin menu that installs or updates these tools when I click.)
Evidence in `deploy/Dockerfile`:
- `gh` is installed from apt as root (lines 51-58).
- Node.js/npm, Chromium, build-essential and Rust (via rustup into `/opt/rustup` and `/opt/cargo`, owned by `aidlc`) are installed only when `RUNNER_TOOLCHAIN=1` (lines 65-83). The Rust version is pinned by `ARG RUST_TOOLCHAIN=1.100`.
- The Claude CLI is installed to `/usr/local/bin/claude` with `CLAUDE_CODE_VERSION=stable`, and auto-update is turned off by `/etc/claude-code/managed-settings.json` (`DISABLE_AUTOUPDATER=1`) (lines 91-97).
- The container runs as `USER aidlc` (line 105), so it cannot write to root-owned paths at runtime.

Settings (`crates/web/src/app/settings.rs`) has Access, Registry, General, Repos, Workflow, GitHub, AI and Agents panels. None of them shows the installed tool versions or offers an install or update.

**3. A blocked intent does not explain itself.** Requester, about intent `implement-again` on the hub board: "cái này bị block hoài mà không biết lỗi gì, cơ chế hiển thị lỗi nghèo nàn." (It keeps getting blocked and I can't tell what the error is; error display is poor.)
Evidence from the running hub container (`/repos/hub/.dtech-aidlc/intents/implement-again/`, dtech-aidlc 2.28.1):
- `dtech-aidlc status` shows `runner.state = "blocked"`, `stage = "build"`, `reason = "stage_timeout 30m exceeded"`, `retries = 1`, `spawns = 7`.
- `build` is `ready`. `history` holds six identical `plan-accept` entries for the same plan revision (05:13, 06:03, 07:39, 09:40, 12:57, 14:07). There is no history entry for any block, timeout or kill, so the seven failed runs leave no visible trace.
- `answers.md` holds only the person's "Continue" / "continue" replies.
- Each of `runs/build-4.log` to `runs/build-7.log` ends on `→ Agent: Build pass 2 implement` with no result line. The worktree has two step commits (steps 1 and 4) and uncommitted `crates/web/src/app/markdown.rs`. So each session redoes plan review, starts the builder, and is killed by the 30-minute stage timeout. The log does not show this.
- The UI shows only `Reason: stage_timeout 30m exceeded` (`RunnerPanel`, `board.rs` lines 1315-1353) and a 2-line clamp on the board card (`board.rs` line 254), with a Retry button. It does not say what timed out, how many times it happened, whether progress was made, or what to do (for example raise `stage_timeout`, or look at the worktree). The runner's own messages for other exits are more helpful ("read its last message below, then reply or retry", `crates/core/src/runner.rs` lines 499-502).

Open questions:
- Q1 (tools): Which tools are in scope for the first slice: gh, claude, Node/npm, Rust toolchain, and anything else (Chromium, wasm target, cargo-leptos)?
- Q2 (tools): The container runs as `aidlc` and gh and Node come from root-owned apt. Should install or update work only for user-writable tools (rustup, a user-level Claude install, npm prefix), or may the image grant elevated rights? This is a security decision for a human.
- Q3 (tools): Should updates survive a container restart? Today only `/data`, `/home/aidlc` and `/repos` are volumes (`deploy/compose.yaml` lines 19-22); `/opt` and `/usr/local/bin` are reset to the image on recreate.
- Q4 (tools): Who counts as "admin"? The hub has an access token, but no roles.
- Q5 (errors): Should repeated blocks of the same kind stop auto-retry, or only be shown clearly?
- Q6 (errors): Is the `implement-again` loop (plan re-accepted on every run, builder killed at 30 minutes) a runner bug that this intent must fix, or only something to display? This intent assumes display only (see Out of scope).

## Who

- **Hub operator / admin**: runs the Dockerised hub (port 7420) and owns its image, tool versions and logins. Today they must edit `deploy/Dockerfile` and rebuild to change a tool.
- **Reviewer on the board**: opens an intent to check its PR and CI and decide a gate. Today they scroll past artifacts and logs to find the PR.
- **Anyone unblocking an intent**: today they see a one-line reason and a Retry button, and cannot tell why the intent is stuck.

## Outcome

- On the intent detail page, a reader sees the intent's PRs (number, state, link) and CI result without scrolling, at desktop and at narrow widths. The rest of the page reads as a balanced layout, not a long main column beside a stack of side panels.
- An admin can see, from the hub UI, which tools the runner depends on (at least gh, claude, Node/npm, Rust) and their installed versions. For tools the hub is allowed to manage, the admin can install or update them with a click and see whether it worked, without rebuilding the image.
- When an intent is blocked, its page and board card say in plain words what happened (for example: the Build session ran past the 30-minute stage timeout and was stopped), how many times it has happened, when it last happened, and what the person can do next. Past blocks stay visible in the intent's audit.

## Signals of success

1. With a viewport 1440 px wide and 900 px tall, opening an intent that has an open PR shows the PR number, state, link and CI result within the first screen, without scrolling. A test or screenshot check confirms it.
2. With a viewport 390 px wide, the same PR information appears before the artifact text in page order. An SSR HTML test confirms the PR element comes before the artifact tabs.
3. The hub UI has an admin page or section that lists at least gh, claude, node/npm and rustc/cargo, each with its installed version, or with "not installed". Each version matches what `<tool> --version` prints in the container.
4. For at least one tool in scope (Q1/Q2 decide which), pressing Install or Update in that page changes the version the page shows and what `--version` prints in the container. No image rebuild is needed. A failure shows the command's error text on the page.
5. Install and update requests are refused unless the request carries the hub's access token. A test confirms a request without it is refused.
6. For an intent whose runner state is `blocked` with reason `stage_timeout 30m exceeded`, the intent page shows a plain-language explanation that names the stage and the timeout, the number of blocked runs or retries, the time of the last block, and at least one next step. An SSR test fed the `implement-again` runner JSON confirms it.
7. Each time the runner blocks an intent, an entry with its reason and time goes into the intent's history, so the Audit panel lists it. After two blocks, the Audit shows two entries.
8. The board's "Needs you" card for a blocked intent shows the full reason on hover or expand, not cut at two lines. An SSR test with a long reason finds the full reason text in the card.

## Out of scope

- **Fixing why `implement-again` keeps timing out**: the plan is re-accepted on each run and the builder is killed at 30 minutes. This is a separate runner/loop intent. This intent only makes the cause visible (see Q6).
- **Installing any arbitrary package from the UI**, or a general shell or terminal in the hub. Only a fixed list of known tools, decided by Q1.
- **Root or sudo rights for the runtime container**, and changing `deploy/Dockerfile`'s base image. If Q2 decides tools that need root (gh and Node from apt) cannot be managed at runtime, the first slice shows their versions as read-only. The image stays the way to change them.
- **Role-based access control or user accounts.** "Admin" means a holder of the hub's existing access token, unless Q4 decides otherwise.
- **A full visual redesign** of the board, Settings or the Monitor. Only the intent detail page layout and the blocked-error display change.
- **Changes to the CLI's text output** beyond what the hub needs to show block history.
