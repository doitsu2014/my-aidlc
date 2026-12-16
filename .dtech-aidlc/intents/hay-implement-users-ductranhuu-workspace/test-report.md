# Test report: v3 P0, Cargo workspace split

Branch `feat/v3-p0-workspace-split`, HEAD `82b16ad`, clean tree (only untracked `.dtech-aidlc/intents/`). Baseline OLD = v2.12.0 built from `main` (`dc9147f`) in a scratch `git worktree` (removed afterwards, `git worktree list` shows only the main checkout and an unrelated Orca worktree). `S` = `/private/tmp/claude-501/s/313868899274/scratchpad`. `NEW` = `target/debug`.

## Commands run

| # | Command | Exit |
|---|---|---|
| 1 | `cargo build --workspace --locked` | 0 |
| 2 | `cargo clippy --workspace --locked --all-targets -- -D warnings` | 0 |
| 3 | `cargo test --workspace --locked --no-fail-fast` | 0 |
| 4 | `cargo test --locked -p dtech-aidlc-app` | 0 |
| 5 | `cargo metadata --no-deps --format-version 1 \| jq -r '.workspace_members\|length'` | 0 |
| 6 | Layout, rename, grep, CI and tests-diff checks from AC1, AC2, AC3, AC4 (`#[ignore]`), AC5 and AC6 (see below) | as stated per criterion |
| 7 | `git worktree add --detach $S/v212 main` then `cargo build --locked --manifest-path $S/v212/Cargo.toml --target-dir $S/v212-target` | 0 |
| 8 | AC7: `printf REQ \| $NEW/dtech-aidlc-app mcp --project $T` and the same with `$NEW/dtech-aidlc-mcp`, `diff`, `--bogus` on both | 0 / 0 / 1 / 1 |
| 9 | AC8: `$S/mon.sh` (curl matrix) against `$NEW/dtech-aidlc-app serve`, `$NEW/dtech-aidlc monitor`, `$OLD/dtech-aidlc monitor`; `serve --port 0`; no-arg and `foo` | see AC8 |
| 10 | AC9: `install` with OLD and NEW in fresh temp dirs, `diff -r`, `.mcp.json` command replay with NEW on PATH (HOME pointed at `$S/fakehome` to keep the user home untouched) | 0 |
| 11 | AC10: `$S/ac10.sh` run with OLD and NEW (install, start, status, next, write intent.md, report plan, status, next, bad stage, unknown command), `diff`; `--help` diff; `--version` | 0 |
| 12 | AC11/AC12: `grep -m1 '^## ' CHANGELOG.md`, `cargo install --path crates/cli --locked --root $S/inst`, `cargo install --path crates/app --locked --root $S/inst`, `git diff main -- Cargo.lock` | 0 |
| 13 | `git diff main -M` filtered to code lines under `rust-cli`, `crates/*/src` (security-risk check) | 0 |
| 14 | `git worktree remove --force $S/v212; git worktree prune` | 0 |

Not run, by instruction: `dtech-aidlc approve`, `reject`, `back`, `skip`, `close`, `decide`, and `report` for this intent.

## Results

- Build, clippy and test all exit 0. Clippy has no warnings.
- `cargo test --workspace --locked --no-fail-fast`: every `test result` line is `ok`, with 0 failed and 0 ignored. Passed counts:
  - core unit 29
  - app unit 5
  - integration: artifact 4, config 4, e2e 6, install 9, intent_flow 8, mcp 4, repos 7, session_usage 15, telemetry 17 (sum 74)
  - Total **108** (29 + 5 + 74), matching the baseline. The binary unit-test targets and doc-tests report 0 tests.
- `dtech-aidlc-app serve`, `dtech-aidlc monitor` (new) and `dtech-aidlc monitor` (v2.12.0) return identical status-code matrices for 13 requests.
- The MCP output of `dtech-aidlc-app mcp` and `dtech-aidlc-mcp` is byte-identical. It also matches v2.12.0 once the version string is normalised.
- No failures were found.

