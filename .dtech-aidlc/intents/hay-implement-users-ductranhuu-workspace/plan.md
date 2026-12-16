# Plan: v3 P0, split the Rust code into a Cargo workspace without changing behavior

From: intent.md, spec.md (approved, 2026-12-16). Repo base: `main` at `dc9147f`, built as v2.12.0. Branch: `feat/v3-p0-workspace-split`. Never commit to `main`.

## Steps

Conventions for every step:
- Use `git mv` for every move, so history is kept and `git diff -M` shows renames.
- Stage explicit paths only. Never `git add -A`, because `.dtech-aidlc/` and `target/` must stay out of these commits.
- Commit message: `hay-implement-users-ductranhuu-workspace step <N>: <what>`, ending with the attribution line `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Run the step's narrow test and read the result before committing. A step is done only when its test passes.

Baseline facts the steps rely on. These were checked against the code on 2026-12-16.
- `rust-cli/stages.rs` has **24** `include_str!` calls. **23** of them point at `../core/…`: 6 templates, 7 agents, 9 commands at lines 73-81, and 1 more `dtech-aidlc-expand.md` in the test at line 162. The 24th is the README/cheatsheet pair at line 143: `for doc in [include_str!("../README.md"), include_str!("../docs/cheatsheet.md")]`. The module doc comment (lines 1-2) says `core/` twice. The spec says "32 occurrences"; the real number is 23.
- `crate::` references in the files that move to `app`: `mcp/mod.rs:6` (`crate::intent`), `mcp/mod.rs:17` (`crate::stages`), `monitor/mod.rs:20-21` (`crate::util`), and `monitor/http.rs:373,375,389,390,391` (`crate::telemetry`, `crate::util`). `super::*` at `http.rs:385` stays.
- `tests/` has 16 `dtech_aidlc::` occurrences across 9 files. `tests/session_usage.rs` and `tests/telemetry.rs` use `rusqlite::Connection` directly. The spec does not mention this; see step 3c.
- Unit tests: artifact 3, install 1, session_usage 15, stages 6, telemetry 1, util 3 (core total 29), plus monitor/http 5 (app). Integration tests: artifact 4, config 4, e2e 6, install 9, intent_flow 8, mcp 4, repos 7, session_usage 15, telemetry 17 (74). Total: **108**.
- There is an untracked leftover from an earlier test run at `rust-cli/monitor/.dtech-aidlc/`.

- [x] **Step 0. Baseline and cleanup (no commit).**
  - Run `cargo test --locked --no-fail-fast 2>&1 | grep '^test result'` on the current tree, and write down the passed counts (expect 108).
  - Run `rm -rf rust-cli/monitor/.dtech-aidlc`. It is untracked, so nothing gets committed.
  - Build the v2.12.0 reference for later diffs: `S=$(mktemp -d); git worktree add "$S/v212" main && cargo build --locked --manifest-path "$S/v212/Cargo.toml" --target-dir "$S/v212-target"`, then `OLD="$S/v212-target/debug"`. Keep `$S` until step 6.
  - Test: the baseline shows 108 passed and 0 failed, and `git status --short rust-cli` prints nothing.

- [x] **Step 1. Rename the markdown `core/` to `assets/` (still single-package).**
  - `git mv core assets`.
  - `rust-cli/stages.rs`: replace `"../core/` with `"../assets/` on all 23 lines, and `core/` with `assets/` in the doc comment on lines 1-2. Use `sed -i '' 's#"\.\./core/#"../assets/#' rust-cli/stages.rs` and then edit the comment by hand.
  - `.gitignore:13`: "from core/" becomes "from assets/".
  - Test: `cargo test --locked --lib stages` passes (6 tests). `grep -c '\.\./core/' rust-cli/stages.rs` prints `0`.
  - Commit: `step 1: move markdown core/ to assets/`.

- [x] **Step 2. Create the three crates (one atomic commit, because the middle states do not compile).**
  - **2a. Root `Cargo.toml`.** Replace it with the virtual workspace exactly as in spec "Crates and files": `[workspace]` with members `crates/core`, `crates/app`, `crates/cli` and `resolver = "2"`; `[workspace.package]` with version `2.13.0`, edition `2021`, license `MIT`, publish `false`, rust-version `1.100`; `[workspace.dependencies]` with `serde_json` (features `preserve_order`) and `rusqlite` `0.32.1` (features `bundled`).
  - **2b. `crates/core`.**
    - `mkdir -p crates/core/src && git mv rust-cli/{artifact,config,install,intent,repos,session_usage,stages,store,telemetry,util}.rs crates/core/src/ && git mv rust-cli/lib.rs crates/core/src/lib.rs`.
    - `lib.rs`: delete `pub mod mcp;` and `pub mod monitor;`. Change the header doc comment to say this is the core library used by `dtech-aidlc` (crates/cli) and `dtech-aidlc-app` (crates/app).
    - `stages.rs`: `"../assets/` becomes `"../../../assets/` (23 lines). `include_str!("../README.md")` becomes `"../../../README.md"`, and `"../docs/cheatsheet.md"` becomes `"../../../docs/cheatsheet.md"`.
    - `crates/core/Cargo.toml`: `[package] name = "dtech-aidlc-core"`, with `version.workspace = true`, `edition.workspace = true`, `license.workspace = true`, `publish.workspace = true`, `rust-version.workspace = true`. `[lib] name = "dtech_aidlc_core"` is optional because it is the default. `[dependencies] serde_json = { workspace = true }`, `rusqlite = { workspace = true }`.
  - **2c. `crates/app` (library only in this step).**
    - `mkdir -p crates/app/src && git mv rust-cli/mcp crates/app/src/mcp && git mv rust-cli/monitor crates/app/src/monitor`.
    - New `crates/app/src/lib.rs`: a one-line `//!` doc, then `pub mod mcp;` and `pub mod monitor;`.
    - In `mcp/` and `monitor/`, replace `crate::intent`, `crate::stages`, `crate::util` and `crate::telemetry` with `dtech_aidlc_core::…` (the 9 sites listed above). No other edit to `mcp/*.rs` or `monitor/*.rs`.
    - `crates/app/Cargo.toml`: `name = "dtech-aidlc-app"` with the same five `*.workspace = true` fields. `[dependencies] dtech-aidlc-core = { path = "../core" }`, `serde_json = { workspace = true }`. Do not add `[[bin]]` yet (step 3).
  - **2d. `crates/cli`.**
    - `mkdir -p crates/cli/src/bin && git mv rust-cli/main.rs crates/cli/src/main.rs && git mv rust-cli/mcp_main.rs crates/cli/src/bin/dtech-aidlc-mcp.rs`.
    - `main.rs:3`: `use dtech_aidlc_core::{config, install, intent, repos, session_usage, telemetry, util};` plus a new line `use dtech_aidlc_app::monitor;`. `main.rs:220`: `dtech_aidlc::store::` becomes `dtech_aidlc_core::store::`. Nothing else changes; `HELP` and the dispatch stay byte-identical.
    - `bin/dtech-aidlc-mcp.rs`: `dtech_aidlc::mcp::run` becomes `dtech_aidlc_app::mcp::run`.
    - `crates/cli/Cargo.toml`: `name = "dtech-aidlc"`, the five `*.workspace = true` fields, and `default-run = "dtech-aidlc"`. `[dependencies]`: `dtech-aidlc-core = { path = "../core" }`, `dtech-aidlc-app = { path = "../app" }`, `serde_json = { workspace = true }`. **`[dev-dependencies] rusqlite = { workspace = true }`** (see below). Two `[[bin]]` entries: `dtech-aidlc` at `src/main.rs`, and `dtech-aidlc-mcp` at `src/bin/dtech-aidlc-mcp.rs`. Nine `[[test]]` entries, `name = "<n>"`, `path = "../../tests/<n>.rs"`, for n in artifact, config, e2e, install, intent_flow, mcp, repos, session_usage, telemetry.
    - **Spec gap, filled mechanically:** `tests/session_usage.rs:556-557` and `tests/telemetry.rs:202` call `rusqlite::Connection`. Integration tests only see their owning package's dependencies, so `crates/cli` needs `rusqlite` as a dev-dependency. The spec lists only `core`, `app` and `serde_json` for cli. This is the only addition, and it does not change `Cargo.lock` versions because the workspace pins the same `rusqlite`.
  - **2e. `tests/`.** `sed -i '' 's/dtech_aidlc::/dtech_aidlc_core::/g' tests/*.rs tests/common/mod.rs`. That makes 16 replacements and nothing else. `CARGO_BIN_EXE_dtech-aidlc` and `CARGO_BIN_EXE_dtech-aidlc-mcp` resolve unchanged, because both bins belong to the package that owns the tests.
  - **2f. `rust-cli/` gone.** `test ! -e rust-cli` must hold. If an empty directory is left, remove it with `rmdir`.
  - **2g. `Cargo.lock`.** Run `cargo build --workspace` once without `--locked` to regenerate the lock, then check `git diff -- Cargo.lock`. It may only add the `dtech-aidlc-core` and `dtech-aidlc-app` entries and change the `dtech-aidlc` entry (version 2.13.0 and its dependency list). If any third-party `version =` line changes, run `git checkout Cargo.lock`, find the cause and fix it. Do not pin around it.
  - Test: `cargo test --workspace --locked --no-fail-fast 2>&1 | grep '^test result'` shows only `ok` lines, and the passed counts sum to 108: core 29, app 5, cli integration 74, and 0 in the bin targets. Also `cargo clippy --locked --workspace --all-targets -- -D warnings` exits 0.
  - Commit: `step 2: split into crates/core, crates/app, crates/cli workspace (2.13.0)`. Stage `Cargo.toml Cargo.lock crates tests` and the `rust-cli` deletions (already staged by `git mv`).

