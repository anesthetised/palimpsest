# ADR 0001 — Memory records and their provenance

**Status** Accepted

## Context

An agent must be able to revise a conclusion without rewriting what someone
reported. A correction can affect several conclusions, including conclusions
that cite other conclusions. A record can still be the latest revision of a
claim even though its evidence has changed.

## Decision

Palimpsest owns identity, version history, provenance and consistency checks.
The caller owns the vocabulary of each namespace, the meaning of its keys
and the judgment behind each claim. The core has no built-in topics.

Use two record kinds.

- An **observation** records an event or report. It carries a source reference,
  attribution, the time of recording and, when known, the time of the event.
  A report establishes what was said. The statement itself may be mistaken.
- A **claim** expresses an interpretation under a stable key in a namespace.
  Each version has a distinct record ID, an author, an explicit assessment
  and at least one source record. A hypothesis remains tentative
  even if it is the only version.

A source reference identifies an origin such as a message or document version.
Several records can share one origin. For evidence accounting, follow the
derivation graph to the original observations and deduplicate known origins.
Different IDs alone do not establish independence.

### Claim assessment

The author records `confidence`, `basis` and `rationale` on each claim
version. Palimpsest computes `needs_review` separately from the evidence
graph. A well-supported claim can need review.

| Confidence | Meaning |
| --- | --- |
| `unassessed` | The author has not assessed the claim. This state sits outside the scale. |
| `tentative` | The claim is plausible, but substantial alternative explanations remain. |
| `supported` | The evidence justifies using the claim in further reasoning. |
| `well_supported` | Strong direct evidence or independent corroboration supports the claim. |

For an assessed claim, record one or more grounds in `basis` and a brief
`rationale` explaining why the cited evidence warrants that level of
confidence. An unassessed claim still needs provenance.

| Basis | Meaning |
| --- | --- |
| `direct_statement` | A source explicitly states the claim. |
| `direct_observation` | The author observed the relevant event or state firsthand. |
| `inference` | The author drew a conclusion from the cited premises. |
| `independent_corroboration` | Independent origins agree. Explain what establishes their independence. |

Changing the assessment creates a new revision, even if the wording stays
the same. Retrieval rank, access frequency and repeated interpretations of
one origin never raise confidence automatically. Preserve external numeric
measurements with their source and method in metadata. Do not convert them
into an author's confidence level automatically.

### Relations

| Relation | Direction | Effect |
| --- | --- | --- |
| `derived_from` | Claim → specific observation or claim version | Records a premise used to reach this conclusion. |
| `corrects` | Observation → earlier observation | Records an explicit correction while preserving the original report. |
| `supersedes` | Claim → earlier claim version(s) under the same key | Replaces the listed versions in current lookup. |
| `contradicts` | Record → conflicting record | Exposes a disagreement in both directions. Neither side wins automatically. |

A correction needs an explicit target. A later change in circumstances can
be a new observation without making a previous observation inaccurate.
Each edge names a concrete record. Reject missing targets and cycles in
derivation and revision chains. Keep provenance within the namespace.

### Read behavior

`resolve(namespace, key)` returns every current version of the claim, its
assessment and any review reasons. Zero versions means the key is unknown.
Multiple versions represent an unresolved choice. Never silently pick one.

For each current version, follow its premises transitively. If an observation
has a correction or a premise cites a superseded claim, return
`needs_review` with the affected IDs and the path to each reason. Compute this
at read time initially. A review reason does not prove a claim false.
The caller decides whether to revise it. Never silently substitute a new
premise into an old argument. [ADR 0008](0008-disputed-claims.md) also
flags explicit challenges to the requested version or any claim in its proof.

`history` follows revision edges. `explain` follows the exact evidence used
by the requested version, preserving earlier evidence even after correction.
A similarity search can suggest a key. Resolve it before using its contents
as current guidance.

### Write behavior

`observe` stores a report, optionally with a correction target. `derive`
creates a claim for an absent key. `revise` creates a new version referencing
the expected current set and the evidence for the new conclusion.

Serialize the comparison and write per store across clients, including
independent CLI and MCP processes. Compare the entire expected set, including
the empty set on first creation. A mismatch returns the actual IDs for
reconciliation. Store the new version and its edges atomically. Independently
committed observations survive rejected revisions.

The YantrikDB adapter can map `corrects` to `custom:corrects`. Its
`fact_key_heads` lookup supplies candidate versions. Palimpsest computes
review reasons and guards concurrent creation. A lock scoped to a single
process cannot protect a store shared by several processes.

## Acceptance example

1. Record O1 reporting a Friday deadline and O2 reporting SFTP delivery.
2. Derive C1, “Upload via SFTP by Friday”, from O1 and O2. Set confidence
   to `well_supported` with basis `direct_statement` because the delivery
   instructions explicitly specify both the deadline and protocol. Derive C2,
   “Review on Thursday”, from C1. Derive C3, “Use SFTP”, from O2 alone.
3. Record O3 correcting O1 to Wednesday. C1 and C2 need review. C3 does not.
   Resolving C1 now returns both `well_supported` and `needs_review: true`.
4. Revise C1 to C4 using O3 and O2. C4 now resolves without a warning.
   C2 still references C1 and needs review until separately reconsidered.
5. Reject a concurrent attempt to replace C1 again. After reopening the
   store, C4 is the sole current revision for its key. Explaining C1 still
   returns O1 and O2 and the original assessment.
6. Read C2 repeatedly and cite it in several summaries. Its confidence
   stays unchanged and the summaries add no independent origins.

## Consequences

Read-time traversal costs more than a head lookup. Bound the work and
report incomplete traversal explicitly. An incomplete check cannot certify
a clean result. The first implementation needs no background inference
service. A business rule for interpreting a correction remains the caller's
responsibility.

[ADR 0002](0002-store-ownership.md) defines the write boundary.
[ADR 0003](0003-memory-lifecycle.md) governs visibility and erasure.
