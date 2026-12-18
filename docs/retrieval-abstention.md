# When should retrieval return nothing?

On the held-out questions, all three thresholds that preserved complete
development contexts also kept **all 16 unsupported results** that lexical
retrieval returned. Requiring two thirds of the query terms in one record
removed 12 of them at the cost of 10 of the 15 complete contexts.

Keep these filters out of production recall. An agent that needs to answer
a question should check which requested details the sources actually support.

## Reproduce

Use the [local E5 artifacts](embeddings.md) and set `E5_MODEL`,
`E5_TOKENIZER` and `E5_RUNTIME` as in the [retrieval guide](retrieval.md#reproduce).

```sh
cargo run --locked --release --features e5 --example retrieval -- abstain
cargo test --locked --features e5 --example retrieval
```

The [example](../examples/retrieval/abstain.rs) prints every query, packed
fixture ID and score. Three runs with fresh stores agreed on selections and
scores. Tied ranks and floating point results can vary across runs and hosts.
Tests use the hashed encoder and require no model files.

## Design

The [development](../examples/retrieval/abstain/dev.json) and
[held-out](../examples/retrieval/abstain/held-out.json) questions use
separate synthetic stores with 38 records each. The two sets share question
patterns but use different subjects and sources. Each set has 17 pairs and
four unrelated controls, giving 76 questions overall.

Each pair asks about a familiar topic. One question has a full answer in
the store. The other asks for at least one missing detail. For example, the
freight lift has weight and passenger limits, while only the crane has a
height limit. A query for the lift's weight and height has a partial answer.
An agent might still use that evidence. Here the task requires **all**
requested details.

[LexicalGraph](retrieval.md#protocol) runs once per question, with ten hits,
two hops, three records and 384 bytes. All policies keep or drop that same
context as a unit. Empty contexts stay empty. The evaluator checks for
every required observation ID in the packed context. Each labeled fact has
one current witness here. A matching claim alone earns no credit. This
measures evidence availability without generating an answer.

- **Baseline** keeps every nonempty context.
- **Single** scores the highest fraction of distinct query terms found in
  one packed record. **Union** uses terms from all packed records together.
  Both lowercase alphanumeric words and include common words.
- **Cosine** takes the maximum similarity between the E5 query vector and
  each packed record's stored E5 passage vector. For 32 nonempty contexts
  per split, median extra time for encoding, vector reads and comparison
  ranged from 4.9 to 5.7 ms across the three local runs.

Each calibrated threshold is the minimum score among complete development
contexts. This gives the highest inclusive cutoff that keeps them all.
Calibration finishes before opening the held-out store. Two fixed lexical
rules also test a stricter cutoff of two thirds.

## Results

Both splits began with 15 complete contexts, one incomplete nonempty
context and one empty result for the 17 answerable questions. The baseline
also returned nothing for one of the 17 unsupported questions and all four
unrelated controls in each split. The controls stay separate so those easy
cases cannot inflate performance on familiar topics.

A pair counts as solved only when the complete context survives and its
unsupported counterpart returns nothing. The table counts contexts kept.
Higher is desirable for complete contexts and solved pairs only.

| Split | Policy | Complete | Incomplete | Unsupported | Pairs solved |
|---|---|---:|---:|---:|---:|
| Development | Baseline and each calibrated rule | 15/15 | 1/1 | 16/17 | 0/17 |
| Development | Single ≥ 2/3 | 6/15 | 0/1 | 6/17 | 0/17 |
| Development | Union ≥ 2/3 | 10/15 | 0/1 | 10/17 | 2/17 |
| Held-out | Baseline and each calibrated rule | 15/15 | 1/1 | 16/17 | 0/17 |
| Held-out | Single ≥ 2/3 | 5/15 | 0/1 | 4/17 | 1/17 |
| Held-out | Union ≥ 2/3 | 8/15 | 0/1 | 8/17 | 0/17 |

The correction for laboratory interns set all three development thresholds.
It says to use the silver elevator and omits the original subject. The packed
context scored 1/6 on both lexical measures and 0.758706 on cosine. A stricter
cutoff would discard this correction.

## Why one threshold struggles

As a diagnostic, compare scores within pairs where the known side was
complete and the other side nonempty. The complete side scored higher on
12/15 held-out pairs for Cosine, 4/15 for Single and 3/15 for Union. A
higher score within a pair helps only if the cutoff falls between the two.

- The bistro lunch question scored 0.910 on cosine. The dinner question
  scored 0.896 even though only another venue listed dinner prices.
- The marathon badge correction applied to runners. Their question scored
  0.800, below the unsupported question about volunteers at 0.826. No
  minimum cosine threshold can keep only the supported side of this pair.
- The kayak material was present but the rental rate was indexed under a
  boat number. Retrieval missed that second record before scoring. A filter
  can hide this partial context but cannot recover the lost fact.

These are small synthetic sets with deliberately similar questions. The
results are specific to lexical candidate retrieval and this packing budget.
They do not establish an error rate for semantic search or for generated answers.
