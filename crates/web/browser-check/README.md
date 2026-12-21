# Browser check: paged Events table and version badge

Run by hand (not part of CI). It builds a throwaway hub, seeds 120 and 12 events for two intents,
serves it with the real web binary and drives headless Chrome at 1280x900 and 390x844.

```sh
cargo leptos build --release        # builds the site (wasm) that the binary embeds
touch crates/web/build.rs && cargo build   # rebuild the debug binaries so they embed that site
cd crates/web/browser-check
npm install
node check.mjs <screenshot-dir>     # exits non-zero if a check fails
```

Needs Node 18+, Chrome (`CHROME`, default `/usr/bin/google-chrome`) and `python3` (seeds the events
table). `BIN_DIR` overrides `target/debug`. Unset `DTECH_AIDLC_ROOT` if your shell sets it.

It checks: `#app-version` equals `v<dtech-aidlc --version>` (drawer open on mobile); the 120-event
intent shows 50 rows, "Page 1 of 3", Previous disabled; Next gives page 2, then the last page with
20 rows and Next disabled; Previous goes back; the table is scrolled to the top after a page change;
the 12-event intent shows 12 rows and no pager. Screenshots: badge, pages 1 to 3 and the no-pager
case, per viewport.

Manual fallback without Node or Chrome: start `dtech-aidlc-web`, open an intent with more than 50
events, Telemetry tab, and repeat the list above by hand.