## Acceptance criteria check

| AC | Verdict | Evidence |
|---|---|---|
| AC1 | PASS | The `test -f … && test ! -e rust-cli && test ! -e core && echo ok` check printed `ok`. `cargo metadata … workspace_members\|length` printed `3`. |
| AC2 | PASS | `git diff main --summary -M -- core assets \| grep -c '(100%)'` printed 22 and `git ls-tree -r --name-only main core \| wc -l` printed 22. `grep -v '^ rename'` printed nothing (exit 1), so every file is a pure rename. |
| AC3 | PASS | `grep -rn '"\.\./core/\|rust-cli/' crates assets` printed nothing (exit 1). `git grep -n 'rust-cli\|\[`core/`\]' -- README.md docs/cheatsheet.md docs/runbook.md .gitignore` printed nothing (exit 1). `grep -n 'crates/cli\|crates/app\|assets/' README.md` shows the two install lines (96-97), the tailwind path (245) and the layout sentence with `assets/` (247). The spec's line numbers 244/246 are off by one, which is cosmetic. |
| AC4 | PASS | All `test result` lines are `ok`. Sum is 108, which is at least 108, with the per-suite counts exactly as the spec lists. `ignored` is 0 everywhere. `git grep -n '#\[ignore\]' crates tests` printed nothing (exit 1). |
| AC5 | PASS | `git diff main -M -- tests/ \| grep '^[-+][^-+]' \| grep -v 'dtech_aidlc_core\|dtech_aidlc::'` printed nothing. `git diff main -- tests/ \| grep -c CARGO_BIN_EXE` printed `0`. |
| AC6 | PARTIAL | Local part PASS: clippy exit 0, and `grep -c -- '--workspace' .github/workflows/ci.yml` printed `3` (build, test and clippy lines 58, 61 and 64). The green PR CI on windows and macos was not checked, see Gaps. |
| AC7 | PASS | Both commands exit 0 and `diff a.out b.out` is empty. The tools list printed `next,report,start,status`. `serverInfo` is `{"name":"dtech-aidlc-mcp","version":"2.13.0"}`. `--bogus` on both `dtech-aidlc-mcp` and `dtech-aidlc-app mcp` prints `dtech-aidlc-mcp: usage: dtech-aidlc-mcp [--project <dir>]` and exits 1. `tests/mcp.rs` ran 4 passed inside AC4. Extra check: the v2.12.0 alias output equals the new output once the version is normalised. |
| AC8 | PASS | `serve` stderr: `monitor: http://127.0.0.1:PORT/#token=<32 hex>  (Ctrl+C to stop)`, token length 32. The status matrix is identical across `app serve`, new `monitor` and old `monitor`: `/` no token 200, `/` bearer 200, `/` foreign Host 421, `/api/usage` no token 401, wrong token 401, bearer 200, foreign Host 421, `/api/events?session=A` bearer 200, none 401, foreign Host 421, bad Origin 403, POST 405, `/other` 404. `serve --port 0` printed `dtech-aidlc-app: --port needs a whole number from 1 to 65535` and exit 1 (old `monitor --port 0` gives the same message with the `dtech-aidlc:` prefix and exit 1). `cargo test -p dtech-aidlc-app`: 5 passed, including `token_stays_in_the_header`. No arguments printed the usage and exit 0, and `foo` printed the usage to stderr and exit 2. The spec's example `/` without a token returns 200 on all three builds. The index page is public and the token lives in the URL fragment, so this is unchanged behaviour. |
| AC9 | PASS | `diff -r $A $B` is empty (19 files). The install stdout is identical once the temp dir is normalised. `.mcp.json` has `"command": "dtech-aidlc-mcp"` and `args ["--project","."]`. With `$NEW` on PATH, replaying that command in `$B` gave `tools/list` = `next,report,start,status` (resolved to `target/debug/dtech-aidlc-mcp`). |
| AC10 | PARTIAL, one step not run | `diff <(OLD --help) <(NEW --help)` is empty. `--version` prints `dtech-aidlc 2.12.0` (old) and `dtech-aidlc 2.13.0` (new). The step sequence compared with timestamps stripped is identical (69 lines): install, start, status, next, a valid intent.md, `report plan` (status `ready`, same revision hash `fnv1a64:b9ade8c593326dc6:95`), status, next (with `review_revision`), a bad stage and an unknown command. The `reject … plan --note x`, second `report plan` and `approve … plan` steps were not run, see Gaps. |
| AC11 | PASS | The first `## ` heading in `CHANGELOG.md` is `## 2.13.0`. The section mentions `dtech-aidlc-app`, the `dtech-aidlc-mcp` deprecation and `cargo install --path crates/cli --locked`. Both `cargo install --locked --root $S/inst` commands exit 0, and `ls $S/inst/bin` lists `dtech-aidlc`, `dtech-aidlc-app`, `dtech-aidlc-mcp`. The installed `dtech-aidlc --version` is `2.13.0`. |
| AC12 | PASS | `git diff main -- Cargo.lock` changes only the `dtech-aidlc` package (2.12.0 to 2.13.0 plus new dependency entries) and adds `dtech-aidlc-app` and `dtech-aidlc-core`. There is no third-party `version =` change. |

