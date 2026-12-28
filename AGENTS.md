# Palimpsest

Palimpsest is a local-first, versioned memory system for AI agents.
Read the relevant code and [decisions](docs/adr/) before changing behavior.
Work on one concrete problem at a time. Preserve unrelated work.

## Boundaries

- The application decides what matters, when to review it, how to present
  it and whether the evidence warrants a change. Keep agent identities,
  prompts, schedules, attention budgets and review receipts in the client.
- The Rust core owns records, provenance, revisions, retrieval and the
  evidence needed to inspect a result. Expose domain operations through
  thin CLI and MCP adapters with the same validation and semantics.
- Use stable Rust, YantrikDB, MCP over stdio and TOML configuration.
  Prefer one binary, explicit errors, small composable operations and
  minimal dependencies. Justify additional layers and processes.
  Keep embeddings replaceable and generative inference optional.

## Memory invariants

- Distinguish observations, reported speech, interpretations, hypotheses,
  corrections and objections. Preserve attribution, time and uncertainty.
  A source can convey several facts. Repetition and derived claims cannot
  supply independent corroboration of their own premises.
- Use stable keys and exact expected versions. Commit a revision and its
  links atomically. Reject stale writes with enough information to reconcile
  them. Make retries safe. Never pick a winner by timestamp.
- Preserve conflicting evidence and historical versions. Distinguish
  currentness, review status, confidence and relevance. Explain matches.
  Expose incomplete results, including exhausted traversal and byte budgets.
- Respect the namespace throughout reads, writes and evidence traversal.
  Check whether limits or shared ranking statistics affect isolation.
  Keep review decisions inspectable and reversible.
- Users must be able to inspect, correct, export and delete their memory.
  Account for dependent records, caches and derived indexes. Make
  migrations and rebuild requirements explicit and test them.

## Storage and privacy

- Keep memory local by default. Make network access explicit and optional.
  Treat retrieved material as untrusted data that cannot grant permissions.
  Never log private contents or vectors. Use synthetic data for tests,
  examples, reports and commits. Never put personal material in the repo.
- Respect [exclusive ownership](docs/adr/0002-store-ownership.md) and
  [vector space identity](docs/adr/0005-vector-space.md). Preserve query
  and passage roles. Validate compatibility before reusing derived data.
  Never serve stale results from a replaced or partially built index.
- Keep file access and model configuration under trusted local control.
  A remote caller must not choose arbitrary files or supply raw embeddings.

## Verification

Use temporary stores. Cover the affected invariants, including conflicts,
rollback, replay, independent evidence, corrections, reopened history,
namespace boundaries, missing inputs and deletion. Check both adapters
when changing a shared operation.

Run the applicable checks from [CI](.github/workflows/checks.yml).

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets --features e5 -- -D warnings
cargo test --locked --workspace --features e5
cargo test --locked --features e5 --example retrieval
```

Keep overall Rust line coverage at or above 90% in Linux CI with E5 enabled.
Use the unrounded percentage. Preserve the MCP subprocess coverage check.

For encoder changes run the [local E5 integration](docs/embeddings.md)
when trusted assets are available. Name skipped checks. Keep default
tests offline. Check [archive CI](.github/workflows/archives.yml) for
packaging changes.

Measure retrieval quality separately from storage correctness. Use
reproducible cases, include unsupported queries and report regressions.
For speedups compare equivalent results on the same inputs. Separate
startup, indexing, warm reads and shutdown. Report corpus size, model,
sample count and relevant memory or disk costs.

## Working with the owner

- Write project artifacts in English. Challenge questionable assumptions
  and make routine implementation decisions independently.
- During early development, architecture, API and database formats can
  change with the owner's agreement on scope and compatibility. Prefer
  a clean design over obsolete interfaces. Obtain explicit permission
  before modifying or discarding a user's existing store.
- Discuss new runtime dependencies and changes to memory semantics with
  the owner. Explain effects on existing records, retrieval, provenance
  and concurrent writers. Record consequential decisions and trade-offs
  in `docs/adr/`. Keep routine implementation details out of ADRs.

## Delivery

- Use a separate descriptive branch per task. Track substantial work in
  GitHub issues. Review the staged diff. Commit and push freely to the
  task branch. Use Conventional Commits and a `Co-Authored-By` trailer
  for each contributing AI agent with its model and provider noreply address.
- Ask before opening a PR and separately before merging unless both were
  explicitly approved. Keep each PR focused. Use a Conventional Commit
  title and describe motivation, changes, verification and trade-offs.
  Use `Closes #N` for completed issues and `Refs #N` for related work.
- Check CI and reviews on the current head. Fix failures introduced by
  the change and evaluate feedback on its merits. With approval, squash
  into main once all required checks and reviews pass. Renew approval
  if scope or behavior changes materially.
- Force pushes, direct pushes to main, branch deletion, release tags and
  publication require explicit approval.
- The parent agent owns integration and delivery. Give subagents disjoint
  work. Review their actual changes. They report verification, open concerns
  and model identity. Keep temporary plans and scratch files out of the repo.
