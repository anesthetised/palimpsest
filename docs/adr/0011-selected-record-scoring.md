# ADR 0011 — Scoring selected records

**Status** Implemented

## Context

A caller comparing known versions needs a similarity for each one.
Filtering a ranked search can lose a candidate when unrelated records
occupy the result window. Search also groups current claims by key and
omits earlier versions.

## Decision

Expose a read-only `score` operation under the same owner as `recall`.
Require a semantic encoder. Encode the query once, then look up each
selected passage directly by namespace and record ID. Compute the dot
product of the two unit vectors, including zero and negative values.
Return only IDs, scores and batch metadata. Leave vectors in the owner.

Accept up to 256 IDs per request to bound work while the owner serializes
other commands. Keep the first occurrence of each ID. Return scores and
unavailable IDs in input order within each list. Missing, inactive and
out-of-scope IDs share one outcome. A complete response has a score for
every distinct input ID.

The [owner's vector space](0005-vector-space.md) is fixed until shutdown.
Check each stored generation against the active one and verify the space
tag when present. Treat a legacy null generation as zero. An incompatible
or malformed vector fails the operation. Return the generation so callers
can detect a rebuild between batches in one store.

## Consequences

Work scales with the selected set. A caller splitting a longer list pays
for one query inference per batch. A generation identifies a rebuild
within a store. Ordinary writes can still occur between requests.

IDs retain their exact versions, including superseded claims and corrected
observations. The caller checks their status separately. Scoring leaves
retrieval rankings, assessments, provenance and access counts unchanged.
Existing stores need no migration.