Additional checks on the spec's critical risks:
- Monitor and MCP code moved without logic edits. The code lines in the `git diff main -M` of `mcp/mod.rs`, `monitor/http.rs` and `monitor/mod.rs` are only `crate::…` to `dtech_aidlc_core::…` changes. `tailwind.css` changes only the comment. `mcp/protocol.rs` and the other monitor assets are 100% renames. The security behaviour is also confirmed live by the AC8 matrix.
- `cli/src/main.rs` changes only imports plus one `crate` path. `crates/core/src/stages.rs` changes only `include_str!` paths and doc comments. The `rust-cli/lib.rs` diff shows `pub mod mcp;` and `pub mod monitor;` removed from the core library.
- The MCP tool list has no gate tool (exactly `next,report,start,status`).

## Gaps

- **AC6, green PR CI on windows-latest and macos-latest:** not checked. It needs a pushed PR and a CI run, which belongs to the Deploy stage. The local half (clippy exit 0, `--workspace` count 3) passes.
- **AC10, `reject <id> plan --note x`, second `report plan` and `approve <id> plan`:** not run. The auto-mode rules and the task brief forbid agents from running the human gate commands `approve` and `reject`. Parity for these two commands is covered only indirectly. `tests/intent_flow.rs` and `tests/e2e.rs` (8 and 6 tests, all passing against the new binaries) exercise gate paths, and the `--help` text is byte-identical. A human or a Deploy reviewer should run the full sequence if a direct OLD vs NEW comparison of those commands is needed.
- **Platform coverage:** all checks ran on macOS (darwin) only. Windows behaviour of `include_str!("../../../assets/…")` and of LF line endings is untested here, and CI is the only check for it.
- **AC9 replay detail:** the `.mcp.json` args were read with a `bash` script that falls back to `--project .` where `mapfile` is unavailable (macOS bash 3.2). Those args equal the file content shown (`["--project", "."]`), so the result is unaffected.
- **Debug builds only:** the old/new comparisons used the debug profile. The `cargo install` check built release binaries and only verified the installed file list, `--version` and the `dtech-aidlc-app` usage.
- No flaky tests were seen in one full run. The suite was run once, so flakiness is not ruled out. Note that `monitor` and `mcp` end-to-end behaviour (served HTML and API content, not just status codes) was compared by status code only, not by body. Bodies are covered by the 5 app unit tests.
- No tests were added and no product code was changed.