- [x] **Step 3. Add the `dtech-aidlc-app` binary (`mcp`, `serve`).**
  - New file `crates/app/src/main.rs`, about 30 lines, std only:
    - `args = std::env::args_os().skip(1)`, then match on the first argument:
    - `mcp`: `ExitCode::from(mcp::run(rest))`, where `rest` is everything after `mcp`, passed through untouched. `mcp::run` prints its own `dtech-aidlc-mcp: usage: …` and exits 1 on bad flags, so AC7 matches the alias.
    - `serve`: the rest is either empty (`port = None`) or exactly `--port <v>` (`port = Some(v)`). Then `match monitor::run(Path::new("."), port) { Ok(c) => ExitCode::from(c), Err(e) => { eprintln!("dtech-aidlc-app: {e}"); ExitCode::from(1) } }`. Any other shape of `serve` arguments prints usage to stderr and exits 2. Range checks on `--port` stay inside `monitor::run` / `parse_port`, so `--port 0` gives `dtech-aidlc-app: --port needs a whole number from 1 to 65535` and exit 1.
    - No argument, `help`, `--help` or `-h`: usage to stdout, exit 0. Anything else: usage to stderr, exit 2.
    - The usage text is the two lines given in the spec, verbatim.
  - `crates/app/Cargo.toml`: add `[[bin]] name = "dtech-aidlc-app"`, `path = "src/main.rs"`.
  - Test: `cargo build --locked --workspace`, then the AC7 and AC8 command checks (see Proof), and `cargo test --locked -p dtech-aidlc-app` (5 passed).
  - Commit: `step 3: add dtech-aidlc-app binary with mcp and serve`.

