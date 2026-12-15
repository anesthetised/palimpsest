#!/usr/bin/env bash
# Combine the two native builds from one commit. Never tag or publish.
set -euo pipefail

version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')
tag="v$version"
archives=("palimpsest-$tag-aarch64-apple-darwin.tar.gz" "palimpsest-$tag-x86_64-unknown-linux-gnu.tar.gz")
if [[ -e "target/bundle-$tag" ]]; then
    echo "Bundle already exists for $tag" >&2
    exit 1
fi
work=$(mktemp -d target/bundle.XXXXXXXX)
trap 'rm -rf "$work"' EXIT
for archive in "${archives[@]}"; do
    tar -tzf "target/archives/$archive" > "$work/contents"
    printf '%s\n' LICENSE NOTICE palimpsest | cmp - "$work/contents"
    tar -xOzf "target/archives/$archive" LICENSE | cmp - LICENSE
    tar -xOzf "target/archives/$archive" NOTICE | grep -Fx "palimpsest $version (AGPL-3.0-only)"
    cp "target/archives/$archive" "$work/"
done
rm "$work/contents"
(
    cd "$work"
    shasum -a 256 "${archives[@]}" > checksums.txt
    shasum -a 256 -c checksums.txt
)
if [[ "$tag" == v0.1.0 ]]; then
    cp docs/releases/v0.1.0.md "$work/notes.md"
else
    previous=$(git tag --merged HEAD --sort=-version:refname | awk '/^v[0-9]+\.[0-9]+\.[0-9]+$/ { if (!seen++) print }')
    if [[ -z "$previous" || "$previous" == "$tag" ]]; then
        echo "Expected a previous release tag and an untagged candidate" >&2
        exit 1
    fi
    git-cliff --config cliff.toml "$previous..HEAD" --strip all --output "$work/notes.md"
fi
test -s "$work/notes.md"
git rev-parse HEAD > "$work/commit.txt"
mv "$work" "target/bundle-$tag"
