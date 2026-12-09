# A hand-over brief is written fresh each time, never patched from an earlier post

Status: decided 2026-12-04 · revisit if a resumed session still reuses an old body

**Question:** When a session hands over a second time, may the agent reuse the `whatsNext` it posted before?

**Decision:** No. It writes the brief again, in the current format. The one exception is a `decision-candidates:` turn, which re-posts the brief unchanged so the dialog keeps what the user is reading.

**Evidence:**

- Session `b83a76bd`, 2026-12-04T21:21:26Z, patched its earlier brief with `jq` (`.whatsNext |= sub(…)`) and re-posted it, still one paragraph, after the formatting rule had been written. The old format survived the patch.
- The rule: `environment.md` §Suggest a fresh session, step 3, and the `new-session:` turn text ("Write the brief fresh, not from an earlier post"), built by `__bramSessionContextNewSessionTurn` in `app/__shell/helpers.js` (commit `fb2292d0`).
- Not yet verified on a resumed session: `b83a76bd`'s next brief (21:41:56Z) was written fresh, but nobody judged its formatting.

**Alternatives:**

- Patching the earlier body. It's faster, but it carries forward whatever the old format and old facts were.

**Revisit when:** a resumed session reuses an old body despite the turn's reminder.
