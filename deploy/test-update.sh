#!/usr/bin/env bash
# test-update.sh <old image> <new image>: the update of a Docker install (AC19, AC25). The hub of the
# old image gets data and is then updated with the documented command to 99.0.0-a, the new image. The
# page of that hub shows the command to 99.0.0, and this script runs exactly that text.
# `doitsu2014/my-aidlc` must come from a registry on this machine: Docker's `registry-mirrors` has
# http://localhost:5000, so nothing is pushed or changed outside. Needs docker, curl and python3.
set -euo pipefail
[ "$#" -eq 2 ] || { echo "usage: test-update.sh <old image> <new image>" >&2; exit 2; }
old=$1
new=$2
cd "$(dirname "${BASH_SOURCE[0]}")/.."
image=doitsu2014/my-aidlc
next=99.0.0
port=7499
compose=(docker compose -f deploy/compose.yaml)
work=$(mktemp -d)
mkdir "$work/my repos"
chmod 777 "$work/my repos"
trap '"${compose[@]}" down --volumes >/dev/null 2>&1 || true; sudo rm -rf "$work"' EXIT

docker info --format '{{.RegistryConfig.Mirrors}}' | grep -q 'http://localhost:5000' ||
    { echo "Docker has no mirror http://localhost:5000: this would ask the public registry" >&2; exit 1; }
[ -z "$("${compose[@]}" ps -aq)" ] || { echo "a hub of this checkout is here already" >&2; exit 1; }

fail() {
    echo "FAIL $1" >&2
    "${compose[@]}" logs 2>&1 | sed 's/#token=[0-9a-f]*/#token=.../' >&2
    exit 1
}

# publish <image> <version>: into the local registry only. A label makes each version another image.
publish() {
    printf 'FROM %s\nLABEL test.version=%s\n' "$1" "$2" | docker build -q -t "localhost:5000/$image:$2" - >/dev/null
    docker push -q "localhost:5000/$image:$2" >/dev/null
}

served() { docker inspect -f '{{index .Config.Labels "test.version"}}' "$("${compose[@]}" ps -q aidlc)"; }

# ask <method> <path> [body]: the answer, then its status on a line of its own.
ask() {
    curl -sS --max-time 20 -w '\n%{http_code}\n' -X "$1" "http://127.0.0.1:$port$2" -H "Authorization: Bearer $token" \
        ${3:+-H "Origin: http://127.0.0.1:$port" -H 'Content-Type: application/json' --data "$3"}
}

wait_for_page() {
    for _ in $(seq 300); do
        if curl -fsS -o /dev/null "http://127.0.0.1:$port/" 2>/dev/null; then
            token=$("${compose[@]}" exec -T aidlc cat /data/token)
            return
        fi
        sleep 0.2
    done
    fail "no page"
}

# data: what the hub keeps, as readable JSON. One key is left out: `machine` of `/api/assistant` is
# the name of the computer, not stored data, and new in 2.43.0.
data() {
    local page
    for page in tasks tasks/t-0001 intents settings/general settings/workflow "assistant?chat=$chat"; do
        ask GET "/api/$page" | python3 -c '
import json, sys
page = sys.argv[1]
body, status = sys.stdin.read().rstrip("\n").rsplit("\n", 1)
if status != "200":
    sys.exit(f"{page}: status {status}")
value = json.loads(body)
if page.startswith("assistant?"):
    value.pop("machine", None)
print("#", page)
print(json.dumps(value, indent=1, ensure_ascii=False))' "$page"
    done
}

# wait_for_the_runner: until it has taken the intent of the task and is done with it. Before that,
# the state of the intent changes by itself.
wait_for_the_runner() {
    for _ in $(seq 60); do
        ask GET /api/tasks/t-0001 >"$work/task"
        if python3 -c '
import json, sys
states = [i["runner"] for i in json.loads(open(sys.argv[1]).readline())["intents_detail"]]
sys.exit(not states or any(s in (None, "queued", "running") for s in states))' "$work/task"; then return; fi
        sleep 1
    done
    fail "an intent is still queued or running after 60 s"
}

# same_data <what happened>: compares with $work/before.
same_data() {
    data >"$work/after"
    diff "$work/before" "$work/after" >&2 || fail "$1 changed the data"
}

