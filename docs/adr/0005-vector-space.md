# ADR 0005 — One vector space per store

**Status** Implemented

## Context

The default word-count encoder and multilingual E5 small both produce
384 floats. A dot product across those spaces has no retrieval meaning.
The pinned YantrikDB version resolves its public re-embedding API through
a model download registry. Palimpsest requires explicit local artifacts.

## Decision

The owner holds one encoder shared by all namespaces. Its provider, revision,
preprocessing and dimensions identify the space in the database metadata.
Opening a store with a different encoder fails. A new store takes the
identity of its first encoder. [ADR 0015](0015-store-compatibility.md)
replaces the original assumption that unmarked records were hashed.
Recover supported unmarked records by logical export and restore.

Callers supply the encoder to `Store::open`. Writes take the text and
evidence directly. Only the owner computes the passage vector, after checking
the receipt and validating the write. A successful replay skips inference.
Query and passage roles share a space and can use different prefixes.

Keep one vector per memory in YantrikDB. An explicit offline rebuild
holds the owner lock and updates the vectors, generation and space marker
in a single SQLite transaction. Drop the handle before serving requests.
On the next open YantrikDB builds its in-memory index from committed rows.
The adapter supports the same-width plain, active, unchunked records that
Palimpsest writes. Revisit these checks when upgrading YantrikDB or adding
encryption, retention or chunking.

## Consequences

The service is offline during a rebuild. A failure rolls back the transaction.
Retry from the beginning. Budget disk space for the transaction journal.
Record IDs, text, assessments, typed links and request receipts remain intact.
Use the same Palimpsest release for all owners. Older executables lack the
space check. New reads and rankings do not alter confidence.
