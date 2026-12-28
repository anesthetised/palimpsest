# Manage a local store

[Documentation](README.md)

Stores are local and unencrypted. Use a private directory owned by the
current user. Keep the path short enough for `owner.sock`. Namespaces
share storage and access permissions. Use separate stores for isolation.
[Reversible forgetting](adr/0003-memory-lifecycle.md) is still design work.
[Permanent erasure](adr/0017-erasure-boundary.md) is disabled. A snapshot
can restore a report and its write receipt even if the original store no
longer returns the report.

## Local owner

`palimpsest --store /absolute/private/store init` initializes a model-free store.
The CLI and MCP server share one owner over a Unix domain socket.

Clients start the owner on demand. A background owner exits after 300
idle seconds. Override with `--idle-seconds N` on the starting client.
Use `serve` for a foreground owner that prints `ready` after binding and
runs until stopped unless an idle timeout is supplied.

The default encoder uses 384-dimensional hashed word counts and requires
no model files.
The [optional local E5 encoder](embeddings.md) runs in the owner process.
For a new index built from local observations, a foreground E5 owner can
[reuse passage vectors](embeddings.md#reuse-observation-vectors) from
a stopped store. The caller still supplies every observation and link.
Compare retrieval strategies with the [offline benchmark](retrieval.md).

In an E5 build, use [offline reindexing](embeddings.md#change-encoders)
to switch encoders after stopping the owner. Back up the store first.
The operation covers all namespaces.

## Upgrade a store

**Keep the binary that wrote the store.** Palimpsest v0.7.0 uses backend
schema 56. This checkout requires schema 58. This build refuses to open,
export, reindex or reuse passages from a schema 56 store with
`incompatible_store`. The [format check](adr/0015-store-compatibility.md)
prevents an irreversible backend migration.

1. Pause requests, stop the owner and back up the entire stopped store.
   Use a copy for the [snapshot transfer](#move-a-stopped-store).
2. Export with the old binary. Restore with the new binary into an unused
   directory. The new index is rebuilt from the snapshot.
3. Check current decisions, history, evidence and search before switching
   clients. Start a foreground E5 owner with the intended model options
   before restarting MCP clients.
4. To roll back before any new writes, use the original binary and original
   store. After new writes, keep both stores and reconcile the changes first.

### Connection compatibility

The socket protocol alone cannot tell you which database you are using.
A running v0.7.0 owner can handle requests from a new client against the old
store. Stop the owner before switching versions.

Published releases through v0.5.0 use an unversioned socket protocol.
Mixing one of those binaries with a versioned peer fails before the
operation runs. The CLI and MCP report `incompatible_owner` with restart
instructions and the owner's release when known. Pause retries while
waiting for idle shutdown. Each connection resets the idle timer.

The [v0.7.0 upgrade notes](releases/v0.7.0.md) apply to the move from
v0.6.0 to v0.7.0, which kept the same database layout.

If you see `incompatible_store`, keep the original intact.
Use a compatible release on a stopped copy to [export and restore](#move-a-stopped-store)
into a new directory. A populated store with the recognized layout but no
encoder marker is eligible for validated export only. If export fails,
stop and retain the copy. Never force a downgrade or change format markers.

## Move a stopped store

Starting with v0.6.0, use `export` and `restore` offline. Stop the owner cleanly
and choose new paths under a trusted local directory. Both commands cover
**all namespaces** and print the number of records on success. Set
`OLD_BIN` to the executable that wrote the store and `NEW_BIN` to the
destination version. For a move within one version, use the same path for both.

```sh
"$OLD_BIN" --store ./stopped-copy export ./memory.snapshot
"$NEW_BIN" --store ./restored restore ./memory.snapshot
```

If export reports that the source needs a checkpoint, pause all clients.
Run `"$OLD_BIN" --store ./stopped-copy serve --idle-seconds 1` with the original
encoder options and let it exit on its own. Retry the export. Never delete
the database journal or WAL to force a snapshot.

The archive contains private text and write receipts in plaintext. Keep it
outside the source store. Its checksum detects accidental damage. Restore
only trusted archives. The first format accepts up to 64 MiB in total.
Neither command replaces an existing destination. No server tool accepts
archive paths.

Restore rebuilds the index locally. For E5, append
`--e5 "$E5_MODEL" "$E5_TOKENIZER" "$E5_RUNTIME"` to the restore command
in an E5 build and [start the owner with those files](embeddings.md).
The default uses the model-free encoder. Check the restored history before
switching clients. Keep the original until the new store has been verified.
See [format and recovery limits](adr/0014-logical-snapshots.md).

## Socket protocol

Direct clients of `owner.sock` must send `{"protocol":1}` first and
wait for the [owner greeting](adr/0013-owner-protocol.md) on the
same connection before sending one operation. Both peers verify
credentials. The 1 MiB limit includes the newline of each JSON frame.
The 10-second client timeout covers connection, greeting and operation.
