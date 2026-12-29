#!/usr/bin/env bash
# package.sh <target> <program folder> <output folder>: writes
# dtech-aidlc-<version>-<target>.tar.gz and prints its path. The updater accepts only an archive
# with exactly these four plain files at the top level.
set -euo pipefail
[ "$#" -eq 3 ] || { echo "usage: package.sh <target> <program folder> <output folder>" >&2; exit 2; }
target=$1 programs=$2 out=$3
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
version=$("$root/deploy/release/check-version.sh")
names=(dtech-aidlc dtech-aidlc-web dtech-aidlc-mcp LICENSE)

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
for name in dtech-aidlc dtech-aidlc-web dtech-aidlc-mcp; do
    install -m 755 "$programs/$name" "$stage/$name"
done
install -m 644 "$root/LICENSE" "$stage/LICENSE"

# Root keeps the owner in the archive when it unpacks, so the build machine's user must not be in it.
if tar --version | grep -q 'GNU tar'; then
    owner=(--owner=0 --group=0 --numeric-owner)
else
    owner=(--uid 0 --gid 0)
fi
mkdir -p "$out"
archive=$out/dtech-aidlc-$version-$target.tar.gz
# macOS: without COPYFILE_DISABLE, tar adds a "._" file for each file with extended attributes.
COPYFILE_DISABLE=1 tar --format ustar "${owner[@]}" -czf "$archive" -C "$stage" "${names[@]}"

[ "$(tar -tzf "$archive")" = "$(printf '%s\n' "${names[@]}")" ] ||
    { echo "package: unexpected files in $archive:" >&2; tar -tzf "$archive" >&2; exit 1; }
echo "$archive"
