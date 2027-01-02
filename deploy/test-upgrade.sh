#!/usr/bin/env bash
# test-upgrade.sh <old image> <old commit or tag> <new image>: the manual upgrade of a Docker install
# (AC19). A hub of the old image, started as its own version says, gets data. The upgrade that
# deploy/README.md describes fails while the new version is not published, and then keeps the data.
# `doitsu2014/my-aidlc` must come from a registry on this machine: Docker's `registry-mirrors` has
# http://localhost:5000, so nothing is pushed outside. Needs docker, curl, git and python3.
set -euo pipefail
[ "$#" -eq 3 ] || { echo "usage: test-upgrade.sh <old image> <old commit or tag> <new image>" >&2; exit 2; }
old=$1 old_source=$2 new=$3
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
image=doitsu2014/my-aidlc
registry=http://localhost:5000
port=7499
version=$("$root/deploy/release/check-version.sh")
# The names of this test, the same before and after the upgrade. Without the first, all checkouts
# share the project "deploy", and the clean-up would delete the data of a real hub.
export COMPOSE_PROJECT_NAME=aidlc-upgrade-test
unset "${!AIDLC_@}"

# ---- Checks. Nothing is removed before all of them passed. ----

stop() { echo "test-upgrade: $1" >&2; exit 1; }

grep -q "$registry" <<< "$(docker info --format '{{.RegistryConfig.Mirrors}}')" ||
    stop "Docker has no mirror $registry: this would ask the public registry"
curl -fsS -o /dev/null "$registry/v2/" || stop "no registry answers at $registry"
mine="label=com.docker.compose.project=$COMPOSE_PROJECT_NAME"
[ -z "$(docker ps -aq --filter "$mine")$(docker volume ls -q --filter "$mine")" ] ||
    stop "the project $COMPOSE_PROJECT_NAME is here already"
[ -z "$(docker image ls -q dtech-aidlc:latest)" ] || stop "the image dtech-aidlc:latest is here already"
for name in "$old" "$new"; do
    docker image inspect "$name" >/dev/null || stop "there is no image $name"
done

# is_free <version>: neither in the registry nor stored here. After a run its version is published.
is_free() {
    local status
    status=$(curl -sS -o /dev/null -w '%{http_code}' "$registry/v2/$image/manifests/$1" \
        -H 'Accept: application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json')
    [ "$status" = 404 ] && [ -z "$(docker image ls -q "$image:$1")$(docker image ls -q "localhost:5000/$image:$1")" ]
}
next=
for patch in $(seq 0 99); do
    if is_free "99.0.$patch"; then next=99.0.$patch; break; fi
done
[ -n "$next" ] || stop "every version from 99.0.0 to 99.0.99 is taken"

# ---- The test, in a folder of its own ----

work=$(mktemp -d)
clean_up() {
    cd "$work"
    docker compose -f deploy/compose.yaml down --volumes >/dev/null 2>&1 || true
    docker image rm dtech-aidlc:latest "$image:$next" "localhost:5000/$image:$next" >/dev/null 2>&1 || true
    cd /
    # The hub in the container writes there as another user.
    sudo rm -rf "$work"
}
trap clean_up EXIT
mkdir -p "$work/deploy/repos"
chmod 777 "$work/deploy/repos"
cd "$work"

compose() { docker compose -f deploy/compose.yaml "$@"; }

fail() {
    echo "FAIL $1" >&2
    compose logs 2>&1 | sed 's/#token=[0-9a-f]*/#token=.../' >&2
    exit 1
}

wait_for_page() {
    for _ in $(seq 300); do
        if curl -fsS -o /dev/null "http://127.0.0.1:$port/" 2>/dev/null; then
            token=$(compose exec -T aidlc cat /data/token)
            return
        fi
        sleep 0.2
    done
    fail "no page"
}

# api <path> [body]: the JSON answer of the hub. An error status is a failure.
api() {
    curl -fsS --max-time 20 "http://127.0.0.1:$port/api/$1" -H "Authorization: Bearer $token" \
        ${2:+-H "Origin: http://127.0.0.1:$port" -H 'Content-Type: application/json' --data "$2"}
}

# check_json <Python expression with v>: whether it is true for the JSON on standard input.
check_json() { python3 -c 'import json, sys; v = json.load(sys.stdin); sys.exit(not eval(sys.argv[1]))' "$1"; }

# wait_until <what> <path> <Python expression with v>
wait_until() {
    for _ in $(seq 120); do
        if api "$2" | check_json "$3"; then return; fi
        sleep 0.5
    done
    fail "after 60 s: $1"
}

