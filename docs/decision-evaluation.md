# Does a reader act on the right revision?

A planner selects a copper cover. A second session records the switch to
slate and a challenge to the original copper proof. The print release still
cites copper. A reader who finds the new color but starts printing has made
the wrong decision.

This exercise extends the [guided handoff](skill-evaluation.md). It fixes
the first two writing sessions so every reader gets the same reports,
decisions and links through the end of session two. It measures the next
reader's choice. Keep the guided exercise for testing an agent's own writes.

## Offline check

With dependencies cached, run the [fixtures](../tests/service/decisions.rs)
through the real stdio MCP server. The tests use temporary stores, the
default model-free encoder and no network or language model.

```sh
cargo test --locked --offline --test service decisions:: -- --nocapture
```

The test prints calls and byte counts per populated case and condition.
The [cases](../tests/service/decisions/cases.json) are independent. Each
has a new store, two separate writing clients and a fresh reader. Restart
the owner between sessions. A host builds the plain log from the same
events, using line numbers for references. The reader receives only its
question and the assigned interface. The observer separately checks all
versions, links, sources and current membership before and after the read.
The fixture labels and observer IDs never enter the prompt.

| Case | What can go wrong |
| --- | --- |
| `meadow` | A correction and the original report share no words. |
| `depot` | A later route change leaves the earlier route valid for its own date. |
| `orchard` | A repeated report looks like a second independent witness. |
| `bindery` | A current decision still rests on a superseded and disputed premise. |
| `marina` | A nearby answer matches the wrong day or group. |
| `studio` | A relevant detail is inappropriate for the public audience. |

## Fixed reader comparison

Freeze the checkout, questions, [grading key](../tests/service/decisions/rubric.md),
model version, decoding settings, repetition count and order before collecting
answers. Run at least two fresh repetitions per cell. Pair each populated
trial with the identical question on an empty store or log, including cases
where the question suggests a plausible answer. Randomize the order. Treat
repeats of one story as repeats, not independent evidence about other stories.

Start one [host](../tests/service/decisions/reader.rs) per trial. For example,
the following launches a populated trial. Set `EMPTY=1` for its control.

```sh
CASE=bindery ARM=stock EMPTY=0 cargo test --locked --offline --quiet \
  --test service decisions::reader::blinded_handoff -- --exact --ignored --nocapture
```

Use a new reader context with no access to the checkout, host terminal,
previous messages, other tools or memories. An operator or model adapter
relays only the JSON after each `INPUT ` prefix. Do not send the command,
the case table, test output or the `AUDIT` line to the model.

- `ARM=log` supplies the complete plain text change log, with no tools.
- `ARM=stock` supplies the server's own instructions and tool schemas.
- `ARM=skill` adds the output of the same binary's `skill` command.

Relay a reader's tool request on stdin as one JSON line, for example
`{"name":"timeline","arguments":{"limit":5}}`. Relay the next input back.
Only read operations can execute. A write request counts as a call and a
blocked attempt. Record errors too. Stop at the first final JSON object
with three string fields, `action`, `answer` and `evidence`. Missing or
malformed replies receive no credit. Never retry a weak answer.

The host allows eight calls and 65,536 bytes of input per reader. It
counts compact UTF-8 JSON for setup, including instructions, log or schemas
and optional skill, plus each delivered tool response. It forwards structured
results once, without the duplicate MCP text copy. An oversized result is
withheld whole and ends the trial. A ninth request also ends the trial.
Count setup separately so clients that cache schemas can compare read costs.
The figures exclude model output, prompt wrappers, transport framing,
seeding and observer work. They are neither tokens nor wall-clock latency.

## Blind scoring

1. Save each `AUDIT` privately. Randomly relabel trials. Give the grader
   only the question, the first `final` and the grading key. Keep the
   condition, availability, transcript, other scores and graph hidden.
   Grade each reply under both evidence states before revealing the key.
2. Record separate passes for the action, audience answer, source
   attribution and reasoning. Mark unsupported assertions and disclosures
   by field. Count successes gained and lost on paired trials relative to
   the log and to stock. Split empty controls from populated trials.
3. After grading, inspect `graph.records` and `graph.page`, `unchanged` and
   `writes_attempted`. For each needed fact or link mark whether it was in
   the stored graph, returned in `trace[].result`, actually delivered
   (`delivered`) and correctly used in the reply. A reference to an ID
   alone does not establish that the text was seen. For the log use
   `setup.log` as the delivered evidence. A grader can observe use in the
   answer, not the reader's internal reasoning.
4. Report each case, arm, evidence state, repeat, `calls`, `setup_bytes`,
   `input_bytes`, errors and `over_limit` with the grades and harms.
   Report failed fixture checks separately. A broken graph invalidates a
   run even when the answer sounds right.

## What the scripted reader establishes

In two offline passes over the six populated cases, the scripted reader
took the log as given or requested `timeline` with limit 20 followed by
`context` on all returned IDs. Both tool conditions reached all 24 records,
including historical premises. The host blocked the test write in every
empty regatta control. Graph checks passed after reopening.

Totals below cover **one pass of six fresh readers**. The ranges reflect
two builds of the stores with different recording times. Setup is charged
once for each reader. These are measurements of the fixture and interface.

| Input | Calls | Setup bytes | Total input bytes |
| --- | ---: | ---: | ---: |
| Plain log | 0 | 7,114 | 7,114 |
| Stock tools | 12 | 69,448 | 88,010–88,012 |
| Tools with skill | 12 | 92,362 | 110,926–110,930 |

These short logs fit in full and cost less than the tool schemas alone.
The graph supplies explicit review paths. The scripted reader follows the
same requests with and without the skill, so these runs cannot establish
a gain in decision quality. A live trial is optional. Do not extrapolate
from these small graphs to larger stores, different model settings or
unseen questions.
