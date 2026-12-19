#!/bin/sh
# Builds crates/web/src/monitor/assets/editor.min.js from entry.js and writes THIRD_PARTY_NOTICES.txt.
# Run by hand, never by cargo: `npm ci && ./build.sh`. Pins are exact in package.json and package-lock.json.
# Fails if a bundled package has no licence file, a licence other than MIT, or licence text that
# would end the trailing comment early (`*/`).
set -eu
cd "$(dirname "$0")"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

ESBUILD=./node_modules/.bin/esbuild
PINS=$(node -e '
const d = require("./package.json").dependencies;
console.log(Object.keys(d).filter((k) => k !== "esbuild").sort().map((k) => k + "@" + d[k]).join(" "));')
ESBUILD_VERSION=$("$ESBUILD" --version)

"$ESBUILD" entry.js --bundle --minify --format=iife --target=es2020 --legal-comments=eof \
  --metafile="$TMP/meta.json" \
  --banner:js="/* dtech-aidlc editor bundle: CodeMirror 6 + @replit/codemirror-vim. Pinned: $PINS. Built with esbuild $ESBUILD_VERSION. Licences: crates/web/editor/THIRD_PARTY_NOTICES.txt, appended at the end. */" \
  --outfile="$TMP/editor.js" --log-level=warning

node - "$TMP/meta.json" > THIRD_PARTY_NOTICES.txt <<'EOF'
const fs = require("fs");
const path = require("path");
const meta = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
const names = new Set();
for (const input of Object.keys(meta.inputs)) {
  const m = input.match(/node_modules\/((?:@[^/]+\/)?[^/]+)\//);
  if (m) names.add(m[1]);
}
const fail = (msg) => {
  process.stderr.write("build.sh: " + msg + "\n");
  process.exit(1);
};
const out = [];
for (const name of [...names].sort()) {
  const dir = path.join("node_modules", name);
  const pkg = JSON.parse(fs.readFileSync(path.join(dir, "package.json"), "utf8"));
  if (pkg.license !== "MIT") fail(`${name}: licence ${pkg.license} is not MIT`);
  const file = fs.readdirSync(dir).find((f) => /^licen[cs]e(\.(md|txt))?$/i.test(f));
  if (!file) fail(`${name}: no licence file`);
  const text = fs.readFileSync(path.join(dir, file), "utf8").replace(/\r\n/g, "\n").trim();
  if (text.includes("*/")) fail(`${name}: licence text contains */`);
  out.push(`== ${name}@${pkg.version} (${pkg.license}) ==\n${text}\n`);
}
process.stdout.write(out.join("\n"));
EOF

{
  cat "$TMP/editor.js"
  printf '/*!\n'
  cat THIRD_PARTY_NOTICES.txt
  printf '*/\n'
} > ../src/monitor/assets/editor.min.js
ls -l ../src/monitor/assets/editor.min.js