- [x] **Step 4. CI covers the whole workspace.** This step can run in parallel with step 5; both are small, so a separate worktree is not worth it.
  - `.github/workflows/ci.yml`: `cargo build --locked --workspace`, `cargo test --locked --workspace --no-fail-fast`, `cargo clippy --locked --workspace --all-targets -- -D warnings`. The `target/debug` PATH lines stay as they are.
  - Test: `grep -c -- '--workspace' .github/workflows/ci.yml` prints `3`. The YAML stays valid: `ruby -ryaml -e 'YAML.load_file(".github/workflows/ci.yml")'` exits 0, or Python's `yaml` if Ruby is missing.
  - Commit: `step 4: run CI build, test and clippy with --workspace`.

- [x] **Step 5. Docs, Tailwind comment and CHANGELOG.**
  - `README.md:96`: replace the line with `cargo install --path crates/cli --locked   # installs dtech-aidlc and dtech-aidlc-mcp (alias)` and `cargo install --path crates/app --locked   # installs dtech-aidlc-app (mcp, serve)`.
  - `README.md:244`: both `rust-cli/monitor/assets/` become `crates/app/src/monitor/assets/`. The note says "rebuild from the repo root", and these paths are relative to the root.
  - `README.md:246`: `` [`core/`](core) `` becomes `` [`assets/`](assets) ``. Add one sentence: the Rust code is a workspace, with `crates/core` (library), `crates/app` (`dtech-aidlc-app`) and `crates/cli` (`dtech-aidlc`).
  - `docs/cheatsheet.md:29`: the same two install lines as the README.
  - `docs/runbook.md:295`: `rust-cli/monitor/assets/chart.umd.min.js` becomes `crates/app/src/monitor/assets/chart.umd.min.js`. Line 299: `rust-cli/session_usage.rs` becomes `crates/core/src/session_usage.rs`.
  - `docs/runbook.md:31`: `cargo install --path . --locked` becomes `cargo install --path crates/cli --locked` (plus `crates/app` for `dtech-aidlc-app`). The spec lists only lines 295 and 299, but this line would document a command that fails on a virtual workspace (R9, R10), so the fix stays within R9. Flagged for acceptance.
  - `crates/app/src/monitor/assets/tailwind.css:3`: both `rust-cli/monitor/assets/` become `crates/app/src/monitor/assets/`. `app.css` is not rebuilt, because comments are not compiled.
  - `CHANGELOG.md`: add a new top `## 2.13.0` section above the old ones. It covers four points:
    - New `dtech-aidlc-app mcp [--project <dir>]` and `serve [--port <n>]`.
    - `dtech-aidlc-mcp` is deprecated. It stays through 2.13.x as a bin of `crates/cli`. `install` still writes it into `.mcp.json`, and the removal release must first switch `install` to `dtech-aidlc-app` `["mcp","--project","."]`.
    - New install commands: `cargo install --path crates/cli --locked` and `cargo install --path crates/app --locked`. `--path .` no longer works.
    - The markdown moved from `core/` to `assets/`, and the Rust code moved into `crates/{core,app,cli}`.
  - Historical CHANGELOG lines and `docs/plans/**` stay as they are.
  - Test: `cargo test --locked -p dtech-aidlc-core stages` passes, because `stages.rs` embeds the README and cheatsheet and `loop_command_preserves_human_gates_and_test_boundary` checks their phrases. The AC3 and AC11 grep checks also pass.
  - Commit: `step 5: point docs at assets/ and crates/, add 2.13.0 changelog`.

