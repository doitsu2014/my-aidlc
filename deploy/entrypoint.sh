#!/bin/sh
# dtech-aidlc-web listens on 127.0.0.1 only and answers only `Host: 127.0.0.1:$AIDLC_PORT`.
# socat lets Docker's port mapping reach it; publish host 127.0.0.1:$AIDLC_PORT -> container 7421
# so the browser's Host and Origin still match. Extra args go to dtech-aidlc-web (--hub, --no-run).
#
# Every start makes sure a hub exists at $AIDLC_HUB_DIR (default /repos/hub; `init` is idempotent)
# and opens its board, unless the args already pick a --hub. AIDLC_HUB_DIR= (empty) turns this off.
set -eu
port="${AIDLC_PORT:-7420}"
hub_dir="${AIDLC_HUB_DIR-/repos/hub}"

case " $* " in *" --hub "*) pick=no ;; *) pick=yes ;; esac
if [ -n "$hub_dir" ]; then
    out=$(dtech-aidlc init --json --hub "$hub_dir" ${AIDLC_HUB_NAME:+--name "$AIDLC_HUB_NAME"})
    # ponytail: reads registry.name from `init --json` (pretty, 4-space indent); use jq if that output changes.
    name=$(printf '%s\n' "$out" | sed -n 's/^    "name": "\(.*\)",$/\1/p')
    [ -n "$name" ] || { echo "entrypoint: cannot read the hub name from: $out" >&2; exit 1; }
    if [ "$pick" = yes ]; then set -- --hub "$name" "$@"; fi
fi

# ponytail: socat is not supervised; if it dies the UI is unreachable until a restart.
socat TCP-LISTEN:7421,fork,reuseaddr "TCP:127.0.0.1:$port" &
exec dtech-aidlc-web --port "$port" "$@"
