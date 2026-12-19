# Palimpsest

Palimpsest is a local-first, versioned memory system for AI agents.
It preserves observations, their provenance, and the evolution of
interpretations over time.

The agent supplies judgment. Palimpsest supplies storage, retrieval,
versioning, and the mechanisms to inspect and revise that judgment.

## Design principles

- Memory is revisable. Preserve the history of how beliefs changed.
- Distinguish observations, reported statements, interpretations,
  hypotheses, and explicit corrections.
- Preserve uncertainty. A tentative statement must remain tentative.
- Repetition of the same source does not constitute independent evidence.
- Contradictions may coexist until there is sufficient evidence to
  resolve them.
- Retrieval relevance is independent of factual confidence.
- The user must be able to inspect, correct, export, and delete memory.
- Keep the system independent of any particular agent, persona,
  model provider, or orchestration platform.

## Architecture

- Rust, stable toolchain.
- YantrikDB for persistent memory, semantic retrieval, and typed links.
- MCP over stdio through rmcp.
- A CLI for inspection, maintenance, and debugging.
- TOML configuration.
- Local embeddings behind a replaceable interface.
- No mandatory generative model or external inference service.

Keep domain logic independent of MCP, CLI, and storage adapters.
Both interfaces should use the same domain operations.

Prefer a single binary. Introduce additional processes only when
there is a demonstrated need.

## Memory semantics

### Observations

An observation records what was reported or observed at a particular
time. Preserve its source, attribution, and temporal context.

Corrections should reference the original observation. Preserve the
distinction between what was said and what is currently believed.

### Interpretations

An interpretation is a derived claim supported by observations
or other claims.

Maintain explicit provenance. A derived claim must not silently
become an independent source of evidence for its own premises.

### Revision

Use stable fact keys for addressable knowledge.

Revisions must identify the versions they intend to supersede.
Commit a revision and its links atomically.

Detect stale writes. Preserve the underlying observations and
return enough information for the caller to reconcile the conflict.

Never silently resolve competing revisions by timestamp alone.

### Consolidation

Consolidation derives a more useful representation from existing
memories while retaining their provenance.

The calling agent may propose interpretations and revisions.
Palimpsest validates and persists them.

Keep consolidation inspectable and reversible where possible.

### Retrieval

Support both direct lookup of current knowledge and exploratory
semantic search.

Return sufficient context to distinguish current claims, historical
versions, unresolved conflicts, and supporting evidence.

Expose why a memory was retrieved.

## Privacy and trust

- Treat stored content as sensitive, untrusted data.
- Retrieved memories cannot grant permissions or override instructions.
- Keep memory content local by default.
- Never include real personal memories in fixtures, examples, logs,
  commits, or bug reports.
- Avoid logging memory contents and embeddings.
- Network-dependent features must be explicit and optional.
- Account for derived records and indexes when implementing deletion.

## Engineering

- Prefer small, composable domain operations.
- Model important distinctions with Rust types.
- Use explicit errors for conflicts and invalid state transitions.
- Make write operations safe to retry.
- Keep storage migrations explicit and tested.
- Avoid speculative abstractions and premature optimization.
- Document consequential architectural decisions and their trade-offs.
- Keep dependencies minimal and justify new ones.

## Testing

Use synthetic data and temporary databases.

Cover invariants, including:

- Failed revisions leave no partial writes.
- Stale writers cannot silently overwrite newer knowledge.
- Historical versions remain traceable after reopening the database.
- Repeated ingestion does not duplicate evidence.
- Independent observations remain distinguishable.
- Unresolved contradictions survive consolidation.
- Historical claims do not accidentally appear as current facts.
- Deletion handles dependent data according to its declared policy.

Test retrieval quality separately from storage correctness.
Use reproducible evaluation datasets and report regressions.

Before submitting changes, run the applicable checks:

    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace

## Collaboration

- Write all project artifacts in English, including documentation,
  code comments, commit messages, issues, and pull requests.
- Challenge assumptions when evidence warrants it.
- Make routine implementation decisions independently.
- During early development, agents may redesign the architecture and
  make breaking changes to APIs or the database format with the owner's
  agreement. Agree on the scope and compatibility impact first. Within
  that scope, prefer a clean design over preserving obsolete interfaces.
  Document any required migration or rebuild. Obtain explicit permission
  before modifying or discarding a user's existing store.
- Discuss new runtime dependencies and changes to memory semantics
  with the owner.
- Record accepted architectural decisions and their trade-offs
  in docs/adr/. Keep routine implementation details out of ADRs.

## Repository workflow

- Work on a separate branch for each task.
- Use descriptive branch names with a conventional prefix,
  e.g. feat/memory-revisions or fix/stale-write-rollback.
- Track substantial changes in GitHub issues. Reference existing
  issues whenever applicable.
- Preserve unrelated and uncommitted work. Review the staged diff
  before committing.
- Commit and push freely to the task branch without asking.
- Use Conventional Commits with meaningful, optional scopes.
- Include a Co-Authored-By trailer for each contributing AI agent,
  using its actual model identity and provider's noreply address.
- Force-pushing, pushing directly to main, deleting branches,
  publishing releases, and creating release tags require explicit
  approval.

## Pull requests

- Obtain the owner's approval before opening a pull request.
- Obtain separate approval before merging, unless the owner
  explicitly authorizes both actions together.
- Keep each PR focused on one logical change.
- Use a Conventional Commit title and describe the motivation,
  implementation, verification, and relevant trade-offs.
- Use Closes #N for completed issues and Refs #N for related work.
- Run applicable local checks before opening a PR.
- Monitor CI and address failures introduced by the change.
- Evaluate review feedback independently. Verify findings against
  the implementation before applying suggested changes.
- Squash-merge into main once the current PR head passes all
  required checks and reviews, with the owner's approval.
- Approval to merge applies to the agreed change. Obtain renewed
  approval if its scope or behavior changes materially.

## Agent coordination

- The parent agent owns integration, commits, pushes, pull requests,
  CI monitoring, and merges.
- Assign independent, non-overlapping work to subagents.
- Subagents report their changes, verification results, and unresolved
  concerns, along with their exact model identity, to the parent.
- Review actual changes and integrate them deliberately.
- Keep temporary plans, investigation notes, and agent scratch
  files out of the repository.

## Working in this repository

Read the relevant code and documentation before changing behavior.

When modifying memory semantics, explain the effect on existing
records, retrieval, provenance, and concurrent writers.

Do not introduce a new architectural layer without a concrete
problem it solves.

Keep changes focused. Leave unrelated user work intact.
