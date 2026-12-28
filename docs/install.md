# Install Palimpsest

[Documentation](README.md)

Choose one method. Each works with the [correction example](../README.md#try-a-correction).
If you have a v0.7.0 store, [export a copy](stores.md#upgrade-a-store)
before replacing the old binary or running `brew upgrade`.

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
This example uses the Apple Silicon archive for v0.8.0.

```sh
archive=palimpsest-v0.8.0-aarch64-apple-darwin.tar.gz
grep -F "  $archive" checksums.txt | shasum -a 256 -c - &&
  tar -xzf "$archive" &&
  ./palimpsest --version
```

The macOS build has no Developer ID signature or notarization. The archives
include E5 support. Model files and ONNX Runtime are optional and separate.
Put the verified executable on your `PATH` or use `./palimpsest` in the examples.

## Windows

Starting with v0.8.0, download the native ZIP for your machine from
[GitHub Releases](https://github.com/anesthetised/palimpsest/releases).
For a source build, install stable Rust, the MSVC C++ build tools and
the Windows SDK.

| Windows | Rust target and ZIP suffix |
| --- | --- |
| x64 | `x86_64-pc-windows-msvc` |
| ARM64 | `aarch64-pc-windows-msvc` |

For a ZIP, download just that archive and its release's `checksums.txt`
into an empty directory. Verify and extract them in PowerShell.

```powershell
$zip = Get-Item .\palimpsest-v*-pc-windows-msvc.zip
$digest = (Get-FileHash $zip.FullName -Algorithm SHA256).Hash
if ((Get-Content .\checksums.txt) -notcontains "$digest  $($zip.Name)") {
    throw "Archive checksum missing or incorrect"
}
Expand-Archive -LiteralPath $zip.FullName -DestinationPath .\bin
$exe = (Resolve-Path .\bin\palimpsest.exe).Path
```

For a source build, run the [commands below](#build-from-source) and set
`$exe = (Resolve-Path .\target\debug\palimpsest.exe).Path` instead.
Try a model-free store under an existing, trusted local parent. Let
Palimpsest create the final directory with a private access list.

```powershell
& $exe --version
$store = Join-Path $env:LOCALAPPDATA 'Palimpsest Demo'
& $exe --store $store init
& $exe --store $store discover
```

Use the same paths in your [MCP host](mcp.md). For optional semantic
search, follow the [Windows E5 instructions](embeddings.md#windows).

## Build from source

Use stable Rust on macOS, Linux or Windows. The build pins [YantrikDB 0.31.0](https://crates.io/crates/yantrikdb/0.31.0)
for [atomic linked writes](https://github.com/yantrikos/yantrikdb/pull/424)
and [indexed head lookups](https://github.com/yantrikos/yantrikdb/pull/425).

From the repository root, run

```sh
cargo build --locked
cargo test --locked --workspace
```

Use `./target/debug/palimpsest` in the examples. For semantic search,
follow the [E5 build and setup instructions](embeddings.md#run-locally).
