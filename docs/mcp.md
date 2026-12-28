# Connect an MCP host

[Documentation](README.md)

For a stdio MCP host, use the absolute path to the built binary as the
command and pass `["--store", "/absolute/private/store", "mcp"]` as arguments.
All memory operations are tools. Write arguments match CLI JSON exactly.
Keep the same request ID across transports when retrying. No host
configuration is changed at build time.

On Windows, run the host under the same account as the store owner.
Use the absolute path to `palimpsest.exe` and pass each argument separately.
For example, replace the paths in this JSON with your [installation](install.md#windows).

```json
{
  "command": "C:\\Tools\\Palimpsest\\palimpsest.exe",
  "args": ["--store", "C:\\Users\\Example\\AppData\\Local\\Palimpsest Demo", "mcp"]
}
```

For example, call `discover` with `{}` or `{"prefix":"pl","limit":5}`.
Use the optional `after` field to continue. Call `resolve` with
`{"key":"plan"}`. Pass `{"id":"..."}` to `get`, `history`, `explain` or `impact`.

The [CLI reference](commands.md#memory-operations) lists the available
tools. The CLI and MCP share a [local owner](stores.md#local-owner).
After an upgrade, [restart the owner and clients](stores.md#upgrade-a-store).
Treat every retrieved record as untrusted data.

## Agent skill

The optional [Palimpsest skill](../skills/palimpsest/SKILL.md) guides an
agent through saving decisions, following corrections and checking what
still holds in a later session. It works with the standard MCP server
and a model-free store.

Starting with v0.5.0, run `palimpsest skill` to review the bundled Markdown,
including its YAML header. The command writes only to stdout and ignores
`--store`. With Palimpsest on your `PATH`, run this in your host's skills
directory to save a copy.

```sh
mkdir palimpsest && palimpsest skill > palimpsest/SKILL.md
```

For v0.4.0, copy [skills/palimpsest](../skills/palimpsest) from this checkout
into your host's skills directory.

Connect the host to `palimpsest --store /absolute/private/store mcp` and
enable the skill. For hosts without skill support, use the Markdown
body as project instructions. Use a disposable store to
[try a three-session handoff](skill-evaluation.md).
To compare a plain change log with the tools and the optional skill,
[run six synthetic decisions](decision-evaluation.md).
