# ADR 0006 — Finding evidence for review

**Status** Accepted

## Context

An agent can inspect a claim when it knows which one to check. It also
needs a way to find records worth revisiting. Retrieving the same evidence
repeatedly must never turn it into additional corroboration.

## Decision

Expose `review` through the local owner, CLI and stdio MCP. Accept three
optional arguments. `before` is an exclusive Unix time cutoff in seconds
for the recording time of current claim versions. Omission disables age
checks. `after` is the last scanned record ID. `limit` bounds records
examined on a page, including records that yield no candidates.

A page contains `namespace`, `candidates`, `next_after` and `incomplete_ids`.
Each candidate identifies a record, a count of distinct origins and
one or more reasons with links to the evidence.

| Reason | Evidence |
| --- | --- |
| `corrected_premise` | Path from a current claim through the original premise to the correction |
| `revised_premise` | Path through a specific earlier claim to its successor |
| `contradiction` | Explicitly conflicting records, with neither side selected as true |
| `disputed_claim` | Path from a current claim through the [disputed version](0008-disputed-claims.md) to the objection |
| `unsummarized` | Related reports with distinct origins that lack a shared current summary |
| `age` | Recording time of a current claim older than the supplied cutoff |

Follow `next_after` even on an empty page. Each call observes one consistent
owner state. A later call can see intervening writes. An exhausted
traversal budget must identify the affected records. A scan with any
incomplete IDs cannot certify that all evidence has been reviewed.

## Explicit links

On `observe`, the caller can name one conflicting record with `contradicts`
and one earlier observation with `related_to`. Validate all IDs in the
current namespace before committing the report and links together. Reject
a correction and a contradiction aimed at the same target. Contradictions
are visible from both ends through `get`. Review reports the pair once,
on the observation that declared it. A later correction or revision
preserves the original disagreement.

Group observations by their direct `related_to` target. Skip corrected
observations and count each origin once per group. A current claim citing
the target and a linked report directly covers that pair. A second copy of
the same linked origin cannot reopen a covered pair. Revising away the
shared evidence can make a pair eligible again. Do not infer topic
membership from similar text, time, or a chain of unrelated links.

For claims, `origin_count` measures distinct origins in the original
premises. For observations it counts the observation and the uncovered
origins presented with it. An opposing record adds no supporting evidence.
The caller still decides whether any two origins are independent.

## Consequences

The store uses native `contradicts` and `custom:related_to` edges. Existing
records require no migration. Absent optional fields preserve the original
digest input for write retries. Explicit links change that input. Existing
stores can surface corrected premises immediately. Reports without explicit
links cannot form a group by similarity alone.

Review scans up to 50 current records per call. For each, the review
budget allows 128 nodes in a proof, 128 IDs across returned proof paths
and up to 128 neighbors per link lookup. Omit an over-budget candidate
and report its ID in `incomplete_ids`. Inspect it with `get` or use the
larger traversal budget of `explain` for claims. Starting another page
does not retry the incomplete record.

Keep the caller in charge of interpretation. Use `get` and `explain` to
inspect exact records before proposing a new claim. If a revision is
warranted, resolve the key and explicitly supply the expected heads.
Review never writes a summary, selects a winner, changes an assessment,
updates usage counts or hides an older record.
