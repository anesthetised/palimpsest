# Local embeddings

The default build works offline without model assets. The optional
`e5` feature supports the pinned CPU ONNX graph for
[intfloat/multilingual-e5-small](https://huggingface.co/intfloat/multilingual-e5-small/tree/614241f622f53c4eeff9890bdc4f31cfecc418b3).
It uses the model's query and passage prefixes, a 512-token limit, masked
mean pooling and L2 normalization. This provides vectors for local use.
No CLI or MCP command returns the vectors.

## Acquire and verify files

Only the explicit setup steps use the network. Run them outside the store.
The model and tokenizer are distributed under the
[model repository's MIT license](https://huggingface.co/intfloat/multilingual-e5-small).
ONNX Runtime is distributed under its
[MIT license](https://github.com/microsoft/onnxruntime/blob/main/LICENSE).
Keep the applicable notices when redistributing artifacts.

```sh
assets=$(mktemp -d)
rev=614241f622f53c4eeff9890bdc4f31cfecc418b3
base="https://huggingface.co/intfloat/multilingual-e5-small/resolve/$rev"
export E5_MODEL="$assets/model.onnx"
export E5_TOKENIZER="$assets/tokenizer.json"
curl -fL "$base/onnx/model.onnx" -o "$E5_MODEL"
curl -fL "$base/tokenizer.json" -o "$E5_TOKENIZER"
shasum -a 256 "$E5_MODEL" "$E5_TOKENIZER"
```

The loader checks both SHA-256 digests before inference.

| File | SHA-256 |
| --- | --- |
| model.onnx | `ca456c06b3a9505ddfd9131408916dd79290368331e7d76bb621f1cba6bc8665` |
| tokenizer.json | `0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39` |

Install a trusted ONNX Runtime 1.24 CPU library for the host architecture.
The runtime is native executable code. Verify the package against the
publisher's checksums. Set `E5_RUNTIME` to the absolute path of the shared
library. For example, with a compatible Python environment and
[the 1.24.4 wheel](https://pypi.org/project/onnxruntime/1.24.4/#files) installed,
locate `libonnxruntime.1.24.4.dylib` or `libonnxruntime.so.1.24.4` under
`onnxruntime/capi`. Python is not needed at runtime.

## Windows

Use the [Windows ZIP or an MSVC source build](install.md#windows) with
`--features e5`. Download the same [ONNX model](https://huggingface.co/intfloat/multilingual-e5-small/resolve/614241f622f53c4eeff9890bdc4f31cfecc418b3/onnx/model.onnx)
and [tokenizer](https://huggingface.co/intfloat/multilingual-e5-small/resolve/614241f622f53c4eeff9890bdc4f31cfecc418b3/tokenizer.json)
as above. Use the CPU runtime that matches **palimpsest.exe**.

| Target | Microsoft ONNX Runtime | ZIP SHA-256 |
| --- | --- | --- |
| x64 | [win-x64 1.24.4](https://github.com/microsoft/onnxruntime/releases/download/v1.24.4/onnxruntime-win-x64-1.24.4.zip) | `d2319fddfb6ea4db99ccc4b60c85c517bcd855721f5daa6a06d40d7cb2ee2357` |
| ARM64 | [win-arm64 1.24.4](https://github.com/microsoft/onnxruntime/releases/download/v1.24.4/onnxruntime-win-arm64-1.24.4.zip) | `47dc80aa39da792271af10be5993919536a4dab0965ec1e6043ef37f1df7a693` |

Use `Get-FileHash -Algorithm SHA256` on all three files. Compare the
digests with the tables before extracting the runtime next to the model.
Keep the DLLs together in the extracted `lib` directory. From that asset
folder, use PowerShell with `$exe` set to the absolute executable path.
For ARM64 substitute `arm64` for `x64`. Start with a new store.

```powershell
$model = (Resolve-Path .\model.onnx).Path
$tokens = (Resolve-Path .\tokenizer.json).Path
$dll = (Resolve-Path .\onnxruntime-win-x64-1.24.4\lib\onnxruntime.dll).Path
$store = Join-Path $env:LOCALAPPDATA 'Palimpsest E5'
& $exe --store $store serve --e5 $model $tokens $dll
```

Wait for `ready` and keep that process running while clients use the store.

## Run locally

Build in the checkout. The Rust bindings load the supplied runtime dynamically.
The ignored integration test requires all three local files.

```sh
cargo build --locked --release --features e5
cargo test --locked --release --features e5 --test e5 -- --include-ignored
bin=./target/release/palimpsest
store=$(mktemp -d)
"$bin" --store "$store" serve --e5 "$E5_MODEL" "$E5_TOKENIZER" "$E5_RUNTIME"
```

Wait for `ready`. Leave this owner running while CLI and MCP clients use
the same store path. It loads the model once. Clients auto-start only a
hashed owner, which cannot open an E5 store. If an E5 owner stops, start
it again explicitly. No model or runtime download occurs on startup.

## Reuse observation vectors

When rebuilding a disposable index from a separate source of truth, stop
its owner and wait for a clean shutdown. Use a fresh private destination.
Supply the same verified E5 artifacts and the old store directory.

```sh
new_store=$(mktemp -d)
"$bin" --store "$new_store" serve --e5 "$E5_MODEL" "$E5_TOKENIZER" "$E5_RUNTIME" \
  --reuse-passages-from "$store"
```

After `ready`, submit the current observations to the new owner with
`observe`. Build links with the new IDs. The new store starts empty.
Each write still requires its own attribution and request ID. A matching
observation in the same namespace can skip inference, even if its origin
or links changed. All queries and claims use the encoder as usual.

The source must be a trusted, owner-only directory with existing
`owner.lock` and `memory.db` files and no pending WAL or rollback journal.
Startup fails if another owner holds the source lock, the vector space
differs or the destination already contains a database. The source is
released before `ready`. The destination may have been initialized if
startup failed. Use a fresh directory to try passage reuse again.

[Hidden observations](stores.md#hide-or-recover-a-record) are excluded
before the row limit.
The owner holds up to 8,192 passage vectors in memory, including possible
matches that you never submit. With E5 this takes up to 12 MiB of vector
data plus keys and table overhead. Stop the owner to release the table.
Restart with just `--e5`. Only submitted observations persist in the
new index. The old store remains intact. See the
[reuse decision](adr/0012-passage-reuse.md) for limits and validation.

## Change encoders

Stop the owner first. Use a disposable store or keep a verified backup.
The [offline rebuild](adr/0005-vector-space.md) covers every namespace,
including historical versions and hidden records. Use a trusted local
encoder. The count includes only visible records.
Never open a converted store with binaries that predate the space check.

```sh
"$bin" --store "$store" reindex --e5 "$E5_MODEL" "$E5_TOKENIZER" "$E5_RUNTIME"
```

If interrupted, reopen with the original encoder or retry the command.
After a successful rebuild, use the matching encoder. To switch back,
stop the owner and run `"$bin" --store "$store" reindex --hashed`.
