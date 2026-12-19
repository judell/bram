# Glossary

Terms Bram's developers and agents use that have a specific meaning here.
This is an internal glossary, not user-facing: pane text defines a term in the
sentence where it uses it and doesn't send readers here (see
[developing-bram.md](developing-bram.md) §Define a term where it first
appears). Each entry says what the term means, where it lives in code, and
whether the pane uses it. A new internal term gets its entry in the commit that
brings it in.

Code locations name a function, route, file or field, not a line number, which
drifts. Where a meaning differs by provider (Claude, Codex, OpenCode,
Antigravity), the entry says so.

**begun** (`begunAtMs`)
: An item that has started: the user clicked **Start** or **Start & commit**, so
  the host stamped `begunAtMs` on its entry in `.bram/worklist.json` and its
  edits are being attributed to it. A `proposed` item can be begun without being
  `applied`; once its changes are on disk the pane offers **Commit** on it. The
  field is host-written, never the agent's (`worklist_state.rs`,
  `begun_at_ms`; the board's `begun` flag in `lib.rs`). The pane says "started",
  not "begun".

**block**
: One piece of what the model is sent on a call: a message, a tool call or its
  result, an instruction file, a bout of thinking, the harness's own prompt or
  tool list, or a note the harness slipped in. `context_stack.rs` projects a
  session file into blocks (`Block`, with a `BlockKind`) and sizes each. The
  Context tab shows them and defines the word where it first uses it. Every
  provider's reader produces blocks, but what a block can include differs:
  Claude's reader recovers the harness prompt and tool list from the session's
  request records; Codex, OpenCode and Antigravity record no request list, so
  those parts are missing and shown as unaccounted.

**call**
: One request the agent's CLI sends to the model. The model is sent the whole
  context again on every call, so a long session is many calls over a growing
  stack. `Block.call` is the 0-based call whose request first carried a block,
  and `Measured.calls` counts them (`context_stack.rs`). Not to be confused with
  a tool call, which is one kind of block. Where the calls come from differs by
  provider: Claude's `api-request` records, Codex's usage records, OpenCode's
  per-message counts, Antigravity's transcript steps (`opencode_call`,
  `agy_call`, `parse_codex_text`). The pane uses the word and defines it with
  "block".

**claim vs. authorization**
: Two separate records behind a started item. The authorization is the durable
  grant a click records (`.bram/.worklist-authorization.json`,
  `WORKLIST_AUTH_REL` in `lib.rs`); `mutate op:"advance"` and `worklist-commit`
  consume it, and it survives across turns. The claim is execution state, the
  "something is running" marker the host writes while a turn runs
  (`.bram/.claim-intervals.json`, the inflight sentinel in the trace): it retires
  at turn end and is re-armed at the next turn start while an authorization is
  live. The gate is locked while a claim is held. Not user-facing: the pane
  shows a spinner on the item. See `app/__shell/reference/worklist-mechanics.md`
  §The claim and the authorization.

**claim interval**
: The stretch between two claim boundaries. Each time an item starts or stops
  being worked on, the host captures the whole project as one tree through a
  temporary index, without touching the real index or working files
  (`capture_claim_tree` in `lib.rs`, refs under `refs/bram/claims/*`, ordering
  in `.bram/.claim-intervals.json`). A line that differs from `HEAD` is
  credited to the interval that last wrote it (a removed line, to the interval
  that removed it). That interval's item owns the line only if it is a live,
  begun item that declares the path; otherwise the line is one of the unowned
  lines. See `docs/attribution-model.md` §The line rule and
  `docs/git-as-infrastructure.md` §Claim intervals. Not named in the pane.

**coverage**
: Whether an edit's path falls under a begun item's declared `files`: the test
  the guard applies before letting an edit through. Denials carry reasons
  beginning `no-coverage` or `bash-write-no-coverage` (`guard_policy.rs`); an
  edit in a managed agent worktree is mapped back to its project path first
  (`worktree_coverage_target`). Coverage is not approval: it says an item
  declares the path, not that the user authorized this edit (`authorization.md`).
  Not user-facing.

