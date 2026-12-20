#!/bin/sh
# Vendors Mermaid 13.0.0: copies dist/mermaid.min.js byte for byte from `npm pack mermaid@13.0.0` to
# src/monitor/assets/mermaid.min.js and writes THIRD_PARTY_NOTICES.txt (the package LICENSE plus the
# bundle's own leading third-party notice). Run by hand, never by cargo. Nothing from the package is run.
# Fails if the sha256 differs from the pinned value.
set -eu
VERSION=13.0.0
SHA256=bf855332d909c8a5ec994c173e012110dea009ff1fc5d562cd736a76d4971bc5
cd "$(dirname "$0")"
HERE=$(pwd)
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

(cd "$TMP" && npm pack "mermaid@$VERSION" --silent >/dev/null && tar -xzf "mermaid-$VERSION.tgz")
BUNDLE="$TMP/package/dist/mermaid.min.js"
ACTUAL=$(sha256sum "$BUNDLE" | cut -d' ' -f1)
if [ "$ACTUAL" != "$SHA256" ]; then
  echo "sha256 mismatch: expected $SHA256, got $ACTUAL" >&2
  exit 1
fi
cp "$BUNDLE" "$HERE/../src/monitor/assets/mermaid.min.js"

{
  echo "Mermaid $VERSION (MIT), vendored unchanged as crates/web/src/monitor/assets/mermaid.min.js."
  echo
  cat "$TMP/package/LICENSE"
  echo
  echo "Notices of the packages bundled into mermaid.min.js, copied from the leading comment of the bundle:"
  echo
  awk 'NR==1,/\*\//' "$BUNDLE" | sed -e '1s|^/\*!||' -e '$s|\*/$||'
} > "$HERE/THIRD_PARTY_NOTICES.txt"
echo "sha256 $ACTUAL"
