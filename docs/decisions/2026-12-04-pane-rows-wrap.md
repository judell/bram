# Text in a pane row wraps; the long text gets `width="*"`

Status: decided 2026-12-04 · revisit if XMLUI makes `Text` in an `HStack` wrap by default

**Question:** When a row's title, description or path runs long, should it wrap, be truncated, or overflow?

**Decision:** It wraps. In an `HStack`, the text that can be long gets `width="*"` (or sits in a `width="*"` column with its controls under it). Truncate only on purpose, with `maxLines` and a way to see the whole value. Check with a long value before asking Jon to look.

**Evidence:**

- Jon, 2026-12-04, on the New session dialog's decision candidates: "The candidate rows don't wrap. They should. And this needs to be a standing rule because I constantly need to make that correction."
- The same correction, made before as one-off fixes: `e4a5ce5a` (2026-08-23, claimant badges), `dabca2f3` (2026-10-21, Commits list tags), `8c0c6500` (2026-10-31, detail modal titles). Found with `/__search?q=wrap width star`.
- The rule: `docs/developing-bram.md` §Rows wrap, commit `16a6a9ac`.

**Alternatives:**

- A `Text` sized to its content (XMLUI's default in an `HStack`). It runs off the edge and pushes the controls after it off screen.
- Truncating by default. It hides the value the user needs to read.

**Revisit when:** XMLUI changes how `Text` sizes inside an `HStack`, which would make the rule unnecessary.
