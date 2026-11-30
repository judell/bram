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

**demo instance**
: A disposable second Bram, run against a synthetic project, for developing and
  testing a pane change by driving it by hand and reading its trace.
  `scripts/demo-instance.sh` wraps `scripts/demo_instance.py`, which builds the
  repository (marked by `.bram-demo.json`, with a `demo/base` branch and no
  remotes), saves and restores scenarios, and launches Bram on it. It logs
  `[demo-instance]` lines to the source checkout's trace. See
  `docs/developing-bram-reference.md` §The synthetic-testbed method. Developer
  tooling, not shown to users.

**gate** (gate bar, gate line)
: The Worklist's lifecycle buttons, **Start / Start & commit / Commit / Drop**,
  acting on the ticked items. The gate bar is the footer component that holds
  them (`app/tools/components/WorklistGateBar.xmlui`). A gate line is the one-line
  turn a click sends the agent: `approved:` with a `gate` of `to apply`,
  `apply-and-commit` or `to commit`, or `drop:`. A message sent with items
  ticked goes as `iterate:`. Gate lines always go inline, never as a pointer
  (`outbound_turn_envelope_reason` in `lib.rs`). Not user-facing: the pane names
  the buttons.

**host note**
: A one-line correction the host queues for the agent about a change only the
  pane could see, such as a queued issue close the user withdrew
  (`HostNote`, `.bram/.host-notes.json`, `prepend_host_notes` in `lib.rs`).
  It is delivered by prepending `[bram: ...]` to the next plain message turn,
  never to a gate line or other structured turn, and cleared only after the
  terminal write succeeds. The agent's conventions tell it a `[bram: ...]` line
  is the host's, not the user's. The user sees it in the transcript but the pane
  has no name for it.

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
  `SEND_LEDGER_STRAND_GRACE_MS`. It drives restoring the composer's text and the
  "did not reach the agent" notice. Served at `/__send-ledger` (`docs/apis.md`).
  Landing is found per provider's session record (for OpenCode, a rebuilt
  export, so by record identity rather than byte offset). The pane says "send"
  and "did not reach the agent".

**stack reader**
: The per-provider code in `context_stack.rs` that turns a session's records
  into the stack of blocks (`Reader`, `reader_for`, `build`). One each for
  Claude (requests, or the record walk for older sessions), Codex rollouts,
  OpenCode's database and Antigravity's `transcript_full.jsonl`. A provider with
  no reader answers `supported: false` and the Context tab says so. Not named
  in the pane.

**unowned lines**
: Lines on a file a commit takes whole that no item wrote: chat-turn edits,
  edits between claim windows, a neighbour's lines on a file it doesn't declare.
  The gate commits whole files, so they ride along and the commit response
  discloses them as `unownedTaken` (`membership_unowned_taken` in `lib.rs`).
  `GET /__worklist/will-commit` reports them beforehand as `unowned`. Not
  user-facing as a term; the pane says the commit includes edits made outside
  any item.

## Transport terms

These five are defined in [apis.md](apis.md#key-terms), not repeated here:

- **Route**: [apis.md#key-terms](apis.md#key-terms)
- **Loopback**: [apis.md#key-terms](apis.md#key-terms)
- **Tauri scheme**: [apis.md#key-terms](apis.md#key-terms)
- **Tauri IPC**: [apis.md#key-terms](apis.md#key-terms)
- **Filesystem coordination**: [apis.md#key-terms](apis.md#key-terms)
