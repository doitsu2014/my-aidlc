#!/bin/sh
# Fake `claude` for runner tests. `__DIR__` is replaced with the test's temp dir at write time.
# Each call is recorded in __DIR__/calls/<n>/ (argv NUL-separated, cwd, env), then the fake acts
# on __DIR__/fake.mode. Modes are added with the runner tests; an unknown or missing mode exits 0.
n=1
mkdir -p "__DIR__/calls"
while ! mkdir "__DIR__/calls/$n" 2>/dev/null; do n=$((n + 1)); done
call="__DIR__/calls/$n"
printf '%s\0' "$0" "$@" > "$call/argv"
pwd -P > "$call/cwd"
env > "$call/env"
# Keep this call's --settings file (the runner rewrites it per spawn).
prev=
for a in "$@"; do
  [ "$prev" = --settings ] && cp "$a" "$call/settings.json"
  prev=$a
done
# Like the real claude: a `Write(path)` deny rule is rejected at startup.
prev=
for a in "$@"; do
  if [ "$prev" = --settings ]; then
    for r in $(grep -o '"Write([^"]*)' "$a" | tr -d '"'); do
      echo "Permission deny rule (runs/settings.json): $r is not matched by file permission checks — only Edit(path) rules are. Use Edit(…) instead (Edit rules cover all file-editing tools)" >&2
      exit 1
    done
  fi
  prev=$a
done

mode=$(cat "__DIR__/fake.mode" 2>/dev/null)
# With __DIR__/fake.id: the stage from `dtech-aidlc next`, and a per-stage mode when one is set.
if [ -f "__DIR__/fake.id" ]; then
  id=$(cat "__DIR__/fake.id")
  intent="$DTECH_AIDLC_ROOT/.dtech-aidlc/intents/$id"
  stage=$(dtech-aidlc next "$id" --json | sed -n 's/^  "stage": "\([a-z]*\)",*$/\1/p' | head -n 1)
  echo "$stage" > "$call/stage"
  [ -d "$DTECH_AIDLC_ROOT/.dtech-aidlc/worktrees/$id" ] && : > "$call/had-worktrees"
  [ -f "__DIR__/fake.mode.$stage" ] && mode=$(cat "__DIR__/fake.mode.$stage")
fi
rev() { dtech-aidlc next "$id" --json | sed -n 's/^  "review_revision": "\(.*\)",*$/\1/p' | head -n 1; }

case "$mode" in
  exit1) exit 1 ;;
  probe)
    # AI Test: the answer for this --model (or `default`) from __DIR__/probe.<model>.
    m=default
    prev=
    for a in "$@"; do
      [ "$prev" = --model ] && m=$a
      prev=$a
    done
    case "$(cat "__DIR__/probe.$m" 2>/dev/null)" in
      ok) echo '{"is_error":false,"result":"OK","duration_ms":404}'; exit 0 ;;
      401) echo "API Error: 401 authentication_error" >&2; exit 1 ;;
      404) echo "API Error: 404 not_found_error model" >&2; exit 1 ;;
      *) echo "fake: no probe answer for $m" >&2; exit 1 ;;
    esac ;;
  probe-env)
    # AI Test masking (P2d AC1): the secret vars first, so they reach `detail`, then all of env.
    # stdout is valid JSON: newlines become spaces, control chars go, `\` and `"` are escaped.
    s=
    for k in GH_TOKEN ANTHROPIC_API_KEY ANTHROPIC_AUTH_TOKEN; do
      eval "v=\${$k-}"
      [ -n "$v" ] && s="$s$k=$v "
    done
    rest=$(env | tr '\n' ' ' | tr -d '\000-\037' | sed 's/\\/\\\\/g; s/"/\\"/g')
    printf '{"is_error":true,"result":"%s%s"}\n' "$s" "$rest"
    printf '%s\n' "$s" >&2
    env >&2
    exit 1 ;;
  stream)
    # Live log: stream-json events on stdout, one plain line on stderr.
    echo '{"type":"system","subtype":"init","model":"claude-fable-5-2","session_id":"s"}'
    echo '{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"Plan first."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"dtech-aidlc next"}}]},"parent_tool_use_id":null}'
    echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"stage plan"}]},"parent_tool_use_id":null}'
    echo "fake: on stderr" >&2
    echo '{"type":"result","subtype":"success","is_error":false,"num_turns":2,"duration_ms":1500}'
    exit 0 ;;
  session)
    # A session driven by the test: stdin is logged line by line to stdin.log, the files
    # __DIR__/events/0, 1, ... are printed as they appear, and closing stdin ends it.
    exec 3<&0
    { while IFS= read -r l; do printf '%s\n' "$l" >> "$call/stdin.log"; done; : > "$call/stdin.closed"; } <&3 &
    i=0
    while :; do
      if [ -f "__DIR__/events/$i" ]; then cat "__DIR__/events/$i"; i=$((i + 1)); continue; fi
      [ -e "$call/stdin.closed" ] && exit 0
      sleep 0.05
    done ;;
  auth401)
    echo "API Error: 401 authentication_error"
    exit 1 ;;
  sleep)
    # A child in the group, then wait for the test's stop file; the child goes with us.
    sleep 3600 &
    bg=$!
    echo "fake: started"
    while [ ! -e "__DIR__/stop" ]; do sleep 0.1; done
    kill "$bg"
    exit 0 ;;
  late)
    # Writes one more file when it is told to stop: its path is in __DIR__/late.path.
    trap 'echo late > "$(cat "__DIR__/late.path")"; exit 0' TERM
    echo "fake: started"
    while :; do sleep 0.1; done ;;
  stubborn)
    # Does not stop when it is told to.
    trap '' TERM
    echo "fake: started"
    while :; do sleep 0.1; done ;;
  hang)
    echo "fake: last line"
    sleep 3600 &
    wait ;;
  happy)
    # The prompt is the first line of stdin.
    IFS= read -r l && printf '%s\n' "$l" > "$call/stdin.log"
    # Write the stage artifact, report, and decide Plan..Test as the delegated reviewer.
    cp "__DIR__/artifacts/$stage.md" "$intent/$(cat "__DIR__/artifacts/$stage.name")"
    dtech-aidlc report "$id" "$stage" || exit 3
    if [ "$stage" = build ]; then
      dtech-aidlc review "$id" build plan-accept "$(rev)" || exit 4
      for wt in */; do echo "fake change" >> "$wt/FAKE.md"; done
      dtech-aidlc report "$id" build || exit 5
    fi
    case "$stage" in
      plan|design|build|test) dtech-aidlc review "$id" "$stage" approve "$(rev)" ;;
      deploy) gh pr create --title x --body y ;;
    esac
    exit 0 ;;
  repos-change)
    echo "add c: needed for the change" > "$intent/repos-change.md"
    exit 0 ;;
  *) exit 0 ;;
esac
