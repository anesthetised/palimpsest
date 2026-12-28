# Manage a local store

[Documentation](README.md)

Stores are local and unencrypted. Use a private directory owned by the
current user. Namespaces
share storage and access permissions. Use separate stores for isolation.
You can [hide a record and recover it later](#hide-or-recover-a-record).
[Permanent erasure](adr/0017-erasure-boundary.md) is disabled. A snapshot
can restore a report and its write receipt even if the original store no
longer returns the report.

## Local owner

`palimpsest --store /absolute/private/store init` initializes a model-free store.
The CLI and MCP server share one owner. On Unix, keep the store path
short enough for the Unix domain socket `owner.sock`. On Windows, the
clients use a local named pipe and verify the owner on every connection.

On Windows use a local NTFS drive and a trusted parent, such as
`$env:LOCALAPPDATA`. Avoid shared folders, network drives, junctions and
cloud sync. Let the [CLI create the directory](install.md#windows).
Existing directories and database files must allow the current account
and exclude other ordinary users. Administrators and SYSTEM can have
access. Palimpsest rejects unsafe permissions without changing them.
See [Windows ownership](adr/0019-windows-ownership.md) for the limits.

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

## Hide or recover a record

Save the **namespace and record ID** privately first. Stop the owner and
use the local CLI on a checkpointed store. For example, preview hiding
one record in the `demo` namespace, inspect `ok.affected`, then use the
`ok.token` from that preview to confirm.

```sh
palimpsest --store ./store --namespace demo forget RECORD_ID
palimpsest --store ./store --namespace demo forget RECORD_ID --confirm TOKEN
```

To bring it back, get a new token for recovery.

```sh
palimpsest --store ./store --namespace demo recover RECORD_ID
palimpsest --store ./store --namespace demo recover RECORD_ID --confirm NEW_TOKEN
```

The preview shows how many records would change visibility without
printing their contents or IDs. Confirmation returns `applied: true`.
Retry the last confirmation if its reply was lost. If the checkpoint
changed before confirmation, preview again. A running owner blocks both
commands. MCP clients cannot invoke them.

Dependent claims, earlier versions of hidden claims, corrections and
objections targeting hidden records also disappear. Independent reports
and later revisions with visible premises remain. Other hidden sources
can keep a claim hidden after recovery. If someone created a new claim
under the same key, check `resolve` for competing versions.

**Keep the original store to allow recovery.** It still contains all
plaintext and vectors. While records are hidden, startup builds an extra
in-memory index of visible data. For large stores, start `serve` and wait
for `ready`. Reindex uses the local encoder on every record and reports
only the visible count. See [visibility rules](adr/0018-reversible-forgetting.md).

## Upgrade a store

**Keep the binary that wrote the store.** Palimpsest v0.7.0 uses backend
schema 56. Palimpsest v0.8.0 requires schema 58. It refuses to open,
export, reindex or reuse passages from a schema 56 store with
`incompatible_store`. The [format check](adr/0015-store-compatibility.md)
prevents an irreversible backend migration.

1. Pause requests, stop the owner and back up the entire stopped store.
   Use a copy for the [snapshot transfer](#move-a-stopped-store).
2. Export with the old binary before updating it. Restore with the new
   binary into an unused directory. The new index is rebuilt from the
   snapshot. See the [v0.8.0 upgrade steps](releases/v0.8.0.md#upgrading-an-existing-store).
3. Check current decisions, history, evidence and search before switching
   clients. Start a foreground E5 owner with the intended model options
   before restarting MCP clients.
4. To roll back before any new writes, use the original binary and original
   store. After new writes, keep both stores and reconcile the changes first.

### Connection compatibility

The owner protocol alone cannot tell you which database you are using.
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

Export writes only **visible records**. It omits hidden links and the
write receipts of records whose outgoing links were trimmed. Restoring
that archive cannot recover hidden records. Do not replay prior requests
into the restored copy. Earlier archives may still contain hidden data.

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

## Owner protocol

Direct clients of the Unix socket or Windows named pipe must send
`{"protocol":1}` first and
wait for the [owner greeting](adr/0013-owner-protocol.md) on the
same connection before sending one operation. Both peers verify
credentials. The 1 MiB limit includes the newline of each JSON frame.
The 10-second client timeout covers connection, greeting and operation.
