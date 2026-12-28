# ADR 0016 — What was recorded by a given time?

**Status** Accepted for the offline experiment. No new operation or format.

## Decision

Keep [timeline](0009-temporal-retrieval.md) as a way to page through current
memory. Its exclusive `before` filters hits. A report can show a correction
that arrived after the cutoff. A decision superseded since then can disappear
entirely. [History](0001-memory-model.md) recovers the versions of one claim
but cannot recover all the warnings a reader could have seen at each step.

For historical questions, define a separate **recording-time view**. Given a
fixed archive and namespace, reconstruct the graph recorded **through** T.
This is a statement about the archive. It cannot establish that an agent
read a record, agreed with it or acted on it.

| Question | What the records establish |
| --- | --- |
| What did the store say by Tuesday? | Recompute heads and evidence through Tuesday. The experiment below checks this on a complete fixture. |
| What evidence about Monday is available now? | Read current reports including late arrivals, inspect their optional `occurred_at`, sources and corrections. Check the original premises of past decisions. |
| Which rule actually applied throughout Monday? | A report may give an explicit interval in its text. No structured validity interval or rule for resolving competing accounts is stored. |
| When did this installation first receive an imported report? | A [snapshot](0014-logical-snapshots.md) preserves the source recording time. A local receipt or import log would be needed. |

## Building the view

1. Read a consistent inventory. Scope it to the namespace. Include records
   whose stored `recorded_at <= T` using the stored precision. Include all
   ties together. Event time never substitutes for recording time. Leave an
   absent event time unknown. An arbitrary ID order can stabilize a page
   within a tie but cannot establish which write came first.
2. Keep links declared by those writes. A correction belongs to its
   correcting report, a dispute to the objection and a supersession to
   the revision. Rebuild incoming links from the retained outgoing edges.
   An edge written later between two older records would need its own
   recording time. Today's backlinks cannot date that edge.
3. Enforce [current suppression](0003-memory-lifecycle.md) even on old
   views. If a necessary row, time, target or visibility decision is
   missing, withhold the affected result. Never drop a denied successor
   and silently promote its predecessor. The experiment conservatively
   refuses the entire view when a covered record is denied, its eligibility
   cannot be determined or a visible reference lacks its target. A later
   record outside the cutoff contributes no warning or truncation signal.
4. Only now compute heads, proof paths, review flags, distinct origins,
   previews, counts, cursors and completeness. Keep every competing head.
   A revision changes the head, not an earlier decision's premises.
   A reporting error keeps both accounts and its correction link.
   A new circumstance need not invalidate an earlier observation.
   An [objection](0008-disputed-claims.md) stays unresolved until the
   evidence is reconsidered. No operation infers when a fact stopped
   being true from the time of the next write.
5. Apply limits to that view. Bind pagination to one archive, namespace,
   cutoff and filter. Restart if the inventory or permissions change.
   Incomplete evidence cannot justify a clean assessment. A fixed T alone
   cannot freeze a live database against late imports or clock changes.

## Executable example

```sh
cargo test --locked --offline --test recording_time
```

The [test](../../tests/recording_time.rs) reconstructs each cutoff from a
reopened final store and compares it with a separate store populated only
through that point, also reopened. It normalizes IDs to fixture labels.
The writer supplies the real clock, so the test assigns tied timestamps
and simulates an imported competing head only on stopped temporary stores.

| Through | Expected result |
| --- | --- |
| Monday | Gate A and the map based on it are current and have no warning. |
| Tuesday | The plan moves to B. The map still cites A and needs review for the revision. |
| Wednesday | A report about Monday arrives. Its attribution has no correction yet. |
| Thursday | The attribution is corrected. An objection to A adds a second reason to check the map. |
| Friday | Two plans are current. A new key changes the one-key pages. |
| Saturday | Nine corrections exceed the eight-entry preview. Wednesday's view stays complete. |

The tests also check an empty cutoff, a point between groups, missing
premises and a simulated denial. In contrast, today's `timeline` ending
before Tuesday already excludes the old A plan and flags the map.

## Limits

The reference uses one namespace, single-premise acyclic proofs, known
IDs and a simulated suppression mask. It reconstructs outgoing links only
for these fixtures. It does not provide an inventory API, restore erased
history or reconstruct past search ranking. A trustworthy general reader
would need a complete inventory and a stable snapshot. Exact local arrival
order across ties or imports, later changes to links or visibility, and
machine-queryable validity would require additional write semantics.
