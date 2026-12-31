#!/usr/bin/env bash
# old-coreutils.sh: AC37 with the tools of Ubuntu 26.04 as first released. Runs the contract tests
# `host_tools` in a container of ubuntu:26.04 with rust-coreutils 0.8.0, on the kernel of this machine.
# Needs docker, python3 and Linux 6.4 or newer: older kernels lack a call that this version makes.
set -euo pipefail
readonly TOOLS_VERSION=0.8.0-0ubuntu3
readonly IMAGE=aidlc-old-coreutils

fail() { echo "FAIL $1" >&2; exit 1; }

# check_kernel <release>: whether it is 6.4 or newer.
check_kernel() {
    local major minor
    IFS=.- read -r major minor _ <<<"$1"
    echo "kernel $1"
    ((major > 6 || (major == 6 && minor >= 4))) || fail "this needs Linux 6.4 or newer"
}

# build_tests: prints the path of the test program.
build_tests() {
    cargo test --locked -p dtech-aidlc-web --test host_tools --no-run --message-format=json |
        python3 -c 'import json, sys; print(*[m["executable"] for m in map(json.loads, sys.stdin) if m.get("executable") and m["target"]["name"] == "host_tools"])'
}

# check_result <file>: all three tests ran and passed. A skipped one proves nothing.
check_result() {
    grep -q '^test result: ok\. 3 passed; 0 failed; 0 ignored;' "$1" || fail "not all three tests of host_tools ran and passed"
}

# The tools of `TOOLS` in host_tools.rs, a person without administrator rights, and what the test
# reads in /etc. The old version comes last and only from the pocket of the first release.
build_image() {
    docker build -t "$IMAGE" --build-arg "VERSION=$TOOLS_VERSION" --build-arg "USER_ID=$(id -u)" --build-arg "GROUP_ID=$(id -g)" - <<'DOCKERFILE'
FROM ubuntu:26.04
ARG VERSION USER_ID GROUP_ID
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      bash ca-certificates findutils gawk gcc git gzip jq libc6-dev make nodejs perl procps python3 sed tar util-linux vim xz-utils \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --allow-downgrades "rust-coreutils=$VERSION" \
 && rm -rf /var/lib/apt/lists/*
RUN groupadd -o -g "$GROUP_ID" person && useradd -o -m -u "$USER_ID" -g "$GROUP_ID" -s /bin/bash person
RUN [ -s /etc/environment ] || echo 'PATH=/usr/bin' > /etc/environment; chmod 644 /etc/environment; test -n "$(ls /etc/ssl)"
USER person
DOCKERFILE
}

in_image() { docker run --rm --init "$@"; }

check_tools() {
    local installed named
    installed=$(in_image "$IMAGE" dpkg-query -W -f '${Version}' rust-coreutils)
    [ "$installed" = "$TOOLS_VERSION" ] || fail "rust-coreutils is $installed, not $TOOLS_VERSION"
    named=$(in_image "$IMAGE" ls --version)
    echo "$named"
    [[ $named == "ls (uutils coreutils) ${TOOLS_VERSION%%-*}"* ]] || fail "ls is not the one of rust-coreutils $TOOLS_VERSION"
}

main() {
    cd "$(dirname "${BASH_SOURCE[0]}")/../../.."
    check_kernel "$(uname -r)"
    local program said
    program=$(build_tests)
    [ -x "$program" ] || fail "cargo built no program host_tools: '$program'"
    build_image
    check_tools
    said=$(mktemp)
    # Docker's own filter stays on: a hub in a container has it too.
    in_image -e HOST_CONTRACT=1 -e RUST_BACKTRACE=0 -v "$PWD:$PWD:ro" -w "$PWD/crates/web" "$IMAGE" "$program" 2>&1 | tee "$said" ||
        fail "host_tools fails with rust-coreutils $TOOLS_VERSION"
    check_result "$said"
}

# Its parts can be tried on a machine without docker: `source` it, and nothing runs.
if [ "${BASH_SOURCE[0]}" = "$0" ]; then main; fi
