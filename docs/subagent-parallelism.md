# Subagent parallelism in Bram

Each provider schedules its own children. Bram coordinates which Worklist
items can run together, who can change them, which items stay locked and what
the pane shows. **A check mark in the roster is evidence about a transcript.
The Worklist checks bindings separately.**

| Provider | Child in the pane | What holds an item after the parent ends? |
| --- | --- | --- |
| Claude | Roster, transcript, inline peek and permission lookup | Start and stop hooks, with brief-based narrowing and background task checks |
| Codex | Roster and transcript | No automatic hold |
| Antigravity | Roster and transcript | No automatic hold |
| OpenCode | Worklist hold only, no child roster or prompts | Plugin events and the child's running jobs, across the whole inherited batch |

## How a batch runs

1. **Start independent items together.** In the [host](../src-tauri/src/lib.rs),
   `shared_files_started_conflicts` checks the batch against itself and items
   already begun. A declared directory covers descendants. A finished child
   leaves the item on the board, so a shared file can still block another Start.
2. **Give each child its exact item ID, paths and checks.** The parent reviews
   results and handles Worklist transitions. The [guard](../src-tauri/src/guard_policy.rs)
   uses child identity to deny lifecycle calls and edits to the Worklist and
   drafts. A brief guides the child. The approval can cover a wider set of paths.
3. **Track the work.** Authorization permits edits. A claim identifies the items
   receiving credit during a time interval. A binding connects a child to claim
   IDs in `.bram/.delegated-bindings.json`. At main turn start,
   `delegated_note_turn_edge` snapshots existing bindings. `bind_locked` excludes
   IDs held by other children at that point. Siblings launched together can
   inherit the same IDs. Without a claim there is nothing to bind.
4. **Keep unfinished items locked.** Under the claim lock, `retire_claim_locked`
   retains bound IDs. After the main turn, `/__inflight` reports
   `heldByDelegation` when bindings account for the entire remaining claim.
   An item can advance to applied. Commit, Drop and external prune refuse
   bound IDs. Line credit still follows the union of concurrent claim IDs.
5. **Hand back the work.** `delegated_release` compares the union before and
   after release. Only the last child frees an ID. A final stop also ends a
   declared wait on that ID and starts the [authorization window](authorization.md).
   **Release** removes a hold while the process may keep writing. Verify the
   child has stopped first.

For example, if two OpenCode children share A and B, both items stay locked
after the first child finishes. With Claude, naming A and B in separate
briefs can free A while B continues. For Codex and Antigravity, wait for
delegated edits and review them before ending the parent's work.

## How Bram recognizes each child

The [roster](subagents.md) starts with `st_gather_subagent_rows`.
`refresh_subagent_spine` reconciles the evidence and signals
`subagent-state-changed`. The pane reads `/__agents`. Transcript updates
use `subagents-changed`. Time alone never releases a binding.

### Claude

`handle_agent_subagent` receives SubagentStart and SubagentStop. The child's
sidecar and first user turn let `delegated_narrow_pending` reduce a binding
when the description or brief identifies a subset of the batch.
Ambiguous briefs keep the full set.

Stop hooks can include background tasks from across the session.
`pending_own_background_tasks` looks for unfinished task IDs in the child's
transcript and excludes subagent entries. A match defers release until a
later final stop or a successful TaskStop of that agent. Foreground calls can
lack hooks and notices, so the roster also checks the foreground sidecar's
finished flag.

### Codex

`codex_child_rollouts` joins the child's `parent_thread_id` to the parent.
`codex_child_own_records` removes replayed parent history. The host checks
rollout signatures because filesystem notifications can miss appends.
`codex_child_is_idle` scans backward for task_started, task_complete or
turn_aborted. A follow-up can reopen a checked child. The encrypted brief
and missing join to the dispatch call limit narrowing and inline peek.
See the [rollout specimens](agent-specimens/codex/README.md).

### Antigravity

