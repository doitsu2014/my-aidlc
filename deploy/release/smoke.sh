#!/usr/bin/env bash
# smoke.sh <program folder> <version>: every program prints that version, and the web app serves a
# page and the files of its UI. Needs only bash and basic tools, so it also runs in a clean
# container: HTTP goes through bash's /dev/tcp, because curl is not everywhere.
set -euo pipefail
[ "$#" -eq 2 ] || { echo "usage: smoke.sh <program folder> <version>" >&2; exit 2; }
programs=$(cd "$1" && pwd)
version=$2
work=$(mktemp -d)
pid=

stop_server() {
    [ -n "$pid" ] || return 0
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    pid=
}
trap 'stop_server; rm -rf "$work"' EXIT

fail() {
    echo "smoke: $1" >&2
    # The log holds the token of the throwaway home; do not teach anyone to print tokens.
    [ ! -f "$work/log" ] || sed 's/#token=[0-9a-f]*/#token=.../' "$work/log" >&2
    exit 1
}

# get <port> <path>: the whole answer in $work/answer; false when nothing answers.
get() {
    (
        exec 3<>"/dev/tcp/127.0.0.1/$1"
        printf 'GET %s HTTP/1.1\r\nHost: 127.0.0.1:%s\r\nConnection: close\r\n\r\n' "$2" "$1" >&3
        cat <&3
    ) >"$work/answer" 2>/dev/null
}

is_ok() {
    head -n 1 "$work/answer" | LC_ALL=C grep -aq '^HTTP/1\.1 200 '
}

# Never the real home, hubs or keychain of the person who runs this.
export HOME="$work/home" DTECH_AIDLC_HOME="$work/home/hub" DTECH_AIDLC_SECRET_DIR="$work/home/secrets"
mkdir -p "$HOME"
cd "$work"

for name in dtech-aidlc dtech-aidlc-web dtech-aidlc-mcp; do
    printed=$("$programs/$name" --version </dev/null 2>&1) || fail "$name --version failed: $printed"
    [ "$printed" = "$name $version" ] || fail "$name --version printed '$printed', not '$name $version'"
done

# The app has no "any free port", so a port in use means another try.
started=
for _ in 1 2 3 4 5; do
    port=$((20000 + RANDOM % 12000))
    "$programs/dtech-aidlc-web" --port "$port" --no-run </dev/null >"$work/log" 2>&1 &
    pid=$!
    for _ in $(seq 100); do
        kill -0 "$pid" 2>/dev/null || break
        if get "$port" /; then started=yes; break 2; fi
        sleep 0.2
    done
    stop_server
done
[ -n "$started" ] || fail "the web app did not start"

is_ok || fail "/ answered: $(head -n 1 "$work/answer")"
LC_ALL=C grep -aq '/pkg/dtech-aidlc-web\.js' "$work/answer" || fail "/ is not the page of the web app"
# Missing when the program was built without the site.
for file in dtech-aidlc-web.js dtech-aidlc-web.wasm dtech-aidlc-web.css; do
    get "$port" "/pkg/$file" || fail "/pkg/$file: no answer"
    is_ok || fail "/pkg/$file answered: $(head -n 1 "$work/answer")"
done
kill -0 "$pid" 2>/dev/null || fail "the web app stopped by itself"
echo "smoke: dtech-aidlc $version works"
