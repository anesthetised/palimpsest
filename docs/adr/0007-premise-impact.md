# ADR 0007 — Finding current claims that depend on a premise

**Status** Accepted

## Context

After a correction an agent may know the original record ID and need to
find every current conclusion that still relies on it. `explain` starts
with a known conclusion. Filtering [review](0006-memory-review.md) would
require a namespace scan and miss dependencies that have no review reason.

## Decision

Expose `impact(id)` through the store, owner, CLI and MCP. Accept an exact
observation or claim version in the active namespace, including a historical
version. Return `namespace`, `premise_id`, `dependents` and `complete`.

Each dependent is a current claim version with an `id`, `key` and one
shortest `path` from that version to the premise, both endpoints included.
Exclude the input itself. Report competing versions separately when they
depend on the input. Keep the same definition of current as `resolve`.

Traverse active, selected `derived_from` links in reverse breadth-first
order. Continue through both current and historical versions. Visit each
ID once, breaking ties within each incoming list by creation time and
then source ID. Only explicit evidence counts. Revision, correction,
disagreement, grouping and common origin alone create no dependency.

In the [delivery example](0001-memory-model.md#acceptance-example), after
C4 replaces C1, `impact(O1)` returns C2 with path `[C2, C1, O1]`.
C1 remains part of the proof. `impact(O3)` returns C4. Following corrections
automatically would conflate these questions. Use the original ID to find
claims still relying on an earlier report.

## Bounds and consistency

One read runs against one owner state. Validate the input and each newly
visited source in the namespace before following it. An unavailable record
or invalid source type fails the request without exposing the linked ID.

Bound the search to 1,024 distinct records including the input, 4,096
evidence edges including repeated destinations and 8,192 IDs across
returned paths. The last limit bounds repeated path prefixes in long
chains. The transport still enforces its own byte limit.

When a limit prevents finishing, return confirmed results with
`complete: false`. A list of incoming links that exceeds the remaining
edge allowance may be skipped in full. Even an empty partial result
leaves the question open. Only exhausting the queue certifies completeness
of the dependent set. The response includes one witness per dependent.
There is no continuation cursor. Resuming correctly would require the
frontier, visited IDs and a consistent snapshot across calls.

## Consequences

Existing evidence and link indexes suffice. No changes to records, writes,
ranking, access counts or provenance are required. Concurrent writers run
before or after this command. A later revision still needs the expected
heads. Use `explain` to check review reasons independently. A dependency
alone says nothing about confidence or whether a conclusion changed.

The operation covers current claims in the visible graph. It cannot
certify physical erasure of historical records or copies under
[ADR 0003](0003-memory-lifecycle.md).
