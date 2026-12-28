# ADR 0017 — What would count as permanent erasure?

**Status** No-go on macOS and Linux. Keep permanent deletion disabled.
This assessment adds no operation or storage format. It extends
[ADR 0003](0003-memory-lifecycle.md).

## Context

A reader can recover a report from a reminder even after the report is
gone. A retry can write the same report again. Both occurred in the
[disposable tests](../../tests/erasure.rs) with YantrikDB 0.31.0.

Protect the contents, attribution and recoverable derivatives of specific
records. Consider a client with old requests, a later operator with read
access to the store and its files, and a crash at any step. Assume a
trusted local operator and cooperating writers under the
[owner lock](0002-store-ownership.md). An agent reading a report cannot
authorize erasure. A namespace shares physical storage with its neighbors.

## Decision

Reject a wrapper around either backend tombstone operation. Both break
links needed to suppress earlier versions. A new database built from
survivors could prevent disclosure through the active index, but leaves
the original, old readers and backups to account for. Reversible hiding
needs its own recovery policy and must preserve the evidence.

### Inventory before any future operation

| Location | Copies and required checks |
| --- | --- |
| Records and graph | Include hidden and superseded versions, text, provenance, keys, assessments, summaries and [write receipts](0004-write-replay.md). Check inbound and outbound links, including broken links. Identify independent copies separately. Two reports may share an origin without sharing a fact. |
| Backend operations | [Writes](https://github.com/yantrikos/yantrikdb/blob/1138027af0637d431d904a0873db466c1ef683b9/crates/yantrikdb-core/src/engine/record.rs) can repeat text in the record and deferred extraction payloads. Check applied and pending operations, metadata, vector fingerprints and any staged bytes. A link operation targeting a claim can name the report in its payload. Inspect both endpoints. |
| Shared derived data | Include FTS5 shadow tables, entities, aliases, token statistics, extracted claims and their logs where present. Regenerate shared structures from verified survivors across all namespaces. A reference scan cannot assign every aggregate or unlinked paraphrase to a source. |
| Vectors and memory | Check active, staged and old generations, chunks, indexes in RAM and queued work. [Reindex](../../src/store/index.rs) replaces vectors in place. It cannot certify old pages or logs. Stop all affected owners, including other [passage reuse](0012-passage-reuse.md) destinations that may still hold digests and vectors after releasing the source lock. |
| Local files | Account for the database, free pages, WAL, shared memory, rollback journals, temporary files, interrupted `.palimpsest-*` staging, old store directories and managed archives. Track ownership explicitly. A filename prefix alone grants no permission to delete. |
| Outside the store | Report unmanaged snapshots, restored copies, backups, client transcripts, source documents, diagnostic output and OS copies as outside control. [Semantic reads](../../src/store/recall.rs) pass vectors to the local engine and skip reinforcement. Optional [backend capture](https://github.com/yantrikos/yantrikdb/blob/1138027af0637d431d904a0873db466c1ef683b9/crates/yantrikdb-core/src/engine/capture.rs) via `YANTRIKDB_CAPTURE` can still write candidate IDs and scores to an external directory. |

The backend enables SQLite and FTS5 deletion controls. Check the
[ordinary tables](https://sqlite.org/pragma.html#pragma_secure_delete) and
[FTS index](https://sqlite.org/fts5.html#the_secure_delete_configuration_option)
separately. Keep the [WAL](https://sqlite.org/wal.html) with the database.
Discarding a journal can lose committed work. A successful SQL transaction
alone cannot establish what an older reader can see.

### Inspect and confirm

This is a proposed local protocol. The tests model only its graph counts
and stale scope check.

1. Pause clients, drain workers and acquire exclusive ownership. Require
   a consistent inventory of every affected store and managed copy.
   Refuse an unknown layout, unreachable owner or unresolved journal.
2. Start from the exact selected versions in one namespace. Follow reverse
   premise links transitively through all versions. Inspect predecessors
   that could become current, successors, corrections, objections and
   associations in both directions. Count each object once. Separate
   records to remove, records requiring review and independent survivors.
   A link alone never authorizes collateral deletion. Stop on unresolved
   disclosure, missing evidence, cross-scope references or truncated walks.
3. Display counts by category, blocked checks and external exclusions.
   Unknown counts stay unknown. Keep text, IDs, keys, paths, vectors,
   digests and raw errors out of the report and logs. A fixture with a
   report, plan and reminder has three connected records, one receipt,
   three vectors and two links. A disconnected copy can still exist.
4. Bind a one-use opaque handle to a private manifest under the lock.
   Include operation, policy version, store identities, namespace, roots,
   exact graph and receipts, visibility, generations, file identities and
   contents, managed copies, proposed actions and exclusions. Require
   explicit operator confirmation. Recompute before committing. Reject a
   changed manifest, lost lock, expired handle or restart. Equal counts
   cannot confirm a different root or a reindexed store.
5. Before any destructive step, durably block access to the affected
   scope. A crash must resume verification or leave that scope unavailable.
   Retire old request IDs without exposing their payloads or enabling a
   replay. Require restore and rebuild to check the same durable decision
   before publishing. No such cross-copy mechanism exists in snapshot v1.

### Acceptance matrix

Run `cargo test --locked --offline --test erasure`. The tests use synthetic
stores, the hashed encoder and direct backend calls after stopping the
owner. They show where Palimpsest would break its own guarantees by
delegating deletion to the backend alone. Reassess each counterexample
when the backend or lifecycle changes.

| Required property | Result in the experiment |
| --- | --- |
| Reject stale confirmation | The inspection model distinguishes roots with identical counts and detects reindexing. It binds a single stopped fixture by directory, root and file digest. No external inventory or authorization flow was tested. |
| Remove all recoverable dependencies | **Fails.** The target row loses text, metadata and embedding. A claim and reminder keep the text with no origins or warning. The reminder vector, broken link and link operation survive. |
| Never promote a predecessor | **Fails.** Both `forget_keep_text` and `forget` make the preceding claim current. The dependent reminder loses its premise and remains readable. |
| Reject old writes without disclosure | **Fails.** Keeping the row text lets a retry reveal a hidden ID. Clearing the receipt allows the same observation or revision request to recreate text under a new ID. |
| Survive an interruption | **Fails for physical erasure.** A pinned reader sees the old text after commit. The child exits with a checkpoint pending. The main file still contains the marker. After restart, search excludes the report and returns the unrelated control. |
| Never restore content through a rebuild | **Partial.** Export and reindex refuse the tombstoned store. Reopening keeps the report unavailable. An earlier [snapshot](0014-logical-snapshots.md) restores both the text and retry receipt into a fresh store. |
| Verify the storage medium | **Unproven.** No power-loss, backup retirement, device sanitization or forensic recovery test was performed. Finding a marker proves retention. A negative scan cannot certify erasure. |

## Consequences

On both supported systems, local model-free and E5 stores share the same
SQLite boundary. The experiment establishes specific logical outcomes
for the model-free fixture. E5 also permits passage reuse across stores.
Neither setup can promise physical erasure. Snapshots contain plaintext.
A managed copy would require separate verification. Unmanaged copies,
filesystem snapshots, copy-on-write storage, remapped blocks, swap and
crash dumps have no verifiable retirement mechanism in this application.

Return **unsupported** before starting when guarantees cannot be met.
If a future operation has started and verification fails, report
**incomplete**, keep the scope blocked and preserve recovery state.
Reconsider only with tested prevention of resurrection, interruption
tests at every publication boundary and evidence for the declared
storage environment. Never silently narrow a request for physical
erasure to hiding records from search.
