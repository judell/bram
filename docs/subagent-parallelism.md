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

## Review findings

- **Early release in Claude.** An unreadable child transcript counts as zero
  own tasks, even with a running shell in the hook. The test
  `a_stop_counts_only_the_subagents_own_tasks` covers this fallback. Reproduce with an unavailable transcript during Stop.
- **A stuck OpenCode hold.** A missed final event, unreadable job table or
  absent wake-up can leave a hold until Release or session teardown. Check
  [delegated traces](trace-vocabulary.md). The roster-based switch warning
  cannot see OpenCode children. After Esc withdraws approval, a follow-up to
  a previously released child may have no claim to inherit.
- **Possible premature completion in Antigravity.**
  `antigravity_parent_heard_from` accepts any matching sender in a system
  message. Test an interim report followed by more work before using that
  signal for a lock. Codex's idle marker likewise ends only one turn.
- **Missing child identity.** OpenCode lookup failure reports `identityFault`
  without an agent ID. Older Antigravity calls can lack `rootConversationId`.
  Verify Codex MCP hooks carry the same ID as child edits. Without identity
  the child-specific checks can be skipped. See [guard limits](authorization.md).
- **Stale instructions.** The [seeded delegation guide](../app/__shell/reference/worklist-mechanics.md)
  still describes Claude-only holds and leaves OpenCode dispatch open.
  It needs to distinguish roster coverage, binding and brief-based narrowing.