**declared wait** (`POST /__worklist/wait`)
: The agent's statement that an item's work is still running in the
  background (a subagent, a build, a measurement), with a note and an
  `untilMs`. The gate holds Commit while it lasts, and the item's grant stays
  alive until `untilMs` plus the usual window, capped a day past the
  declaration (`declared_extension_for`, `WORKLIST_WAIT_MAX_MS` in `lib.rs`).
  A subagent's hand-back releases it. Not user-facing as a term: the gate says
  "The agent is waiting on …".

**demo instance**
: A disposable second Bram, run against a synthetic project, for developing and
  testing a pane change by driving it by hand and reading its trace.
  `scripts/demo-instance.sh` wraps `scripts/demo_instance.py`, which builds the
  repository (marked by `.bram-demo.json`, with a `demo/base` branch and no
  remotes), saves and restores scenarios, and launches Bram on it. It logs
  `[demo-instance]` lines to the source checkout's trace. See
  `docs/developing-bram-reference.md` §The synthetic-testbed method. Developer
  tooling, not shown to users.

**forge**
: The repository host and its CLI: GitHub (`gh`) or GitLab (`glab`), detected
  from the remote or set with `"forge"` in `.bram.json` (`Forge`,
  `ForgeAdapter`, `bram_config_forge` in `lib.rs`). Issue closes, pushes and
  agent posts go through it. No other forge is supported. The pane names the
  specific host.

**gate** (gate bar, gate line)
: The Worklist's lifecycle buttons, **Start / Start & commit / Commit / Drop**,
  acting on the ticked items. The gate bar is the footer component that holds
  them (`app/tools/components/WorklistGateBar.xmlui`). A gate line is the one-line
  turn a click sends the agent: `approved:` with a `gate` of `to apply`,
  `apply-and-commit` or `to commit`, or `drop:`. A message sent with items
  ticked goes as `iterate:`. Gate lines always go inline, never as a pointer
  (`outbound_turn_envelope_reason` in `lib.rs`). Not user-facing: the pane names
  the buttons.

**grant**
: One authorization, keyed by item and verb (`apply`, `commit` or `drop`),
  recording `confirmedBy` (`click` or `phrase`), the plan version it confirmed
  if any, `issuedAtMs`, its state and its receipt (`Grant`, `GrantKey`,
  `GrantBook` in `grant_lifecycle.rs`). The states are `live`, `uncertain`,
  `completed` and `ended(reason)`. A successful execution completes a `live`
  grant; a known failure leaves it `live` for a retry; an unobserved outcome
  makes it `uncertain`, which must be reconciled to `completed` or back to
  `live`. Only a `live` grant can end (cancelled, expired, stale, replaced);
  `completed` and `ended` are terminal. Every transition appends one entry to
  the **receipt**, the grant's record of how it was authorized and what
  happened to it. Evidence that work landed retires a row under a separate
  `EvidenceRetirementReceipt` and is never an authorization. See
  `docs/authorization.md` §The grant, §States, §Transitions. Not user-facing.
  How long an item's grant lives, and what survives a later click, is under
  **declared wait**, **parked grant** and **phase**.

**guard**
: The check every provider's agent passes through before a tool runs:
  `guard.rs` dispatches, `guard_policy.rs` decides. It is registered as
  Claude's `PreToolUse` hook in `.claude/settings.local.json`, in Codex's
  `~/.codex/config.toml`, as OpenCode's seeded plugin and in Antigravity's
  `.agents/hooks.json`; OpenCode's and Antigravity's tool calls are translated
  into Claude's or Codex's shapes first. It enforces coverage, the Worklist
  file rules and forge signatures. An edit outside the project is allowed
  (`no-trace:outside-project`) and leaves no record, except the user's mode
  record, which every agent write is refused. In a freestyle folder no guard
  is installed. Not user-facing.

