# Preparing release archives

**Release archives** builds a candidate for the selected commit. It has read
access to repository contents and cannot create a tag or publish a release.
Pull requests touching packaging, license files or Cargo metadata run a rehearsal.

For v0.1.0, review the [first release notes](releases/v0.1.0.md)
against the final candidate. Confirm the package version in Cargo.toml and check
that the intended main commit passed **Checks**. Run **Release archives**
from Actions on main, or dispatch it with `gh workflow run archives.yml --ref main`.

Download the `release-bundle` artifact within 14 days. Compare `commit.txt`
with the intended main commit. From the directory containing the two
archives, run `shasum -a 256 -c checksums.txt`. Review `notes.md` before
requesting approval for the tag and publication. Check that the notes link
to the source at the release tag and that the tag will match `commit.txt`.
Use a fresh run on main for release assets. A PR preview may contain a temporary merge commit.

## Local checks

Run `scripts/package.sh` from the repository root on Apple Silicon or
Linux x86-64 with stable Rust and Python 3.11+. It builds with the lockfile and the E5
feature, then extracts the archive, checks the version, initializes a
temporary store and rebuilds the empty index without model files.
Each archive in `target/archives/` contains `palimpsest`, `LICENSE` and `NOTICE`.

Review `NOTICE` before publishing. It includes license and attribution files
from the target's Cargo dependency graph, including build and test dependencies.
Check bundled native code and any additional attribution requirements when
updating dependencies. For crates that omit upstream files, copy the license and notice into
`licenses/<crate>-<version>/` from the exact source revision.
[YantrikDB 0.30.0](https://github.com/yantrikos/yantrikdb/tree/fbaffae9ec5b213de2e44ee07d290d2b45942900)
ships without its workspace-level `LICENSE` and `NOTICE`.

Place the archives from both hosts at the same commit in `target/archives/`.
Run `scripts/bundle.sh` with Python 3.11+, Git and shasum installed. Start
with a clean output directory. The script refuses to overwrite a bundle.
For releases after v0.1.0, use a full checkout with release tags and
git-cliff 2.14.2. The latest reachable stable version tag starts the range.
Write Conventional Commit subjects and put migration instructions in
a `BREAKING CHANGE:` footer. The [template](../cliff.toml) lists breaking
changes first and folds internal changes under a disclosure.

The workflow does not sign or notarize release archives. Checksums detect damaged downloads.
They do not authenticate the publisher.