- [x] **Step 6. Full verification against v2.12.0 (no commit unless a fix is needed).**
  - Run every command in the Proof section, AC1 through AC12. Any fix goes into a new commit, `step 6: fix <what>`. If the fix deviates from this plan, edit `plan.md` in the same commit.
  - Afterwards run `git worktree remove "$S/v212"` and remove `$S`.

## Files touched

- `Cargo.toml`: the single package becomes a virtual workspace with `[workspace.package]` 2.13.0 and `[workspace.dependencies]` (step 2).
- `Cargo.lock`: regenerated once; only the three first-party entries change (step 2).
- `core/**` → `assets/**`: pure renames, 100% similarity (step 1).
- `.gitignore`: comment `core/` → `assets/` (step 1).
- `rust-cli/stages.rs` → `crates/core/src/stages.rs`: 23 asset paths, 2 README/cheatsheet paths, doc comment (steps 1 and 2).
- `rust-cli/{artifact,config,install,intent,repos,session_usage,store,telemetry,util}.rs` → `crates/core/src/`: renamed, no content change (step 2).
- `rust-cli/lib.rs` → `crates/core/src/lib.rs`: drop `mcp` and `monitor` modules, header comment (step 2).
- `crates/core/Cargo.toml`: new (step 2).
- `rust-cli/mcp/**` → `crates/app/src/mcp/**`: `crate::` → `dtech_aidlc_core::` only (step 2).
- `rust-cli/monitor/**` → `crates/app/src/monitor/**`: `crate::` → `dtech_aidlc_core::` only (step 2). The `tailwind.css` comment changes in step 5.
- `crates/app/src/lib.rs`: new, two `pub mod` lines (step 2).
- `crates/app/src/main.rs`: new, `mcp` and `serve` dispatch (step 3).
- `crates/app/Cargo.toml`: new (step 2), `[[bin]]` added in step 3.
- `rust-cli/main.rs` → `crates/cli/src/main.rs`: imports only (step 2).
- `rust-cli/mcp_main.rs` → `crates/cli/src/bin/dtech-aidlc-mcp.rs`: one path (step 2).
- `crates/cli/Cargo.toml`: new; 2 bins, 9 tests, `rusqlite` dev-dependency (step 2).
- `tests/{artifact,config,e2e,install,intent_flow,repos,session_usage,telemetry}.rs`, `tests/common/mod.rs`: `dtech_aidlc::` → `dtech_aidlc_core::` (step 2).
- `.github/workflows/ci.yml`: `--workspace` on 3 steps (step 4).
- `README.md`, `docs/cheatsheet.md`, `docs/runbook.md`, `CHANGELOG.md`: paths, install commands, 2.13.0 entry (step 5).
- `rust-cli/monitor/.dtech-aidlc/`: untracked leftover, deleted (step 0).