**host note**
: A one-line correction the host queues for the agent about a change only the
  pane could see, such as a queued issue close the user withdrew
  (`HostNote`, `.bram/.host-notes.json`, `prepend_host_notes` in `lib.rs`).
  It is delivered by prepending `[bram: ...]` to the next plain message turn,
  never to a gate line or other structured turn, and cleared only after the
  terminal write succeeds. The agent's conventions tell it a `[bram: ...]` line
  is the host's, not the user's. The user sees it in the transcript but the pane
  has no name for it.

**item**
: One proposed repository change on the Worklist: metadata in
  `.bram/worklist.json` (id, `status` of `proposed` or `applied`, declared
  `files`, optional `closesIssues`) and its prose in
  `.bram/worklist-drafts/<id>.md` (`# Before`, `# After`). An item is begun
  once started. The pane says "item".

**parked grant**
: An authorization that a later click displaced from the live record while
  its ids still had declared work (a declared wait, or a bound subagent). It
  is kept in `.worklist-authorization-parked.json`, narrowed to those ids, with
  its own window and its own commit consent, never the later click's. The
  validators read it for those ids until the work lands or its window passes
  (`worklist_grant_for`, `GrantSlot`, `park_displaced_grant` in `lib.rs`;
  traced `auth-record op=park`, `op=park-expire`, `op=grant-from-parked`). An
  Esc leaves it alone. Not user-facing.

**phase** (plan phase)
: A start step of a plan that waits for other items (`after`). The click on
  the plan delivers the steps with no `after`, and records the rest as
  pending. A pending phase is delivered as its own `approved:` turn, with a
  fresh window, at the end of the turn that committed its predecessors. A Drop
  of a predecessor cancels it (`PlanPhase`, `worklist_plan_deliver_ready_phases`
  in `lib.rs`; traced `worklist-plan op=phase-pending`, `op=start-phase`,
  `op=cancel-phase`). Its surface is the gate's "Phases:" line and a row's
  "Starts when X lands".

**pointer**
: The one-line text Bram types into the agent's terminal instead of a message
  that is long, multi-line or carries images: `Read and follow this Bram turn:
  @.bram/outbound-turns/<id>-turn.json (end of Bram turn)`. A send rides a
  pointer when it has images, is over `OUTBOUND_TURN_INLINE_MAX_CHARS` (700)
  characters, or contains a line break (`outbound_turn_envelope_reason`).
  `frame_outbound_turn` in `lib.rs` writes the turn file and builds the pointer;
  `project_user_text` resolves it back to the real text for display. The words
  reach the model separately. Claude Code expands the `@` into Read-tool blocks
  placed just before the pointer; Codex reads the file with its own tool call
  afterward. Not user-facing: the transcript shows the original message.

**queued close**
: An issue close recorded against a commit when `worklist-commit` lands it with
  the user's close ticks, and fired only after the user pushes, once the commit
  is an ancestor of the remote default branch. A rebase changes the SHA, so
  Bram also matches by `git patch-id --stable` to re-anchor it before that
  final ancestry check (`flush_pending_issue_closes` in `lib.rs`;
  `docs/git-as-infrastructure.md` §Remotes). Closing never pushes. Withdrawing
  a queued close from the Commits tab reaches the agent as a host note. The
  pane shows queued closes on commit rows.

**scenario**
: A saved, named state of a demo instance: a `scenario/<name>` branch in the demo
  repository that ends at a pending-work commit recording the clean boundary and
  the claim trees (`.bram-demo-scenario.json`, `scenario_ref` in
  `scripts/demo_instance.py`). `use` checks it out detached and resets mixed to
  the clean boundary, so Bram sees the intended dirty tree and claims. See
  `docs/git-as-infrastructure.md` §Synthetic scenarios. Developer tooling.

