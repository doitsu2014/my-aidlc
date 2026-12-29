#!/usr/bin/env bash
# Tests check-version.sh, package.sh and smoke.sh with fake programs. Needs python3 for the fake
# web app. Run: deploy/release/test.sh
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

# passes <name> <command...>
passes() {
    local name=$1; shift
    if "$@" >"$work/out" 2>&1; then echo "ok   $name"; else echo "FAIL $name"; cat "$work/out"; failed=1; fi
}
# fails <name> <text of the error> <command...>
fails() {
    local name=$1 text=$2; shift 2
    if "$@" >"$work/out" 2>&1 || ! grep -qF -- "$text" "$work/out"; then
        echo "FAIL $name"; cat "$work/out"; failed=1
    else
        echo "ok   $name"
    fi
}

version=$("$here/check-version.sh")

# fake_programs <folder> <version> <page path that is missing, or "none">
fake_programs() {
    mkdir -p "$1"
    for name in dtech-aidlc dtech-aidlc-mcp; do
        printf '#!/bin/sh\n[ "$1" = --version ] && echo "%s %s"\n' "$name" "$2" >"$1/$name"
    done
    cat >"$1/dtech-aidlc-web" <<PY
#!/usr/bin/env python3
import http.server, sys
if sys.argv[1:] == ["--version"]:
    print("dtech-aidlc-web $2")
    sys.exit()
class Page(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        body = b'<script src="/pkg/dtech-aidlc-web.js"></script>'
        self.send_response(404 if self.path == "$3" else 200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
print("monitor: #token=0123456789abcdef", flush=True)
http.server.HTTPServer(("127.0.0.1", int(sys.argv[2])), Page).serve_forever()
PY
    chmod +x "$1"/*
}

archive_is_exact() {
    local archive
    archive=$("$here/package.sh" test-target "$work/good" "$work/dist")
    [ "$archive" = "$work/dist/dtech-aidlc-$version-test-target.tar.gz" ]
    [ "$(tar -tzf "$archive" | sort | tr '\n' ' ')" = \
        "$(printf '%s\n' LICENSE dtech-aidlc dtech-aidlc-mcp dtech-aidlc-web | sort | tr '\n' ' ')" ]
    # Plain files only: no folder, no link.
    [ "$(tar -tvzf "$archive" | grep -c '^-')" = 4 ]
    mkdir "$work/unpacked"
    tar -xzf "$archive" -C "$work/unpacked"
    cmp "$work/good/dtech-aidlc" "$work/unpacked/dtech-aidlc"
    [ -x "$work/unpacked/dtech-aidlc-web" ]
}

token_is_masked() {
    "$here/smoke.sh" "$work/no-site" "$version" >"$work/smoke.log" 2>&1 || true
    grep -q 'token=\.\.\.' "$work/smoke.log"
    [ "$(grep -c 0123456789abcdef "$work/smoke.log")" = 0 ]
}

fake_programs "$work/good" "$version" none
fake_programs "$work/old" 0.0.1 none
fake_programs "$work/no-site" "$version" /pkg/dtech-aidlc-web.wasm
fake_programs "$work/no-flag" "$version" none
printf '#!/bin/sh\ncat\n' >"$work/no-flag/dtech-aidlc-mcp"
fake_programs "$work/no-start" "$version" none
printf '#!/bin/sh\n[ "$1" = --version ] && echo "dtech-aidlc-web %s"\n' "$version" >"$work/no-start/dtech-aidlc-web"
fake_programs "$work/two" "$version" none
rm "$work/two/dtech-aidlc-mcp"

passes "tag of this version" "$here/check-version.sh" "v$version"
fails "tag of another version" "is not 'v$version'" "$here/check-version.sh" v0.0.1
fails "tag without v" "is not 'v$version'" "$here/check-version.sh" "$version"
fails "empty tag" "is not 'v$version'" "$here/check-version.sh" ""
export -f archive_is_exact token_is_masked
export here work version
passes "archive has exactly the four files" bash -euo pipefail -c archive_is_exact
fails "a program is missing from the archive" dtech-aidlc-mcp "$here/package.sh" test-target "$work/two" "$work/dist2"
passes "good programs" "$here/smoke.sh" "$work/good" "$version"
fails "old programs" "printed 'dtech-aidlc 0.0.1'" "$here/smoke.sh" "$work/old" "$version"
fails "a program without --version" "dtech-aidlc-mcp --version printed ''" "$here/smoke.sh" "$work/no-flag" "$version"
fails "web app without its site" "/pkg/dtech-aidlc-web.wasm answered: HTTP/1.1 404" "$here/smoke.sh" "$work/no-site" "$version"
fails "web app that does not start" "did not start" "$here/smoke.sh" "$work/no-start" "$version"
passes "token is not printed" bash -euo pipefail -c token_is_masked
exit "$failed"