`antigravity_child_rows` follows `parent_conversation_id` in
`conversation_summaries.db`. A parent sidecar supplies labels. A five-second
roster check catches activity while the parent is idle. A child can be idle
while waiting on background work, so `antigravity_child_finished_via` looks
for a report, a killed child or a server restart that stopped children.
See the [conversation specimens](agent-specimens/antigravity/README.md#subagents).

### OpenCode

The [plugin](../app/__shell/opencode/bram-plugin.js) tags child boundaries
with `parentID`. The host routes them before updating the main turn, status
or transcript. Creation or execution start under the running parent binds
the batch. A wake-up preserves the existing binding even while the parent
works on another item. At success, failure or interruption, only a readable
`job` table with no running row owned by the child permits release.
The parent's job representing that child belongs to the parent.

In the [2.4.3 recording](agent-specimens/opencode/README.md#background-subagents-243--2026-12-19),
a background command woke its child for another turn. Bram checks again at
that turn's end. Interrupting the parent preserves existing bindings.
Session teardown clears them. Run **Setup** in each project and restart
OpenCode to load the plugin.

## Child lifecycle tests

On December 19, 2026, five CLI runs in a disposable Bram project recorded
hook times and IDs alongside Codex rollouts and Antigravity conversation
records. These runs used temporary logging hooks. The installed Bram
hooks do not deliver these child lifecycles to the host.

### Codex CLI 0.179.0

- **Siblings and resume** (parent `01a29200-adf4`). Both children fired
  SubagentStart. Beta replied twice, with two SubagentStop events and only
  one start. A follow-up created a new child turn under the same root turn.
- **Interruption** (parent `01a29201-0b7e`). Interrupting a running sleep
  produced `turn_aborted` without SubagentStop. The same child resumed
  without a new start hook and stopped on a different turn ID. The forked
  rollout also contained an earlier abort for the parent turn. Match the
  child's own turn before interpreting an abort.
- **Background work** (child `01a29233-4ec2`). A 24-second sleep yielded
  a running process session. SubagentStop followed about 2.7 seconds after
  the Bash hook, then task_complete and the parent's SessionEnd. The stop
  payload had no job inventory. This establishes an outstanding handle at
  hand-back. It does not establish process survival after CLI exit.

A safe adapter needs to identify resumed dispatch before parent retirement,
pair interruptions with child turns and confirm outstanding writers have
exited. The rollout can explain a missed hook after the fact. These runs
did not establish that the host sees it in time to retain the claim.

### Antigravity CLI 1.6.1

- **Siblings and resume** (parent `89a7885e`). SessionStart identified each
  child by conversation and root. Beta stopped fully idle, received a
  follow-up, resumed via PreInvocation and stopped fully idle again.
  PreInvocation also repeated within a single assignment. Alpha sent
  STARTED and DONE ten seconds apart. Both satisfy the roster's sender
  check. The parent stopped twice with `fullyIdle=false` before its final
  idle stop.
- **Cancellation** (parent `e99726e3`). During a 45-second sleep the child
  fired Stop with `fullyIdle=false`. Its summary read
  `CASCADE_RUN_STATUS_IDLE` with `not_fully_idle=1`. After
  `manage_subagents` killed the child, the row changed to `killed=1` and
  `not_fully_idle=0`. Only the parent fired a subsequent Stop.

The killed row supplies cancellation evidence. The missing piece is a
reliable link from each dispatch to its owning parent turn. The hook gives
the root conversation and invocation number. Rebinding on every invocation
could assign a background wake to unrelated work. Waiting for the roster
tick could miss the parent turn entirely. Before enabling holds, test a
delayed wake during an unrelated approval and cancellation without a final
hook in the interactive CLI.

### Shared regression checks

The host tests in `delegated_binding_tests` cover sibling retention, a
later chat turn inheriting nothing, an OpenCode wake during other work,
Claude task ownership and forced release on session exit. These test the
shared claim rules independently of provider event delivery.

## Review findings

- **Early release in Claude.** An unreadable child transcript counts as zero
  own tasks, even with a running shell in the hook. The test
  `a_stop_counts_only_the_subagents_own_tasks` covers this fallback. Reproduce with an unavailable transcript during Stop.
- **A stuck OpenCode hold.** A missed final event, unreadable job table or
  absent wake-up can leave a hold until Release or session teardown. Check
  [delegated traces](trace-vocabulary.md). The roster-based switch warning
  cannot see OpenCode children. After Esc withdraws approval, a follow-up to
  a previously released child may have no claim to inherit.
- **Premature completion in the Antigravity display rule.**
  `antigravity_parent_heard_from` accepts any matching sender in a system
  message. The recorded STARTED message satisfies it before DONE. Codex's idle marker likewise ends only one turn.
- **Missing child identity.** OpenCode lookup failure reports `identityFault`
  without an agent ID. Older Antigravity calls can lack `rootConversationId`.
  Verify Codex MCP hooks carry the same ID as child edits. Without identity
  the child-specific checks can be skipped. See [guard limits](authorization.md).

For operating guidance see [Delegating Worklist items](../app/__shell/reference/worklist-mechanics.md#delegating-worklist-items-to-subagents).
