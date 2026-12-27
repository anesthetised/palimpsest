# Preparing release archives

**Release archives** builds a candidate for the selected commit. It has read
access to repository contents and cannot create a tag or publish a release.
Pull requests touching packaging, license files or Cargo metadata run a rehearsal.
The workflow builds natively on Apple Silicon, Intel macOS
(`macos-15-intel`), Linux x86-64 and Linux arm64 (`ubuntu-24.04-arm`).
Each job checks the extracted executable's architecture with `lipo` on
macOS or `readelf` on Linux.

Review the release notes against the final candidate.
Confirm the package version in Cargo.toml and check
that the intended main commit passed **CI**. Run **Release archives**
from Actions on main, or dispatch it with `gh workflow run archives.yml --ref main`.

Download the `release-bundle` artifact within 14 days. Compare `commit.txt`
with the intended main commit. From the directory containing the four
binary archives and the source archive, run `shasum -a 256 -c checksums.txt`.
Review `notes.md` before requesting approval for the tag and publication.
Check that source links point to the release tag and that the tag will
match `commit.txt`.
Use a fresh run on main for release assets. A PR preview may contain a temporary merge commit.

## Homebrew

The bundle includes four binary archives, a source archive built from the same
commit and a generated `palimpsest.rb`. The formula builds the source archive
with Cargo's lockfile and the E5 feature. It pins the SHA-256 of the uploaded
file. Keep the original bundle for any retries.

After approval, tag the exact commit in `commit.txt`. Publish all five
`.tar.gz` files and `checksums.txt` with `notes.md` as the release description.
Keep `commit.txt` and `palimpsest.rb` out of the release assets.

Download the published source archive from the URL in `palimpsest.rb` and
verify its SHA-256 against the formula. Copy the formula to
`Formula/palimpsest.rb` in [the tap](https://github.com/anesthetised/homebrew-tap).
Check the version before updating the tap to avoid reverting a newer release.
The archive workflow has no write access to the tap.

On a clean machine, verify the published formula.

```sh
brew install anesthetised/tap/palimpsest
brew test anesthetised/tap/palimpsest
```

If installation fails, revert the formula update in the tap and investigate
before publishing a new version. Keep existing tags and archives intact.

## Local checks

Run `scripts/package.sh` from the repository root on Apple Silicon, Intel macOS,
Linux x86-64 or Linux arm64 with stable Rust and Python 3.11+. On Linux,
install binutils for `readelf`. The script builds with the lockfile and the E5
feature, then extracts the archive and checks the version. The extracted
binary must reproduce `skills/palimpsest/SKILL.md` byte for byte before
the script initializes a temporary store and rebuilds the empty index
without model files.
Each archive in `target/archives/` contains `palimpsest`, `LICENSE` and `NOTICE`.
Optional [semantic search](embeddings.md) requires an ONNX Runtime library
matching the executable architecture. The offline checks do not load it.

Review `NOTICE` before publishing. It includes license and attribution files
from the target's Cargo dependency graph, including build and test dependencies.
Check bundled native code and any additional attribution requirements when
updating dependencies. For crates that omit upstream files, copy the license and notice into
`licenses/<crate>-<version>/` from the exact source revision.
[YantrikDB 0.30.0](https://github.com/yantrikos/yantrikdb/tree/fbaffae9ec5b213de2e44ee07d290d2b45942900)
ships without its workspace-level `LICENSE` and `NOTICE`.

Place the archives from all four hosts at the same commit in `target/archives/`.
Run `scripts/bundle.sh` with Python 3.11+, Git and shasum installed. Start
with a clean output directory. The script refuses to overwrite a bundle.
For a rehearsal before the version bump, use `scripts/bundle.sh --preview`.
It writes to `target/bundle-preview-vX.Y.Z` and omits the previous release's
introduction when the version still matches the latest tag. Never publish
a preview. A normal run rejects a version that is already tagged.
For releases after v0.1.0, use a full checkout with release tags and
git-cliff 2.14.2. The latest reachable stable version tag starts the range.
Write Conventional Commit subjects and put migration instructions in
a `BREAKING CHANGE:` footer. The [template](../cliff.toml) lists breaking
changes first and folds internal changes under a disclosure.
To introduce a release or explain how to upgrade, add
`docs/releases/vX.Y.Z.md` with links pinned to the new tag.
The bundle places this text above the generated changelog.
The [first release](releases/v0.1.0.md) used handwritten notes alone.

The workflow does not sign or notarize release archives. Checksums detect damaged downloads.
They do not authenticate the publisher.
