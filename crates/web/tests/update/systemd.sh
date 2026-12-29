#!/usr/bin/env bash
# systemd.sh <old programs> <release folder>: an update of the hub as a systemd service with
# Restart=on-failure (AC21, AC23). The release comes from build-next.sh; the old programs are a debug
# build of this source, which may ask a release server on 127.0.0.1. Needs sudo, curl and python3.
set -euo pipefail
[ "$#" -eq 2 ] || { echo "usage: systemd.sh <old programs> <release folder>" >&2; exit 2; }
old=$(cd "$1" && pwd)
release=$(cd "$2" && pwd)
next=99.0.0
work=$(mktemp -d /var/tmp/aidlc-h-systemd-XXXXXX)
unit=aidlc-update-test-$$
source=

stop() { sudo systemctl stop "$unit" 2>/dev/null || true; sudo systemctl reset-failed "$unit" 2>/dev/null || true; }
trap 'stop; [ -z "$source" ] || kill "$source"; rm -rf "$work"' EXIT

fail() {
    echo "FAIL $1" >&2
    # The log holds the token of the throwaway home.
    [ ! -f "$work/case/log" ] || sed 's/#token=[0-9a-f]*/#token=.../' "$work/case/log" >&2
    exit 1
}

main_pid() { systemctl show -p MainPID --value "$unit"; }

# ask <method> <path> [body]
ask() {
    curl -sS --max-time 20 -X "$1" "http://127.0.0.1:$port$2" -H "Authorization: Bearer $(cat "$home/token")" \
        ${3:+-H "Origin: http://127.0.0.1:$port" -H 'Content-Type: application/json' --data "$3"}
}

# until_is <what> <python expression of v>: waits until GET /api/update fits.
until_is() {
    for _ in $(seq 600); do
        if ask GET /api/update 2>/dev/null | python3 -c "import json,sys; v=json.load(sys.stdin); sys.exit(not ($2))" 2>/dev/null; then return; fi
        sleep 0.2
    done
    fail "$1: $(ask GET /api/update || true)"
}

data() { for page in tasks tasks/t-0001 intents settings/general settings/workflow assistant; do ask GET "/api/$page"; echo; done; }

# The release server is a folder: /latest and /download/v<version>/<file>.
site=$work/site
mkdir -p "$site/download"
cp -r "$release" "$site/download/v$next"
python3 - "$next" "$release" >"$site/latest" <<'PY'
import json, os, sys
print(json.dumps({"tag_name": "v" + sys.argv[1], "assets": [{"name": n} for n in sorted(os.listdir(sys.argv[2]))]}))
PY
source_port=$((20000 + RANDOM % 10000))
python3 -m http.server --bind 127.0.0.1 --directory "$site" "$source_port" >/dev/null 2>&1 &
source=$!

# start <what the next version does before it serves>
start() {
    stop
    rm -rf "$work/case"
    mkdir -p "$work/case/bin" "$work/case/user"
    home=$work/case/home
    port=$((30000 + RANDOM % 10000))
    cp "$old"/{dtech-aidlc,dtech-aidlc-mcp,dtech-aidlc-web} "$work/case/bin/"
    was=$("$work/case/bin/dtech-aidlc-web" --version)
    export DTECH_AIDLC_HOME=$home DTECH_AIDLC_FAKE_KEYCHAIN=$work/case/keychain
    "$work/case/bin/dtech-aidlc" init --hub "$work/case/hub" >/dev/null
    (
        cd "$work/case/hub"
        "$work/case/bin/dtech-aidlc" task new "Export report" --description "As CSV"
        "$work/case/bin/dtech-aidlc" start "Export it" --task t-0001
        "$work/case/bin/dtech-aidlc" settings general --name Payments
    ) >/dev/null
    sudo systemd-run --quiet --unit "$unit" --uid "$(id -u)" --gid "$(id -g)" \
        -p Restart=on-failure -p RestartSec=1 -p "StandardError=append:$work/case/log" \
        -E "HOME=$work/case/user" -E "DTECH_AIDLC_HOME=$home" -E "DTECH_AIDLC_FAKE_KEYCHAIN=$DTECH_AIDLC_FAKE_KEYCHAIN" \
        -E DTECH_AIDLC_CLAUDE=/nonexistent/claude -E DTECH_AIDLC_GH=/nonexistent/gh \
        -E "DTECH_AIDLC_UPDATE_SOURCE=http://127.0.0.1:$source_port" -E "UPDATE_TEST_BREAK=$1" \
        "$work/case/bin/dtech-aidlc-web" --port "$port" --no-run
    until_is "the check" 'v["news"] == "available" and v["kind"] == "direct"'
    pid=$(main_pid)
    before=$(data)
    grep -q "Export report" <<<"$before" || fail "the hub has no data"
    [ "$(ask POST /api/update/install "{\"version\":\"$next\"}")" = '{"ok":true}' ] || fail "Update was refused"
}

same_data() { [ "$(data)" = "$before" ] || fail "$1: the data differs"; }

start ""
until_is "the new version" "v['running'] == '$next' and v['update']['state'] == 'done'"
[ "$(main_pid)" = "$pid" ] || fail "systemd has another process"
[ "$(systemctl show -p NRestarts --value "$unit")" = 0 ] || fail "systemd restarted the service"
[ "$("$work/case/bin/dtech-aidlc" --version)" = "dtech-aidlc $next" ] || fail "the CLI is not new"
same_data "updated"
echo "ok   updated in the same process, without a restart by systemd"

start error
until_is "the way back" "v['update'] and v['update']['state'] == 'failed'"
[ "$(main_pid)" = "$pid" ] || fail "systemd has another process"
[ "$("$work/case/bin/dtech-aidlc-web" --version)" = "$was" ] || fail "the old program is not back"
same_data "after an error"
echo "ok   a new version that ends goes back in the same process"

start kill
until_is "the way back" "v['update'] and v['update']['state'] == 'failed'"
[ "$(systemctl show -p NRestarts --value "$unit")" = 1 ] || fail "systemd did not restart the service once"
[ "$("$work/case/bin/dtech-aidlc-web" --version)" = "$was" ] || fail "the old program is not back"
same_data "after a kill"
echo "ok   a new version that is killed goes back at the restart by systemd"
