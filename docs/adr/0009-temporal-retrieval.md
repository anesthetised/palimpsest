# ADR 0009 — Recording order and context in search results

**Status** Accepted

## Context

A relevant excerpt can describe an obsolete deadline. Its correction
may share no words with the original. A caller asking for the latest
report also needs a stable way to page past unrelated recent records.

## Decision

Keep relevance ranking and its one-hit-per-key budget in `recall`.
Provide a separate `timeline` operation over active observations and
current claim versions. Filter by namespace, optional FTS5 phrase and
exclusive recording cutoff before applying the limit. Order by recording
time and record ID, both descending. Look up the cursor ID in the same
namespace so a client need not round-trip a floating-point timestamp.
A matching record owns its position even when another head shares its
key. Showing all current heads prevents silently selecting a winner.

Both operations preview explicit corrections and disagreements under
the same owner as the hit. Start from an observation's incoming corrections
and disagreements in either direction, or the correction and contradiction
edges identified by a claim's explanation. Follow subsequent corrections
breadth first. Stop at eight previews per observation or version and
signal truncation. Keep direct IDs and the full inspection operations.
Ordinary associations do not establish errors. Preserve the [review
rules](0008-disputed-claims.md), attribution, ranking and confidence.

## Consequences

Each page sees current links and heads, including changes made after a
cutoff. Pagination does not freeze state across concurrent writes. A
superseded cursor can still locate its position while the record exists.
Imported reports can be recorded long after the events they describe.
To reconstruct earlier interpretations, inspect explicit version history.

The extra link and excerpt reads increase response size and latency.
Phrase lookup uses the existing text index, and time ordering can require
sorting matches. No schema change, re-embedding or new write is needed.
