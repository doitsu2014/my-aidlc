#!/usr/bin/env bash
# crash-helper.sh: AC35 on a machine that is thrown away afterwards. Sets a crash helper that writes a
# file outside the sandbox, shows that it does so for a plain crash, and runs the contract test
# `crash_helper_writes_nothing`, which finds the file's path in CRASH_FILE. Never on a machine of a
# person: `core_pattern` is one setting for the whole kernel.
set -euo pipefail
[ "${CI:-}" = true ] || { echo "crash-helper.sh changes the kernel: only in CI" >&2; exit 2; }
cd "$(dirname "${BASH_SOURCE[0]}")/../../.."
work=$(mktemp -d /var/tmp/aidlc-h-crash-XXXXXX)
was=$(cat /proc/sys/kernel/core_pattern)
trap 'echo "$was" | sudo tee /proc/sys/kernel/core_pattern >/dev/null; sudo rm -rf "$work"' EXIT
export CRASH_FILE=$work/crashed

printf '#!/bin/sh\ncat >/dev/null\necho "$1" >>%s\n' "$CRASH_FILE" >"$work/helper"
chmod +x "$work/helper"
echo "|$work/helper %p" | sudo tee /proc/sys/kernel/core_pattern >/dev/null

# The helper of a pipe pattern runs whatever the limit is, unless that is 1: the limit of the sandbox.
bash -c 'kill -SEGV $$' || true
for _ in $(seq 50); do [ -s "$CRASH_FILE" ] && break; sleep 0.1; done
[ -s "$CRASH_FILE" ] || { echo "FAIL the helper does not run for a plain crash, so the test would prove nothing" >&2; exit 1; }
sudo rm "$CRASH_FILE"

said=$(cargo test --locked -p dtech-aidlc-web --test host_attack crash_helper_writes_nothing -- --ignored 2>&1) || { echo "$said"; exit 1; }
echo "$said"
# A filter that matches no test is a success for cargo.
grep -q 'test crash_helper_writes_nothing \.\.\. ok' <<<"$said" || { echo "FAIL there is no test crash_helper_writes_nothing" >&2; exit 1; }
[ ! -e "$CRASH_FILE" ] || { echo "FAIL a crash in the sandbox started the helper" >&2; exit 1; }
