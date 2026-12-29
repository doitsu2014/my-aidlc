#!/usr/bin/env bash
# build-next.sh <folder> <target>: builds a copy of this source as version 99.0.0, in its own target folder,
# and packs it as a release: <folder>/release/{SHA256SUMS,dtech-aidlc-99.0.0-<target>.tar.gz}.
# The copy fails on purpose before it serves when UPDATE_TEST_BREAK is `error`, `panic` or `kill`.
set -euo pipefail
folder=$1 target=$2
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)
old=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml" | head -n 1)
source=$folder/source
new=$folder/source.new
mkdir -p "$folder"
rm -rf "$new"
mkdir "$new"
# Times are kept, so that the next run builds only what changed.
(cd "$root" && git ls-files -z --cached --others --exclude-standard | tar --null -T - -cf - 2>/dev/null || true) |
    tar -xf - -C "$new"

sed "s/^version = \"$old\"\$/version = \"99.0.0\"/" "$root/Cargo.toml" >"$new/Cargo.toml"
awk -v old="version = \"$old\"" '
    /^name = "dtech-aidlc/ { ours = 1 }
    ours && $0 == old { $0 = "version = \"99.0.0\""; ours = 0 }
    { print }' "$root/Cargo.lock" >"$new/Cargo.lock"
serve=crates/web/src/monitor/mod.rs
awk '
    { print }
    /^\) -> Result<Ending, String> \{$/ {
        print "    match std::env::var(\"UPDATE_TEST_BREAK\").as_deref() {"
        print "        Ok(\"error\") => return Err(\"broken on purpose\".into()),"
        print "        Ok(\"panic\") => panic!(\"broken on purpose\"),"
        print "        Ok(\"kill\") => {"
        print "            let pid = std::process::id().to_string();"
        print "            let _ = std::process::Command::new(\"kill\").args([\"-9\", &pid]).status();"
        print "        }"
        print "        _ => {}"
        print "    }"
        found = 1
    }
    END { exit !found }' "$root/$serve" >"$new/$serve"
touch -r "$root/$serve" "$new/$serve"
touch -r "$root/Cargo.toml" "$new/Cargo.toml"
touch -r "$root/Cargo.lock" "$new/Cargo.lock"
rm -rf "$source"
mv "$new" "$source"

cd "$source"
# Without symbols, as programs of a release are small: the hub refuses a program over 300 MB.
CARGO_TARGET_DIR=$folder/target CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_STRIP=symbols \
    cargo build --locked -p dtech-aidlc -p dtech-aidlc-web

rm -rf "$folder/release"
mkdir "$folder/release"
cp "$folder"/target/debug/{dtech-aidlc,dtech-aidlc-web,dtech-aidlc-mcp} LICENSE "$folder/release/"
cd "$folder/release"
archive=dtech-aidlc-99.0.0-$target.tar.gz
COPYFILE_DISABLE=1 tar -czf "$archive" dtech-aidlc dtech-aidlc-web dtech-aidlc-mcp LICENSE
rm dtech-aidlc dtech-aidlc-web dtech-aidlc-mcp LICENSE
if command -v sha256sum >/dev/null; then sha256sum "$archive"; else shasum -a 256 "$archive"; fi >SHA256SUMS
