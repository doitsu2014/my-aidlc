#!/usr/bin/env bash
# The data of a Docker install hangs on the service, volume and port names in compose.yaml: with
# another name, `up` starts an empty hub. Compares them with the names used since 2.42.1.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
failed=0

# has <file> <whole line>
has() {
    if grep -qxF -- "$2" "$1"; then echo "ok   $1: $2"; else echo "FAIL $1 lacks: $2"; failed=1; fi
}

has compose.yaml '  aidlc:'
has compose.yaml '      - "127.0.0.1:${AIDLC_PORT:-7420}:7421"'
has compose.yaml '      - aidlc-home:/data'
has compose.yaml '      - aidlc-user:/home/aidlc'
has compose.yaml '      - ${AIDLC_REPOS:-./repos}:/repos'
has compose.yaml '      AIDLC_PORT: ${AIDLC_PORT:-7420}'
has compose.yaml '      AIDLC_HUB_DIR: ${AIDLC_HUB_DIR-/repos/hub}'
has compose.yaml '      AIDLC_HUB_NAME: ${AIDLC_HUB_NAME:-}'
has compose.yaml '  aidlc-home:'
has compose.yaml '  aidlc-user:'
has compose.yaml '    image: doitsu2014/my-aidlc:${AIDLC_VERSION:-latest}'
has compose.build.yaml '  aidlc:'
has compose.build.yaml '      dockerfile: deploy/Dockerfile'
# Compose names the volumes after the project (the folder "deploy"); `name:` would change that.
if grep -q '^ *name:' compose.yaml compose.build.yaml; then echo "FAIL a name: key renames the volumes"; failed=1; fi
exit "$failed"
