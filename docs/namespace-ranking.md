# Namespace scope and search ranking

Writing to B can change which record A receives at `limit: 1`. A still
receives only its own records. Use **separate stores** when another
corpus must have no influence on ranking or candidate selection. That
includes independent evaluation splits.

A namespace scopes operations within one trusted [owner](adr/0002-store-ownership.md).
The caller controls who can select a namespace or access a store. Each store
has one [vector space](adr/0005-vector-space.md), and a
[snapshot](adr/0014-logical-snapshots.md) includes every namespace.

## What depends on the rest of the store?

| Read | Scope and limits |
|---|---|
| Record and evidence reads | Keys, heads, IDs, revisions and links resolve within the selected namespace. Writes and snapshot restore check link targets. Correction and disagreement previews can extend beyond the hit limit but stay in scope. |
| [Timeline](adr/0009-temporal-retrieval.md) | Namespace and optional phrase filter precede pagination. Recording time and ID order the matches, so BM25 statistics have no effect on order. |
| Lexical recall | SQL filters by namespace, active status and supersession before the candidate limit. SQLite FTS5 computes BM25 from the shared text index. Document counts, term frequencies across documents and average length can change rank and membership of a limited page. Record ID breaks ties. The API returns a term match and snippet, without the numeric rank. |
| Semantic recall | A shared vector search supplies candidates. Namespace filtering and a bounded supplemental search can recover local candidates. The reported similarity is one component of the backend's ranking. Diversity selection can discard near duplicates. |
| [Selected scoring](adr/0011-selected-record-scoring.md) | For known IDs, `score` reads exact local versions without a candidate search. With fixed query and passage vectors their dot products are independent of other records. A supplied out-of-scope ID is echoed in `unavailable_ids` like a missing ID. The generation belongs to the store. |

Both [recall paths](../src/store/recall.rs) request up to three times the
hit limit before grouping claims by key and checking current versions.
Semantic recall also drops nonpositive similarities. Neither a full page
nor a short one certifies exhaustive retrieval. A preview's `complete`
flag describes that preview alone.

With YantrikDB 0.31.0 defaults, the initial vector search requests up to
20 times that candidate budget across the store. If fewer than half of
the requested pool (bounded by index size) survive filtering, the backend
can score the remaining eligible namespace records directly. It skips
this step above 100,000 remaining eligible records. Other namespaces can
therefore affect which candidates get considered. The fallback and its
thresholds are backend details, with no promise of stable top-k membership.

## Controlled comparison

Run the [offline tests](../tests/namespace_ranking.rs) and
[lexical cost probe](../examples/namespace_ranking.rs) on temporary stores.

```sh
cargo test --locked --test namespace_ranking
cargo run --locked --release --example namespace_ranking
```

The tests copy A through a snapshot to hold IDs, times and links fixed.
They compare whole hits against A alone, including labels, versions,
links and previews. For lexical `zephyr quokka`, A has `zephyr entry`,
`quokka entry` and five nonmatching reports. Two of those reports supply
a correction and an objection. The first hit at limit 1 always matches
the first hit at limit 20.

| B's indexed reports | A's two hits in order |
|---|---|
| None | Equal BM25, ascending ID |
| Five `quokka` | `zephyr entry`, `quokka entry` |
| The same five plus twelve `zephyr` | `quokka entry`, `zephyr entry` |

The separate semantic test uses fixed 384-dimensional unit vectors.
A's superseded claim scores 1 by cosine, its current version 0.75, and
two distinct observations tie at 0.5. B adds 127 matches at 1, including
a claim under the same key. This exceeds the initial search windows of
60 and 120 for limits 1 and 2. Both stores returned A's current claim
first, either tied observation in the next slot and both at limit 20.
This small case showed no loss of local results. It establishes no general
tie order or recall rate for larger indexes.

## Cost of local BM25

The probe seeds 128 synthetic observations in A and 896 in B using the
hashed encoder. A has 16 `zephyr` and 32 `quokka` matches. B has 784 and
112 respectively. It builds an extra external-content FTS5 index per
namespace in a stopped, exclusively locked copy of the shared store.
The local index and separate A store returned identical IDs, raw snippets
and BM25 values for all 15 candidates at a hit limit of five. The shared
index chose a different first hit, so its timing is context only.

Ranges from three fresh release runs with YantrikDB 0.30.0 on Apple M1 Max,
macOS arm64, Rust 1.100.1. Each configuration ran one warm-up and 200 timed executions
of the same prepared query per run. Other build activity made tail latency
noisy. Storage counts logical SQLite pages across both namespaces, excluding
journals, model files and owner memory.

| Configuration | Warm p50, µs | Warm p95, µs | KiB |
|---|---:|---:|---:|
| Two separate stores, query A | 61–65 | 71–683 | 6,416 |
| One shared store, existing index | 234–263 | 1,297–2,718 | 5,180 |
| Shared store plus two local indexes, query A | 66–67 | 179–235 | 5,236 |

The two extra indexes took 1.67–1.92 ms to build and added 56 KiB.
Query timing excludes startup, seeding, index construction, hit resolution,
transport and shutdown. The probe covers a single skewed query and static
indexes. It does not measure concurrent writes, semantic index partitioning
or the cost of running two live owners.

**Decision.** Keep the existing scope and ranking behavior. Warm local
BM25 looked comparable to a separate store here. Shipping it would also
require atomic index maintenance, rebuild and deletion checks, and would
leave vector candidate selection shared. Separate stores already isolate
both corpora at the cost of separate owners, indexes and model resources.
