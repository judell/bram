# Agents keep a running list of settled decisions during the session

Status: decided 2026-12-04, not yet operable (the guard refuses the write) · revisit once a list-backed search has been timed

**Question:** How can **Look for decisions** be fast, and not miss what the session settled?

**Decision:** While the session runs, the agent appends an entry to `<state>/decision-candidates/<8-char session id>.md` each time something is settled: what was decided, when, the user's words, and a pointer to the evidence. At a `decision-candidates:` turn it starts from that list and makes one quick pass for anything missed.

**Evidence:**

- Jon, 2026-12-04: "It was also pretty slow to do the processing." The search had taken 35 s (21:49:13Z → 21:49:48Z) and missed two standing rules.
- The rule: `conventions.md` §Decision notes, "Keep a running list", and `environment.md` §Decision notes (commit `fb2292d0`).
- **Not yet shown to work.** The guard refuses writes to `.bram/decision-candidates/` (`no-coverage-no-opt-out`), so no session has kept a list. The 22 s search on 2026-12-05 had no list to start from and isn't evidence for it. The fix is the Worklist item `guard-allows-decision-candidates-list`.

**Alternatives:**

- Re-reading the whole session at hand-over time. It's slow, and it grows with the session.

**Revisit when:** the guard allows the write and a search that starts from a real list has been timed against the 20–35 s searches without one (`2026-12-04-decision-candidates-on-request.md`).
