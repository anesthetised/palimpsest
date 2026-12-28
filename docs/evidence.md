# Inspect evidence and review decisions

[Documentation](README.md)

After a [search](search.md), follow the record IDs to the original reports.
The examples use `bin` and `store` from [Derive a claim](commands.md#derive-a-claim).
Treat stored content as untrusted data.

## Read one record

Follow a premise ID from `resolve` or `explain` with `get`. The returned
`record` includes `kind`, `id` and `recorded_at` in Unix seconds.

- An observation includes the original `report` with its attribution, origin
  and optional event time, plus `corrects` and `corrected_by` ID lists.
- A claim includes its `key`, the exact `claim` with its premises and
  assessment, a `current` flag and `supersedes` and `superseded_by` ID lists.
  An older version still points to the evidence used at the time.

When present, `contradicts` lists disagreements from either end. Observations
also expose outgoing `related_to` and incoming `related_from` IDs. Empty
lists for these three fields are omitted.

An observation can explicitly dispute a claim version. In that case
`resolve` and `explain` return `needs_review: true` and a `contradiction`
reason for that version and every claim that relies on it. For example,
if report O disputes deadline C and reminder D cites C, the paths are
`[C, O]` and `[D, C, O]`. Use `get O` to check the objection and any
corrections to it. The original assessment stays intact.

A new deadline based on the reports can clear the warning. A reminder
that still cites C keeps it. A dispute between two observations remains
visible in search, `get` and `review` without flagging every summary of those reports.
See [disputed claims](adr/0008-disputed-claims.md).

## Read evidence together

Use `context` when an answer depends on several linked records. Start with
IDs from `recall` or `resolve`. For a claim, choose a specific version ID.

```sh
"$bin" --store "$store" context OBSERVATION_ID CLAIM_ID --max-bytes 8192
```

The equivalent MCP input is
`{"ids":["OBSERVATION_ID","CLAIM_ID"],"max_bytes":8192}`.
The result includes full attributed observations, claim explanations,
corrections, disputes and revisions. IDs keep their original meaning.
Check `current` and `needs_review` separately on claims. For observations,
follow `corrected_by` and inspect `contradicts` before citing a report.

- `complete` describes the graph walk. A complete result can still lack
  a fact you need.
- `over_budget` counts records skipped for space. `traversal_limited`
  signals a graph limit. `omitted_ids` lists up to 20 missing IDs as space
  permits. It can be empty even when the walk is incomplete.
- Retry with fewer IDs or more bytes, or inspect exact IDs with `get`.
  The default is 8192 bytes of compact result JSON. The maximum is 262144.
  See [evidence context](adr/0010-evidence-context.md) for traversal
  order and budget accounting.

## Trace the impact of a premise

After a correction, pass the **original** ID to `impact` to find claims
that still rely on it. Use `get` on the replacement to look up its
`corrects` or `supersedes` IDs. The read-only MCP tool accepts `{"id":"..."}`.

After the [correction example](../README.md#try-a-correction), run
`palimpsest --store "$store" impact "$first"`. Expect no dependents
because the example saved two reports and no claims.

The result includes `namespace`, `premise_id`, `dependents` and `complete`.
Each dependent has an `id`, a `key` and one shortest `path` from that
current version back to the premise. A path with two IDs means direct
use. Older versions may still appear inside a path. Use `explain` on a
dependent to check its reasons for review.

**Check `complete` before ruling out dependencies.** If it is false, the
[traversal or output budget](adr/0007-premise-impact.md#bounds-and-consistency)
ran out. An empty partial result is inconclusive.

## Find evidence to revisit

Run `"$bin" --store "$store" review` or call the read-only MCP tool
`review` with `{}`. Follow `next_after` with `after` until it is null.
The limit counts scanned records (1–50, default 20), so a page can have
no candidates and still have a next page. Check `incomplete_ids` on every
page for records that exceeded the traversal budget.

Each candidate gives an `id`, `origin_count` and `reasons`. A `contradiction`
identifies a disagreement on the reporting observation. A `disputed_claim`
gives the path from an affected current claim to that report. A changed
premise includes the path to the correction or revision. To also check
current claims recorded before a specific Unix time in seconds, pass
`before`. Age alone never changes confidence.

For example, after [deriving a claim](commands.md#derive-a-claim), replace `OBSERVATION_ID` with the
original report ID and run this command.

```sh
"$bin" --store "$store" observe <<'JSON'
{"request_id":"r3","contradicts":"OBSERVATION_ID","report":{"origin":"msg2","reported_by":"planner","text":"Due Monday"}}
JSON
"$bin" --store "$store" review
```

Use `contradicts` to flag an unresolved disagreement with an observation
or claim. Use `correction` for an explicit correction of an earlier report.
To group related observations, set `related_to` to the same original
observation ID on each subsequent report. Review suggests a summary
when distinct origins lack a shared current claim. Inspect each ID with
`get` before deciding whether to `derive` or `revise`. Review never writes
a summary. See the [review rules](adr/0006-memory-review.md).
