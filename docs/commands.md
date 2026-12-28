# CLI commands and writes

[Documentation](README.md)

Pass `--store PATH` before every command except [`skill`](mcp.md#agent-skill).
The directory must belong to the current user and deny access to group
and others. Keep the path short enough for a Unix socket named `owner.sock`.
A new directory is created with mode 0700 if its parent exists.
Use `--namespace NAME` to select a logical scope
(default `default`). Namespaces share an owner and are not an access boundary.

Writes read a JSON object from stdin. Memory operations return `{"ok": ...}` or
`{"error": ...}`. Rejected commands exit with a nonzero status.

See [search](search.md) for retrieval modes and limits, [evidence](evidence.md)
for dependencies and review, and [store operations](stores.md) for
`init`, `serve`, `reindex`, `export`, `restore` and the offline
[`forget` and `recover` commands](stores.md#hide-or-recover-a-record).

## Memory operations

| Command | Arguments or result |
| --- | --- |
| `observe` | `request_id`, `report`, optional `correction`, `contradicts` and `related_to` IDs |
| `derive` | `request_id`, a new `key`, `claim` with at least one premise ID |
| `revise` | `request_id`, existing `key`, new `claim` and `expected`, the nonempty array of all current IDs from `resolve` |
| `recall` | `QUERY`, optional `--limit N` and `--mode lexical\|semantic` |
| `score QUERY ID...` | 1–256 exact record IDs, requires a semantic encoder |
| `timeline` | Optional `QUERY`, `--before SECONDS`, `--after ID` and `--limit N` |
| `discover` | Optional `--prefix TEXT`, `--limit N` and `--after KEY` |
| `review` | Optional `--before SECONDS`, `--after ID` and `--limit N` |
| `context ID...` | 1–20 exact record IDs, optional `--max-bytes N` |
| `get ID` | An observation or exact claim version with its direct links |
| `resolve KEY` | Current versions, including assessment, origins and review reasons |
| `history ID` | IDs only, starting with the requested claim version and following its predecessors |
| `explain ID` | One specific claim version, its evidence and review reasons |
| `impact ID` | Current claim versions that depend on this exact record |

## Keys, assessments and retries

For `derive`, `revise` and `resolve`, keys are trimmed and folded to ASCII
lowercase, then must match `[a-z0-9][a-z0-9._/-]{2,127}`. A malformed key
returns `invalid_input`. Resolving a valid but unknown key returns an empty
`versions` array. Use `recall` for questions and `discover` to browse keys.

For an assessed claim, use an object such as
`{"assessed":{"confidence":"supported","basis":["direct_statement"],"rationale":"The dispatcher specified the date."}}`.
The [memory model](adr/0001-memory-model.md) lists the available values.

Use a fresh opaque request ID for each logical write. After a timeout,
retry the original input with the same ID. Changing the payload under a
committed ID returns `request_mismatch`. The same error protects a hidden
record or a hidden outgoing link, even for an exact retry.
A stale write returns `conflict` with the actual version IDs.
Reconcile the versions before submitting a new write. See [retry semantics](adr/0004-write-replay.md).

## Derive a claim

Use a fresh private directory and a model-free store. Set `bin` to the
[installed executable](install.md).

```sh
bin=palimpsest
store=$(mktemp -d)
"$bin" --store "$store" init
"$bin" --store "$store" observe <<'JSON'
{"request_id":"r1","report":{"origin":"msg1","reported_by":"dispatch","text":"Due Friday"}}
JSON
```

Repeat the last command to recover the same record ID. Substitute that ID
for `OBSERVATION_ID` in the following example.

```sh
"$bin" --store "$store" derive <<'JSON'
{"request_id":"r2","key":"plan","claim":{"text":"Ship Friday","author":"planner","premises":["OBSERVATION_ID"],"assessment":"unassessed"}}
JSON
"$bin" --store "$store" recall "When do we ship?" --limit 5
"$bin" --store "$store" timeline "Friday" --limit 5
"$bin" --store "$store" discover --prefix pl --limit 5
"$bin" --store "$store" resolve plan
"$bin" --store "$store" get OBSERVATION_ID
```

The report records what dispatch said. The claim records the planner's
interpretation. To [check a disagreement](evidence.md#find-evidence-to-revisit),
keep the report ID and reuse this store.
