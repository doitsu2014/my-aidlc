#!/usr/bin/env bash
# test-terminal.sh <image>: Terminal view in the container, with the settings of compose.yaml. What a
# person types there knows the hub and the tools of the image, sees only the variables that the
# security chapter lists, and writes files as `aidlc`. Needs docker, curl and python3.
set -euo pipefail
[ "$#" -eq 1 ] || { echo "usage: test-terminal.sh <image>" >&2; exit 2; }
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
port=7498
page=api/assistant/terminal
tag=doitsu2014/my-aidlc:terminal-test
# Not the project "deploy", which every checkout shares: the clean-up deletes its data.
export COMPOSE_PROJECT_NAME=aidlc-terminal-test
unset "${!AIDLC_@}"

stop() { echo "test-terminal: $1" >&2; exit 1; }

mine="label=com.docker.compose.project=$COMPOSE_PROJECT_NAME"
[ -z "$(docker ps -aq --filter "$mine")$(docker volume ls -q --filter "$mine")" ] ||
    stop "the project $COMPOSE_PROJECT_NAME is here already"
[ -z "$(docker image ls -q "$tag")" ] || stop "the image $tag is here already"
docker image inspect "$1" >/dev/null || stop "there is no image $1"

work=$(mktemp -d)
clean_up() {
    cd "$work"
    docker compose -f deploy/compose.yaml down --volumes >/dev/null 2>&1 || true
    docker image rm "$tag" >/dev/null 2>&1 || true
    cd /
    # The hub in the container writes there as another user.
    sudo rm -rf "$work"
}
trap clean_up EXIT
mkdir -p "$work/deploy/repos"
chmod 777 "$work/deploy/repos"
cp "$root/deploy/compose.yaml" "$work/deploy/"
printf 'AIDLC_PORT=%s\nAIDLC_VERSION=%s\n' "$port" "${tag#*:}" >"$work/deploy/.env"
cd "$work"

compose() { docker compose -f deploy/compose.yaml "$@"; }
in_container() { compose exec -T aidlc "$@"; }

fail() {
    echo "FAIL $1" >&2
    compose logs 2>&1 | sed 's/#token=[0-9a-f]*/#token=.../' >&2
    exit 1
}

# ask <method> <path> [body]: prints the status; the answer is in the file `answer`.
ask() {
    curl -sS --max-time 20 -o answer -w '%{http_code}' -X "$1" "http://127.0.0.1:$port/$2" \
        -H "Authorization: Bearer $token" \
        ${3:+-H "Origin: http://127.0.0.1:$port" -H 'Content-Type: application/json' --data "$3"}
}

# expect <status> <method> <path> [body]
expect() {
    local status
    status=$(ask "${@:2}")
    [ "$status" = "$1" ] || fail "$2 /$3 answers $status and not $1: $(cat answer)"
}

# answer_is <Python expression with v>: whether it is true for the JSON of the last answer.
answer_is() { python3 -c 'import json, sys; v = json.load(open("answer")); sys.exit(not eval(sys.argv[1]))' "$1"; }

# type_line <command>: as a person enters it in Terminal view.
type_line() {
    expect 200 POST $page/input "$(python3 -c 'import json, sys; print(json.dumps({"text": sys.argv[1] + "\r"}))' "$1")"
}

docker tag "$1" "$tag"
compose up -d
for _ in $(seq 300); do
    if curl -fsS -o /dev/null "http://127.0.0.1:$port/" 2>/dev/null; then break; fi
    sleep 0.2
done
token=$(in_container cat /data/token) || fail "no token"

# 1. Off until someone turns it on at the machine.
expect 200 GET $page
answer_is 'v["state"] == "off" and v["on"] is False' || fail "Terminal view is not off: $(cat answer)"
expect 403 POST $page/open '{"cols":120,"rows":40}'
expect 403 PUT $page '{"on":true}'
in_container dtech-aidlc terminal on
expect 200 POST $page/open '{"cols":120,"rows":40}'
echo "ok   Terminal view opens only after: dtech-aidlc terminal on"

# 2. What a person does there. Each command leaves its output and its exit code.
type_line 'mkdir /tmp/seen; cd /repos/hub'
type_line 'run() { n=$1; shift; "$@" >/tmp/seen/$n 2>&1; echo $? >/tmp/seen/$n.exit; }'
type_line 'run monitor dtech-aidlc monitor --repo hub'
type_line 'run task dtech-aidlc task new "From the terminal"'
type_line 'run cargo cargo --version'
type_line 'run claude claude --version'
type_line 'run env env -0'
type_line 'run file touch made-here'
type_line 'echo shown-$((40 + 2)); touch /tmp/seen/done'
for _ in $(seq 300); do
    if in_container test -e /tmp/seen/done; then break; fi
    sleep 0.2
done
in_container test -e /tmp/seen/done || fail "the commands did not end"
for name in monitor task cargo claude env file; do
    [ "$(in_container cat /tmp/seen/$name.exit)" = 0 ] || fail "$name: $(in_container cat /tmp/seen/$name)"
done
echo "ok   monitor knows the hub; task new, $(in_container cat /tmp/seen/cargo) and Claude Code $(in_container cat /tmp/seen/claude) work"

expect 200 GET api/tasks
answer_is '"From the terminal" in json.dumps(v)' || fail "the board has no such task: $(cat answer)"
echo "ok   the new task is on the board"

[ "$(in_container stat -c %U /repos/hub/made-here)" = aidlc ] || fail "the new file does not belong to aidlc"
echo "ok   a new file belongs to aidlc"

# 3. The variables. The shell itself adds the last line.
in_container cat /tmp/seen/env | python3 -c '
import sys
names = {v.split("=", 1)[0] for v in sys.stdin.read().split("\0") if v}
listed = {"HOME", "PATH", "TERM", "DTECH_AIDLC_HOME", "DTECH_AIDLC_SECRET_DIR", "CARGO_HOME",
          "RUSTUP_HOME", "DTECH_AIDLC_ASSISTANT_SOCKET"}
by_the_shell = {"PWD", "OLDPWD", "SHLVL", "_"}
missing, others = listed - names, names - listed - by_the_shell
if missing or others:
    sys.exit(f"missing: {sorted(missing)}, not listed: {sorted(others)}")
' || fail "the shell has other variables"
echo "ok   the shell has the listed variables and no others of the hub"

# 4. The output reaches the page. The stream has no end, so curl stops it.
curl -sS --max-time 3 "http://127.0.0.1:$port/$page/stream?from=0" -H "Authorization: Bearer $token" >stream || true
python3 -c '
import base64, sys
event, shown = None, b""
for line in open("stream", encoding="utf-8"):
    if line.startswith("event: "):
        event = line[7:].strip()
    elif line.startswith("data: ") and event == "output":
        shown += base64.b64decode(line[6:])
sys.exit(b"shown-42" not in shown)
' || fail "the stream does not show the output"
echo "ok   the output stream shows what the commands print"

# 5. Turned off on the page: the terminal is gone.
expect 200 PUT $page '{"on":false}'
expect 403 POST $page/input '{"text":"x"}'
in_container dtech-aidlc terminal status
echo "ok   Terminal view can be turned off on the page"
