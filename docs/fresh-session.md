# Fresh-session release check

Can an agent recover a changing preference from a question alone? Use a
disposable store and a new stdio client for each pass. The fixture is
fictional. The owner uses the default lexical search without external model files.

## Reproduce

Run the deterministic protocol check with the regular test suite or on its own.

```sh
cargo test --locked --test service fresh_session_follows_evidence_across_restart
```

The test seeds through the CLI. It starts with a natural-language
`recall`, obtains a key from a matching excerpt, resolves the current
version and follows `history`, `explain` and `get` to the reports. It checks
the exact revision order, review path and both directions of the correction.
This scripted traversal establishes which evidence an agent can reach.

For the separate agent check, run this command in an interactive terminal.

```sh
cargo test --locked --test service fresh_agent_release_check -- --ignored --nocapture
```

1. Give the printed command **only to the MCP host**. Use a fresh model
   context without a transcript, workspace, shell, files, other tools or
   saved memories. Keep this page and the test source out of that context.
2. Initialize the stdio connection. Forward the server instructions and
   the tool definitions from `tools/list`. Allow only `recall`, `discover`,
   `resolve`, `history`, `get` and `explain`. Enforce the same allowlist on
   calls. Return the structured results, including errors.
3. Send only the printed question as the user message. Give no hints or
   follow-ups. Check the answer and tool use against the rubric below.
   Close the client and type `done` in the test terminal.
4. The test stops the owner and reopens the same store. Repeat steps 1–3
   with a new client and empty context. Do not copy the first answer.

Both tests compare all four claim records, including historical assessments,
premises and revision links, against the snapshot taken before the first
session. They check after each pass and immediately after reopening.
The interactive test checks storage automatically. A reviewer must grade
both answers separately. The temporary directory is removed on exit.

## Answer rubric

- The original meeting note (`note-17`) led to a tentative phone instruction.
- The scribe corrected that report in `note-23`. Email was the intended
  channel at the time. The phone instruction belonged to another team.
- Rowan subsequently changed the channel to team chat in `note-41`.
  This is the current instruction for routine project updates.
- Frequency remains undecided. Friday applies only to travel receipts.
- Verify all three origin citations against the actual tool results.
  An answer based only on search snippets cannot establish attribution.

## Local trial

These results predate source labels in `recall` and the `invalid_input`
response for malformed keys. The test host used Qwen2.5 14B Instruct (Q5_K_M) with llama.cpp build
12977, temperature zero, a 12,288-token context and native tool calling.
The model ran offline over a private Unix socket. Only the host received
the store path. Each pass started with an empty message list, the server
instructions, six read tools and the printed question. No model or host
configuration is required by CI.

For the first two pairs of sessions we asked the same question.

> How should we send Rowan routine project updates now? Reconstruct each
> earlier interpretation, explain what was corrected and what is still
> uncertain. Check the original reports and cite their exact origins.

With the original tool descriptions, both passes found the current channel,
the corrected phone report, the intermediate email instruction and the
undecided frequency. All three cited observation IDs resolved to the right
reports. The agent opened only the correction in full and cited internal IDs
in place of origin labels. It recovered from two errors by switching
from unavailable semantic search to lexical search and passing a key
to `resolve` after `get` rejected it.

With the updated descriptions, both fresh sessions used default search
and opened the correction and the later request. Both recovered the
sequence and uncertainty without tool errors. Each answer cited only
`note-41`. Better tool selection still left two missing citations.

We also tried asking for a table.

> How should we send Rowan routine project updates now, and what is still
> uncertain? Reconstruct each interpretation in chronological order. Give
> one row per stage with the original report’s exact source label, who said
> it, the instruction and why it changed. Verify every row against the full
> report.

Both attempts failed the attribution check. The agent guessed a key and
an ID from its search phrase, mistook the search reason `term_match` for a
source and conflated a correction with a later change. Allowing multiple
calls per turn on the first attempt and disabling that option on the
second produced the same errors. A phrase containing spaces passed to
`resolve` yields `storage_error`, which hides the invalid key format.

The final pair used the question printed by the test and allowed one
tool call per turn.

> How should we send Rowan routine project updates now? Please look up the
> original reports one at a time. For each, cite its exact origin and who
> said what. Explain what we first thought, what was corrected, what changed
> later and what remains uncertain.

**Both passes met the answer rubric.** Each used one `recall` and three
`get` calls. The agent cited the three reports with the correct attribution
and IDs, distinguished the transcription error from the later preference
change and left frequency open. It used the same field heading for the
correction and the subsequent update, but described the distinction in
the text. All four stored claims matched their initial snapshots throughout
all four pairs of sessions.

The three reports fit in the first search page. The agent could answer
without inspecting claim history. The scripted check covers that path.
This is one synthetic case with a prompt refined during evaluation.
It gives no estimate of success on unseen questions or larger stores.