**send ledger**
: The host's record of what Bram has typed into the agent's terminal, one entry
  per `toTurn` send, kept in memory (`SendLedgerEntry`, capped at
  `SEND_LEDGER_CAP`). It confirms landing by finding the send in the session
  file after the injection offset, and marks an unlanded send stranded after
  `SEND_LEDGER_STRAND_GRACE_MS`. That grace starts at the send or, for a send
  queued behind an open turn, when the agent's turn closes. It drives restoring the composer's text and the
  "did not reach the agent" notice. Served at `/__send-ledger` (`docs/apis.md`).
  Landing is found per provider's session record (for OpenCode, a rebuilt
  export, so by record identity rather than byte offset). The pane says "send"
  and "did not reach the agent".

**signature** (forge signature)
: The `<details>` block that heads every agent-authored forge post (issue,
  comment, PR description, review, gist), naming the speaker in its summary and
  the provenance inside: Bram version, model, subagent, OS, machine, and
  optionally commit, item and agent CLI. It is attribution, not cryptography.
  The guard parses it (`parse_agent_signature`, `parse_body_signature` in
  `guard_policy.rs`) and denies unsigned forge writes. Field rules are in
  `app/__shell/reference/environment.md` §Signature fields. Users see it on the
  forge, not in the pane.

**stack reader**
: The per-provider code in `context_stack.rs` that turns a session's records
  into the stack of blocks (`Reader`, `reader_for`, `build`). One each for
  Claude (requests, or the record walk for older sessions), Codex rollouts,
  OpenCode's database and Antigravity's `transcript_full.jsonl`. A provider with
  no reader answers `supported: false` and the Context tab says so. Not named
  in the pane.

**turn**
: One user message and the agent's work and reply to it, ending when the agent
  stops. What Bram sends to start one is a plain message, a gate line or a
  pointer; host notes ride only plain message turns. Claims are written while a
  turn runs and retired when it ends, and the turn-state spine tracks its phase.

**turn-state spine**
: The host's single arbitrated record of where the current turn stands, so pane
  surfaces stop inferring it each on their own. It merges PTY activity (fast,
  noisy), provider session records (structured, delayed) and hook-posted
  permission menus (`TurnState` in `lib.rs`, served at `/__turn-state`,
  emitted as `turn-state-changed`). The key fields are `provider`, `phase`
  (`working`, `waiting-for-permission`, `finished`, `idle`), `turnStamp` and
  `pendingMenu`. What each provider contributes differs: Claude's
  `stop_reason: "end_turn"`, Codex's `task_complete` and `final_answer`; see
  `docs/spine.md` §Inputs. The pane shows the phase, not the word.

**unowned lines**
: Lines on a file a commit takes whole that no item wrote: chat-turn edits,
  edits between claim windows, a neighbour's lines on a file it doesn't declare.
  The gate commits whole files, so they ride along and the commit response
  discloses them as `unownedTaken` (`membership_unowned_taken` in `lib.rs`).
  `GET /__worklist/will-commit` reports them beforehand as `unowned`. Not
  user-facing as a term; the pane says the commit includes edits made outside
  any item.

**workflow / freestyle**
: The two modes a folder can run in, chosen at Bram's first wake there.
  Workflow runs Setup, which seeds the conventions and installs the guard, and
  routes changes through the Worklist. Freestyle writes nothing into the folder
  and installs no hooks; the user commits ticked files from the Git tab. The
  choice is kept in the user's mode record (`~/.bram/folders.json`, or under
  `$BRAM_USER_STATE_DIR`; `is_user_mode_record` in `guard_policy.rs`), which
  only the host writes. A freestyle folder can switch to workflow; there is no
  switch back yet. See `README.md` §Workflow or Freestyle. The pane uses both
  words.

## Transport terms

These five are defined in [apis.md](apis.md#key-terms), not repeated here:

- **Route**: [apis.md#key-terms](apis.md#key-terms)
- **Loopback**: [apis.md#key-terms](apis.md#key-terms)
- **Tauri scheme**: [apis.md#key-terms](apis.md#key-terms)
- **Tauri IPC**: [apis.md#key-terms](apis.md#key-terms)
- **Filesystem coordination**: [apis.md#key-terms](apis.md#key-terms)