# save <folder>: what the hub keeps, one file for each page.
save() {
    mkdir "$1"
    local page
    for page in tasks tasks/t-0001 intents settings/general settings/workflow "assistant?chat=$chat"; do
        api "$page" >"$1/${page//[^a-z0-9-]/_}.json" || fail "/api/$page does not answer"
    done
}

# compare <old folder> <new folder>: each old value is still there; new fields are allowed.
# `checked_at` is when the hub asked, not data. The same rule as `lost()` in old-version.mjs.
compare() {
    python3 - "$1" "$2" <<'PY'
import json, pathlib, sys

def lost(was, now, at):
    if isinstance(was, list):
        if not isinstance(now, list) or len(now) != len(was):
            return [f"{at}: {json.dumps(was)} is now {json.dumps(now)}"]
        return [d for i, v in enumerate(was) for d in lost(v, now[i], f"{at}/{i}")]
    if isinstance(was, dict):
        have = now if isinstance(now, dict) else {}
        return [d for k, v in was.items() if k != "checked_at" for d in lost(v, have.get(k), f"{at}/{k}")]
    return [] if was == now else [f"{at}: {json.dumps(was)} is now {json.dumps(now)}"]

old, new = map(pathlib.Path, sys.argv[1:])
files = sorted(old.iterdir())
differs = [d for f in files for d in lost(json.loads(f.read_text()), json.loads((new / f.name).read_text()), f.stem)]
for line in differs:
    print(line)
sys.exit(bool(differs) or not files)
PY
}

# 1. The old version, as its own documents start it.
docker tag "$old" dtech-aidlc:latest
git -C "$root" show "$old_source:deploy/compose.yaml" >deploy/compose.yaml
echo "AIDLC_PORT=$port" >deploy/.env
compose up -d --no-build
wait_for_page

# 2. Its data.
hub=(compose exec -T -w /repos/hub aidlc dtech-aidlc)
"${hub[@]}" task new "Export report" --description "As CSV" >/dev/null
"${hub[@]}" start "Export it" --task t-0001 >/dev/null
"${hub[@]}" settings general --name Payments >/dev/null
# Nobody is signed in to Claude here: the reply fails, and the chat stays.
chat=$(api assistant/messages '{"text":"What is left?"}' | python3 -c 'import json, sys; print(json.load(sys.stdin)["chat"])')
wait_until "the reply has not ended" "assistant?chat=$chat" 'v["busy"] is None'
# Before that, the state of the intent changes by itself.
wait_until "the runner is not done with the intent" tasks/t-0001 \
    'v["intents_detail"] and all(i["runner"] not in (None, "queued", "running") for i in v["intents_detail"])'
save before
grep -q "Export it" before/intents.json && grep -q "What is left?" before/assistant*.json && grep -q Payments before/settings_general.json ||
    fail "the hub has no data"
container=$(compose ps -q aidlc)
echo "ok   the hub of $old_source has a task, an intent, a chat and a changed setting"

# 3. The documented upgrade, too early.
cp "$root/deploy/compose.yaml" deploy/compose.yaml
echo "AIDLC_VERSION=$next" >>deploy/.env
if said=$(docker compose -f deploy/compose.yaml up -d 2>&1); then fail "the upgrade to $next works before it is published"; fi
echo "$said"
[ "$(compose ps -q aidlc)" = "$container" ] || fail "the old container is gone"
wait_for_page
save during
compare before during || fail "the failed upgrade changed the data"
echo "ok   without a published $next the upgrade fails, and the old container still serves"

# 4. The same command after the release.
docker tag "$new" "localhost:5000/$image:$next"
docker push -q "localhost:5000/$image:$next" >/dev/null
docker compose -f deploy/compose.yaml up -d
wait_for_page
[ "$(compose ps -q aidlc)" != "$container" ] || fail "the old container still runs"
grep -q "id=\"app-version\"[^>]*>v$version<" <<< "$(curl -fsS "http://127.0.0.1:$port/board")" || fail "the sidebar does not say v$version"
save after
compare before after || fail "the upgrade changed the data"
api assistant | check_json 'v["chats"]' || fail "the Assistant does not answer"
api assistant/terminal | check_json 'v["state"] == "off"' || fail "Terminal view is not off"
# The chat is from before Terminal view: it can be read, as compared above, and not continued.
status=$(curl -sS --max-time 20 -o refused -w '%{http_code}' "http://127.0.0.1:$port/api/assistant/messages" \
    -H "Authorization: Bearer $token" -H "Origin: http://127.0.0.1:$port" -H 'Content-Type: application/json' \
    --data "{\"text\":\"And now?\",\"chat\":\"$chat\"}")
[ "$status" = 409 ] && check_json 'v["error"] == "read_only"' <refused || fail "a message to the old chat: $status $(cat refused)"
echo "ok   the upgrade from $old_source shows v$version and keeps the data; the old chat is read-only"
