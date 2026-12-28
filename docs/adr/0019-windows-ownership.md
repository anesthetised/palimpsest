# ADR 0019 — Windows store ownership

**Status** Accepted

## Context

Native x64 and ARM64 clients need the same [exclusive owner](0002-store-ownership.md)
and [connection protocol](0013-owner-protocol.md) as Unix clients. Windows
named pipes inhabit a shared namespace. A private database directory alone
cannot protect a pipe or identify the process answering it.

## Decision

Hold the exclusive lock on `owner.lock` for the database lifetime. Derive
the pipe name from the volume serial number and directory file ID so that
case and path aliases reach the same endpoint. The lock determines ownership.
Only its holder can start serving. Require first-instance creation, reject
remote clients and keep a listener bound across connections.

Use a protected [pipe access list](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights)
granting only the current user. Clients check the pipe owner and grants
before the greeting and allow identification only. After each incoming
frame the server obtains the writer's token, reverts immediately and
compares user SIDs before processing the frame. Fail closed on verification
errors. No account data enters the protocol.

Create private directories with inheritable grants for the current user.
Inspect existing handles for ownership, permissions and reparse points.
Reject multiple links to store files. Allow trusted SYSTEM and Administrators
grants on disk to accommodate Windows-managed and elevated files.
Open SQLite on a canonical drive path. Encode read-only inspection paths
as [local file URIs](https://www.sqlite.org/uri.html) with the same drive.
Keep [compatibility checks](0015-store-compatibility.md) under the lock.

## Consequences

Use a trusted local parent on NTFS. The boundary excludes other ordinary
accounts. It does not isolate programs running as the same user, privileged
administrators or an attacker who can replace ancestor directories.
Another account can occupy a pipe name and prevent startup. Clients refuse
an untrusted endpoint and never bypass the owner.

For [snapshot publication](0014-logical-snapshots.md), flush the staged
files and move within the same parent with write-through and no replacement.
Windows has no equivalent parent-directory sync here. After a power loss,
verify the destination and retain the original until recovery is confirmed.
The logical snapshot format and retry semantics stay the same.
