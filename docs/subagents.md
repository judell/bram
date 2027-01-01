# Subagent transcripts

How Bram shows a subagent's transcript, for all four providers. For the chips
themselves, see [The chip strip](subagent-parallelism.md#the-chip-strip).
The choice of how to find Codex, OpenCode and Antigravity children is recorded in
[`decisions/2026-10-30-subagent-transcript-provider-discovery.md`](decisions/2026-10-30-subagent-transcript-provider-discovery.md);
this doc covers everything around it.

## What the feature is

A subagent is a child agent working inside its parent's turn. Bram shows each
one as a chip on the footer's session line, and clicking the chip shows that
child's turns in the Transcript. `SubagentPeek` shows them inline under the
tool call that dispatched the child.

Bram doesn't spawn subagents. It only reads what the provider recorded. A
child's activity is never the main session's activity.

## The provider seam

| | Claude (shipped) | Codex (shipped) | Antigravity (shipped) | OpenCode (shipped) |
|---|---|---|---|---|
| Where the child is | `<sid>/subagents/agent-<id>.jsonl`, or under `workflows/wf_*/` | its own rollout in `~/.codex/sessions/<y>/<m>/<d>/` | its own conversation under `~/.gemini/antigravity-cli/brain/<id>/`, the parent's layout | a row in `session_v2` |
| Link to parent | the directory | `parent_thread_id` in `session_meta` | `parent_conversation_id` in `conversation_summaries.db` (`nesting_depth` 1) | `parent_id` |
| Child's id | `agent-<id>` | `id` (its `session_id` is the **parent's**) | its `conversation_id` | the row's `id` |
| Label | `.meta.json`: `agentType`, `description`, `toolUseId` | `agent_path`, `agent_nickname` | the parent's `.system_generated/subagents/<child>.json`: `subagentDescriptor.role`, `typeName` | `agent`, `title` |
| Link to the dispatching call | `toolUseId` | the parent's `SubAgentActivity` record of kind `started`: its `id` is the `spawn_agent` call's, its `agent_thread_id` the child's | the parent's `invoke_subagent` result names the child's `conversationId`; the sidecar's `spawnStepIndex` | the `subagent` tool's `metadata.sessionID` |
| Task | the first user turn | encrypted in `spawn_agent` | the child's step 0, a `SYSTEM_MESSAGE` with `sender=<parent>` and the brief in `content=` | the first user turn |
| Completion | `<task-notification>` in the parent | none: `task_complete` ends a turn, so idle stands in for finished | the child's `send_message`: a `SYSTEM_MESSAGE` in the parent with `sender=<child id>` | `time_idle` no earlier than `time_busy`, and no running `job` row of the child's own |
| Evidence | `st_subagent_files` | [`codex` specimens](agent-specimens/codex/README.md), rollouts `01a18d7d…` and `01a18ddf…` | [`antigravity` specimens](agent-specimens/antigravity/README.md#subagents), conversations `25f3af97…` and `56c15607…` (2026-12-15, agy 1.5.20) | [`opencode` specimens](agent-specimens/opencode/README.md) |

The OpenCode column describes the 2.1.4 transcript. The [2.4.3 runs](agent-specimens/opencode/README.md)
show children working beyond the parent turn. See [Subagent parallelism](subagent-parallelism.md)
for Worklist holds and the four providers' completion signals.

## Where the code is provider-specific

`st_gather_subagent_rows` (the roster) and `read_subagent_turns` branch on the
provider: Codex goes through `codex_child_rollouts`, Antigravity through
`antigravity_child_rows` (the summaries rows naming the parent) and the
existing export of the child's transcript, OpenCode through
`opencode_child_rows_in` and an export written when the child is opened,
everything else through the Claude path below. The session list excludes
Antigravity children in `antigravity_summary_rows_from_db`, the one reader
behind every consumer, the way `codex_session_is_subagent` does for Codex.
OpenCode's list reads top-level rows only. The Claude path's assumptions:

- **`st_subagent_files`** finds children by walking the directory from
  `st_session_subagents_dir`, which is the sidecar layout. For a Codex or
  OpenCode session that directory doesn't exist, so the answer is an empty
  list, not an error. `st_tag_agent_tool_entries`, which gives Claude's tool
  rows their peek, needs it; the other providers' records name the child, so
  the turn parser tags theirs. `sweep_subagents_for_pending_call` and the
  pending-call lookups, which find a subagent's permission prompt, are still
  Claude-only.
- **`is_subagent_transcript_path`** tests for a path component named
  `subagents`. A Codex child has none, so the turn-end gate in
  `check_jsonl_for_turn_end` also asks `codex_session_is_subagent`.
- **`is_own_subagent_transcript_path`** decides when the watcher emits
  `subagents-changed`, and it's anchored to the Claude sessions directory.

**A Codex child's rollout replays its parent's history first.**
`codex_child_own_records` cuts to the child's own work. Its task can't be shown,
because Codex stores that message encrypted.

Both routes resolve the parent through `active_session_path`, and that is
provider-aware already. The coupling is below it.

Keep the routes' response shape, so the chips, the Transcript view and
`SubagentPeek` need no changes. OpenCode exports are Claude-shaped, so its
children go through the same projection pass as a main session.

## Completion

`st_subagent_state_str` derives three states:

- **`finished`:** the parent recorded completion
  (`ParentScan`), or, for an agent of a Claude workflow run, the run's
  `journal.jsonl` holds its `result` line (`WorkflowJournal`; the parent
  announces only the whole run). This beats recency.
- **`running`:** the transcript changed within
  `SUBAGENT_RECENT_ACTIVITY_MS` (2 minutes).
- **`waiting`:** neither. It's stopped or wedged, and Bram doesn't guess which.
  One case it does know: a stamped interim notice ("waiting on its own
  background work") in the parent newer than the agent's last transcript write
  means it is paused right now, so it reads `waiting` at once instead of after
  the two-minute window (`ParentRecord::interim_ms`,
  `st_subagent_state`), and the row's `waitReason` says
  `background-work`; silence alone gives `no-record`. The chip hover names
  the difference. A resume moves the agent's transcript past the notice and
  recency rules again.

Only explicit evidence sets `finished`. A failed read yields `waiting`, never a
false completion. Keep that rule for the new providers:

- **OpenCode** has explicit evidence in its database (`opencode_child_state`):
  the child's turn has ended (`time_idle` no earlier than `time_busy`) and the
  `job` table shows nothing of its own running. `idle_outcome` is not evidence:
  it keeps the last turn's value while a resumed child works.
- **Antigravity has explicit evidence in the parent.** A child ends with
  `send_message` to its parent, and the parent's transcript gets a
  `SYSTEM_MESSAGE` whose text carries `sender=<child id>`
  (`antigravity_parent_heard_from`); the parent wakes to running on it with no
  user turn. The Transcript shows it as a quiet note, "Report from subagent
  (its role)", as it does for the other agents. The summaries row's `status` is run state, not completion: it
  read idle mid-turn while the child waited on a background task. After the
  report it reads idle with `not_fully_idle` 0, which the roster traces as
  corroboration (`op=agy-row-disagrees` when it doesn't agree) and never uses
  as the verdict. The parent's `subagents/<child>.json` sidecar kept
  `SUBAGENT_STATE_ALIVE` after the report, so it labels and never finishes.
- **Codex has no such evidence, so it uses idle.** `task_complete` ends a turn,
  not the child: a `followup_task` from the parent opens another, and 0.166.0 has
  no close tool. `codex_child_is_idle` reads the last turn record, and an idle
  child shows `✓`. A follow-up takes it back to `●`. This one rule departs from
  "only explicit evidence": the turn's end is explicit, the child's isn't. See
  [`subagent-second-turn-child-records.jsonl`](agent-specimens/codex/subagent-second-turn-child-records.jsonl).
  Its final report does reach the parent's rollout, as a readable
  `agent_message`, and the Transcript shows it as the same quiet note
  (`codex_subagent_report`). The messages before it are encrypted.
- **Claude** has a trap: its `SubagentStop` also fires on ordinary turns with
  an empty `agent_type` (see the
  [specimen index](agent-specimens/README.md)), so don't read it as "a
  subagent ran".
- **Claude's foreground shape has no notice** (#505). An Agent call answered
  inline (`"requestShape":"foreground"` in the `.meta.json` sidecar; the
  built-in `web-fetch` type runs this way even when asked for background)
  writes no `<task-notification>` to the parent, and the three seen so far
  reached the host with no `SubagentStart` or `SubagentStop` either, so neither
  completion rule above can ever fire and the agent read `waiting` for life.
  For that shape only, the sidecar's `"finished":true` counts
  (`st_sidecar_finished`). It is not trusted for the background shape: a
  background agent that stops to wait on its own background work (issue 244)
  already has `"finished":true` in its sidecar while it waits (observed
  2026-11-20 23:05 on Claude Code 2.1.330, agent `a1b736f62e6664483`, five
  seconds after the interim notice and three minutes before its resume), so
  for that shape the flag means "stopped", not "done".
- **Claude's TaskStop of the agent is a finish** (`st_parent_task_stopped_after`,
  `finished_via: task-stopped`). The parent records it as a tool result whose
  `toolUseResult` holds the agent's id as `task_id`, `task_type: "local_agent"`
  and "Successfully stopped task". It fires no hook and no task-notification
  (Claude Code 2.1.332, 2026-11-30 19:14:21Z), so this record is the only
  evidence. A TaskStop of a shell (`local_bash`) doesn't count.
- **A quiet, unbound, stopped agent finishes even while "paused".** The stop
  rule (stop newer than the latest start, then 30 minutes with no write or
  stop) is checked before the interim-notice pause, since the stop rule
  exists for exactly that agent.

## A deferred stop and how it ends

A bound subagent that stops while background tasks of its own are still
running is paused, not done: the host keeps its binding and records a
`deferral` on it in `.delegated-bindings.json` (`sinceMs`, the task ids it
waits on, and Claude Code's task output folder once the parent's interim
notice names it). Before 2026-11-30, the only way out was a later
`SubagentStop` after the subagent resumed, or a hand **Release**. That day the
task (`strings` reading stdin, backgrounded by the harness after 120 s) could
never finish, and the orchestrator's TaskStop fired no hook.

The deferral now ends when:

- **The subagent resumes** (`SubagentStart`): the deferral clears, and its
  next stop decides again.
- **The parent's TaskStop names it** (`op=release reason=task-stopped`).
- A final `SubagentStop`, as before (`reason=stop`).

A command that dies on its own, with no TaskStop and no resume, ends nothing:
it writes no more output, so the line turns stalled and **Stop** or
**Release** ends the deferral. A rule that released when every deferred
task's output file ended `[killed]` was built and cut before commit
(2026-11-30): never seen live, and Stop covers the case in one click.

No timer releases a bound agent. Instead the gate line says what it waits on,
and once the work looks stuck it names **Release** in warning color:

- **Output basis** (preferred): the deferred tasks' output files
  (`<output folder>/<task-id>.output`) haven't changed for 10 minutes.
- **Age basis** (fallback, when no output file is found): the deferral is 20
  minutes old.

`/__inflight`'s `delegated` rows carry the host's view as `deferral:
{sinceMs, quietMs, stalled, basis}`, so the pane reads no clock. The spine
tick re-checks every 5 s and signals `inflight-claim-changed` when a deferral
turns stalled, and again each time its minutes of quiet move, so the line's
"in N minutes" keeps up. The row's status says the same thing ("Subagent
waiting on a command", then "Subagent's command looks stuck") instead of
"Held by a subagent". `BRAM_DEFERRAL_STALL_OUTPUT_MS` and
`BRAM_DEFERRAL_STALL_AGE_MS` shorten the thresholds for a demo run.

Once stalled, a **Stop** button sits beside Release when the subagent's
parent session is the live one (the row's `sessionId` equals `/__agents`'
`sessionId`): only that Claude can TaskStop the agent. A click sends Claude
a plain chat message naming the item, the subagent and its agent id and
asking for TaskStop, then reads "Stopping…" until the host releases the
binding through `reason=task-stopped`. In any other session the line names
Release alone. Release leaves the command running; Stop ends it.

OpenCode records the same deferral when a child ends its turn while it owns a
running job, and clears it when the child starts again. It keeps no output
file Bram can read, so "looks stuck" goes by age alone, and there is no
**Stop**, since TaskStop is Claude's tool: **Release** is the recovery. When
the job table can't be read, the binding stays with no hint. Codex and
Antigravity bindings last until the parent hands the work back, so they have
no deferral either.

## Ending the session ends its subagents

Subagents run inside the agent CLI's process. A new session, a resumed
session and a provider switch all end that process, so every subagent dies
mid-work, the session end releases the items they held
(`[delegated] op=release reason=session-end`), and their unfinished edits
stay on disk. So the pane asks first: one guard in the three helpers that do
it (`__bramEndWorkGuard` in `helpers.js`) reads the live session's roster at
click time, and with a subagent running or waiting it parks the action and
shows a confirmation in the footer (**Wait**, or **Start / Resume / Switch
anyway**). Every provider whose subagents the roster lists is covered, with
no branch.

## Failure classes to design against

Each has already happened in Bram. Codex's are from the trace of session
`01a18d7d` on 2026-10-30; a Codex parent and child both ran in that session.

**A child is taken for the main session.** Observed for Codex: `/__agents`
returned an empty roster, named the child rollout as the active session, and
Bram switched between parent and child. The cause is visible:
`latest_codex_session_path` follows the most recent writer among rollouts with
a matching `cwd`, and a child has the same `cwd`, so a working child can
outrank its parent. The child has to be excluded from selection and
added to the roster; doing only one leaves the bug. OpenCode's
`parent_id IS NULL` filter already does the first half. For Claude the
directory layout prevents this.

**Child activity drives main-session state.** `bdbf4a36d` fixed this for
Claude: a background subagent writing after the main turn ended re-armed the
claim and locked the Worklist row. The fix gates main-session effects behind
`is_subagent_transcript_path`, which, as above, doesn't recognise Codex
children. Expect the same bug there until it does.

**Menu answers miss, and menus come back.** Observed for Codex:
`answer-miss reason=no-key-match` with repeated menu reappearances, alongside
the parent/child switching. The cause isn't established, and a later run with
that switching fixed showed none, but it also showed no permission menus. The Claude history is
the place to start: `40855ce4` made hook menu claims a queue, because parallel
subagent prompts defeat a single slot, and `d0c2e80e` bound an answer to the
displayed prompt's own id instead of the oldest pending call.

**A subagent's edits land outside any claim.** The commit for #461 came out
entirely unowned. A subagent's timing is suspected but unconfirmed. Line
ownership is tracked in #436, and #454's grant redesign may change this class.
Don't count it as understood.

## The subagent spine

Subagent state is a host-owned record, shaped like the
[turn-state spine](spine.md): `SubagentSpine` holds one `SubagentState` per
agent of the active session, and `refresh_subagent_spine(app, source)` is the
one arbitration point. It gathers the same inputs the roster always read
(transcript mtimes, the sidecar, the start/stop ledger, the delegated
bindings, the parent's notices, the clock), runs the pure rules above, diffs
against the held rows, stamps `source` / `reason` / `sinceMs` on the rows
whose visible state moved, writes one `[subagents] op=state` trace line per
transition, and emits `subagent-state-changed` only then. `/__agents` serves
the record.

Callers name themselves: `watcher` (a subagent write, or a parent append and
so its notices), `hook` (SubagentStart / SubagentStop), `tick` (the clock,
every 5 s, so the recency window and the stop rule land on time with no
file change), `fetch` (the route). The parent transcript is read once per
change (`ParentScan`, keyed by length and mtime), not once per fetch.

Before the spine, every row was recomputed per fetch and the pane learned of
changes only from file signals; the clock and the parent sent none, so timed
transitions and an interim notice were invisible until something else
prodded a refetch (2026-11-21 07:19:17Z: the notice landed, nothing emitted,
the chip read ● through the pause). Debug it the spine way: if the record
was right, fix the consumer; if wrong, fix the gather or a rule.

## Refresh

Follow [Push over polling](developing-bram.md#push-over-polling). The footer
roster refetches on `subagent-state-changed`, which the spine emits for any
cause. `subagents-changed` stays the content signal for the Transcript's
subagent view and the peek, which change without a state change.

For Codex, the host polls. On macOS the directory watcher reports a rollout only
at its create and its writer's close, not on appends (reproduced with `notify`
8.2.0 outside Bram), so it goes quiet while a child works. The parent has always
updated through `start_codex_session_poll_fallback`, not the watcher. That poll
now also compares `codex_children_signature` while Codex is the running agent,
and emits `subagents-changed` only on a change. Linux and Windows weren't checked.

For OpenCode, the data is in SQLite, so no file event reports a child. The
plugin forwards a child's turn boundaries marked with `parentID`, and
`opencode_child_event` refreshes the spine on each, apart from the main
session's turn state. Between boundaries the 5-second tick finds a moved row.
For OpenCode and Antigravity, `refresh_subagent_spine` also emits
`subagents-changed` when a row's time moves, so an open child transcript
reloads.

## Open

- An OpenCode child's permission prompt shows only in OpenCode's terminal.
- Antigravity children reach the roster on the spine's tick
  (`SUBAGENT_SPINE_TICK_MS`), not on a file event: the parent's watcher runs
  only during the parent's turn, and a child works while the parent is idle.
- Whether prompt sweeps should cover Codex and OpenCode children. Unsettled
  until the `no-key-match` cause is known.
- Releasing Codex and Antigravity holds without the parent's hand-back, once
  each has reliable evidence of a child's final completion.
