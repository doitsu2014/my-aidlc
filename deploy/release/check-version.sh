#!/usr/bin/env bash
# check-version.sh [<tag>]: prints the version in Cargo.toml. With a tag (also an empty one), fails
# unless the tag is "v" plus that version.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

version=$(awk '/^\[/ { section = $0 }
    section == "[workspace.package]" && $1 == "version" { gsub(/"/, "", $3); print $3 }' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] ||
    { echo "check-version: no usable version in Cargo.toml: '$version'" >&2; exit 1; }
if [ "$#" -gt 0 ] && [ "$1" != "v$version" ]; then
    echo "check-version: tag '$1' is not 'v$version', the version in Cargo.toml" >&2
    exit 1
fi
echo "$version"
