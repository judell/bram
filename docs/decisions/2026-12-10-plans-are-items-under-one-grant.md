# A parallel run is a plan of items under one grant that lasts as long as the work

Status: decided 2026-12-10 · revisit when a phased plan has run hands-off on two projects, or when a later phase starts work the user did not mean to approve

**Question:** When an agent refactors the Worklist into parallelizable tasks and runs them delegated (subagents, worktrees), what does the user's one click authorize, how long does it last, and what does the board show while the work runs?

**Decision:**

- **The parts of a run are items, not one bundled item.** Each part keeps its own files, its own landing (applied) and its own Commit, so the veto stays per part.
- **One click authorizes the whole plan, later phases included.** A plan can order its parts: a part that shares a file with an earlier part, or needs its result, starts when the earlier part lands. The click on the plan is the consent for every phase it lists; a Drop on any part cancels the phases after it. Each phase's authorization is issued when that phase starts, so the window is fresh.
- **The grant lasts as long as the declared work.** A declared wait (`POST /__worklist/wait`) or a subagent bound to the claim keeps the authorization alive until the wait ends or the subagent returns; the flat 30-minute window applies only to work nothing has declared.
- **Where the work runs is on the board.** A part worked in a worktree or by a subagent says so in its wait line, and its landing is the diff applied to this tree, visible and committable like any applied item.
- **A click on other items doesn't retire a grant whose work is declared.** The authorization record is one file and a click writes it whole; a displaced grant whose ids are named by a wait or bound to a subagent is parked, keeps its own window and its own commit consent, and is read for those ids until its work lands or its window passes.

The mechanisms: `172914ef` (the grant lasts as long as the declared work), `591750ad` (phases start when predecessors land), `a45abf11` (the hand-back stamps a grant the agent has already read, which the resolve route marks consumed), and the item `parked-grants-survive-a-later-click`.

<details>
<summary><b>Evidence</b></summary>

- `~/cognitive-tours`, 2026-12-10, `.bram/bram-traces/bram-trace.log`: four `auth-record op=refuse … authorization expired` lines in one day, on three items (`tour-read-by-click` at 23:39Z and 00:01Z, `doors-and-tours-per-diagram` at 01:51Z, `minimal-map` at 03:17Z), 32 to 55 minutes old against the 30-minute `WORKLIST_AUTH_TTL_MS` (`src-tauri/src/lib.rs:168`). Every big delegated item there outran the window. judell/bram#527 records the first three and asks for the wait or the subagent to keep the grant alive.
- The same project's `minimal-map` draft (`.bram/worklist-drafts/minimal-map.md`, "Execution"): "On Start, two subagents at once, each in its own worktree, under this one authorization … each commits on its branch; the orchestrator merges the two branches … applies the merged diff here, and the item awaits Commit. `double-click-descends` is replaced by this item." Two parts were fused into one 15-file item to get a single Start past the shared-file refusal; the branch commits and the merge happened where the board can't see; the item's advance was the fourth refusal above, so finished work read as stopped.
- This repo, 2026-12-10, session a65074e6: four items started with one click each and run as four subagents in one tree (files disjoint, so no worktrees). What the run lacked: the plan route (`/__worklist/plan`, `lib.rs:103952`) has steps but no order, so "Do recommended" fires every start at once; a started item declaring a file another started item declares is refused (one started item per file), so a dependent part can't be on the board at all until the first commits; the wait declared for the subagent (`handle_worklist_wait`, `lib.rs:26358`) showed on the gate and held Commit correctly.
- The board's first delegated run under this note, 2026-12-10, this repo's trace: the chart part's advance at 04:05Z shrank the Start record to the host part's id (`auth-record op=consume-shrink … remaining=["authorization-outlasts-declared-wait"]`); the Commit click on two decision items at 04:20Z wrote a new record (`op=write kind=approved ids=["decision-plans-are-items-under-one-grant","decision-notes-index-plans"]`); the host part's advance at 04:26Z, 24 minutes after its click, was refused `id not in auth`. The clock never came into it: a later click on a sibling replaced the running part's grant. The fourth bullet above is the answer.
- The same run's second test, on `plan-phases-start-when-predecessors-land`'s own Start: wait declared and capped to a day (`capped: true`), hand-back at 06:14Z released the wait (`worklist-wait op=release reason=subagent-ended`) but wrote no stamp, and the advance at 06:25Z was refused with the flat message. `/__worklist/resolve` marks an approved record consumed when the agent reads it (`op=consume` 16 s after the click) while mutate and commit keep honouring it; the stamp had skipped consumed records. Fixed in `a45abf11`.
- Jon, 2026-12-10, feedback on the protocol question: "I think where we are headed is the kind of protocol that we are walking through on cognitive tours where I can ask the agent to … refactor the work list into parallelizable tasks … we are closing on a way of [requesting] this kind of thing with a better understanding of how and why we would be doing it than the time we tried." And to the shape above: "Yes!"
</details>

<details>
<summary><b>Alternatives</b></summary>

- **Each phase waits for its own click.** Keeps a veto at every boundary, but the point of delegating a run is to stop watching it; the user comes back to a board that has been waiting, not working. The per-part Commit keeps the veto that matters: nothing lands in the repo without a click.
- **One bundled item per run.** What cognitive-tours did under the current rules. Rejected: the board shows one row for several landings, the merge happens off the board, and one refusal hides all the work.
- **A longer flat window.** Rejected: security-h4 bounded the grant on purpose, so a stale click can't authorize work hours later; tying the window to declared work keeps that bound for everything undeclared.
- **Phases start when their predecessors are applied rather than committed.** Rejected for now: the shared-file rule keys on commit, and a predecessor that is applied but then dropped would leave the successor built on vanished edits.
</details>

**Revisit when:** a phased plan has run hands-off end to end on two projects (the first will be cognitive-tours), or a later phase starts work the user did not mean to approve, which would argue for a per-phase click after all.
