# ADR 0014 — Move a logical graph into a new local store

**Status** Implemented for stopped stores

## Context

An agent may have no independent copy of its memory. Replaying a list of
public writes assigns new IDs and times and can lose old retry receipts.
A physical copy ties recovery to one database layout. Passage reuse is
useful only if the caller still has the underlying evidence.

## Decision

Use an explicit local operation with trusted filesystem paths. Export
locks the source as in [ADR 0012](0012-passage-reuse.md) and reads a
checkpointed, immutable attachment. No encoder or normal owner startup is
needed. A nonempty WAL or rollback journal requires a clean shutdown with
a compatible owner. Never remove those files to force an export.

Transfer the visible graph of all namespaces together. Under
[ADR 0018](0018-reversible-forgetting.md), omit hidden records, links to
them and request receipts for records with trimmed outgoing links.
Version 1 accepts active hot records written by Palimpsest and active
selected links. Reject other lifecycle
states, unknown metadata and unsupported link types. The archive is a
UTF-8 file comprising the line `palimpsest-snapshot-v1`, a second line
containing the lowercase BLAKE3 checksum of the remaining bytes, then one
compact JSON object with `records` and `links`. Lines end in LF. The
checksum provides no authentication or encryption.

- Records retain insertion order, exact ID, namespace, text, original
  recording time in decimal seconds as a string, typed metadata and the
  optional request ID and digest from [ADR 0004](0004-write-replay.md).
  The event time, when known, stays distinct from the recording time.
  Treat digests as opaque historical receipts. The original write may
  have had different input ordering from the stored graph.
- Each link contains source, target and kind in original traversal order.
  Keep premises, revisions, corrections, disagreements and ordinary
  associations separate. All targets must already exist in the same
  namespace at the source's insertion point. Validate the graph before
  creating a destination. Derive heads and review flags from links.
- Keep indexes, vector data, access history, backend operation logs,
  model files, locks and external application state out of the archive.
  Re-encode every passage with the chosen local model. Relevance scores
  and internal generation numbers may change.

Restore writes to a new private sibling directory. The regular workers
drain the write queue during reconstruction. Close the store and read its
logical contents back before publishing it. A mismatch fails the restore.
Use the same staging pattern for the private archive file. Publish with
an atomic no-replace rename on macOS and Linux. A final directory sync
error can leave a complete destination in place. Inspect it before retrying.
A hard interruption may leave private `.palimpsest-*` staging material.
Treat it as sensitive and verify no operation owns it before cleanup.

## Consequences

The commands do not merge, change namespaces, resurrect suppressed records
or open a user's database for migration. Version 1 holds the graph in
memory and caps the encoded archive at 64 MiB. Peak memory can exceed the
archive size. Export depends on the pinned source schema. Future changes
need explicit reader compatibility checks and migration tests. A larger
streaming format, selective transfer, lifecycle support, provenance
authentication and physical erasure require separate decisions.

The [round-trip tests](../../tests/snapshot.rs) compare public reads after
reopening, verify re-encoding and replay, and exercise queue pressure.
Module tests cover malformed data, interruption and destination races.