## Risks

**What could break**
- **Monitor security (critical).** The bearer token, Host/Origin checks, CSP-safe assets, loopback bind and per-run token must move verbatim. Guard: `git diff main -M -- crates/app/src/monitor` may show only the 7 `crate::` → `dtech_aidlc_core::` edits plus the `tailwind.css` comment. The 5 `http.rs` tests run under `-p dtech-aidlc-app`. Any other diff there sends the intent back to Design.
- **MCP gate surface (critical).** `mcp/` moves with only the 2 path edits. AC7 checks that `tools/list` returns exactly `next,report,start,status` from both entry points.
- **Installed repos.** Their `.mcp.json` runs `dtech-aidlc-mcp`. The alias stays a bin of `crates/cli`, which the README names as the primary install, and `install` output does not change (AC9).
- **Integration test directory.** Tests now run with their working directory in `crates/cli`. A grep found no paths relative to the working directory; all of them use `current_dir(root)` on temp dirs. If something does break, fix it with `CARGO_MANIFEST_DIR`, as a path-only change.
- **Lock drift.** Regenerating without `--locked` could in theory move third-party versions. Cargo keeps the existing pins when it only adds path packages, and AC12 checks the diff.
- **`include_str!` leaving the crate (`../../../`).** This works for path and workspace builds, and `publish = false` avoids packaging problems. Windows CI keeps LF through `core.autocrlf false`.
- **Version bump in output.** `--version` and the MCP `serverInfo.version` become 2.13.0. That is the only expected difference from OLD (AC10). `HELP` in `main.rs` has no version (only `main.rs:282` prints `CARGO_PKG_VERSION`), so the `--help` diff stays empty.

**Riskiest step:** step 2. It is a single atomic commit touching all three manifests, about 20 moves, `tests/` and `Cargo.lock`, and nothing in between compiles. It is kept reviewable by allowing only mechanical edits (moves, `crate::` and `use` paths, manifests), each listed above, and by running the full 108-test suite and clippy before the commit.

