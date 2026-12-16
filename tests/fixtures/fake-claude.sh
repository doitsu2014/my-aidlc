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

mode=$(cat "__DIR__/fake.mode" 2>/dev/null)
case "$mode" in
  exit1) exit 1 ;;
  sleep)
    # A child in the group, then wait for the test's stop file; the child goes with us.
    sleep 3600 &
    bg=$!
    echo "fake: started"
    while [ ! -e "__DIR__/stop" ]; do sleep 0.1; done
    kill "$bg"
    exit 0 ;;
  hang)
    echo "fake: last line"
    sleep 3600 &
    wait ;;
  *) exit 0 ;;
esac
