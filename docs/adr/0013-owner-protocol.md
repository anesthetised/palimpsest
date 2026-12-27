# ADR 0013 — Check the local protocol on every connection

**Status** Implemented

## Context

A client can outlive its owner, and an owner can survive a binary upgrade.
A v0.1.0 owner can answer a v0.5.0 client's `get`, omit newer dispute
warnings and reject a later `context` as `invalid_request`. A successful
read provides no assurance about the next operation or the next owner.

## Decision

Version the local wire protocol independently of the package, MCP and
store formats. Require an exact revision match. Revision 1 guarantees
`observe`, `derive`, `revise`, `recall`, `score`, `context`, `timeline`,
`discover`, `review`, `get`, `resolve`, `history`, `explain` and `impact`.
The operation set includes validation and result semantics. For example,
`score` still returns `embedding_error` on a model-free owner. Bump the
revision when changing the operation set or breaking that contract.

Use one [verified connection](0002-store-ownership.md) per call. Exchange
newline-delimited JSON in this order.

1. The client sends only `{"protocol":1}`.
2. The owner replies with its revision and build release, for example
   `{"protocol":1,"release":"0.5.0"}`. The release is diagnostic. The
   greeting objects use exactly the fields shown. The revision is an
   unsigned 32-bit integer. The release contains 1–128 ASCII letters,
   digits or characters from `.-+`.
3. If revisions differ, both sides close. Otherwise the client sends
   one request on that socket, for example
   `{"namespace":"default","operation":{"op":"resolve","args":{"key":"plan"}}}`.
4. The owner sends one existing `ok` or `error` reply and closes.

Keep the 1 MiB limit per frame including the newline. The greeting shares
the existing 10-second timeout. Never cache the result, reconnect to send
the operation, start a replacement on a mismatch or retry automatically.

## Consequences

This adds a local round trip. A legacy owner rejects the greeting before
receiving a namespace or operation. A new owner rejects an unversioned
first frame before decoding a request. Neither path touches records or
[write receipts](0004-write-replay.md). Existing stores need no migration.

Both adapters report `incompatible_owner` for mismatched revisions or a
complete but invalid greeting. Unknown versions are null. Interrupted
or oversized frames remain transport failures. If a connection fails
after dispatch, the write outcome can still be uncertain. Reuse the
original request ID and identical input for any deliberate retry.
