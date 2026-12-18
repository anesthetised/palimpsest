# Retrieval evaluation

The question is how much current source evidence an agent gets in a small
context. This experiment runs outside the server on a disposable store.
It changes no production ranking or model configuration.

The [context budget experiment](retrieval-budget.md) measures how often
the returned observations cover every requested detail, even when several
details share an origin. Run it without downloading model files.

```sh
cargo run --locked --release --features e5 --example retrieval -- budget
```

The [abstention experiment](retrieval-abstention.md) compares lexical
coverage and E5 similarity on 76 questions. It measures how many complete
contexts each filter discards while suppressing unsupported results.

## Recommendation for v1

Start with **lexical search and bounded traversal** for source lookup on
small stores. Keep semantic search available for questions that share
little vocabulary with the records. Test this policy on a larger corpus
before changing the default in `recall`. Neither traversal strategy ships
as a new mode in this change.

In the [measured runs](retrieval-v1.md), both traversal strategies found
all 12 required origins across the ten answerable held-out questions.
LexicalGraph took 0.394 ms at the median versus 6.941 ms for Graph.
Plain lexical search found six origins. Filtering review flags alone
raised hybrid coverage from seven to nine. Following links raised it to
twelve. Answer quality remains untested.

Three examples explain the trade-offs.

- A search for the Orchid staff entrance ranked the old west-gate report.
  Its correction mentions only a crew and a north turnstile. The explicit
  link connected the query to the new entrance without relying on shared
  vocabulary. Guests still use the west gate.
- On development questions, Graph found 11 of 12 origins and LexicalGraph
  found ten. The Spanish drone payload question needed the vector lane.
  Both approaches missed the planetarium closing time when two reports
  from one source consumed the context budget.
- LexicalGraph included 14 irrelevant items among 30 held-out hits.
  It returned records for the unsupported Orchid parking question.
  Graph returned records for both unsupported questions. A nonempty
  response is weak evidence that the store can answer a question.

Use plain lexical search for literal lookups where callers inspect the
matched records themselves. Evaluate source deduplication and abstention
on fresh questions before expanding the context budget. Graph traversal
in this fixture benefits from hand-authored links. Coverage on missing
or incorrect links and on large stores remains unknown.

## Reproduce

Use the [verified E5 files and runtime](embeddings.md). Export
`E5_MODEL`, `E5_TOKENIZER` and `E5_RUNTIME` as absolute paths. Run from
the repository root on an idle machine.

```sh
cargo run --locked --release --features e5 --example retrieval -- held-out
```

Omit `held-out` for development. Neither run needs a network connection
after dependencies and artifacts are available. For peak resident memory,
run the built example directly with `/usr/bin/time -l target/release/examples/retrieval held-out`
on macOS or `/usr/bin/time -v target/release/examples/retrieval held-out`
on Linux. This includes model loading and seeding for the entire process.

## Protocol

[Corpus v1](../examples/retrieval/v1/records.json) has 48 synthetic records.
Similar keys distinguish freight from passenger piers and employee from
guest entrances. Each pair includes a correction affecting just one side.
The [development](../examples/retrieval/v1/dev.json) and
[held-out](../examples/retrieval/v1/held-out.json) sets each have 12 queries,
including two with no evidence. The sets use disjoint target origins in
the same store. Freeze ranking and budgets before evaluating the held-out
set. New tuning after publication needs fresh evaluation questions.

The [ranking code](../examples/retrieval/rank.rs) sees the question and a
namespace. Only the scorer sees the expected sources, facts and related
claims. Each question maps required details to one or more alternative
observation IDs in `facts`. The fixture checks that those observations
exist and their origins match the expected set. Unsupported questions
have empty `evidence` and `facts`.
Each strategy gets up to three complete items and 384 bytes of newline-delimited
JSON, counting IDs, text, review flags and newlines. Oversized candidates
are skipped. Every search requests ten hits per lane. All strategies pack
records through the same `get` and review checks.

| Strategy | Candidate order |
|---|---|
| Lexical | SQLite FTS5 with BM25 over literal terms |
| Vector | E5 query vector through YantrikDB's semantic ranking, including its native scoring and diversity selection |
| Hybrid | Reciprocal rank fusion of both lists, summing `1 / (60 + rank)` from rank one, with ties in first-seen order |
| Filtered | Hybrid, skipping records flagged for review |
| LexicalGraph | Lexical with review filtering and the same traversal as Graph, without query inference |
| Graph | Filtered, visiting premises and corrections before their parent, up to two hops and once per ID |

Graph traversal here is an experiment on direct links. Skipping a record
that merits review can discard true information. The agent still needs
access to conflicting reports and the explanation in normal use.

## Reading the report

- **Evidence** counts distinct required observation origins found per
  question, summed over questions. A second copy cannot earn extra credit.
  Related current claims provide context but earn no source credit.
- **Facts** counts each required detail once per question if the final
  context includes at least one labeled observation without a review flag.
  A single observation can cover several details. Claims earn no fact credit.
- **Complete** counts answerable questions with every detail present.
  **Source-only** counts questions where every required origin appeared
  but at least one detail was missing.
- **Empty** counts correct empty responses on questions without evidence.
  An empty result on an answerable question misses every required origin.
- **Hits** counts all packed records. Stale counts flagged records, including
  corrected reports and claims with changed premises. Irrelevant counts
  remaining records outside the labeled sources and related claims. Repeats
  counts further reports from the same relevant origin within a response.
  They may supply complementary details.
- **Bytes/query** is mean packed size rounded down. **Reads** counts explicit
  `get` calls during packing, including candidates that did not fit. Internal
  database reads and `explain` calls are outside this counter.
- Latency covers retrieval, traversal and packing. Each strategy warms up
  once. Three rounds rotate execution order. Quality and read counts come
  from round one. The p50 and p95 use all 36 observations per strategy.
  Exact ordering can vary on ties and with YantrikDB's time-dependent scores.
- The second table lists every incomplete answer and false positive, with
  missing origins, missing details and fixture IDs for the returned records.
  The benchmark never opens user data.