**Spec deviations to accept with this plan**
1. `crates/cli` gets `[dev-dependencies] rusqlite = { workspace = true }`. The integration tests need it, and the spec omits it.
2. `docs/runbook.md:31` install command is updated. Otherwise it documents a command that fails.
3. The embed count is 23 asset `include_str!` plus the README/cheatsheet pair, not the spec's 32. The rule in the spec ("every `include_str!`") is unchanged.

**Options considered and rejected**
- *Moving `tests/` into `crates/cli/tests/`.* This makes a bigger diff, and AC5 then gets noisier. `[[test]] path = "../../tests/…"` keeps the files where they are.
- *Putting the alias bin in `crates/app`.* Then `CARGO_BIN_EXE_dtech-aidlc-mcp` would not exist in the package that owns the tests, so `tests/common/mod.rs` would need edits (against AC5).
- *Making `dtech-aidlc monitor` exec `dtech-aidlc-app serve`.* That needs the binary on PATH and is a behavior change. The spec keeps it in-process.
- *Several smaller compile-green commits for the split, such as core first with mcp/monitor still in cli.* That adds temporary manifests and re-moves for no review benefit. One mechanical commit is simpler to verify against the rename rules.
- *Changing `stages.rs` asset paths only once, in step 2.* Step 1 instead does a separate `../assets/` edit, so that commit builds and tests alone and AC2's pure-rename check is easy to read. The final diff is the same.
- *A `[workspace.dependencies]` entry for the internal crates.* Two path dependencies do not need indirection.

## Proof

Set up as in spec "Acceptance criteria": `OLD` is built in step 0. `NEW=target/debug` after `cargo build --locked --workspace`.

| Step | Narrow proof |
|---|---|
| 0 | Baseline `cargo test --locked --no-fail-fast` gives 108 passed. `git status --short rust-cli` is empty after the cleanup. |
| 1 | `cargo test --locked --lib stages` gives 6 passed. `grep -c '\.\./core/' rust-cli/stages.rs` prints 0. |
| 2 | `cargo test --workspace --locked --no-fail-fast` gives only `ok` lines, passed sum 108, ignored 0. `cargo clippy --locked --workspace --all-targets -- -D warnings` exits 0. The `Cargo.lock` diff touches only first-party entries. |
| 3 | `cargo test --locked -p dtech-aidlc-app` gives 5 passed. The AC7 and AC8 commands below pass. |
| 4 | `grep -c -- '--workspace' .github/workflows/ci.yml` prints 3. |
| 5 | `cargo test --locked -p dtech-aidlc-core stages` passes. The AC3 and AC11 greps pass. |

Acceptance criteria, as commands run in step 6:

- **AC1:** `test -f crates/core/src/lib.rs && test -f crates/app/src/main.rs && test -f crates/app/src/lib.rs && test -f crates/cli/src/main.rs && test ! -e rust-cli && test ! -e core && echo ok` prints `ok`. `cargo metadata --no-deps --format-version 1 | jq -r '.workspace_members|length'` prints `3`.
- **AC2:** `git diff main --summary -M -- core assets | grep -c '(100%)'` equals `git ls-tree -r --name-only main core | wc -l`. `git diff main --summary -M -- core assets | grep -v '^ rename'` is empty.
- **AC3:** `grep -rn '"\.\./core/\|rust-cli/' crates assets` exits 1. `git grep -n 'rust-cli\|\[`core/`\]' -- README.md docs/cheatsheet.md docs/runbook.md .gitignore` is empty. `grep -n 'crates/cli\|crates/app\|assets/' README.md` shows the install lines and lines 244 and 246.
- **AC4:** `cargo test --workspace --locked --no-fail-fast 2>&1 | grep '^test result'` shows only `ok`. The passed counts sum to at least 108 (core 29, app 5, artifact 4, config 4, e2e 6, install 9, intent_flow 8, mcp 4, repos 7, session_usage 15, telemetry 17), and ignored is 0. `git grep -n '#\[ignore\]' crates tests` is empty.
- **AC5:** `git diff main -M -- tests/ | grep '^[-+][^-+]' | grep -v 'dtech_aidlc_core\|dtech_aidlc::'` is empty. `git diff main -- tests/ | grep -c CARGO_BIN_EXE` prints `0`.
- **AC6:** `cargo clippy --locked --workspace --all-targets -- -D warnings` exits 0. `grep -c -- '--workspace' .github/workflows/ci.yml` prints `3`. PR CI is green on windows-latest and macos-latest. This is checked in the Deploy stage, after the PR exists.
- **AC7:** Set `T=$(mktemp -d)`. `REQ` is three lines: the `initialize` from `tests/common/mod.rs::init()`, `{"jsonrpc":"2.0","method":"notifications/initialized"}`, and `{"jsonrpc":"2.0","id":1,"method":"tools/list"}`.
  - `printf '%s\n' "$REQ" | $NEW/dtech-aidlc-app mcp --project "$T" > a.out` and the same with `$NEW/dtech-aidlc-mcp` into `b.out` both exit 0, and `diff a.out b.out` is empty.
  - `tail -1 a.out | jq -r '[.result.tools[].name]|sort|join(",")'` prints `next,report,start,status`.
  - `--bogus` on both prints `dtech-aidlc-mcp: usage: dtech-aidlc-mcp [--project <dir>]` and exits 1.
