# Palimpsest documentation

Start with the [correction example](../README.md#try-a-correction).
The [memory model](adr/0001-memory-model.md) explains what observations,
claims and versions represent.

## Guides

| Task | Guide |
| --- | --- |
| Install a binary, use Homebrew or build from source | [Installation](install.md) |
| Configure a host and give an agent the bundled skill | [MCP and the agent skill](mcp.md) |
| Record a report, derive a claim or retry a write | [CLI commands](commands.md) |
| Find records by words, time, key or similarity | [Search and browsing](search.md) |
| Follow corrections, check dependencies or review claims | [Evidence and review](evidence.md) |
| Run the owner, hide or recover records, upgrade or transfer | [Store management](stores.md) |
| Set up semantic search and reuse existing vectors | [Local embeddings](embeddings.md) |

## Evaluations

- [Three-session handoff](skill-evaluation.md) and [six decisions across sessions](decision-evaluation.md)
- [Retrieval](retrieval.md), [fixtures](retrieval-v1.md), [context budgets](retrieval-budget.md) and [abstention](retrieval-abstention.md)
- [Ranking across namespaces](namespace-ranking.md) and [recording-time views](adr/0016-recording-time-views.md)

## Design and verification

Linux CI requires at least **90% overall Rust line coverage** with E5 enabled.
It checks the unrounded percentage and verifies that the MCP subprocess
recorded coverage. Download the
`rust-coverage` artifact from a [CI run](https://github.com/anesthetised/palimpsest/actions/workflows/checks.yml)
and open `index.html` to inspect individual lines. The optional test that
loads real E5 weights is excluded from this measurement.

- [All architecture decisions](adr/)
- [Vector space and offline reindexing](adr/0005-vector-space.md)
- [Store ownership](adr/0002-store-ownership.md) and
  [Windows access controls](adr/0019-windows-ownership.md)
- [Revision and forgetting](adr/0003-memory-lifecycle.md) and
  [why permanent erasure remains disabled](adr/0017-erasure-boundary.md)
- [Memory invariants](../tests/memory.rs), [replay](../tests/replay.rs) and
  [cross-process integration tests](../tests/service.rs)
- [Generated histories and independent graph checks](graph-contract.md)
- [Fresh-session release check](fresh-session.md)
- [Preparing release archives](releases.md)
