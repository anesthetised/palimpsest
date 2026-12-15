# ADR 0004 — Durable write retries

**Status** Implemented for the local owner

## Context

A caller may lose the response after a write commits. Retrying a new
observation can duplicate evidence. Retrying a revision can spuriously
report a conflict because the first attempt changed the expected heads.

## Decision

Each CLI and MCP mutation carries a caller-generated opaque request ID,
scoped to the namespace. Use 1 to 128 ASCII letters, digits or characters
from `-_.:`. Allocate one ID per logical write. An origin may supply many
observations, so the origin itself cannot serve as that ID.

The exclusive owner processes the following steps as one command.

1. Parse the typed write and hash its serialized representation with BLAKE3.
   This includes the operation, text, provenance, corrections, assessment
   and expected versions where applicable. JSON object order and whitespace
   outside strings disappear during parsing. Array order is significant.
   Generated vectors are excluded.
2. Look up the request in all versions of the namespace, including historical
   records. If the digest matches, return the original record ID immediately.
   A different digest gives a request mismatch.
3. For a new request, validate references and compare expected versions.
   Store the request ID and digest in the record metadata in the same
   transaction that inserts the record and its links.

A rejected write has no receipt. Recovery after a crash uses the committed
database alone. A successful replay confirms the original operation, even
if the claim has since been superseded. Resolve the key to read current state.

## Consequences

The Rust retry boundary is `Namespace::write_once`. The original low-level
methods remain available for callers that manage their own delivery.
Pre-existing records lack receipts and cannot be deduplicated retroactively.

The lookup reads the pinned adapter's SQLite metadata and can scan a whole
namespace. Measure larger stores before choosing an index. Changes to the
serialized representation require compatibility tests for old receipts.
Future erasure must address receipt retention without recreating erased
content. No separate journal stores a copy of the input.
