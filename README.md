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
  <a href="docs/README.md#design-and-verification" title="CI requires at least 90% Rust line coverage"><img src="https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/anesthetised/palimpsest/badges/coverage.json" alt="Rust line coverage (90% minimum)"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--only-blue" alt="License AGPL-3.0-only"></a>
</p>

Palimpsest gives agents local, versioned memory through a CLI and an MCP
server. Save a report, record a decision based on it, then trace which
decisions need review when the report changes. Each version keeps the
evidence its author used.

> [!WARNING]
> Palimpsest is in early development. Releases may break API compatibility
> or change the database format. Back up your store before upgrading.
> **Before upgrading from v0.7.0**, stop the owner and export a copy
> with the old binary. [Restore the snapshot](docs/stores.md#upgrade-a-store)
> with v0.8.0 into a new directory.

## Install

```sh
brew install anesthetised/tap/palimpsest
```

You can also [download a binary or build from source](docs/install.md)
on macOS, Linux and [Windows](docs/install.md#windows). Each platform
has x64 and ARM64 builds. The default search works offline without model files.
[Local E5 embeddings](docs/embeddings.md) are optional.

## Try a correction

Dispatch reported Friday by mistake. The shipment is due Monday.
With `jq` installed, try a search using only the incorrect day.

```sh
store=$(mktemp -d)
first=$(palimpsest --store "$store" --idle-seconds 1 observe <<'JSON' | jq -er '.ok.id'
{"request_id":"r1","report":{"origin":"msg1","reported_by":"dispatch","text":"Ship Friday."}}
JSON
)
palimpsest --store "$store" observe >/dev/null <<JSON
{"request_id":"r2","correction":"$first","report":{"origin":"msg2","reported_by":"dispatch","text":"Ship Monday."}}
JSON
palimpsest --store "$store" recall Friday --limit 1 |
  jq -c '.ok.hits[0] | {original: .excerpt, correction: .context.items[0].excerpt, needs_review}'
```

```json
{"original":"Ship Friday.","correction":"Ship Monday.","needs_review":true}
```

The correction travels with the original even though it doesn't match the
search term. Use [`impact`](docs/evidence.md#trace-the-impact-of-a-premise)
to find decisions that still cite the original.

## Connect an agent

Run `palimpsest --store /absolute/private/store mcp` as a stdio server.
Stores are local and unencrypted. Keep the directory private and treat
retrieved text as untrusted data.

- [Configure MCP and the optional agent skill](docs/mcp.md)
- [Write observations and revise claims](docs/commands.md)
- [Search records](docs/search.md) and [check their evidence](docs/evidence.md)
- [Back up, move or upgrade a store](docs/stores.md)
- [Browse all documentation](docs/README.md)

## License

Palimpsest is licensed under the [GNU Affero General Public License, version 3 only](LICENSE)
(`AGPL-3.0-only`). Binary archives include dependency licenses and attributions
in `NOTICE`.
