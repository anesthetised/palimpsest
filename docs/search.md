# Search and browse memory

[Documentation](README.md)

| Starting point | Operation |
| --- | --- |
| A question or a few words | [`recall`](#search-by-question) |
| A literal phrase or a time range | [`timeline`](#browse-recent-records) |
| A key or prefix | [`discover` and `resolve`](#explore-a-store) |
| Known IDs to rank by similarity | [`score`](#compare-selected-records) |
| A version whose sources matter | [`context` and `explain`](evidence.md) |

Use the [CLI example](commands.md#derive-a-claim) to set `bin` and `store`
or supply the corresponding arguments to [MCP tools](mcp.md).

## Search by question

Use `recall` without knowing a key or record ID. For example,
run `"$bin" --store "$store" recall "When do we ship?" --limit 5` or call
`recall` via MCP with `{"query":"When do we ship?","limit":5}`. The response
contains the active `namespace`, retrieval `mode` and ranked `hits`.
Each observation or distinct claim key counts once toward the limit
(1–20, default 5). A query can contain up to 4096 UTF-8 bytes.

- A model-free owner uses `lexical`. SQLite FTS5 searches record text for
  any of up to 64 distinct words and ranks by BM25. Punctuation separates
  words. Operators are literal words. A `term_match` includes a snippet
  around a match. No matches produce an empty list.
- An [E5 owner](embeddings.md) defaults to `semantic`. Pass
  `--mode lexical` or `"mode":"lexical"` for word search instead.
  Explicit semantic search requires a compatible encoder. A `vector_match`
  reports the similarity component of YantrikDB's ranking. Even unrelated
  passages can have positive similarity. Check the evidence before answering.

Hits and their links stay within the selected namespace. Other namespaces
can affect ranking through shared BM25 statistics and vector candidate
limits. For independent rankings, use [separate stores](namespace-ranking.md).

Observation hits include an ID, excerpt, source label (`origin`) and
attribution (`reported_by`). Each label over 1024 UTF-8 bytes is returned
as `null`. Use `get` with the observation ID to read the full report and
verify the source. The `reason` field explains how the search matched.
If `needs_review` is true, use
`get` on the IDs in `corrected_by`. A claim hit lists the `matched_id`
and **all** current `versions` for its key, each with an ID, excerpt and
review flag. Multiple versions indicate an unresolved choice. Use `resolve`
for assessments and review paths, then `history` for earlier versions.
Excerpts are capped at 240 characters. Search considers up to three times
the requested count before grouping and filtering, so the list can be short.
Reads skip reinforcement and leave assessments unchanged.

### Check corrections and disagreements

A search for "Friday" can return a report that someone later corrected
to "Monday". The correction need not contain the search term. Both
`recall` and `timeline` show it beside the original, even with `limit: 1`.

- Observations include direct `corrects`, `corrected_by` and `contradicts`
  IDs. A disagreement alone leaves `needs_review` false on an observation.
- Each observation and each current claim version has a `context` object.
  Its `items` preview explicit corrections and disagreements, including
  corrections to those reports. For claims these start at the corresponding
  review reasons anywhere in the proof. Use `explain` for the full paths
  and for revisions of premises.
- Each item describes the link from `from_id` to `id`, with `change` and
  an `excerpt` of the latter. A disputed claim has a `current` flag.
  Inspect the original records with `get` before citing them.
- Up to eight items appear per context. When `complete` is false, inspect
  the direct IDs and follow the links in `get`. The limit applies only to
  previews. A complete preview cannot rule out unrecorded disagreements.

## Browse recent records

Use `timeline` to ask what was recorded most recently. Omit the query to
browse the namespace or provide a phrase of up to 4096 UTF-8 bytes.

```sh
"$bin" --store "$store" timeline "ship Friday" --limit 5
"$bin" --store "$store" timeline "ship Friday" --limit 5 --after RECORD_ID
```

The equivalent MCP arguments for the first request are
`{"query":"ship Friday","limit":5}`. Copy a non-null `next_after` into
`after` with the same filters. Request 1–20 records per page
(default 5). SQLite FTS5 matches adjacent
words in order. Punctuation separates words and search operators have no
special meaning. No embedding model is required.

Hits are observations and current claim versions, newest `recorded_at`
first, with descending record ID as the tie-breaker. An observation's
optional `occurred_at` describes the event. Both times use Unix seconds.
Each matching version gets its own position and shows all current versions
for that key. The same key can appear more than once.

Use `before` for a strict upper bound on recording time. Every request
reads the current store. Even with a cutoff, later corrections remain
visible and superseded claims stay out of the results. Use `history` to
inspect past versions. See the [retrieval decision](adr/0009-temporal-retrieval.md).
For a worked example of what the store could have shown at an earlier
date, see the [recording-time experiment](adr/0016-recording-time-views.md).
It runs offline and leaves the public timeline unchanged.

## Explore a store

Use `discover` to browse keys. The result contains
`namespace`, a sorted list of distinct current `keys` and `next_after`.
The prefix is literal, trimmed and ASCII case-insensitive. Pages default
to 20 keys and accept 1 to 100. Pass a non-null `next_after` as `--after`
with the same prefix to continue. Each page reflects the store at the
time of that request.

Each key includes `head_count` and `needs_review` across its current versions.
For a single version, `description` previews up to 120 characters of claim
text. With competing versions it is null. Use `resolve` to see all versions
currently in effect and the reasons for review.

## Compare selected records

Use `score` with an [E5 owner](embeddings.md) when you already know
which records to compare. For example, compare two versions of a plan
even if more recent records fill every position in a search result.

```sh
"$bin" --store "$store" score "When do we ship?" OLD_ID NEW_ID
```

The equivalent MCP input is
`{"query":"When do we ship?","ids":["OLD_ID","NEW_ID"]}`.
Supply a nonblank query of up to 4096 UTF-8 bytes after trimming and
1–256 nonblank IDs of up to 128 bytes each. Neither may contain NUL.
Duplicates count toward the input limit.

- `scores` contains one `{id, similarity}` per available ID in order of
  first appearance. The score is the dot product of normalized vectors.
  Zero and negative values are included. Other records have no effect.
- `unavailable_ids` repeats only IDs from the request. Missing,
  out-of-scope and [hidden](stores.md#hide-or-recover-a-record) IDs
  share the same outcome.
  `complete` is true when every distinct requested ID has a score.
  Check `namespace` and `generation` before combining batches from the
  same store. An offline reindex changes the generation.
- Similarity measures relevance only. Historical versions retain their
  own scores. Verify current status, corrections and evidence with
  `get` or `context`. A model-free owner returns `embedding_error`.

See [scoring selected records](adr/0011-selected-record-scoring.md).
