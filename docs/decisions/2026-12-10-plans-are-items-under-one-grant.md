# A parallel run is a plan of items under one grant that lasts as long as the work

Status: decided 2026-12-10 · revisit when a phased plan has run hands-off on two projects, or when a later phase starts work the user did not mean to approve

**Question:** When an agent refactors the Worklist into parallelizable tasks and runs them delegated (subagents, worktrees), what does the user's one click authorize, how long does it last, and what does the board show while the work runs?

**Decision:**

- **The parts of a run are items, not one bundled item.** Each part keeps its own files, its own landing (applied) and its own Commit, so the veto stays per part.
- **One click authorizes the whole plan, later phases included.** A plan can order its parts: a part that shares a file with an earlier part, or needs its result, starts when the earlier part lands. The click on the plan is the consent for every phase it lists; a Drop on any part cancels the phases after it. Each phase's authorization is issued when that phase starts, so the window is fresh.
- **The grant lasts as long as the declared work.** A declared wait (`POST /__worklist/wait`) or a subagent bound to the claim keeps the authorization alive until the wait ends or the subagent returns; the flat 30-minute window applies only to work nothing has declared.
- **Where the work runs is on the board.** A part worked in a worktree or by a subagent says so in its wait line, and its landing is the diff applied to this tree, visible and committable like any applied item.

<details>
<summary><b>Evidence</b></summary>

- `~/cognitive-tours`, 2026-12-10, `.bram/bram-traces/bram-trace.log`: four `auth-record op=refuse … authorization expired` lines in one day, on three items (`tour-read-by-click` at 23:39Z and 00:01Z, `doors-and-tours-per-diagram` at 01:51Z, `minimal-map` at 03:17Z), 32 to 55 minutes old against the 30-minute `WORKLIST_AUTH_TTL_MS` (`src-tauri/src/lib.rs:168`). Every big delegated item there outran the window. judell/bram#527 records the first three and asks for the wait or the subagent to keep the grant alive.
- The same project's `minimal-map` draft (`.bram/worklist-drafts/minimal-map.md`, "Execution"): "On Start, two subagents at once, each in its own worktree, under this one authorization … each commits on its branch; the orchestrator merges the two branches … applies the merged diff here, and the item awaits Commit. `double-click-descends` is replaced by this item." Two parts were fused into one 15-file item to get a single Start past the shared-file refusal; the branch commits and the merge happened where the board can't see; the item's advance was the fourth refusal above, so finished work read as stopped.
- This repo, 2026-12-10, session a65074e6: four items started with one click each and run as four subagents in one tree (files disjoint, so no worktrees). What the run lacked: the plan route (`/__worklist/plan`, `lib.rs:103952`) has steps but no order, so "Do recommended" fires every start at once; a started item declaring a file another started item declares is refused (one started item per file), so a dependent part can't be on the board at all until the first commits; the wait declared for the subagent (`handle_worklist_wait`, `lib.rs:26358`) showed on the gate and held Commit correctly.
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
