# Offline graph contract

Run the [reference histories](../tests/contract/model.rs), [store checks](../tests/contract.rs)
and [process tests](../tests/service.rs) against temporary stores. All inputs are synthetic.
With the locked dependencies already cached, these checks need no network or model files.

```sh
cargo test --locked --offline --test contract --test service
cargo test --locked --offline --test memory --test review --test replay --test snapshot
cargo test --locked --offline --lib store::impact
```

## Reproduce a history

Each test pairs two seeds in separate namespaces of one store. Both use the same
keys, reports and origins. The pairs are 0/7, 1/6, 2/5 and 3/4. The test checks
the graph after each attempted write and again after reopening. Failure output
includes the seed and the trace up to the first failing check. To save one pair
for a regression, capture its output and keep the failing prefix.

```sh
cargo test --locked --offline --test contract seeds_1_and_6 -- --nocapture > /tmp/graph-1-6.log 2>&1
```

Numbers identify operations from zero, including rejected attempts. Store IDs and
wall-clock times can change between runs. The seed toggles three optional premises.

| Step | Operation | Expected outcome |
| --- | --- | --- |
| 0–2 | Report twice from `dispatch`, once from `audit` | Three records, two origins |
| 3–5 | Derive `base` from 0, `left` from 3 and 1, `right` from 3 | Seed bit 0 adds 2 to `right` |
| 6–7 | Derive `join` from 4 and 5, `independent` from 1 and 2 | Seed bit 1 adds a shortcut from 6 to 3 |
| 8–9 | Correct 0, revise `base` from 3 using 8 | Seed bit 2 keeps 3 as an explicit premise of 9 |
| 10–12 | Dispute 3, correct 8, correct 10 | The dispute still applies to 3. The correction to 8 flags 9 |
| 13–14 | Revise `base` expecting [3] then [3, 9] | Both conflict with actual [9]. The graph stays unchanged |
| 15 | Revise `left` from 4 using 9 and 11 | Heads are 9, 15, 5, 6 and 7 for the five keys in creation order |

At the end, `impact(0)` includes 5 and 6. Bit 2 adds 9 and 15. Record 7 stays
clean even though 1 shares its origin with 0. Record 6 still cites 4. Its review
reasons end in 4 → 15, 3 → 9, 3 → 10 and 0 → 8. Both arms of the diamond can
justify a shortest path to 3 unless bit 1 provides the shorter direct edge.

## How to compare a store

The model uses only the Rust standard library. It enumerates every premise path
in these small acyclic histories, then matches changes against the reached versions.
It counts distinct supporting origins and computes dependents from the forward
paths of current heads. Each returned witness must be a real path of minimum
length. Missing, duplicate or extra results fail. Equal-length alternatives are valid.

To try another implementation, reuse `history`, `Graph::apply` and `Graph::proof`.
Adapt the public writes and reads in `Run`, mapping successful operation numbers
to opaque record IDs. Preserve the namespace, revision links, conflict payloads
and completeness signals. The model has no database, owner or receipt logic.
A second database would need its own transaction and recovery tests.

| Guarantee | Additional checks and expected outcome |
| --- | --- |
| [Versions and provenance](adr/0001-memory-model.md), [lifecycle](adr/0003-memory-lifecycle.md) | [Memory](../tests/memory.rs) and [snapshot](../tests/snapshot.rs) cover imported competing heads, historical reads and independent corroboration. Supersession retains the old proof. |
| [Ownership](adr/0002-store-ownership.md), [replay](adr/0004-write-replay.md) | [Service](../tests/service.rs) races first writes and loses replies. One winner and its exact premises survive reopening. The rejected request ID remains available. [Replay](../tests/replay.rs) also checks receipts on historical versions. |
| [Review](adr/0006-memory-review.md), [disputes](adr/0008-disputed-claims.md) | [Review](../tests/review.rs) covers cutoff, grouping, empty pages and 64 versus 65 two-ID dispute paths. Over-budget proofs appear in `incomplete_ids`. |
| [Impact](adr/0007-premise-impact.md) | [Contract](../tests/contract.rs) fills all 8,192 path IDs. One more dependent makes the result partial. [Unit tests](../src/store/impact.rs) isolate node, edge and path limits. |
| [Timeline](adr/0009-temporal-retrieval.md), [context](adr/0010-evidence-context.md) | [Memory](../tests/memory.rs) checks pagination, preview limits and the full UTF-8 envelope at size and size minus one. [Contract](../tests/contract.rs) checks 64 versus 65 proof nodes and the last byte of metadata. An unchecked claim is omitted even when no omission ID fits. |

## Recovery and limits

The CLI revision test discards the reply, stops the owner and retries the same
request through MCP. The original ID must return despite the stale predecessor.
Changing the premises must yield `request_mismatch` and preserve both versions.
A separate socket test disconnects after the first response byte.

Recovery requires retaining the request ID and payload, reconnecting to an owner
and resending the operation. The receipt lookup can scan the namespace. Resolve
the key separately for its current state. The suite measures neither recovery
time nor retrieval quality. It covers process loss after commit. It gives no
guarantee about power loss, every possible interleaving, forgotten records or
physical erasure. The generated histories have one head per known key and fit
on a single page. A partial traversal never establishes a clean result.
