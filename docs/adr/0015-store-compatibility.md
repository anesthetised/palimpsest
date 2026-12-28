# ADR 0015 — Check the store before backend startup

**Status** Implemented for YantrikDB 0.31.0. Supersedes the fallback for
unmarked stores in [ADR 0005](0005-vector-space.md).

## Context

Opening a file through YantrikDB can run schema migrations and recovery
before Palimpsest has read a single record. The [owner handshake](0013-owner-protocol.md)
happens later. Even a read request can start a new owner.

## Decision

Hold the exclusive owner lock from inspection through use. Only the absence
of `memory.db` **and** its WAL, shared memory and rollback journal permits
initialization. An empty file, an orphan sidecar or an unfinished rollback
journal needs investigation. The files must be regular, owned by the caller
and have one link. Use a trusted directory with cooperating processes.

Before passing an existing file to the backend, attach it read-only to a
fresh in-memory reference database. Open a checkpointed file as immutable.
For owner startup and reindexing with a nonempty WAL, use a normal read-only
attachment so committed WAL frames count. SQLite can update shared memory
in that case. Export and passage reuse still require a checkpoint.

Accept only the current physical format. A logical snapshot bridges the
two backend versions.

- SQLite application ID and user version are zero. The non-internal schema
  definitions must match the pinned backend in both directions. Ignore page
  placement and SQLite statistics. Reject even additional custom indexes.
- Require backend schema 58 and a canonical, nonnegative active generation.
  Refuse pending erasure or file scrubbing before opening the backend.
  Every memory must have the Palimpsest source. Recognize only the
  structured vector space marker and the optional
  [visibility marker](0018-reversible-forgetting.md) under `palimpsest.*`.
- Ordinary opens require the configured encoder to match. Explicit offline
  `reindex` can replace a known space. Reuse requires the same semantic
  space and a fresh destination.
- Never infer an encoder for an existing unmarked store. The sole recovery
  exception is **export** of a populated, otherwise recognized layout.
  Validate all logical records, links and receipts under the rules of
  [ADR 0014](0014-logical-snapshots.md). Reject unsupported lifecycle
  states, foreign rows and unknown metadata rather than dropping them.

An unrecognized format produces `incompatible_store`, including on CLI or
MCP auto-start. A socket protocol mismatch remains `incompatible_owner`.
These checks identify the layout. They neither authenticate the file nor
validate every record during normal startup.

## Crossing the schema boundary

Palimpsest v0.7.0 uses schema 56. [YantrikDB 0.31.0](https://github.com/yantrikos/yantrikdb/releases/tag/v0.31.0)
can renumber operations for sync, remove the content of previously
forgotten records and rewrite an existing database on first open.
Even a file stamped 58 may have unfinished work. The
[startup routine](https://github.com/yantrikos/yantrikdb/blob/1138027af0637d431d904a0873db466c1ef683b9/crates/yantrikdb-core/src/engine/erase.rs)
can resume when `erase_backfill_467` or `erase_scrub_467` is pending.
The same preflight check applies to owner startup, offline reindex,
export and passage reuse. Snapshot export also rejects records with
`erased_at` set.

The [logical format](0014-logical-snapshots.md) stays at version 1.
The socket contract stays at revision 1. A v0.7.0 owner can still serve a
new client from the old store, so stop all writers before making the copy.
The backend's destructive `forget` cannot implement
[reversible forgetting](0003-memory-lifecycle.md).

## Upgrade and rollback

1. Stop all clients and the original owner. Retain the entire original.
   Rehearse on a disposable copy. Use a release that understands the source
   to [export a logical snapshot](../stores.md#move-a-stopped-store).
   If a reader rejects the layout or cannot account for all data, stop.
   Never edit version markers, remove journals or open an unknown newer
   format with an older executable.
2. Restore with the candidate into a new directory. This re-encodes all
   passages. Verify IDs, namespaces, current and historical claims, disputed
   and corrected evidence, and idempotent write retries before switching.
   If interrupted, inspect the destination and any private staging material
   as described in ADR 0014. Retry to an unused path.
3. Before any new writes, rollback means pointing the original binary at
   the untouched original. After new writes, preserve both stores and
   reconcile them before switching. Binaries before v0.7.0 lack this
   format check. Never point them at a new database.

A future dependency upgrade must explicitly review the schema pin, data
that migrations might discard, and the snapshot readers on both sides.
There is no automatic migration or downgrade. The extra in-memory setup
and schema comparison apply once per open.

[Refusal tests](../../tests/compatibility.rs) check database and WAL bytes.
[Snapshot tests](../../tests/snapshot.rs) interrupt reconstruction, retry
and compare the resulting graph. Run the cross-release test separately
with a trusted v0.7.0 binary.

```sh
PALIMPSEST_PREVIOUS=/absolute/path/to/palimpsest-v0.7.0 \
  cargo test --locked --test snapshot previous_release_and_candidate -- --ignored
```
