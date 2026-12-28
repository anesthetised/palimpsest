#!/usr/bin/env bash
# Combine native builds from one commit. Never tag or publish.
set -euo pipefail

preview=false
if [[ $# -eq 1 && "$1" == --preview ]]; then
    preview=true
elif [[ $# -ne 0 ]]; then
    echo "Usage: scripts/bundle.sh [--preview]" >&2
    exit 1
fi

version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Expected a stable version" >&2; exit 1; }
tag="v$version"
archives=(
    "palimpsest-$tag-aarch64-apple-darwin.tar.gz"
    "palimpsest-$tag-x86_64-apple-darwin.tar.gz"
    "palimpsest-$tag-aarch64-unknown-linux-gnu.tar.gz"
    "palimpsest-$tag-x86_64-unknown-linux-gnu.tar.gz"
    "palimpsest-$tag-aarch64-pc-windows-msvc.zip"
    "palimpsest-$tag-x86_64-pc-windows-msvc.zip"
)
dest="target/bundle-$tag"
if [[ "$preview" == true ]]; then
    dest="target/bundle-preview-$tag"
elif git show-ref --verify --quiet "refs/tags/$tag"; then
    echo "Release tag $tag already exists" >&2
    exit 1
fi
if [[ -e "$dest" ]]; then
    echo "Bundle already exists at $dest" >&2
    exit 1
fi
work=$(mktemp -d target/bundle.XXXXXXXX)
trap 'rm -rf "$work"' EXIT
for archive in "${archives[@]}"; do
    path="target/archives/$archive"
    if [[ "$archive" == *.zip ]]; then
        (cd target/archives && shasum -a 256 "$archive") | cmp - "$path.sha256"
        unzip -Z1 "$path" > "$work/contents"
        printf '%s\n' LICENSE NOTICE palimpsest.exe | cmp - "$work/contents"
        unzip -p "$path" LICENSE | cmp - LICENSE
        unzip -p "$path" NOTICE | grep -Fx "palimpsest $version (AGPL-3.0-only)"
    else
        tar -tzf "$path" > "$work/contents"
        printf '%s\n' LICENSE NOTICE palimpsest | cmp - "$work/contents"
        tar -xOzf "$path" LICENSE | cmp - LICENSE
        tar -xOzf "$path" NOTICE | grep -Fx "palimpsest $version (AGPL-3.0-only)"
    fi
    cp "$path" "$work/"
done
rm "$work/contents"

# Pin the tap to the exact source archive distributed with the binaries.
source_archive="palimpsest-$version.tar.gz"
git archive --prefix="palimpsest-$version/" HEAD | gzip -n > "$work/$source_archive"
tar -xOzf "$work/$source_archive" "palimpsest-$version/Cargo.toml" | cmp - Cargo.toml
source_sha=$(shasum -a 256 "$work/$source_archive" | awk '{print $1}')
sed -e "s/@VERSION@/$version/g" -e "s/@SHA256@/$source_sha/g" \
    scripts/palimpsest.rb.in > "$work/palimpsest.rb"
(
    cd "$work"
    shasum -a 256 "${archives[@]}" "$source_archive" > checksums.txt
    shasum -a 256 -c checksums.txt
)
if [[ "$tag" == v0.1.0 ]]; then
    cp docs/releases/v0.1.0.md "$work/notes.md"
else
    previous=$(git tag --merged HEAD --sort=-version:refname | awk '/^v[0-9]+\.[0-9]+\.[0-9]+$/ { if (!seen++) print }')
    if [[ -z "$previous" ]]; then
        echo "Expected a previous release tag and an untagged candidate" >&2
        exit 1
    fi
    git-cliff --config cliff.toml "$previous..HEAD" --strip all --output "$work/changes.md"
    test -s "$work/changes.md"
    if [[ "$previous" != "$tag" && -f "docs/releases/$tag.md" ]]; then
        cat "docs/releases/$tag.md" > "$work/notes.md"
        echo >> "$work/notes.md"
    fi
    cat "$work/changes.md" >> "$work/notes.md"
    rm "$work/changes.md"
fi
test -s "$work/notes.md"
git rev-parse HEAD > "$work/commit.txt"
mv "$work" "$dest"
