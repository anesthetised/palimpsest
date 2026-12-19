# ADR 0010 — Bounded evidence for selected records

**Status** Implemented

## Context

A correction may only say “Use the other gate.” Its meaning depends on the
original report. A current plan may still refer to a premise that someone
revised. A caller can reconstruct both cases through separate reads, but a
write between reads can change the graph during reconstruction.

## Decision

Expose one read-only `context` operation under the existing exclusive owner.
The caller selects 1–20 exact IDs from the active namespace in priority order.
An unknown or out-of-scope ID fails the request. The owner reads the graph
without interleaving other commands, running inference or reinforcing hits.

Visit each distinct root first in input order, then walk breadth first. Emit
each ID once and keep the direct links on its record. Equal text or equal
origins never merge records.

- For observations, enqueue correcting reports, the reports they correct
  and explicit disagreements. Retain full text, origin, attribution and times.
- For claims, enqueue successors, objections, exact premises and predecessors.
  Keep the version's assessment, current flag and bounded explanation.
  Follow revisions in both directions so an old premise can be compared
  with its successors. Preserve the original evidence of each version.
- Leave loose associations and reverse dependencies to `get` and `impact`.
  The operation does not search for records about the same subject.

The order within each directed link group follows creation time and ID.
Disputes visit incoming links first. Only premises contribute to the origins
in a claim explanation. As in [ADR 0008](0008-disputed-claims.md), an
objection can trigger review without becoming supporting evidence.
Historical versions may have clean premises. Current versions may still
need review. Check both flags.

## Limits

The default budget is 8192 bytes and the maximum is 262144. Count compact
UTF-8 JSON of the shared result including metadata, escaping and omissions.
Allow for timestamp serialization across the owner socket. CLI and MCP
envelopes, including the MCP text copy, are outside this budget. If the
metadata alone cannot fit, return `invalid_input`.

Consider at most 64 records and 512 adjacency entries, including repeated
destinations. Each claim also uses a separate 64-node explanation limit
with the same bound on review reasons. If adjacency or proof expansion
exceeds a limit, omit the affected record and flag the traversal. The
caller can still inspect individual records using other operations.

Keep whole items in traversal order. Continue through an oversized item
so its correction can still fit. Finalize metadata before filling any
remaining space with up to 20 omitted IDs. A record can refer to an ID
outside the returned items. Check `complete` before relying on the bundle.

## Consequences

A single call may read and transmit more evidence than a targeted lookup.
The caller chooses when to use it. Completeness covers the specified walk
only. It cannot guarantee that a question is answerable or that sources
agree. This operation adds no stored data and needs no migration.
