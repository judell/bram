# Bram reference: development principles

Seeded by Bram Setup as `.claude/bram-reference/development-principles.md`.
General engineering rules for any project developed with Bram, whatever
its language or framework. Read it before you write new code, and when
you design anything that waits, retries, polls, or decides that
something is "ready".

Each rule is short, gives its reason, and cites where it was learned.
Framework-specific rules live elsewhere: XMLUI rules come from the
xmlui-mcp server's `xmlui_rules`, and Bram's own source rules live in
Bram's developer docs, which aren't seeded.

## Before writing code, stop at the first rung that holds

Walk down the ladder and stop at the first answer that works:

1. **Does this need to exist?** If not, skip it.
2. **Is it already in this codebase?** Reuse it.
3. **Does the standard library do it?** Use it.
4. **Is it a native platform feature?** Use it.
5. **Is it in an installed dependency?** Use it.
6. **Can it be one line?** Write one line.
7. **Only then: the minimum that works**, plus one small test if it has
   logic.

Be lazy about the solution, never about reading the code first: rung 2
holds only if you looked. Validation, security and accessibility are
never cut to make a rung hold.

**Why:** code that already exists has been run, tested, and read by
someone else. New code is all cost until it proves itself, and every
line is one more for the next reader. In Bram, a macOS download fallback
(`3c0b6293`, judell/bram#530) reused the existing download-naming and
collision helpers (rung 2) and the HTTP client already in use (rung 5).
It wrote new code only for the address mapping and the fetch thread, with
one test for the mapping.

## A fixed interval is guaranteed to be wrong at some point

**Gate on evidence the system emits, not on elapsed time.** Evidence
means a byte sequence, a file appearing, a state change, an event, a
process exiting: something that happens *because* the thing you're
waiting for happened.

- **A timer may bound how long to wait. It never decides "ready".** A
  timeout that gives up and reports failure is fine. A delay after
  which you assume success is a guess, and it will be wrong on a slower
  machine, a busier moment, or the next release of whatever you're
  waiting on.
- **When no evidence exists yet, say so.** Instrument to find some
  (see `.claude/bram-reference/diagnostics.md`, §Log-first development),
  and until you have it, mark the timer in the code and the commit as a
  known exception with the evidence it's waiting for.
- **Check again at the moment of acting.** Evidence that was true when
  you decided can be stale by the time you act. Re-read the state just
  before the write, not only when the decision is made.

**Why:** the same code in Bram broke this twice in a day. A New session
handoff was moved "from time to evidence" (Bram `fcab2b3`; judell/bram#314,
"still time-gated, not evidence-gated"). A 400 ms settle window then
added to it (`4fab6f0`) worked when Claude Code's startup mode bounce
came after 290 ms, and failed at 2026-09-30 22:10Z when it came after
437 ms: the first message was pasted into a terminal that had just
switched its input off. The bounce itself was the evidence to wait for.
