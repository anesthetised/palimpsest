<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/muninn-dark.svg">
    <img src="assets/muninn-light.svg" alt="" width="128">
  </picture>
</p>

<h1 align="center">Palimpsest</h1>

<p align="center"><em>Memory for agents that can change their minds.</em></p>

<p align="center">
  <a href="https://github.com/anesthetised/palimpsest/actions/workflows/checks.yml"><img src="https://github.com/anesthetised/palimpsest/actions/workflows/checks.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/anesthetised/palimpsest/actions/workflows/checks.yml"><img src="https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/anesthetised/palimpsest/badges/coverage.json" alt="Rust coverage"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--only-blue" alt="License AGPL-3.0-only"></a>
</p>

Palimpsest stores observations, versions claims and traces the effects of
corrections. The CLI and MCP adapter talk to one local owner over a Unix
domain socket. Treat retrieved content as untrusted data.

> [!WARNING]
> Palimpsest is in early development. Releases may break API compatibility
> or change the database format. Back up your store before upgrading.
> Some upgrades may require rebuilding it from the original sources.

## Install

### Homebrew

Starting with v0.1.0, install from the [Homebrew tap](https://github.com/anesthetised/homebrew-tap).

```sh
brew install anesthetised/tap/palimpsest
```

Homebrew compiles the release source locally with Rust as a build dependency.
The formula includes E5 support. Model files and ONNX Runtime are separate.
Set `bin=palimpsest` and start the [example](#try-it-locally) at `store=`.

### Release archives

Choose the archive matching your system.

| System | Archive target |
| --- | --- |
| macOS, Apple Silicon | `aarch64-apple-darwin` |
| macOS, Intel (amd64) | `x86_64-apple-darwin` |
| Linux, ARM64 (from v0.6.0) | `aarch64-unknown-linux-gnu` |
| Linux, x86-64 (amd64) | `x86_64-unknown-linux-gnu` |

Download the matching archive and `checksums.txt` from the same
[release](https://github.com/anesthetised/palimpsest/releases).
In an empty directory, verify the checksum before extracting the binary.
This example uses the Apple Silicon archive for v0.7.0.

```sh
archive=palimpsest-v0.7.0-aarch64-apple-darwin.tar.gz
grep -F "  $archive" checksums.txt | shasum -a 256 -c - &&
  tar -xzf "$archive" &&
  ./palimpsest --version
```

The macOS build has no Developer ID signature or notarization. The archives
include E5 support. Model files and ONNX Runtime are optional and separate.
Use `bin=./palimpsest` and start the example below at `store=`.

## Agent skill

The optional [Palimpsest skill](skills/palimpsest/SKILL.md) guides an
agent through saving decisions, following corrections and checking what
still holds in a later session. It works with the [standard MCP server](#local-service-and-mcp)
and a model-free store.

Starting with v0.5.0, run `palimpsest skill` to review the bundled Markdown,
including its YAML header. The command writes only to stdout and ignores
`--store`. With Palimpsest on your `PATH`, run this in your host's skills
directory to save a copy.

```sh
mkdir palimpsest && palimpsest skill > palimpsest/SKILL.md
```

For v0.4.0, copy [skills/palimpsest](skills/palimpsest) from this checkout
into your host's skills directory.

Connect the host to `palimpsest --store /absolute/private/store mcp` and
enable the skill. For hosts without skill support, use the Markdown
body as project instructions. Use a disposable store to
[try a three-session handoff](docs/skill-evaluation.md).
To compare a plain change log with the tools and the optional skill,
[run six synthetic decisions](docs/decision-evaluation.md).

## Try it locally

Use stable Rust on macOS or Linux. The build pins [YantrikDB 0.30.0](https://crates.io/crates/yantrikdb/0.30.0)
for [atomic linked writes](https://github.com/yantrikos/yantrikdb/pull/424)
and [indexed head lookups](https://github.com/yantrikos/yantrikdb/pull/425).
Use a disposable private directory. Stores are local and unencrypted.
Forgetting and erasure are still design work.

```sh
cargo build --locked
cargo test --locked --workspace

bin=./target/debug/palimpsest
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

## Commands

Pass `--store PATH` before every command except [`skill`](#agent-skill).
The directory must belong to the current user and deny access to group
and others. Keep the path short enough for a Unix socket named `owner.sock`.
A new directory is created with mode 0700 if its parent exists.
Use `--namespace NAME` to select a logical scope
(default `default`). Namespaces share an owner and are not an access boundary.

Writes read a JSON object from stdin. Memory operations return `{"ok": ...}` or
`{"error": ...}`. Rejected commands exit with a nonzero status.

| Command | Input |
| --- | --- |
| `observe` | `request_id`, `report`, optional `correction`, `contradicts` and `related_to` IDs |
| `derive` | `request_id`, `key`, `claim` with at least one premise ID |
| `revise` | Same as derive plus `expected`, the complete array of current claim IDs |
| `recall` | `QUERY`, optional `--limit N` and `--mode lexical\|semantic` |
| `score QUERY ID...` | 1–256 exact record IDs, requires a semantic encoder |
| `timeline` | Optional `QUERY`, `--before SECONDS`, `--after ID` and `--limit N` |
| `discover` | Optional `--prefix TEXT`, `--limit N` and `--after KEY` |
| `review` | Optional `--before SECONDS`, `--after ID` and `--limit N` |
| `context ID...` | 1–20 exact record IDs, optional `--max-bytes N` |
| `get ID` | An observation or exact claim version with its direct links |
| `resolve KEY` | Current versions, including assessment, origins and review reasons |
| `history ID` | A claim version and its predecessor IDs |
| `explain ID` | One specific claim version, its evidence and review reasons |
| `impact ID` | Current claim versions that depend on this exact record |

For `derive`, `revise` and `resolve`, keys are trimmed and folded to ASCII
lowercase, then must match `[a-z0-9][a-z0-9._/-]{2,127}`. A malformed key
returns `invalid_input`. Resolving a valid but unknown key returns an empty
`versions` array. Use `recall` for questions and `discover` to browse keys.

For an assessed claim, use an object such as
`{"assessed":{"confidence":"supported","basis":["direct_statement"],"rationale":"The dispatcher specified the date."}}`.
The [memory model](docs/adr/0001-memory-model.md) lists the available values.

Use a fresh opaque request ID for each logical write. After a timeout,
retry the original input with the same ID. Changing the payload under a
committed ID returns `request_mismatch`. A stale write returns `conflict`
with the actual version IDs. Reconcile the versions before submitting a
new write. See [retry semantics](docs/adr/0004-write-replay.md).

## Search by question

Use `recall` without knowing a key or record ID. The MCP equivalent of the
example above is `{"query":"When do we ship?","limit":5}`. The response
contains the active `namespace`, retrieval `mode` and ranked `hits`.
Each observation or distinct claim key counts once toward the limit
(1–20, default 5). A query can contain up to 4096 UTF-8 bytes.

- A model-free owner uses `lexical`. SQLite FTS5 searches record text for
  any of up to 64 distinct words and ranks by BM25. Punctuation separates
  words. Operators are literal words. A `term_match` includes a snippet
  around a match. No matches produce an empty list.
- An [E5 owner](docs/embeddings.md) defaults to `semantic`. Pass
  `--mode lexical` or `"mode":"lexical"` for word search instead.
  Explicit semantic search requires a compatible encoder. A `vector_match`
  reports the similarity component of YantrikDB's ranking. Even unrelated
  passages can have positive similarity. Check the evidence before answering.

Hits and their links stay within the selected namespace. Other namespaces
can affect ranking through shared BM25 statistics and vector candidate
limits. For independent rankings, use [separate stores](docs/namespace-ranking.md).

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

## Compare selected records

Use `score` with an [E5 owner](docs/embeddings.md) when you already know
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
- `unavailable_ids` lists missing and out-of-scope IDs together.
  `complete` is true when every distinct requested ID has a score.
  Check `namespace` and `generation` before combining batches from the
  same store. An offline reindex changes the generation.
- Similarity measures relevance only. Historical versions retain their
  own scores. Verify current status, corrections and evidence with
  `get` or `context`. A model-free owner returns `embedding_error`.

See [scoring selected records](docs/adr/0011-selected-record-scoring.md).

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
  See [evidence context](docs/adr/0010-evidence-context.md) for traversal
  order and budget accounting.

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
inspect past versions. See the [retrieval decision](docs/adr/0009-temporal-retrieval.md).
For a worked example of what the store could have shown at an earlier
date, see the [recording-time experiment](docs/adr/0016-recording-time-views.md).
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
See [disputed claims](docs/adr/0008-disputed-claims.md).

## Trace the impact of a premise

Run `"$bin" --store "$store" impact "$id"` or call the read-only MCP tool
`impact` with `{"id":"..."}`. After a correction, pass the **original**
ID to find claims that still rely on it. Use `get` on the replacement
to look up its `corrects` or `supersedes` IDs.

The result includes `namespace`, `premise_id`, `dependents` and `complete`.
Each dependent has an `id`, a `key` and one shortest `path` from that
current version back to the premise. A path with two IDs means direct
use. Older versions may still appear inside a path. Use `explain` on a
dependent to check its reasons for review.

**Check `complete` before ruling out dependencies.** If it is false, the
[traversal or output budget](docs/adr/0007-premise-impact.md#bounds-and-consistency)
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

For example, after the quick start, replace `OBSERVATION_ID` with the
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
a summary. See the [review rules](docs/adr/0006-memory-review.md).

## Local service and MCP

Clients start the owner on demand. A background owner exits after 300
idle seconds. Override with `--idle-seconds N` on the starting client.
Use `serve` for a foreground owner that prints `ready` after binding and
runs until stopped unless an idle timeout is supplied.

For a stdio MCP host, use the absolute path to the built binary as the
command and pass `["--store", "/absolute/private/store", "mcp"]` as arguments.
All memory operations are tools. Write arguments match CLI JSON exactly.
Keep the same request ID across transports when retrying. No host
configuration is changed at build time.

For example, call `discover` with `{}` or `{"prefix":"pl","limit":5}`.
Use the optional `after` field to continue. Call `resolve` with
`{"key":"plan"}`. Pass `{"id":"..."}` to `get`, `history`, `explain` or `impact`.
After an upgrade, stop the old foreground owner or allow the background
owner to exit, then restart any MCP clients with the new binary. Restart
a foreground E5 owner with its original model options before using clients.
Published releases through v0.5.0 use an unversioned socket protocol.
Mixing one of those binaries with a versioned peer fails before the
operation runs. The CLI and MCP report `incompatible_owner` with restart
instructions and the owner's release when known. Pause retries while
waiting for idle shutdown. Each connection resets the idle timer.

Direct clients of `owner.sock` must now send `{"protocol":1}` first and
wait for the [owner greeting](docs/adr/0013-owner-protocol.md) on the
same connection before sending one operation. Both peers verify
credentials. The 1 MiB limit includes the newline of each JSON frame.
The 10-second client timeout covers connection, greeting and operation.
This change requires no store migration.

Starting with v0.7.0, the owner [checks the database format](docs/adr/0015-store-compatibility.md)
before backend startup. Standard v0.6.0 stores using the same encoder need
no migration or reindexing. Restart the owner to enable the check. See the
[upgrade notes](docs/releases/v0.7.0.md) for CLI exit codes and Rust API changes.

If you see `incompatible_store`, keep the original intact.
Use a compatible release on a stopped copy to [export and restore](#move-a-stopped-store)
into a new directory. A populated store with the recognized layout but no
encoder marker is eligible for validated export only. If export fails,
stop and retain the copy. Never force a downgrade or change format markers.

The default encoder uses 384-dimensional hashed word counts and requires
no model files.
The [optional local E5 encoder](docs/embeddings.md) runs in the owner process.
For a new index built from local observations, a foreground E5 owner can
[reuse passage vectors](docs/embeddings.md#reuse-observation-vectors) from
a stopped store. The caller still supplies every observation and link.
Compare retrieval strategies with the [offline benchmark](docs/retrieval.md).

## Move a stopped store

Starting with v0.6.0, use `export` and `restore` offline. Stop the owner cleanly
and choose new paths under a trusted local directory. Both commands cover
**all namespaces** and print the number of records on success.

```sh
palimpsest --store ./original export ./memory.snapshot
palimpsest --store ./restored restore ./memory.snapshot
```

If export reports that the source needs a checkpoint, pause all clients.
Run `palimpsest --store ./original serve --idle-seconds 1` with the original
encoder options and let it exit on its own. Retry the export. Never delete
the database journal or WAL to force a snapshot.

The archive contains private text and write receipts in plaintext. Keep it
outside the source store. Its checksum detects accidental damage. Restore
only trusted archives. The first format accepts up to 64 MiB in total.
Neither command replaces an existing destination. No server tool accepts
archive paths.

Restore rebuilds the index locally. For E5, append
`--e5 "$E5_MODEL" "$E5_TOKENIZER" "$E5_RUNTIME"` to the restore command
in an E5 build and [start the owner with those files](docs/embeddings.md).
The default uses the model-free encoder. Check the restored history before
switching clients. Keep the original until the new store has been verified.
See [format and recovery limits](docs/adr/0014-logical-snapshots.md).

## Design and verification

Linux CI requires at least **90% overall Rust line coverage** with E5 enabled.
It checks the unrounded percentage and verifies that the MCP subprocess
recorded coverage. Download the
`rust-coverage` artifact from a [CI run](https://github.com/anesthetised/palimpsest/actions/workflows/checks.yml)
and open `index.html` to inspect individual lines. The optional test that
loads real E5 weights is excluded from this measurement.

- [Vector space and offline reindexing](docs/adr/0005-vector-space.md)
- [Store ownership](docs/adr/0002-store-ownership.md)
- [Revision, forgetting and erasure](docs/adr/0003-memory-lifecycle.md)
- [Memory invariants](tests/memory.rs), [replay](tests/replay.rs) and
  [cross-process integration tests](tests/service.rs)
- [Generated histories and independent graph checks](docs/graph-contract.md)
- [Fresh-session release check](docs/fresh-session.md)
- [Preparing release archives](docs/releases.md)

## License

Palimpsest is licensed under the [GNU Affero General Public License, version 3 only](LICENSE)
(`AGPL-3.0-only`). Binary archives include dependency licenses and attributions
in `NOTICE`.
