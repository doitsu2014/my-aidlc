#!/bin/sh
# Vendors @xterm/xterm 6.0.0 and @xterm/addon-fit 0.11.0: copies their built files byte for byte from
# `npm pack` to src/monitor/assets/ and writes THIRD_PARTY_NOTICES.txt. Run by hand, never by cargo.
# Nothing from the packages is run. Fails if a sha256 differs from the pinned value.
set -eu
XTERM=6.0.0
FIT=0.11.0
XTERM_JS_SHA256=14903579ff54664cd72f8e8699e6961a6272c21863ec1c3b118cdc8af5d4a972
XTERM_CSS_SHA256=854a7c0fb70e8b1a083c16797ab827299fb18744f5ad34f227b48337e33293c6
FIT_JS_SHA256=ba3ea256ce0620a0992a197d6c9baea64823fc93d8da07a9e366ca9943c18527
cd "$(dirname "$0")"
HERE=$(pwd)
ASSETS="$HERE/../src/monitor/assets"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

# unpack <package> <version> <archive name>: into a new folder of its own.
unpack() {
  mkdir "$TMP/$3"
  (cd "$TMP/$3" && npm pack "$1@$2" --silent >/dev/null && tar -xzf "$3-$2.tgz")
}

# check <file> <sha256>
check() {
  ACTUAL=$(sha256sum "$1" | cut -d' ' -f1)
  if [ "$ACTUAL" != "$2" ]; then
    echo "sha256 mismatch of $1: expected $2, got $ACTUAL" >&2
    exit 1
  fi
}

unpack @xterm/xterm "$XTERM" xterm-xterm
unpack @xterm/addon-fit "$FIT" xterm-addon-fit
CORE="$TMP/xterm-xterm/package"
ADDON="$TMP/xterm-addon-fit/package"
check "$CORE/lib/xterm.js" "$XTERM_JS_SHA256"
check "$CORE/css/xterm.css" "$XTERM_CSS_SHA256"
check "$ADDON/lib/addon-fit.js" "$FIT_JS_SHA256"
cp "$CORE/lib/xterm.js" "$ASSETS/xterm.js"
cp "$CORE/css/xterm.css" "$ASSETS/xterm.css"
cp "$ADDON/lib/addon-fit.js" "$ASSETS/xterm-fit.js"

{
  echo "@xterm/xterm $XTERM (MIT), vendored unchanged as xterm.js and xterm.css in crates/web/src/monitor/assets."
  echo
  cat "$CORE/LICENSE"
  echo
  echo "xterm.js contains code of Visual Studio Code, Copyright (c) Microsoft Corporation, under the same MIT terms."
  echo
  echo "@xterm/addon-fit $FIT (MIT), vendored unchanged as xterm-fit.js in the same folder."
  echo
  cat "$ADDON/LICENSE"
} > "$HERE/THIRD_PARTY_NOTICES.txt"
echo "xterm.js, xterm.css and xterm-fit.js match their sha256"
