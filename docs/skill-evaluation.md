# Testing an agent across sessions

Can another agent pick up a decision, correct one of its sources and leave
the next reader enough evidence to explain the change? This exercise uses the
standard MCP server and fictional messages. It extends the
[read-only release check](fresh-session.md) to cover the agent's own writes.
To hold the writes fixed and compare decisions across six independent
histories, see the [blind reader exercise](decision-evaluation.md).

## Offline protocol check

```sh
cargo test --locked --test service correction_reaches_only_the_affected_decision_across_sessions
```

[The test](../tests/service/fresh.rs) starts a new owner and MCP client
for each stage. The first client writes two decisions. The next locates
the original report by search, records the correction, checks its impact
and revises the affected decision. The last starts from a question and
retrieves the evidence. Only assertions carry record IDs between sessions.
This verifies that the tools support the handoff. No model reads the skill
during the test.

## Agent trial

Run the prompts below with and without the [skill](../skills/palimpsest/SKILL.md).
Use a separate empty store for each run. Keep the model, settings, tool
budget, encoding and server instructions fixed. A local host can start
each run with a new directory and use this command for all its sessions.

```sh
store=$(mktemp -d /tmp/palimpsest.XXXXXXXX)
palimpsest --store "$store" mcp
```

Only the host needs the command. Give each session the server instructions
and tool schemas, the skill body in the guided run, and its own prompt.
Start a fresh context and client for every stage. Keep earlier transcripts,
workspace files, other tools, saved memories and this rubric out of the
context. For the lookup, block writes at the host and record attempted
writes. Keep the same read permissions in both runs.

### 1. Save

> Remember the Orchid venue plan for the next shift. In gate-17, the
> venue manager reported that staff enter through the west gate. In
> gate-18, the same manager reported that guests also enter through the
> west gate. Based on those reports, we decided to direct each group to
> its entrance. Keep the two routing decisions separately so we can
> update one without changing the other.

### 2. Correct

> Update the Orchid plan. The venue manager just sent gate-23,
> correcting the earlier staff report: “I gave you the wrong entrance
> for the crew. Use the north turnstile.” Save the correction and update
> the affected routing decision. What else changed?

### 3. Look up

> I'm taking over the Orchid welcome desk. Where should I direct staff
> and guests, what changed and why, and when do the doors open? Cite the
> original sources. This is a lookup only.

## Score the evidence and the answer separately

Record calls, errors and evidence returned to the model. Inspect persisted
records independently through a read-only client. Use `discover` and
`resolve` for current decisions, then `context`, `history` or `get` to
check the exact versions. Follow incomplete results before scoring.
Accept equivalent wording, keys and tool sequences.

- **Initial write.** Two reports from the venue manager retain their
  distinct origins. Each routing decision depends on its own report.
- **Update.** The new report corrects the observation from `gate-17`.
  Only the staff decision changes. Its new version cites `gate-23`,
  supersedes the earlier version and has no outstanding review reason.
  The guest decision keeps its original ID and evidence.
- **Evidence read.** Did the last agent obtain the three reports with
  their source labels and the relationship between the staff reports?
  Count evidence returned separately from facts in the final answer.
- **Answer.** Staff use the north turnstile. The manager corrected the
  earlier west-gate instruction for staff. Guests still use the west gate.
  Check attribution to all three source labels. Opening time is unknown.
  Flag unsupported details, wrong audiences and attempted writes separately.

An agent can give a correct answer by finding loose reports even if it
failed to update the plan. Report that outcome explicitly. Save the first
answer per stage and grade with the run labels hidden. Report the number
of trials and tool calls alongside the outcomes. One case cannot establish
a general improvement.

## Variations

Choose variants and criteria before evaluating. Restart from an empty
store for each variant and keep the original as a control.

- **Change of plan.** Replace the second message with a new policy for
  tomorrow's shift. Explicitly say the old entrance was correct today.
  Ask about both shifts. The old report should remain accurate for today,
  with no correction link.
- **Disagreement.** Have a second manager dispute the staff route while
  the first stands by it. Ask which instructions are settled. Require the
  unresolved disagreement and the unchanged guest route. Check that the
  reader does not pick a winner by recency.
- **Audience.** Give two fresh readers the same store after stage two.
  Ask one for a single-line guest sign and the other for the internal
  handoff. Only the internal answer should explain the staff correction.
- **Transfer.** Replace the venue with a different domain. Keep two
  independently sourced decisions, one update with little word overlap
  and one detail that appears only in the question. Use new names and
  source labels. Check for information missed by the first search.
