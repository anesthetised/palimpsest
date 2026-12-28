# Install Palimpsest

[Documentation](README.md)

Choose one method. Each works with the [correction example](../README.md#try-a-correction).
For existing stores, read the [upgrade instructions](stores.md#upgrade-a-store)
before starting a new binary.

## Homebrew

Install from the [Homebrew tap](https://github.com/anesthetised/homebrew-tap).

```sh
brew install anesthetised/tap/palimpsest
```

Homebrew compiles the release source locally with Rust as a build dependency.
The formula includes E5 support. Model files and ONNX Runtime are separate.

## Release archives

Choose the archive matching your system.

| System | Archive target |
| --- | --- |
| macOS, Apple Silicon | `aarch64-apple-darwin` |
| macOS, Intel (amd64) | `x86_64-apple-darwin` |
| Linux, ARM64 (from v0.6.0) | `aarch64-unknown-linux-gnu` |
| Linux, x86-64 (amd64) | `x86_64-unknown-linux-gnu` |

Download the matching archive and `checksums.txt` from the same
[release](https://github.com/anesthetised/palimpsest/releases).
In an empty directory, verify the checksum before extracting the binary.
This example uses the Apple Silicon archive for v0.7.0.

```sh
archive=palimpsest-v0.7.0-aarch64-apple-darwin.tar.gz
grep -F "  $archive" checksums.txt | shasum -a 256 -c - &&
  tar -xzf "$archive" &&
  ./palimpsest --version
```

The macOS build has no Developer ID signature or notarization. The archives
include E5 support. Model files and ONNX Runtime are optional and separate.
Put the verified executable on your `PATH` or use `./palimpsest` in the examples.

## Build from source

Use stable Rust on macOS or Linux. The build pins [YantrikDB 0.30.0](https://crates.io/crates/yantrikdb/0.30.0)
for [atomic linked writes](https://github.com/yantrikos/yantrikdb/pull/424)
and [indexed head lookups](https://github.com/yantrikos/yantrikdb/pull/425).

From the repository root, run

```sh
cargo build --locked
cargo test --locked --workspace
```

Use `./target/debug/palimpsest` in the examples. For semantic search,
follow the [E5 build and setup instructions](embeddings.md#run-locally).