# offer: writes the answer of a check that found $next, because a release build asks only GitHub.
offer() {
    for _ in $(seq 300); do
        if ask GET /api/update | head -n 1 | python3 -c 'import json,sys; v=json.load(sys.stdin); sys.exit(v["checking"] or not v["checked_at"])'; then break; fi
        sleep 0.2
    done
    docker run --rm --user 10001 -v deploy_aidlc-home:/data python:3-slim python3 -c '
import json, sqlite3, sys
files = ["SHA256SUMS", f"dtech-aidlc-{sys.argv[1]}-x86_64-unknown-linux-musl.tar.gz"]
c = sqlite3.connect("/data/dtech-aidlc.db", timeout=10)
c.execute("INSERT OR REPLACE INTO app(key, value) VALUES(?, ?)", ("update_check",
    json.dumps({"at_ms": 1, "good_at_ms": 1, "error": None, "latest": {"version": sys.argv[1], "files": files}})))
c.commit()' "$next"
}

# shown <key>: a text of the Docker part of the page.
shown() { ask GET /api/update | head -n 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["docker"][sys.argv[1]])' "$1"; }

# case_of <hub folder> <hub name>
case_of() {
    local dir=$1 name=$2 repos="$work/my repos" command lookup
    "${compose[@]}" down --volumes >/dev/null 2>&1 || true
    AIDLC_PORT=$port AIDLC_HUB_DIR=$dir AIDLC_HUB_NAME=$name AIDLC_REPOS=$repos AIDLC_VERSION=0.0.1 \
        "${compose[@]}" up -d --pull always
    wait_for_page
    [ "$(served)" = 0.0.1 ] || fail "the old image does not run"
    if [ -n "$dir" ]; then
        "${compose[@]}" exec -T -w "$dir" aidlc sh -c 'dtech-aidlc task new "Export report" --description "As CSV" && dtech-aidlc start "Export it" --task t-0001' >/dev/null
        # Nobody is signed in to Claude here: the reply fails and the chat stays.
        chat=$(ask POST /api/assistant/messages '{"text":"What is left?"}' | head -n 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["chat"])')
        for _ in $(seq 300); do
            if ask GET /api/assistant | head -n 1 | python3 -c 'import json,sys; sys.exit(json.load(sys.stdin)["busy"] is not None)'; then break; fi
            sleep 0.2
        done
        wait_for_the_runner
        data >"$work/before"
        grep -q "Export report" "$work/before" && grep -q "What is left?" "$work/before" || fail "the hub has no data"
    fi

    # The first upgrade, by the documented command with the same values.
    AIDLC_PORT=$port AIDLC_HUB_DIR=$dir AIDLC_HUB_NAME=$name AIDLC_REPOS=$repos AIDLC_VERSION=99.0.0-a \
        "${compose[@]}" up -d --pull always
    wait_for_page
    [ "$(served)" = 99.0.0-a ] || fail "the new image does not run"
    [ -z "$dir" ] || same_data "the first upgrade"
    echo "ok   '$dir' '$name': the first upgrade keeps tasks, intents, chats and settings"

    offer
    command=$(shown command)
    echo "     $command"
    [ "$(ask POST /api/update/install "{\"version\":\"$next\"}" | tail -n 1)" = 409 ] || fail "the install route does not refuse"
    lookup=$(shown lookup)
    [ "$(bash -c "$lookup" | sed -n 's|^\(.*\) -> /repos$|\1|p')" = "$repos" ] || fail "the look-up command does not name the folder"
    env -u AIDLC_PORT -u AIDLC_HUB_DIR -u AIDLC_HUB_NAME AIDLC_REPOS="$repos" bash -c "$command"
    wait_for_page
    [ "$(served)" = "$next" ] || fail "the command did not start $next"
    [ -z "$dir" ] || same_data "the update"
    [ "$("${compose[@]}" exec -T aidlc sh -c 'printf "%s|%s|%s" "$AIDLC_PORT" "$AIDLC_HUB_DIR" "$AIDLC_HUB_NAME"')" = "$port|$dir|$name" ] ||
        fail "the container has other values"
    [ "$(bash -c "$lookup" | sed -n 's|^\(.*\) -> /repos$|\1|p')" = "$repos" ] || fail "/repos is another folder"
    echo "ok   '$dir' '$name': the shown command starts $next with the same values and data"
}

publish "$old" 0.0.1
publish "$new" 99.0.0-a
publish "$new" "$next"
case_of "/repos/my hub" "Team's hub"
case_of "" ""
