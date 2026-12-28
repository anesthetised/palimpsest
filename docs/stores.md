# Manage a local store

[Documentation](README.md)

Stores are local and unencrypted. Use a private directory owned by the
current user. Keep the path short enough for `owner.sock`. Namespaces
share storage and access permissions. Use separate stores for isolation.
[Forgetting and erasure](adr/0003-memory-lifecycle.md) are still design work.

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

Pause requests and stop the old foreground owner or let the background
owner exit. Back up the stopped store and check the release notes before
upgrading. Restart a foreground E5 owner with the original model options,
then restart MCP clients with the new binary.

Published releases through v0.5.0 use an unversioned socket protocol.
Mixing one of those binaries with a versioned peer fails before the
operation runs. The CLI and MCP report `incompatible_owner` with restart
instructions and the owner's release when known. Pause retries while
waiting for idle shutdown. Each connection resets the idle timer.

Starting with v0.7.0, the owner [checks the database format](adr/0015-store-compatibility.md)
before backend startup. Standard v0.6.0 stores using the same encoder need
no migration or reindexing. Restart the owner to enable the check. See the
[upgrade notes](releases/v0.7.0.md) for CLI exit codes and Rust API changes.

If you see `incompatible_store`, keep the original intact.
Use a compatible release on a stopped copy to [export and restore](#move-a-stopped-store)
into a new directory. A populated store with the recognized layout but no
encoder marker is eligible for validated export only. If export fails,
stop and retain the copy. Never force a downgrade or change format markers.

## Move a stopped store

Starting with v0.6.0, use `export` and `restore` offline. Stop the owner cleanly
and choose new paths under a trusted local directory. Both commands cover
**all namespaces** and print the number of records on success.

```sh
palimpsest --store ./original export ./memory.snapshot
palimpsest --store ./restored restore ./memory.snapshot
```

If export reports that the source needs a checkpoint, pause all clients.
Run `palimpsest --store ./original serve --idle-seconds 1` with the original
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
