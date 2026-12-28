# ADR 0018 — Reversible forgetting in a stopped store

**Status** Implemented. Extends [ADR 0003](0003-memory-lifecycle.md).

## Context

A caller needs to put evidence out of use without losing the option to
recover it. [Testing both backend tombstones](0017-erasure-boundary.md)
showed how a hidden revision could promote an older version and leave
dependent summaries readable. Filtering hits after retrieval also leaves
hidden records in term statistics and candidate limits.

## Decision

Only a trusted local operator with filesystem access can preview and
confirm `forget` or `recover`. Both require the exclusive owner lock, a
private directory and a checkpoint. Neither operation is available to
MCP clients or over the owner socket. Keep the namespace and ID privately
for recovery. There is no ordinary lookup for forgotten IDs.

### Confirmation and storage

Preview returns the number of records changing visibility and an opaque
token. The token binds the canonical path, action, namespace, ID and exact
checkpoint, including the preceding receipt. Recompute the decision
under the same lock on confirmation. Reject changed inputs or a changed
checkpoint. Retrying the last confirmed operation returns its original
result, even after ordinary writes. A later visibility change invalidates
that retry.

Store the explicit roots and last receipt in one checksummed
`palimpsest.visibility.v1` metadata value. One SQLite statement commits
the change. Keep the marker after recovering the final root. Older builds
that enforce [ADR 0015](0015-store-compatibility.md) reject the unfamiliar
key. The checksum detects damage. File permissions and a trusted local
environment remain essential.

### What becomes hidden

Compute the transitive closure from **all** explicit roots on each change
and on open. From a hidden record, hide the following records in turn.

- Every claim that uses it as a premise, including historical claims.
- Corrections and objections that target it.
- Every predecessor it supersedes. This prevents an older version from
  becoming current and covers claims derived from those predecessors.

Keep independent successors and unrelated observations. Drop links
across the boundary, including ordinary associations. Hiding an objection
does not hide its target. An observation can still mention the same fact
in its own text. The operator must handle independent copies separately.

A dependent can be made an explicit root while already hidden. A change
can therefore affect zero records. Recovery removes one root. It never
overrides another root. Ordinary writes use only visible heads and
premises, so a key with no visible heads admits a new claim. If recovery
exposes competing heads, a revision must name all of them. Timestamps
never break the tie.

### Reads, writes and transfers

While any root exists, build a second, in-memory index from visible
records, original timestamps, links and verified vectors on every open.
All namespaces read from this index. This removes hidden records before
FTS statistics, vector selection, graph traversal, limits and cursors.
[Shared ranking](../namespace-ranking.md) still applies among visible
records. Scoring treats hidden IDs exactly like nonexistent IDs. As in
[ADR 0011](0011-selected-record-scoring.md), the unavailable list repeats only
IDs supplied by the caller. A made-up ID yields the same result regardless
of whether the namespace has any hidden records.

Commit ordinary writes with their links and receipts in the original
database. Append the new visible record to the index before returning.
A failed append blocks further reads and writes until restart. Retry
with the same request ID after reopening. Reserve IDs for hidden writes
and writes with a suppressed outgoing link. Even a matching payload
returns `request_mismatch` so guessing a hidden target cannot confirm it.

Passage reuse excludes hidden observations before the row limit. Offline
reindexing processes the full graph with the trusted local encoder so
recovery works after a model change. Report only the visible count.
[Logical snapshots](0014-logical-snapshots.md) contain the visible graph
and omit receipts for trimmed writes. They cannot restore hidden records
or reserve the omitted request IDs. Do not replay old requests into a
filtered copy.

## Consequences

The original store still contains the full plaintext graph, vectors,
indexes, logs and receipts. Anyone with local file access can read or
change them. Backups, external caches and existing archives remain
untouched. This boundary governs supported reads. It offers no physical
erasure, protection from a local administrator, or timing guarantees.

Preview and confirmation read the whole checkpoint. An active mask costs
additional memory and startup work proportional to the visible graph.
Stores without roots skip reconstruction. For a large store use a
foreground owner and wait for readiness before connecting clients.

[Graph tests](../../tests/visibility.rs), [search and reuse tests](../../tests/visibility_search.rs)
and [CLI and MCP tests](../../tests/visibility_cli.rs) exercise this boundary.
