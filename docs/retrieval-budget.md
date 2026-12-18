# Fact coverage under a context budget

At 384 bytes, maximizing source diversity found all nine required origins
on the targeted questions but left two answers incomplete. One ticket
specified both the material and placement of a wristband. Replacing the
second ticket record with the closing time lost the placement instruction.

## Reproduce

```sh
cargo run --locked --release --features e5 --example retrieval -- budget
cargo test --locked --features e5 --example retrieval
```

The example requires the E5 feature to compile. This mode uses lexical
search with a local hashed encoder for seeding. It loads no model files.
Each v1 split gets a fresh store. The [16 additional records](../examples/retrieval/cases/records.json)
live in a separate store to keep the v1 lexical statistics intact.
The [eight targeted questions](../examples/retrieval/cases/questions.json)
include six answerable questions and two without evidence.

All strategies start from ten lexical hits and pack up to three whole
JSON lines under each byte limit. The [scorer](retrieval.md#reading-the-report)
sees only the final selection. Reads count explicit `get` calls, including
rereads, across all questions in a split. Each combination runs once.
Two runs on fresh stores produced identical reports. Ties can vary.

## Selection rules

- **LexicalGraph** follows premises and corrections for up to two hops,
  skips records that need review and takes items in traversal order.
- **ByOrigin** tries one swap after traversal. It finds the first repeated
  origin among plain observations. A current, unflagged claim in the ranked
  list must cite that origin and offer a direct observation from an unseen
  origin that fits. Corrections, corrected reports and disputed reports
  are protected from eviction. Corrected and disputed candidates are skipped.
- **ExactCopy** requires the repeated observations to match on text,
  attribution and event time as well as origin.
- **WithDisputes** uses ExactCopy and visits explicit contradictions
  immediately after including an observation during traversal. These
  visits share the same hop, item and byte limits.

## Targeted questions at 384 bytes

| Strategy | Origins | Facts | Complete | Source-only | Repeats | Reads |
|---|---|---|---|---|---|---|
| LexicalGraph | 7/9 | 9/12 | 3/6 | 1 | 3 | 43 |
| ByOrigin | 9/9 | 10/12 | 4/6 | 2 | 1 | 89 |
| ExactCopy | 8/9 | 10/12 | 4/6 | 1 | 2 | 72 |
| WithDisputes | 8/9 | 11/12 | 5/6 | 0 | 3 | 73 |

Each strategy returned eight irrelevant records here. All four reached the
last ferry correction and preserved two independent shuttle reports with
identical text. ExactCopy recovered the locker deposit by replacing a copy
of the flyer. Only WithDisputes included both conflicting bridge directions
from one log. Including both leaves the disagreement unresolved.

## Effect of the byte limit

Each cell shows fully covered questions out of six.

| Strategy | 256 bytes | 384 bytes | 512 bytes |
|---|---|---|---|
| LexicalGraph | 1 | 3 | 4 |
| ByOrigin | 1 | 4 | 4 |
| ExactCopy | 1 | 4 | 4 |
| WithDisputes | 2 | 5 | 5 |

The wristband question needs 400 bytes for three records including IDs,
flags and newlines. At 512 bytes they fit, but an unrelated bridge record
took the third slot before the closing time appeared. A larger byte limit
alone could not fix the ordering.

On v1 development questions at 384 bytes, ByOrigin covered 12/13 details
and 9/10 questions by replacing a paraphrase. The others covered 11/13
and 8/10. On the published v1 held-out split all four covered 13/13 and
10/10. Across all splits and budgets, each strategy skipped all stale
items and returned an empty result for only one of two unsupported queries
per split.

Keep production retrieval unchanged. These cases test known failure modes
and measure available evidence only. Test on fresh questions with unrelated
hits and missing evidence before paying for additional reads or changing
how the agent selects context.
