# Decision candidates are offered at the hand-over, and only on request

Status: decided 2026-12-04 · revisit if the on-request search is slow enough that users skip it

**Question:** When a session hands over to a fresh one, should it always look for decision-note candidates, or only when asked?

**Decision:** Only when asked. A `new-session:` turn writes the hand-over brief alone. The New session dialog offers **Look for decisions**, which sends a `decision-candidates:` turn to the session being left.

**Evidence:** from `.bram/bram-traces/` (`brief-requested` / `decisions-requested` → `session-suggest op=posted`).

| When | What | Time |
|---|---|---|
| 2026-12-04 19:48:39Z → 19:51:29Z | Brief and search together | 2 min 50 s |
| 2026-12-04 21:41:19Z → 21:41:56Z | Brief alone | 37 s |
| 2026-12-04 21:42:24Z → 21:42:44Z | Search on request | 20 s |
| 2026-12-04 21:49:13Z → 21:49:48Z | Search on request | 35 s |
| 2026-12-05 03:15:25Z → 03:16:08Z | Brief alone | 43 s |
| 2026-12-05 03:16:57Z → 03:17:20Z | Search on request | 22 s |

- Jon, 2026-12-04: "the whole thing should be optional."
- The rule: `environment.md` §Suggest a fresh session, step 2 (commit `fb2292d0`).

**Alternatives:**

- Searching on every hand-over. The hand-over took nearly three minutes, for candidates the user may not want.

**Revisit when:** the search on request takes long enough that users stop clicking it. The running list (`2026-12-04-decision-candidates-running-list.md`) is meant to keep it short.
