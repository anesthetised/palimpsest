# ADR 0002 — One local owner per store

**Status** Accepted

## Context

An MCP host may start several independent stdio processes. Two clients can
both observe an absent key and create competing first versions. Atomic
insertion of links alone cannot protect the initial absence check.
Separate database handles also maintain their own in-memory indexes.

## Decision

One local daemon owns each store. The CLI and MCP stdio adapters send
requests to it over a Unix domain socket or a
[local Windows named pipe](0019-windows-ownership.md). No TCP listener is required.
The database stays behind a single serialized command boundary. Reading
the current set, comparing expected IDs and committing the version with
its evidence and revision edges form one command. A conflict returns the
actual IDs. Reads must see a consistent view across the traversal.

The owner holds an exclusive OS lock in the store directory from before
opening the database until after closing it. Never unlink the lock file
while the store exists. A client that cannot connect may start an owner.
Only the lock holder may remove a stale socket and bind a new one. Other
contenders reconnect or return an explicit failure. Keep the socket in a
private directory and validate the peer before accepting requests.

## Consequences

The daemon can share one embedder and database handle across processes.
A crashed daemon interrupts all clients. A lost response leaves the write
outcome uncertain. Use durable request IDs before enabling automatic
write retries. Clients must never bypass the owner after a timeout.

Test two simultaneous starters, competing first writes, stale revisions,
client disconnects and reopening the store after a process exits.
