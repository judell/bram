# Prose the pane shows is formatted Markdown, never one long paragraph

Status: decided 2026-12-04 · revisit if agents still write one paragraph

**Question:** How should prose an agent writes for the pane (a hand-over brief, a decision candidate's brief, a plan, an item draft) be laid out?

**Decision:** As Markdown laid out for reading: short paragraphs separated by blank lines, a list for parallel points, bold lead-ins or headings for sections.

**Evidence:**

- Jon, 2026-12-04, reading a hand-over brief in the New session dialog: "more nicely formatted with white space and list". Later the same day, on the decision candidates' briefs: "that's yet another standing rule that we seem to be missing."
- The case: session `b83a76bd` re-posted its earlier brief, patched with `jq` (2026-12-04T21:21:26Z), still one paragraph.
- The rule: `app/__shell/conventions.md` §Prose for the pane is formatted, and the `whatsNext` format in `environment.md` §Suggest a fresh session, step 3 (commit `fb2292d0`).

**Alternatives:**

- One long paragraph, which agents had been writing. The dialog renders Markdown, and a wall of text is hard to read there.

**Revisit when:** briefs or drafts written after `fb2292d0` still arrive as one paragraph; then the rule needs enforcing, not restating.
