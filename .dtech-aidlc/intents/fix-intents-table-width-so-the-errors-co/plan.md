# Plan: Fix Intents table width so the Errors column shows, and use Tailwind CSS to mark up the monitor dashboard

## Steps
As built: no branch, no commits (owner's decision). Changes stay in the working tree, and the owner commits `http.rs`, `tailwind.css`, `index.html`, `app.css` and `README.md` together. AC10 and AC14 use `git diff main` on the working tree. Suggested commit message start: `fix-intents-table-width-so-the-errors-co:`.

0. **Baseline from 2.0.3 (AC7, AC10 inputs; parallel with step 1).** `git worktree add /tmp/base a09119a`. Make the temp project `T` with the sample log (spec AC set-up). In `/tmp/base` run `cargo run -- monitor --port 4567` in `T`. Save to `/tmp/fix-intents-baseline/` (out of git): the AC7 probe JSON for light and dark at 1440 px, the `BOX` result at 1440 px with the sample log and with the long id, and the `content-security-policy` header line from `curl -sI`. No commit.

1. **Guard, test first (R5, AC12, AC13; critical).** Edit only `assets_are_csp_safe` in `rust-cli/monitor/http.rs` (after `#[cfg(test)]`):
   - `index.html` and `app.js`: same loop as today, whole text.
   - `app.css`: must start with `/*! tailwindcss v`; cut at the first `*/`; the head must be `/*! tailwindcss v` + one or more digits and dots + ` | MIT License | https://tailwindcss.com */` (plain string code, no `regex` crate, no new dependency); run the same 11-string banned list and the inline `<script` check on the rest.
   - Red run: `cargo test --locked assets_are_csp_safe` fails on the old `app.css` with the "must start with banner" message. That is the right failure.
   - Mutation check, before any Tailwind output exists: write the six AC13 edits as a throwaway shell script in `/tmp/fix-intents-ac13.sh` (not committed). It prepends the real banner to the old `app.css`, confirms the guard passes, then runs (a) to (f) one at a time, each with `cargo test --locked assets_are_csp_safe` and `git checkout` of the file after. All six must fail. Then restore `app.css`.
   - Commit `http.rs` only. The test stays red on `main`'s `app.css` until step 2; commit steps 1 and 2 together if a green commit per step is wanted.

2. **Tailwind source, markup, generated CSS (R1, R2, R3, R4, R6).**
   - New `rust-cli/monitor/assets/tailwind.css` as the spec "`tailwind.css` (source)" section says: header comment with the rebuild command and version 4.3.5; `@layer theme, base, components, utilities;`; import `tailwindcss/theme.css` layer(theme) and `tailwindcss/utilities.css` layer(utilities) `source(none)`; `@source "./index.html"`; `@theme` with `--font-sans` and the six light colors; `@layer base` with the dark values, `color-scheme`, `th, td`, controls, `:focus-visible`; `@apply` rules for the `app.js` class names (`num`, `err`, `has-error`, `stages`/`done`/`current`, `label`, `#timeline li.span`/`li.step`). All values copied from the 2.0.3 `app.css`.
   - `rust-cli/monitor/assets/index.html`: replace `muted`, `tile`, `grid`, `box`, `num` with utilities as the spec "`index.html` markup" section says. Wrapper `flex flex-wrap gap-x-6`; both sections `flex-auto min-w-0`; both boxes `overflow-x-auto`; `#events` box keeps `scroll` plus `max-h-[70vh] overflow-auto`; header row `*:sticky *:top-0 *:bg-surface-2`. Ids, element order and text unchanged. No `style=`.
   - Generate `app.css` (see Build notes). Then `cargo test --locked assets_are_csp_safe` must pass, and the step 1 script, run on the new `app.css` (no prepend), must show all six mutations fail.
   - Commit `tailwind.css`, `index.html`, `app.css` together.

3. **README (R6).** One line in the Develop section of `README.md`: the rebuild command from Build notes. Commit.

4. **Full check (AC1 to AC15).** Run the Test approach list. Fix only inside the five files. If AC7 shows a difference, change `tailwind.css` or the classes, rebuild, rerun AC7 and AC9. Commit each fix with its step number.

Parallel: step 0 can run beside step 1 (different worktree, no shared files). Steps 1 to 4 run in order; they are too small to split further.

**Build notes (tool and supply chain).**
- Plain `npx @tailwindcss/cli@4.3.5 -i ... -o ...` does **not** work: I ran it and it fails with `Can't resolve 'tailwindcss/theme.css'`, because the CLI package cannot see the `tailwindcss` package from the repo folder. `npx -p tailwindcss@4.3.5 -p @tailwindcss/cli@4.3.5` fails the same way. The spec says the npx form gives "same output"; it needs this fix to run.
- This form works (tested on a probe file; output starts with the exact 4.3.5 banner, has no other `https://`, no `@apply`/`@theme`/`@source`/`@import`). Run from the repo root:
  `T=$(mktemp -d) && npm i -s --no-save --prefix "$T" tailwindcss@4.3.5 @tailwindcss/cli@4.3.5 && NODE_PATH="$T/node_modules" "$T/node_modules/.bin/tailwindcss" -i rust-cli/monitor/assets/tailwind.css -o rust-cli/monitor/assets/app.css --minify; rm -rf "$T"`
  The owner accepted this command in place of the spec's `npx @tailwindcss/cli@4.3.5` line.
  The install goes to a `mktemp -d` folder plus the npm cache in `~/.npm`. Nothing goes into the repo: no `package.json`, no `node_modules`, no `build.rs`. The same command goes in the `tailwind.css` header and in README Develop. The standalone binary (spec's preferred tool) also works with the plain `tailwindcss -i ... --minify` form; I did not fetch it here.
- Pinned package hashes (npm `dist.integrity`): `tailwindcss@4.3.5` `sha512-FcQk9BuffmEHJP2G0XmB2SplU1aLTI7j07Kunk+U74Ny+XiWOtzXz9aujFZ/avntw1e2cOv/3PkgzflQ7gX2vQ==`; `@tailwindcss/cli@4.3.5` `sha512-+evrrLZEgNPDXgdIxD6Zfc23WhSYZQeGwniO5u9M4zC92kbEtIjKd8l2QWeO7du8kl4gF8z7YArnUGHG4y2Jzg==`. No binary SHA-256, because the plan uses npm, not the binary.

**Build notes (as built, pass 2).**
- Exact rebuild command (same text in the `tailwind.css` header and README Develop; AC9 ran it from the README):
  `T=$(mktemp -d) && npm i -s --no-save --prefix "$T" tailwindcss@4.3.5 @tailwindcss/cli@4.3.5 && NODE_PATH="$T/node_modules" "$T/node_modules/.bin/tailwindcss" -i rust-cli/monitor/assets/tailwind.css -o rust-cli/monitor/assets/app.css --minify; rm -rf "$T"`
- Integrity: `npm view <pkg>@4.3.5 dist.integrity` gives the two hashes above, and they match. The installed `package.json` versions are both 4.3.5.
- Deviation, owner's call: no branch and no commits. All changes stay in the working tree on `main`, and the owner commits them. So AC9 used `cmp` against a copy of `app.css` made before the rebuild, in place of `git diff --exit-code`. AC10 and AC14 used `git diff main` on the working tree, with `git status` to show the new `tailwind.css`.
- Deviation: `@theme static` in place of `@theme`. Without it, Tailwind drops theme variables that no utility uses. The `@layer base` rules read `--color-line`, `--color-fg` and `--color-surface-2` through `var()`, so all six colors must reach the output.
- `<table>` gets `border-collapse`. The 2.0.3 rule `table { width: auto }` is the browser default, so it needs no class.
- `ol.stages li` radius 2px = `rounded-xs` (0.125rem). The `.label` 14px = `text-[14px]`.
- AC13 script restores files from copies saved in `/tmp` (not `git checkout`), so the prepended banner on the old `app.css` survives between mutations, and nothing is committed.
- Browser checks used Playwright 1.65.1 (already in the npx cache) with the installed Google Chrome (`channel: 'chrome'`, scroll bars shown, 15 px), not the Orca browser. Nothing was downloaded. The scripts were temp files in `/tmp`.
- The sample log has 23 events, not the 56 the parent spec names (`F56`). The parent ACs compare against `jq` on `L`, so they still hold. F1000 = 50 copies of the sample cut to 1000 lines. The parent's `seq 18` gives only 414 lines.
- Base (2.0.3) at 1440 px: box 685 px, table 704 px, `BOX` `[false,false]`. This confirms the bug. New: box 758 px, `BOX` `[true,true]`. Long id: box 1393 px, `BOX` `[true,true]`, tables stacked.

## Files touched
- `rust-cli/monitor/http.rs` — step 1: `assets_are_csp_safe` only. `CSP`, routes, headers, `token_stays_in_the_header` unchanged.
- `rust-cli/monitor/assets/tailwind.css` — step 2: new Tailwind source. Not served, not embedded.
- `rust-cli/monitor/assets/index.html` — step 2: utility classes; ids, order, text unchanged.
- `rust-cli/monitor/assets/app.css` — step 2: replaced by minified Tailwind output; same path and `include_str!`.
- `README.md` — step 3: one Develop line with the rebuild command.
- `.dtech-aidlc/intents/fix-intents-table-width-so-the-errors-co/` — this intent's own artifacts. AC14 ("only the five files") reads as the code diff: `git diff --name-only main -- . ':!.dtech-aidlc'`.

Not touched: `app.js`, `Cargo.toml`, `Cargo.lock`, `.github/workflows/ci.yml`, other Rust files.

## Test approach
Browser checks: Orca browser `eval` on the page, as in the parent `test-report.md` (viewport 1440 px and 600 px, scroll bar shown; `set media` for dark). "Long id" = the 60-char `a-very-long-intent-id-for-width-testing-of-the-errors-column` row the spec adds to `L`.

| Step | Check | Proves |
|---|---|---|
| 0 | Baseline JSON and `BOX` results saved; Base `BOX` at 1440 px is `[false,…]` (box scrolls, the bug) | inputs for AC7, AC10 |
| 1 | `cargo test --locked assets_are_csp_safe` red on old `app.css`; six mutations each fail on old CSS + banner | AC13 (test first), critical guard |
| 2 | `cargo test --locked assets_are_csp_safe` green; six mutations each fail on new `app.css`; `head -c 70 app.css`; the two `grep` counts; `grep -cE '@apply\|@theme\|@source\|@import' app.css` = 0; `grep -c 'style=' index.html` = 0 | AC5, AC6, AC12 (guard part), AC13 |
| 2 | Rebuild with the Build notes command, then `git diff --exit-code rust-cli/monitor/assets/app.css` exits 0 | AC9 |
| 4 | 1440 px sample log: `BOX` = `[true,true]`, no box scroll bar; `#intents` and `#agents` same `top` | AC1, AC3 |
| 4 | 1440 px long id: `BOX` = `[true,true]` (tables stack) | AC2 |
| 4 | 600 px sample and long id, and 1440 px: `document.documentElement.scrollWidth <= innerWidth` is `true` | AC4 |
| 4 | AC7 probe JSON, light and dark at 1440 px, equals the step 0 baseline (string compare) | AC7, R4 |
| 4 | Parent AC1 to AC21, same method as parent `test-report.md`; AC20 as the spec reads it | AC8 |
| 4 | CSP line from `curl -sI` equals baseline; `git diff main -- rust-cli/monitor/http.rs` changes only lines after `#[cfg(test)]` | AC10 |
| 4 | Page open 15 s: only `127.0.0.1:4567` requests, no CSP violation in console | AC11 |
| 4 | `cargo test --locked --no-fail-fast`; `cargo clippy --locked --all-targets -- -D warnings`; `cargo test assets_are_csp_safe` and `cargo test token_stays_in_the_header` each run 1+ test | AC12 |
| 4 | `git diff --name-only main -- . ':!.dtech-aidlc'` lists the five files; `git diff main -- rust-cli/monitor/assets/app.js rust-cli/telemetry.rs Cargo.toml Cargo.lock .github` empty | AC14 |
| 4 | `test ! -e build.rs && echo ok`; the AC15 `cargo install` with Node off `PATH` prints `no-node` and exits 0 | AC15 |