- **AC8:**
  - In a temp repo, start `$NEW/dtech-aidlc-app serve`, `$NEW/dtech-aidlc monitor` and `$OLD/dtech-aidlc monitor` in turn. Each prints `monitor: http://127.0.0.1:<port>/#token=<32 hex>` on stderr.
  - For each, `curl -s -o /dev/null -w '%{http_code}'` requests `/` and `/api/…` (as in the `http.rs` tests) three ways: with no token, with `Authorization: Bearer <token>`, and with `-H 'Host: evil.example'`. All three servers return the same status codes.
  - `$NEW/dtech-aidlc-app serve --port 0` prints `dtech-aidlc-app: --port needs a whole number from 1 to 65535` and exits 1.
  - `cargo test --locked -p dtech-aidlc-app` gives 5 passed, including `token_stays_in_the_header`.
  - `$NEW/dtech-aidlc-app` exits 0 with usage on stdout. `$NEW/dtech-aidlc-app foo` exits 2.
- **AC9:** Run `A=$(mktemp -d); B=$(mktemp -d); (cd $A && $OLD/dtech-aidlc install > ../a.txt); (cd $B && $NEW/dtech-aidlc install > ../b.txt)`, saving the stdout of each install. `diff -r $A $B` is empty and the two stdouts are identical. `.mcp.json` contains `"command": "dtech-aidlc-mcp"`. With `$NEW` on PATH, piping `REQ` into the command and args from `$B/.mcp.json`, run in `$B`, returns a `tools/list` result.
- **AC10:**
  - `diff <($OLD/dtech-aidlc --help) <($NEW/dtech-aidlc --help)` is empty.
  - In two fresh installed temp repos, run the sequence `start "sample idea"`, `status`, `next`, write a valid `intent.md` from the template, `report plan`, `reject <id> plan --note x`, `report plan`, `approve <id> plan`. The outputs, piped through `sed -E 's/[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z?//g'`, diff empty.
  - `$NEW/dtech-aidlc --version` prints `dtech-aidlc 2.13.0`.
- **AC11:** `grep -m1 '^## ' CHANGELOG.md` prints `## 2.13.0`, and that section mentions `dtech-aidlc-app`, the deprecation, and `cargo install --path crates/cli`. Running `cargo install --path crates/cli --locked --root "$S/inst" && cargo install --path crates/app --locked --root "$S/inst" && ls "$S/inst/bin"` lists `dtech-aidlc`, `dtech-aidlc-app` and `dtech-aidlc-mcp`.
- **AC12:** `git diff main -- Cargo.lock` changes only the `dtech-aidlc`, `dtech-aidlc-app` and `dtech-aidlc-core` entries. `git diff main -- Cargo.lock | grep '^[-+]version' ` shows only first-party versions.
