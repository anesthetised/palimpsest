#!/usr/bin/env bash
# Build and test a native archive. Run from the repository root.
set -euo pipefail

host=$(rustc -vV | awk '/^host:/ {print $2}')
case "$host" in
    aarch64-apple-darwin) arch=arm64 ;;
    x86_64-apple-darwin) arch=x86_64 ;;
    aarch64-unknown-linux-gnu) arch=AArch64 ;;
    x86_64-unknown-linux-gnu) arch=X86-64 ;;
    *) echo "Unsupported archive target: $host" >&2; exit 1 ;;
esac
cargo build --locked --release --features e5 --target-dir target --bin palimpsest
binary=target/release/palimpsest
version=$("$binary" --version)
name="palimpsest-v${version#palimpsest }-$host"

work=$(mktemp -d /tmp/palimpsest.XXXXXXXX)
trap 'rm -rf "$work"' EXIT
mkdir -p target/archives
cargo metadata --locked --format-version 1 --features e5 --filter-platform "$host" |
    python3 scripts/notices.py > "$work/NOTICE"
COPYFILE_DISABLE=1 tar -czf "$work/$name.tar.gz" LICENSE -C "$work" NOTICE -C "$PWD/target/release" palimpsest
tar -xzf "$work/$name.tar.gz" -C "$work"
if [[ "$host" == *-apple-darwin ]]; then
    actual=$(lipo -archs "$work/palimpsest")
else
    actual=$(LC_ALL=C readelf -h "$work/palimpsest" | awk '/Machine:/ {print $NF}')
fi
if [[ "$actual" != "$arch" ]]; then
    echo "Expected a native $arch executable for $host, got $actual" >&2
    exit 1
fi
test "$("$work/palimpsest" --version)" = "$version"
"$work/palimpsest" skill | cmp - skills/palimpsest/SKILL.md
"$work/palimpsest" --store "$work/store" init
"$work/palimpsest" --store "$work/store" reindex --hashed
mv "$work/$name.tar.gz" target/archives/
