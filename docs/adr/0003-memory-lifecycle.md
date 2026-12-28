# ADR 0003 — Revision, reversible forgetting and erasure

**Status** Revision and [reversible forgetting](0018-reversible-forgetting.md)
are implemented. [ADR 0017](0017-erasure-boundary.md)
records the checks that keep physical erasure disabled.

## Context

A corrected report may still explain a past decision. A request to hide or
erase that report has different consequences for its derived claims.

## Decision

| Operation | Ordinary lookup | History and dependencies |
| --- | --- | --- |
| `supersede` | Resolve the new version. | Retain the old version and flag its dependants for review. |
| `forget` | Hide the record from ordinary retrieval. | Retain it for explicit recovery. Suppress dependent claims that could disclose it. |
| `purge` | Remove the content irreversibly within the declared scope. | Remove recoverable copies, including derived material that can reveal the content. |

A hidden or erased head must never cause an older version to silently
become current. Apply visibility rules to direct reads, search, exports,
explanations and caches alike. Restoration after forgetting must respect
other hidden sources and any intervening revisions.

Before erasure, enumerate the affected evidence, summaries, indexes,
embeddings, logs and other retained copies. Show the impact without echoing
sensitive content. Require explicit confirmation for the affected scope.
Report storage outside the operation's control, such as external backups.
If complete removal within the declared scope cannot be guaranteed, return
an unsupported or incomplete outcome. Never equate a database tombstone
with successful erasure.

## Consequences

A conservative implementation may hide more than strictly necessary.
Deletion can break a provenance chain. Explanations must surface that gap
without reconstructing removed content. Keep destructive operations disabled
until recovery, restart and disclosure tests enforce these guarantees.
