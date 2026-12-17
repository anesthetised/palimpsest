# ADR 0008 — Explicit disputes in claim explanations

**Status** Accepted

## Context

An agent resolving a known key could miss a disagreement visible in
[review](0006-memory-review.md). A calendar entry might still look reliable
after a report explicitly challenged the deadline used to create it.

## Decision

During the existing breadth-first evidence walk, check incoming
`contradicts` links on the requested claim and every claim version in
its proof, including historical versions. Each objection sets
`needs_review` and produces a `contradiction` reason in `explain` and
`resolve`. Give one shortest path per disputed version and objection.
The last two IDs are the disputed claim and the reporting observation.
The walk stops at that edge. Only explicit premises contribute origins.

`review` keeps the single `contradiction` entry on the reporting observation
and adds a `disputed_claim` path on each affected current claim. Existing
proof and output limits apply. Claim hits in `recall` and key summaries
in `discover` reflect the same flag. [Impact](0007-premise-impact.md)
continues to follow evidence alone.

A correction to an objection may change only a detail. Preserve the
dispute and inspect the objection's corrections via `get`. A new claim
version inherits this warning only if its evidence still depends on
a disputed version. Supersession by itself creates no dependency.
There is no operation to retract an objection in place.

Keep disagreements between observations visible through `get` and
`review`. A summary can accurately state that two sources disagree.
Flagging every use of those observations would keep the warning on
that summary indefinitely.

## Consequences

The owner computes these paths at read time, including for existing
links. No migration, assessment update or change to ranking is required.
An extra incoming link lookup per claim and validation of each objection
add read cost. Existing traversal limits can now be reached sooner.
Consumers that match reason codes exhaustively need to handle the new
values. Each read sees a single owner state. A subsequent writer can
add a dispute without changing the current heads, so a successful
expected-head check alone does not certify that evidence stayed unchanged.
