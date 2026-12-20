# ADR 0012 — Reuse observation vectors during a rebuild

**Status** Implemented

## Context

An application may use Palimpsest as a disposable search index over
editable documents. Rebuilding after one deletion repeats inference for
every surviving passage. A persistent shared cache would retain derived
data after the application removes the old store.

## Decision

Offer `Store::open_reusing_passages` and the E5 owner option
`serve --reuse-passages-from DIRECTORY`. Require a fresh destination.
Take both owner locks before reading vectors. Open the source only as
an immutable, read-only SQLite attachment. Require a checkpointed source
because immutable mode ignores outstanding journals. Detach and release
the source before starting workers or accepting requests.

Require the same [vector space](0005-vector-space.md) in both stores.
Check each row against the source's active generation, treating a missing
row generation as zero. Generation numbers are local to each store.
Read active, unstaged Palimpsest observations from hot storage. Skip
incompatible model tags, invalid vector lengths, nonfinite values and
vectors outside the unit norm tolerance.

Consider at most 8,192 eligible rows in rowid order, with at most 16 MiB
of vector payload and 1 MiB of namespace and text per row. Retain only
the validated vectors and BLAKE3 digests of the length-framed namespace
and exact text bytes. Use this table only for observation passage
inference. A miss runs the encoder. Query inference, claim writes and
[request replay](0004-write-replay.md) keep their usual behavior.

## Consequences

The application replays its current observations, attribution and links.
The destination assigns new IDs and recording times. Duplicate text can
share computation while preserving separate origins. No source records
or receipts are imported. Existing stores require no migration.

The table remains private to this owner until shutdown. It can contain
vectors for omitted observations. No additional cache file is written.
The operator remains responsible for the original store, any snapshots
and the lifetime of the rebuild process. This operation provides no
erasure guarantee.
