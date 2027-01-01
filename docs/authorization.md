# Authorization in Bram

Bram's policy is that the user decides what may change, the host records and
checks that decision, and the agent carries out the authorized work. The
implementation enforces parts of this policy at different boundaries. It is
not a complete security boundary against arbitrary code running as the same
OS user, and a successful tool call does not establish user consent.

This is the source-repo entry point for that distinction: policy, shipped
checks, exceptions, and pending changes. Agents in managed projects follow
the self-contained [conventions](../app/__shell/conventions.md) and
[mechanics reference](../app/__shell/reference/worklist-mechanics.md), which
Setup installs there. This document is not seeded into those projects.

**Evidence baseline:** source inspection on 2026-10-21 at
`dfed26aa8e94e623d2a8954020b1e93bbbbf9aa8`, plus the linked history below.
Named functions are in [lib.rs](../src-tauri/src/lib.rs) unless stated
otherwise; the loopback gate and its lists are in
[loopback_gate.rs](../src-tauri/src/loopback_gate.rs), and the Git tab's commit
and init in [git_tab.rs](../src-tauri/src/git_tab.rs). Tests named here were inspected, not newly run for this
documentation change. Live receipts are attributed to their issue reports;
the direct-Drop exposure has not been reproduced in a new demo probe here.

## Authority and its limits

These facts answer different questions:

| Fact | What it establishes |
| --- | --- |
| Provider tool permission / sandbox access | Whether the provider lets a tool run or a process reach a resource. |
| Worklist coverage | An item declares a path. A proposal alone is not user approval. |
| Host authorization | A recorded kind and set of item ids, with freshness and interruption state. |
| Addressed turn | Which items the user's feedback concerns. It does not authorize a commit or Drop. |
| Execution claim | Which items are being worked on during a turn. It drives attribution and the spinner. |
| Line ownership | Which claim window owns changed lines. It determines what a commit includes, not whether a user approved it. |
| Commit / push / issue-close consent | Separate decisions with different effects. Approving an edit does not imply any of them. |

The protected pane records gate actions through Tauri IPC before delivering
the corresponding turn. Merely supplying an `approved:` or `drop:` string
is not the normal authority-creation path. Agent recommendations, external
content, and caller-supplied labels such as `via:"agent"` do not establish
human approval.

There are important limits to this model. CORS and the target iframe's
separate origin protect browser boundaries; a same-user process is not
CORS-bound. [The security assessment](security.md#threat-model) accepts that
residual. An agent-readable token file does not distinguish an external TUI
acting for the person from the agent acting for itself. Likewise, a phrase
found in a transcript proves the matcher found text, not that a protected
human-input channel produced it. These limits must accompany claims about
chat approval or external clients.

## Action matrix

Permission-menu callbacks use a separate per-Bram-instance credential,
`BRAM_MENU_TOKEN`, inherited by the terminal child and echoed by its hook as
`bram_token`. Missing or mismatched credentials receive HTTP 403; presenting a
menu does not authorize the underlying tool or a Worklist operation.
`POST /__agent/session`, where a Claude, Codex or Antigravity hook names the
running session, takes the same credential (`handle_agent_session`). It
moves which session Bram shows as current and authorizes nothing. OpenCode's
`POST /__opencode/event` checks the same credential to tell this terminal's
OpenCode from another (`handle_opencode_event`); it stays open to a missing
token until this Bram has seen a valid one, so a project whose plugin predates
the token keeps working until Setup refreshes it. For the active OpenCode
provider, `opencode_event_parent` routes child boundaries to
`opencode_child_event` before main-session updates. A child can hold an
existing claim but receives no new grant. Bram
feature-detects Codex's `--no-daemon` option and OpenCode's `--standalone`
option and adds them to local launches so hooks and plugins run with this
instance's environment rather than a shared server's.
Explicit remote connections are preserved and may require the terminal
fallback. Existing same-user-process limits still apply; no project-readable
credential file or unauthenticated callback fallback is introduced. Regression
coverage: `codex_instance_launch_tests` and `menu_credential_tests`; Windows
live evidence is in #455. Successful validation removes the credential from
the parsed payload before any menu tracing or claim handling.

An existing conversation can remain owned by the shared server after its
terminal closes. Moving it to standalone mode may show Codex's "conversation
is open in another app" dialog. Do not shut down the shared server, which may
own other work. The user must release the conversation there or choose a new
session; holding Bram's queued sends at this dialog is tracked separately
in the Windows release burndown (#455).

The **policy** column governs agent behavior even where enforcement is
coarser. The next column describes current checks, not permission to exploit
their gaps. TTLs and the consumption distinction are explained below.

| Action | Policy / trigger | Shipped check and scope | Evidence / limit |
| --- | --- | --- | --- |
| Claude quota status (`POST /__limits/claude`) | Bram-launched Claude statusLine sends its current `rate_limits` reading. | No grant; the common loopback gate applies. The route stores a display-only reading in `~/.bram/limits/claude.json`, read by every Bram window's Limits tab; it writes no project file and does not affect Worklist state. | `limits::claude_post` (`limits.rs`); trace `[limits] op=claude-post`. A same-user process can post a false reading, but cannot approve, commit or drop. |
| Propose or revise a plan | Agent may author a proposal; user has not approved implementation. | Guard validates Worklist writes, including version increment and separate draft prose. | Worklist history; coverage can exist before approval. |
| Apply | Start approves the named change. | Host records `approved` ids and begins their claim. File tools check coverage; some stronger approval checks only observe. | `auth-record`, audit ledger, `begunAtMs`; see gaps below. |
| Apply while another started item declares a shared file | Start or Start & commit, or a plan's `start` step, on an item whose `files` overlap those of an item that has begun (`begunAtMs` set, or `applied`) and is still on the board, whether or not a subagent holds it; or several items in one click that overlap each other. | `record_worklist_action_authorization` refuses before writing any record, when a gate is `to apply` or `apply-and-commit` (`shared_files_started_refusal`, which tries the live-subagent check `shared_files_busy_refusal` first; a declared directory covers everything under it). `validate_worklist_plan_steps` refuses a `start` step the same way, against started items and other start steps in the plan. The pane dims Start and Start & commit and the tooltip names the row in the way and the shared file. A click the host refuses anyway (a stale pane, a queued click) shows the reason as a toast. Commit and Drop on such an item are not affected. | Trace `[worklist-authorize] op=refuse-shared-files-started ids= busy= files=`; for a subagent-held item `[delegated] op=refuse-shared-files-busy ids= busy= files=`; unit tests on `shared_files_started_conflicts`, `shared_files_busy_conflicts` and the plan route. The same-item case stays `refuse-delegated-live`. |
| Iterate | Feedback on an unstarted item revises its proposal; feedback on begun work permits edits within its scope. | Host stamps addressed context and claim; guard narrows addressed writes. No new lifecycle grant. | Feedback history / claim intervals. Iterate alone does not advance, commit, or drop. |
| Advance | After authorized application, mark the work applied. | `validate_worklist_mutate_authorization`: `approved`, all requested ids, reconciliation freshness; target status must be `applied`. | Worklist history; resolved claim/auth ids retire. |
| Commit | Separate Commit approval, or explicit Start & commit. | `ensure_worklist_commit_authorized`: `approved`, ids, publish freshness; route checks work, paths, membership and commit-message restrictions. Any unsettled conflict is refused before staging (`unsettled_conflict`). While a merge or cherry-pick is unfinished git allows no file list, so the commit takes the whole index (`unfinished_commit`, `worklist_commit_args`); every staged file must still be on the items' files lists, those the merge brought in included. | SHA, audit ledger, history; `[worklist-commit] op=refuse-unsettled-conflict`; tests `git_tab_tests`. A file staged by another process between the last check and a whole-index commit would go in with it. The record does not retain a distinct apply-only versus commit-only kind; see gaps. |
| Queued gate click (Start, Start & commit, Commit while a turn runs) | The user's click, deferred: taken while the agent's turn is in flight, it is held in the pane and delivered when the turn ends. | Nothing is recorded or typed at click time; delivery runs the ordinary path (`submitAuthorizedWorklistTurn` → `record_worklist_action_authorization`), so the record, its TTL and the claim start at delivery. Cancel is the user's too; stopping the turn delivers it sooner. | Pane-side and focus-scoped: a reload drops the click (`gate-click op=dropped reason=reload`), never delivers it later. The host is unchanged and still checks the record at commit. |
| Drop with feedback | User chooses Drop; explain any bytes left on disk. | Host records `drop`; agent resolves and prunes; mutate checks ids and reconciliation freshness. | Drop history. Removes the row, not the edits. |
| Drop without feedback | User chooses Drop in the pane. | `handle_worklist_drop_direct` records authorization itself, resolves and prunes in one HTTP call. | `worklist-drop op=host-direct`; caller identity is assumed, not established by the handler. |
| Clear landed rows | Agent may clear rows for work it committed outside the gate; user may request cleanup. | `handle_worklist_clear_landed` checks repository evidence per id; no Drop grant required. A row a live subagent holds is refused. Clearing retires those ids from the claim and from any grant holding them, and readies plan steps waiting on them; the steps start when the turn ends, or at once when none is running. | Landing SHA, `op=clear-landed`, history; `[auth-record] op=consume` or `op=consume-shrink`; `[worklist-plan] op=phase-ready`; partial refusal is possible. |
| Do recommended | Agent posts a plan; user clicks to execute it. | Host validates plan ids/verbs and serves it only for the current board version; pane uses existing Drop/Commit/feedback paths. Feedback and commit cannot share a plan. | Plan and existing gate traces. Posting the plan grants nothing. A multi-item "What's my next move?" turn that ends with no plan posted draws one host follow-up turn (`next_move_check_at_turn_end`, `next-move-requires-plan`); trace `[next-move-plan]`. The follow-up grants nothing. |
| Plan phase delivered | The user clicked **Do recommended** on a plan whose `start` step carries `after: [ids]`; the step is a later phase, approved by that click and started by the host when the items it waits for have been committed (decision 2026-12-10, plans are items under one grant). | The click delivers the steps with no `after` as before and tells the host (`POST /__worklist/plan {op:"clicked"}`), which writes the later phases on the plan record as pending (`worklist_plan_clicked`). A `worklist-commit` that prunes an id marks it landed on every phase waiting for it (`worklist_plan_on_committed`); at the end of that turn the host delivers every phase whose `after` ids have all landed as one `approved:` turn through the click's own path (`worklist_plan_deliver_ready_phases` → `record_worklist_action_authorization_from`): the record is issued then, with `source: "plan-phase"` and `planApprovedAtMs` = the click, so its TTL and claim start at delivery, and the shared-file refusal runs again at delivery. A Drop that prunes an `after` id cancels every phase waiting on it, and on those (`worklist_plan_on_dropped`). The row's Start on a pending item takes it out of its phase; × on the phase line or an agent's `steps: []` forgets the pending phases. Delivery is held, and retried at the next turn end, while another unconsumed authorization is live for other ids (one record at a time) or a shared file is still in the way. | `[worklist-plan] op=phase-pending\|phase-ready\|start-phase\|start-phase-held\|cancel-phase\|phase-started-early\|phase-carried\|plan-clear` with `ids= after= approvedAtMs=`; the `auth-record` write with `source=plan-phase`; tests `worklist_plan_phase_tests`, `a_start_may_wait_on_an_earlier_step_or_begun_work`, `plan_approved_is_absent_from_the_wire_until_set`. Limits: the consent is the one click, so a phase starts hours later without a fresh look at the board, bounded by the chain of commits each of which the user clicked; the window itself is fresh because the grant is issued at delivery. A pending phase survives a restart on the plan record and starts at the next turn end after its predecessors land. A phase stays pending until its turn is sent: one that could not be sent (`op=start-phase-send-failed`) is tried again at the next turn end. A phase whose predecessor was committed outside the gate never lands and waits until forgotten. |
| Grant parked by a later click | The user clicked Start, Start & commit, Commit or Drop on other items while this item's work was declared under an earlier click: a wait naming it (`POST /__worklist/wait`) or a subagent bound to it. The later click must win the single record; the earlier grant is parked, not lost (decision 2026-12-10, plans are items under one grant). | `write_worklist_authorization_record` → `park_displaced_grant`, before the click's record overwrites the prior one: `ids_to_park` takes the prior record's ids the new record doesn't name, that have declared work, and that `worklist_auth_freshness_ok` still passes; the prior record narrowed to them is appended to `.bram/.worklist-authorization-parked.json`, a list of the same record type. `worklist_grant_for` is the one lookup, the live record if it holds every requested id, else the first parked record that does, and it serves the three validators: `handle_worklist_resolve` (a filtered read; the body says `slot: "parked"`), `validate_worklist_mutate_authorization` and `ensure_worklist_commit_authorized` (through `worklist_auth_value_for`). Each checks the record that holds the ids with that record's own `issuedAtMs`, `workEndedAtMs` and `commitToo`. Retirement narrows or removes the parked record, the hand-back stamps it, and the board's summary and `state_dir_live_claim` count its ids as authorized. `invalidate_worklist_authorization` (Esc) never touches the parked list. | `auth-record op=park kind= ids= displacedBy= source=`, `op=grant-from-parked route=mutate\|commit`, `op=consume slot=parked`, `op=work-ended slot=parked`, `op=park-expire reason=window\|off-board`; tests `a_displaced_grant_with_declared_work_is_parked` through `the_live_record_wire_shape_is_unchanged`. Limits: a parked grant never gains the new click's commit consent (its own `commitToo` governs); it is pruned on every read and write of the list when its window passes by its own declared work's rule, or when its ids have all left the board; a request naming a live id and a parked id together is refused `id not in auth`, as before; the list is a same-user-writable sidecar, like the live record. |
| Direct edit | Same-turn `just do it` or `skip-worklist:` opts out of proposal-first for the requested work. | Claude reads user-turn text; host writes a wildcard direct-edit sidecar for Codex / structured prefix. Guard checks its one-hour lifetime and paths. | Direct-edit audit breadcrumb. A matching phrase/sidecar is not a lifecycle grant. |
| Pause enforcement (Claude only, v1) | The user turns on **Pause Worklist enforcement for Claude** in Settings: an advanced choice to manage work and commits without the Worklist. | `.bram.json` `worklist.enforcement: "paused"`, written by `POST /__settings`. `claude_decision` (`guard_policy.rs`) turns a coverage denial (`no-coverage…`, `bash-write-no-coverage…`) into an allow with reason `enforcement-paused:<original>`; every other deny reason stands. Claude's `SessionStart` / `UserPromptSubmit` hooks add a factual note saying so. Codex, OpenCode and Antigravity are unaffected. | `[worklist-enforcement] op=paused\|resumed` on the settings route; the guard's own `enforcement-paused:` reasons. Not a lifecycle grant: nothing is approved, claimed or committed by it. See the gap below. |
| Plain git / forge work | Requires the user's request; issue-only work needs no Worklist item. | Separate guard rules, not `ensure_worklist_commit_authorized`; Bash coverage is coarse. Forge signatures and session-URL checks apply to inspectable writes. One function, `forge_refusal` (`guard_policy.rs`), makes these checks for every provider, before the project lookup, so they hold in a repo Bram doesn't manage too. Long bodies must fold: `forge_body_fold_verdict` denies `long-forge-body-unfolded` for a body over 30 non-blank lines or 2,500 characters after the signature with no `<details>`/`<summary>` fold (gists and snippets exempt); a forge write on a line too deeply nested or chained to check is denied `forge-line-too-complex`, and one on a line the shell reader can't parse is judged by the whole line; tests `a_forge_write_on_a_line_the_reader_struggles_with_is_still_checked`, `long_forge_body_must_fold`, `codex_long_forge_body_unfolded_is_denied`, `an_unsigned_forge_write_is_refused_outside_a_bram_project_too`. | Git / forge records. Worklist guarantees cannot be projected onto all shell commands. |
| Push | User decides separately, normally with Push; agent pushes only when asked. | Host Push path and shell guard are different surfaces; the shell guard has a post-consumption push grace. | Remote reachability is separate from local commit success. Grace is not proof of push consent. |
| Commit, and git init, from the Git tab (freestyle) | User click only (Commit in the Git tab's dialog; the init button); no agent path. `/__git/init` runs plain `git init` only, no Setup. | `/__git/commit` takes no authorization record: the user's click is the decision, the same as Push. An agent `curl` to it is a shell command the agent's guard sees like any other. The gate's two message rejections apply (forge closing keywords, session URLs), plus path containment (no absolute or `..` paths) and git's own rule that an unfinished merge or conflict blocks a partial commit (`git_tab_commit_refusal`). The commit is an ordinary `git commit`, so the project's hooks can refuse it too. | `[git-commit] op=committed sha= paths= source=git-tab` trace line; `git-status-changed` signal; tests `git_tab_tests`. |
| Test-drive switch / reload / New session / turn | Only for `scripts/switch-matrix.py` on a disposable demo instance. | `POST /__test/{switch,reload,new-session,turn}` exist only when Bram starts with `BRAM_TEST_DRIVE=1` (else 404); they call the same command functions as the pane's IPC. `./bram` never sets it. | `[test-drive] op=enabled` at startup, `op=call route=…` per call. Any process in that instance's project can drive the agent while it's on, which is why it's confined to the demo. |
| Self-update (`POST /__self-update`, `/__self-update/relaunch`) | The pane's update banner; the user decides to update. | No grant or token; the common loopback gate refuses a foreign `Origin` or `Host`. `/__self-update` ignores its request and downloads `install.sh` from the fixed GitHub release URL (or from `BRAM_BASE_URL` in Bram's own environment) and runs it; the 409 is a double-start guard on in-process state. `install.sh` verifies the artifact against `SHA256SUMS` from the same base; the script is not verified by the host. `/relaunch` restarts into the installed binary. | `loopback_gate_refusal`, `handle_self_update_start`, `run_self_update`, `handle_self_update_relaunch` (`loopback_gate.rs`, `lib.rs`); `install.sh`. Reachable by a same-user local process, the accepted residual. |
| Stage a repo prompt from a project page (`POST /__doorway/stage?prompt=<name>`) | A page Bram serves hands the user to the agent, through `/__shell/doorway.js` `BramDoorway.stage(name)`: in the user's browser, or in Bram's own target pane (any app, any provider; Bram Studio's **Get me going** is one). | No grant. The loopback gate admits this one route from this Bram's own page origin (`http://127.0.0.1:<port>` / `http://localhost:<port>`, this port only; `PAGE_ORIGIN_POST_PATHS`), and from the target pane's origin (`TARGET_ORIGIN`, `bramapp://localhost`; `http://bramapp.localhost` on Windows), as well as the usual no-Origin and shell callers. The pane is otherwise display-only (security C1, `c8c320ce`): its scheme handler refuses every `__` host route except a POST to a `PAGE_ORIGIN_POST_PATHS` route, which it forwards to the loopback with the pane's origin set, since only frames in Bram's own webview reach that handler. The request can only **name** a prompt declared in committed `.bram.json` `prompts`; the text comes from that repo file (repo-relative by spelling, 4 KB cap). The host raises Bram's window and the pane puts the text in the message box **unsent**; the user presses Enter. | `page_origin_allowed`, `loopback_gate_refusal`, `target_scheme_passes_page_post`, `handle_target_scheme`, `doorway_prompt_text`, `handle_doorway_stage` (`loopback_gate.rs`, `lib.rs`); `__bramApplyDoorwayStage` (`helpers.js`); `cors_origin_tests`, `doorway_prompt_resolves_only_declared_contained_files`. Traced `[doorway] op=stage\|refused`; from the pane, also `target-scheme op=pass rel=<path> origin-sent=<header>`. The worst a caller can do is bring the window forward with one of the repo's own prompts in the box; it cannot supply words, send a turn, approve, commit or drop. A page on another port or site is refused (`foreign-origin`), and the pane's origin opens no other route. |
| Show a repo message in the assistant's voice from a project page (`POST /__doorway/say?message=<name>`) | A page Bram serves opens Bram with words said to the user, through `/__shell/doorway.js` `BramDoorway.say(name)`: in the user's browser, or in the target pane (Bram Studio's **Ask the assistant** is one). | No grant. The same page-origin exception as the doorway's stage (`PAGE_ORIGIN_POST_PATHS` now holds both routes), with the same pane pass-through. The request can only **name** a message declared in committed `.bram.json` `messages`; the text comes from that repo file with a prompt's checks. The host raises Bram's window, shows the text above the message box labelled with the app's name, and queues it as a host note; it reaches the agent only prepended to a message the **user** chooses to send, and nothing is sent for them. | `page_origin_allowed`, `loopback_gate_refusal`, `target_scheme_passes_page_post`, `doorway_message_text`, `handle_doorway_say`, `queue_host_note`, `write_pty_turn_intent` (`loopback_gate.rs`, `lib.rs`); `__bramApplyDoorwaySay` (`helpers.js`); `cors_origin_tests`, `doorway_message_resolves_only_declared_messages`, `doorway_say_note_is_one_safe_line`. Traced `[doorway] op=say\|refused`, `[host-note] op=queued\|delivered kind=doorway-say`. The worst a caller can do is bring the window forward showing one of the repo's own messages; it cannot supply words, send a turn, approve, commit or drop. |
| Open a new-window link, or save a download, from a pane (issue-151) | A click on a `target="_blank"` link (or `window.open` on a click) in either pane, including the display-only target pane; a response the webview treats as a download. | No grant; not a loopback route. The main window, built in `setup` rather than from `tauri.conf.json` (`"create": false`), carries two handlers. **New window:** never a second webview (always `NewWindowResponse::Deny`). The pane's own origin (`bramapp://localhost`, and its Windows spelling `http://bramapp.localhost`, both recognised on every platform) is rewritten to the app's real address, `right_pane_upstream` plus the path, with `__project/` stripped; any other `__` path is denied, as the target scheme refuses it. The shell origin (`tauri://localhost`, `http://tauri.localhost`) is denied. The opener plugin's own click script is turned off (`open_js_links_on_click(false)`), because on Windows it ran inside the pane iframes and opened the raw href before this handler saw the click. Then the scheme allowlist: only `http`, `https` and `mailto` go to the opener plugin; `file:`, `javascript:`, `data:` and the rest are denied. **Download:** saved to the OS Downloads folder (`download_dir`, a Known Folder on Windows), under a name made safe for Windows on every platform and suffixed ` (1)`, ` (2)` … when taken; refused if that folder can't be resolved. | `classify_pane_link` (the allowlist: the enforcement point), `pane_on_new_window`, `sanitize_download_name`, `pane_download_name`, `unique_download_path`, `pane_on_download` (`lib.rs`); `pane_link_tests`. Traced `pane-link op=open url=… from=new-window ok=…` / `op=deny reason=shell-origin\|host-route\|no-upstream\|scheme\|unparsable`, and `pane-download op=start\|finished\|refuse`. WebKit and WebView2 allow a new window only on a user's click. The worst a page can do is open browser tabs to web addresses on each click, or save files into Downloads, as a browser tab could; it gains no route into Bram and the opener never receives a local file or script URL. |
| Call a host command (Tauri IPC) from a pane (`app-pane-cannot-call-host-commands`) | Only the agent pane (the shell, origin `SHELL_ORIGIN`) calls host commands such as `pty_spawn` or `get_right_pane_url`. The target pane and any other frame may not. | No grant. The `invoke_handler` wrapper in `lib.rs` refuses any call whose browser-set `Origin` header is not the shell origin, reusing `state_change_origin_allowed` (the H6 rule: shell origin allowed, no `Origin` allowed, anything else refused). The capability file no longer grants `opener:default` or `opener:allow-open-path`. Needed because on Windows WebView2 Tauri injects its IPC bootstrap into every frame, so the pane iframe could call every host command; Bram has no app ACL manifest to stop it. | `invoke_handler` wrapper (`lib.rs`), `state_change_origin_allowed` (`loopback_gate.rs`). Traced `[ipc] op=deny cmd= origin=` and `op=allow-no-origin cmd=`. Evidence: a probe on 2026-12-12 at `c4147627` called `get_right_pane_url` from the pane on Windows and it succeeded; after the change the same call is refused with `[ipc] op=deny`. See the gap below for what stays reachable. |
| Comment on an issue, run Setup, restart the project server, or delete, rename, group or ungroup a session (`POST /__issue/comment`, `/__enhance/run`, `/__restart-server`, `/__sessions/{delete,rename,pair,unpair}`) | The pane's own controls, where the user clicks. Setup approves no call that names these. | No grant; the common loopback gate applies, and any method but POST is refused (`post-only`), so a plain GET, such as an approved read carrying an approved word in its query, changes nothing. A same-user local process can still POST, and Claude's allow patterns don't fully prevent that (see "Claude's pre-approved calls" below). | `loopback_gate_refusal` (`loopback_gate.rs`); `[loopback-refusal] reason=post-only`; tests `state_changing_addresses_answer_only_to_post`, `no_approved_get_pattern_reaches_a_state_change`. |
| Paste image (`POST /__paste-image`) | The composer pastes an image to reference in a message. | No grant; the common loopback gate applies. Writes only under `~/.cache/bram/paste/` with a server-built name and an extension from a four-type allowlist; contents and size are unchecked. | `loopback_gate_refusal`, `handle_paste_image` (`loopback_gate.rs`, `lib.rs`). Affects disk space, not the project or authorization state. |
| Release claim early / reorder (`POST /__worklist/end`, `/__worklist/reorder`) | `end`: the agent releases its claim; `reorder`: the user drags rows. | No grant; the common loopback gate applies. `end` shrinks the inflight claim for the named ids. `reorder` needs the current `version` and the exact id set, then changes order only. Neither touches a grant or an item's status. | `handle_iterate_end`, `handle_worklist_reorder` (`lib.rs`). A same-user local process can unlock a running item's claim early; it cannot approve, commit or drop. |
| Flag misaddressed feedback / resend it as chat, or chat as feedback (`POST /__worklist/misaddressed`) | `flag`: the agent says the feedback it is answering isn't about its item; `resend` / `dismiss`: the user's click or next send. | No grant; the common loopback gate applies. `flag` requires a well-formed `<ms>-<itemId>` ref with a live draft in `feedback-drafts/` and an `iterate` turn context addressed to that item, so it can name only the message being answered. `resend` requires the pending ref. Neither touches a grant, a claim or an item's status; `resend` appends a note to the draft, never rewrites or deletes it. `flag-chat` requires the newest outbound turn, sent as chat, while a `general` turn runs, and an item on the board; with no `turnRef` the host fills in the newest send itself, so the same checks hold; `resend-as-feedback` requires the pending chat ref and only returns the turn's saved text and images. `flag-item` has `flag`'s checks (well-formed ref, live draft, `iterate` turn addressed to that ref's item) plus an `id` that is on the board and is not that item; `resend-to-item` requires the pending item ref and only returns the draft's text and a note, leaving the draft unchanged. The feedback the pane then sends goes through the ordinary feedback path, so it is addressed feedback, establishing the claim any feedback does, on the user's click. | `handle_worklist_misaddressed` (`lib.rs`), `misaddressed_feedback_tests`. Codex reaches it through the intent file, flag ops only (`misaddressed_intent_refusal` in `drain_worklist_intent`). A same-user local process could flag the current feedback or append the resend note; it cannot approve, commit or drop, and the pane only sends what the user clicks. |
| Hold an item during delegated work | Claude Start hooks and OpenCode child creation or execution start under the running parent inherit claim IDs. | `bind_locked` and `retire_claim_locked` retain bound IDs across parent completion and interruption. Commit and Drop refuse held IDs. | [OpenCode 2.4.3 evidence](agent-specimens/opencode/README.md). A child execution end releases only after a successful check finds no running job owned by that child. Codex and Antigravity bind at parent dispatch. See [child lifecycle tests](subagent-parallelism.md#child-lifecycle-tests). |
| Register a Codex or Antigravity assignment | The parent dispatches work under an inheritable claim. | The Setup PreToolUse guard requires HTTP 200 from `POST /__agent/dispatch` in the launching terminal. `handle_dispatch` checks the terminal token, active provider and parent session. `register_assignment_locked` saves the binding before acknowledging. | Hook denial prevents dispatch on the tested CLIs. Stale or disabled hooks and provider failures that skip hooks cannot establish holds. |
| Complete one assignment | The parent verifies that delegated writers have stopped. | `handle_assignment_intent` requires a matching single-use parent hook confirmation, live provider and session, and an assignment belonging to that session. Only its ID is released. | `parent-complete` starts the hand-back window for the last holder. The parent attests completion. Bram cannot verify the exit of arbitrary descendants. |
| Release a subagent's hold (`POST /__agent/subagent/release`) | The row's **Release**: the user frees an item held for a subagent whose stop never arrived. | No grant; the common loopback gate applies. Removes the named bindings (`agentIds`) and reconciles the claim in one transaction. | `handle_agent_subagent_release` (`lib.rs`); `[delegated] op=release reason=manual`. A same-user local process can release a hold early; the subagent's later lines then go unowned. It cannot approve, commit or drop. |
| Choose the folder's mode (`POST /__mode`) | The first-wake chooser's **Work this way** on the Workflow or Freestyle card, or the Worklist tab's **Switch to workflow** (decision 2026-11-22). | No grant; the common loopback gate applies. `{"mode":"workflow"\|"freestyle"}`. Freestyle writes the record and nothing else. Workflow runs `git init` when the folder has no repository, then Setup exactly as **Run Setup** does, then writes the record; its `ran` is the `/__enhance/run` body. A folder recorded freestyle takes the workflow upgrade without `force` (that is the Switch to workflow path); a repeat of the same mode, or workflow to freestyle, answers 409 unless `force` is set. There is no route back from workflow in the pane (that is #466's uninstall path). | `handle_mode_choice`, `folder_mode`, `resolve_folder_mode` (`lib.rs`); `[mode] op=chose\|refuse\|git-init\|setup-failed`; `[auto-setup] op=skip reason=mode-undecided\|freestyle`. A same-user local process can put a folder in freestyle or run Setup on it, which seeds files and installs hooks, the same as clicking Run Setup; it cannot approve, commit or drop. |
| Agent write to the mode record (`~/.bram/folders.json`, or `$BRAM_USER_STATE_DIR/folders.json`) | None: the record is the host's. The user chooses in the pane. | Every provider's guard denies the write before any coverage check, because the file is outside every project tree where coverage would otherwise allow it: Claude `Write`/`Edit` (`write_edit_branch`), Claude `Bash` naming the file with a write or redirect, Claude MCP inputs naming it (`mcp_branch`), Codex `apply_patch` (OpenCode's `patch` too), shell and MCP, in a folder Bram doesn't manage as well (`codex_writes_user_mode_record`); `is_user_mode_record`, `bash_names_user_mode_record` (`guard_policy.rs`). | Deny reason `host-owned-mode-record`; test `the_mode_record_is_refused_to_every_agent_write_surface` fires the Write, apply_patch, shell and MCP surfaces. A read of the file is allowed. An agent that spells the path in a way neither check recognizes (a relative path from the home directory, a shell variable other than `$HOME`) is the known gap. |
| Relaunch a held start (`POST /__state-dir/migrate-relaunch`) | The held-start banner's **Retry**, **Mark it as Bram's** or **Finish removing it** (#469). The route keeps the name it had when it also moved `resources/`. | No grant; the common loopback gate applies. Refused with 409 unless this launch is held. Under an `uninstall-leftover` hold it first deletes the leftover `.bram/`, after re-checking that it still carries the uninstall's note. Under an `unmarked-bram` hold (judell/bram#522: a `.bram/` with no marker whose every entry is Bram's and some of it real state) the banner's **Mark it as Bram's** is this route, and the click is the consent: the route first writes `.bram/.gitignore` = `*\n`, after re-checking server-side that the folder still qualifies (a foreign folder is never marked; a failed write answers 409 or 500 and does not relaunch). It relaunches the running executable, never a caller-supplied path. | `handle_state_migrate_relaunch`, `relaunch_self` (`lib.rs`); `mark_unmarked_bram_dir` (`guard_policy.rs`, the enforcement point for the mark; evidence: `unmarked_bram_dir_is_told_from_a_foreign_one`, `another_tools_dotfile_keeps_the_folder_foreign`, `marking_an_unmarked_bram_dir_writes_the_marker_and_changes_nothing_else`); `[state-dir] op=migrate-relaunch`, `[state-migrate] op=mark-bram`. Ends the running instance, so an unwanted call is a disruption, the same accepted residual as the self-update relaunch. It clears no claim and touches no tracked file. |
| State writes while the start is held (0.8.7) | None: a held start runs no agent and changes no state until the `.bram/` in the way is dealt with (#469). | `held_write_refusal` (`loopback_gate.rs`) in `handle_http`, after the loopback gate: every state change (`request_changes_state`: any POST, plus the state-changing GETs) answers 409 `{ok:false, held:<obstacle>}`, except `HELD_ALLOWED_PATHS` (migrate-relaunch, the self-update routes, `__trace/pane`, `__startup-ready`). `held_command_refusal` refuses the Tauri commands that start agents, queue PTY intents or feedback drafts, push, or close issues. The resolver answers `resources/` under a hold, so a write that slips past both never lands in the `.bram/` that isn't Bram's to write. | `[state-hold] op=refuse-write` on stderr (no trace under a hold); tests `a_write_under_a_hold_never_creates_dot_bram`, `held_write_refusal_refuses_state_writes_only`; harness `foreign_dot_bram`, `unmarked_bram`. Raw keystrokes into the terminal are not refused, and an agent a person starts there by hand runs unmanaged, since the guard sees no Bram `.bram/`. |
| Queued issue close | User ticks the close choice; host queues against the new SHA and closes after push. | `enqueue_issue_closes_from_auth` and push-time processing; commit route rejects forge closing keywords that bypass the dialog. | `queuedCloses` / host close records. Direct forge issue actions follow the separate explicit-request policy. |

## Records, transport, and lifecycle

### Where the implementation lives

| Boundary | Implementation |
| --- | --- |
| Pane records an action before sending it | `submitAuthorizedWorklistTurn` in [helpers.js](../app/__shell/helpers.js); Tauri `record_worklist_action_authorization` → `write_worklist_authorization_record` |
| Build the grant | `parse_worklist_authorization_payload`, `build_worklist_authorization_record` |
| Read recorded bodies | `handle_worklist_resolve` |
| Advance / prune | `handle_worklist_mutate`, `validate_worklist_mutate_authorization`, `validate_post_commit_prune_status` |
| Commit | `handle_worklist_commit`, `ensure_worklist_commit_authorized` |
| Drop / verified cleanup | `handle_worklist_drop_direct`, `handle_worklist_clear_landed`, `worklist_item_landed_since` |
| Recommendation | `validate_worklist_plan_steps`, `worklist_plan_current`; pane executes the current plan |
| Codex filesystem transport | `drain_worklist_intent` dispatches to the same handlers |
| Tool enforcement | [guard.rs](../src-tauri/src/guard.rs) dispatches hooks and translates OpenCode's and Antigravity's tool calls into Claude's or Codex's shapes, and carries a child's `agent_id` (OpenCode: the plugin's `parentID` lookup; Antigravity: `rootConversationId` differing from `conversationId`) so the subagent rules apply to them; [guard_policy.rs](../src-tauri/src/guard_policy.rs) implements the decisions for every provider. Registrations: Claude's `.claude/settings.local.json`, Codex's `~/.codex/config.toml`, OpenCode's seeded plugin, Antigravity's group in the project's `.agents/hooks.json` |
| Retirement / interruption | `retire_worklist_authorization_record`, `shrink_inflight_claim_sentinel`, `invalidate_worklist_authorization`, `worklist_auth_freshness_ok` |
| Parked grants | `park_displaced_grant`, `worklist_grant_for`, `read_parked_grants` (pruning), `retire_parked_authorization_ids` |

The ordinary two-stage flow is:

```text
Start click → host records approved ids + execution claim → apply turn
            → edits → advance → applied row, resolved grant/claim retired
Commit click → fresh approved record → commit → history + prune
Push decision → publish commit → process explicitly queued issue closes
```

Start & commit uses one approval and skips the advance. A begun proposed
item with changes may also be committed without first being advanced.
The pane's decision and the route's acceptance checks must be described
separately: the route checks the approved ids and actual work, not the
human-facing button label.

The authorization lives in `.bram/.worklist-authorization.json`, with
`kind`, `ids`, recorded item bodies/feedback, `issuedAtMs`, `source`,
`consumedAtMs`, `interruptedAtMs`, and `commitToo`. It is a **single slot**:
a subsequent gate action replaces it. A grant the replacement displaces
while its ids still have declared work is parked, narrowed to those ids, in
`.bram/.worklist-authorization-parked.json` (the matrix row *Grant parked by
a later click*). `commitToo` records the
apply-and-commit form; it is not a general distinction between apply and
commit authority. `begunAtMs` on the item records that work was started;
it is not a perpetual commit grant.

Execution lives in `.bram/.inflight-claim.json`. Turn-end clears the
claim while a still-live approval may survive and rearm a later turn.
Addressed context is separate again. Thus a general turn with an active,
rearmed grant is different from an unrelated chat edit with no claim.
Attribution follows claim windows; see [the attribution model](attribution-model.md).

### Resolve, consumption, expiry, and interruption

`resolve` delivers recorded bodies and establishes a claim. It stamps
`consumedAtMs` for **approved** records; later resolver reads report
`no_active_authorization`. It does **not** consume Drop records on read.
It is not the final freshness check: mutate and commit independently check
the stored record. An approved resolve is supported when the installed
provider instructions require it; the normal Start path already has a
claim and does not need this extra read.

The mutation and commit validators deliberately do not treat
`consumedAtMs` as a blanket denial, so resolve → edit → mutate works.
Consumption therefore must not be described as preventing every replay.
In the ordinary unconsumed multi-id flow, retirement removes resolved ids
and preserves the rest; final retirement marks the record consumed.
If resolve has already consumed the whole record, the retirement helper
returns `AlreadyConsumed` instead of shrinking it. The board, route checks,
and successful commit removal also matter to repeat-call behavior.

`WORKLIST_AUTH_TTL_MS` is **30 minutes**. Properly issued records expire
against their original issuance time; retiring one id does not refresh the
others. `worklist_auth_freshness_ok` currently applies the age check only
when `issuedAtMs > 0`, another reason not to treat arbitrary writable
sidecar bytes as tamper-proof authority.

The window is measured from the end of *declared* work, not only from the
click (authorization-outlasts-declared-wait, judell/bram#527; the decision is
[2026-12-10-plans-are-items-under-one-grant](decisions/2026-12-10-plans-are-items-under-one-grant.md)).
Past the flat window, `worklist_auth_freshness_ok` reads two declarations
for every requested id (`DeclaredWork`, read at the check):

- **A wait on the id** (`POST /__worklist/wait`, `.worklist-wait.json`)
  holds the record to its `untilMs` plus the TTL. A declaration's `untilMs`
  is clamped to 24 hours after it was made (`WORKLIST_WAIT_MAX_MS`,
  `worklist_wait_from_request`), and the check caps a wait's reach at 24
  hours after the click, so redeclaring cannot stretch one click past that.
  An open-ended wait reaches to the cap.
- **A subagent bound to the id** (#478, `.delegated-bindings.json`) holds
  the record while bound. When the last binding on the id is released
  (`delegated_release` → `declared_work_ended`), the record is stamped
  `workEndedAtMs` and the TTL runs from there; a hand-back (final `SubagentStop`,
  the parent's `TaskStop` ending a deferred one, or OpenCode's final
  child execution end, or the last parent-confirmed assignment) also releases a wait on
  the id, traced `worklist-wait op=release reason=subagent-ended`.

A check that passes only because of a declaration is traced
`auth-record op=extend reason=wait|subagent|hand-back`. Undeclared work
keeps the flat window, and the refusal for a lapsed declaration names it
("the wait it declared ended … minutes ago"). Evidence: four
`authorization expired` refusals in one day on `~/cognitive-tours`
(2026-12-10), every one a delegated item that outran the window.

An interrupt marked on the record blocks **Publish** (commit and uses of
publish freshness), but permits **Reconcile** (advance/prune with the right
kind and ids), still subject to TTL. This was an intentional recovery change
in #255. `invalidate_worklist_authorization` skips already-consumed records;
that detail limits blanket claims that every interrupt revokes every later
route call. An expired mutate refusal also releases the refused ids' claim
so a dead approval cannot keep the board locked.

What counts as an interrupt depends on the agent. For Claude and Codex a
user Esc in the terminal or from the pane marks it at the keystroke
(`pty_menu_clear`). So does refusing a permission prompt there: the chosen
row reads "No" or "No, and tell …", whichever number it has
(`menu_answer_ends_turn`). Answering a question or a picker never does.
OpenCode stops a running turn only on a second Esc
within 5 s, so a single Esc interrupts nothing there. With Bram's OpenCode
plugin in place, the mark (and the claim clear) wait for OpenCode's own
`session.execution.interrupted` event (`opencode_turn_interrupted`), which
covers any stop, Esc-caused or not. Without the plugin no such event
arrives and the keystroke marks it, as for the other agents
(opencode-esc-interrupt).

### Direct edits and provenance

The policy opt-out is scoped to the user's request in the same turn; agents
must not carry it forward as standing permission. Its implementation differs:

- Claude's prose matcher reads the last user message, including referenced
  feedback drafts and outbound-turn files (#431), and emits a best-effort
  audit breadcrumb.
- The host recognizes Codex prose opt-outs and the structured prefix, and
  writes `.bram/.worklist-direct-edit.json` with wildcard paths and a
  **one-hour TTL**. The guard checks time and paths, not a turn identity.
  Thus the stored grant can mechanically outlive the initiating turn.
- The dedicated sidecar survives a later gate click (#352), and the
  guard reads direct-edit records from nowhere else.

None of these creates an approved/drop record for lifecycle calls. General
chat-to-commit authorization remains a separate design question. Whether a
particular shell command passes its guard is also a separate question from
whether the user requested it.

### Transport does not confer authority

HTTP callers use the routes in [the API reference](apis.md#3-worklist--authorization).
Codex and Antigravity calls use an intent file containing `{nonce, route, body}`;
the host returns a matching-nonce result with `ok`, `status`, and
`result` or `error`. The twelve dispatched routes are `worklist-resolve`,
`worklist-mutate`, `worklist-commit`, `worklist-end`,
`worklist-misaddressed`, `sessions-suggest`, `search`, `search-doc`,
`worklist-will-commit`, `worklist-plan`, `worklist-wait` and `worklist-assignments`. `worklist-misaddressed`
passes only the agent's flags
(`flag`, `flag-chat`, `flag-item`) to `handle_worklist_misaddressed`; the
resends and `dismiss` are the user's clicks in the pane, so
`misaddressed_intent_refusal` refuses them here with a 400
(codex-misaddressed-file-transport). `sessions-suggest` calls
`handle_sessions_suggest` with the HTTP route's body; it grants nothing
and creates nothing, only asking the pane to open its New session dialog
pre-filled (codex-sessions-suggest-intent). The five added routes (`search`,
`search-doc`, `worklist-will-commit`, `worklist-plan`, `worklist-wait`)
are read-only or advisory and grant no new authority (`worklist-plan`
refuses `op: "clicked"` via `worklist_plan_intent_refusal` so an agent
cannot self-click its own multi-phase plan).
Unknown routes fail; HTTP Drop, clear-landed and the retired iterate
brackets have no equivalent in this dispatcher. A successful request delivery is not
approval. A missing/mismatched result or `ok:false` must be surfaced.

## Exceptions and enforcement gaps

**Verified cleanup is an intentional exception.** `clear-landed` rechecks
each id against Git. Declared paths must be clean; a qualifying commit
outside the Worklist must have touched them after the relevant starting
point. Claim evidence further excludes begun items with no work of their
own. For never-started items, the state mirror's first-seen time supplies
the starting point and the commit message must name the item. These are
evidence rules, not proof that the proposal's full semantic intent was met.
The route clears eligible ids and reports refused ones; `via` is telemetry.

**Direct Drop assumes its caller.** The feedback-less Drop route introduced
for #340 makes deletion immediate instead of waiting for an agent turn.
It creates its own grant without establishing that a pane click happened.
The later #389 discussion already recognized this exposure. Its existence
is not permission for an agent to bypass Drop approval. Protecting that
route is separate runtime work, not accomplished by documenting it.

**The loopback gate stops pages, not local processes.** `handle_http` applies `loopback_gate_refusal` before dispatch. A state change, meaning any non-GET/HEAD/OPTIONS request or a GET on `STATE_CHANGING_GET_PATHS`, needs no `Origin` or the shell origin, and every request needs a loopback `Host` at this port. The addresses on that list also answer only to POST (`post-only`), except `/__worklist/resolve` and `/__startup-ready` (`STATE_CHANGING_GET_ALLOWED`). CORS alone only stopped a cross-site page reading an answer, not sending the request. The gate adds no caller identity: a same-user local process can still call any route, the accepted residual, and the per-session token was deliberately dropped (`docs/security.md`, H6). `STATE_CHANGING_GET_PATHS` is hand-kept, so a new route that changes state without reading the method must be added to it. `READ_ONLY_POST_PATHS` names the POST routes the engine keeps read-only (`/query`), which a project page's own loopback origin may call; this is not a same-origin allowance in general, since that would let a page drive the Worklist. Without it, 0.8.3 to 0.8.5 refused `/query` from such a page as `foreign-origin` (field report, 2026-11-09). `PAGE_ORIGIN_POST_PATHS` names the one state-changing POST a page Bram serves may call from its own loopback origin at this port (`/__doorway/stage`, doorway-stage-a-repo-prompt). It is admitted because what it can do is bounded: a caller names a prompt the repo committed, and the text is staged in the message box, never sent. A route joins that list only if the same holds for it. `/__paste-image` has no size cap, so such a process can fill disk under `~/.cache/bram/paste/`. Refusals are traced as `[loopback-refusal]`. Windows, OpenCode and Codex callers were read, not exercised, when this landed.

**The loopback root serves the project, minus its dot-directories.** A path that matches no route is read from the project root (`route_request`'s terminal project-serve, for target-app preview and SPA fallback). Before 0.8.4 that included `.git/` (`/.git/config` answered 200), and `/resources/../src-tauri/Cargo.toml` and `/__bram/../.git/config` (sent as-is) slipped past the state-folder route's traversal check into it. `project_path_refusal` (`lib.rs`) now answers 404 to any segment that is `.` or `..` or starts with a dot, and to a backslash, drive colon or leading slash, traced `[project-serve] op=refused`. Bram's state stays at `/__bram/`, which has its own traversal check (`state_url_rel`); its `/resources/` alias was removed in 0.8.7, so `/resources/<path>` is an ordinary project path. No caller in the trace archives since 2026-07-20 requested a dot path. This narrows what a same-user local process can read through the port. It is not a boundary against that process, which can read the files directly anyway (loopback-root-serves-dotgit).

**Claude's pre-approved calls are wider than their names.** Setup writes
`CLAUDE_CURL_ALLOW_PATTERNS` (`loopback_gate.rs`) so that Claude's reads of
Bram and its Worklist and session-suggestion posts run without a prompt. In
those patterns `*` matches any characters. An approved word anywhere in an
address satisfies the pattern, so the gate, not the pattern, keeps a plain
GET off the addresses that change state (`post-only`). These remain open, and
a command using them runs without asking:

- **An approved POST reaches other addresses.** The `__worklist` and
  `__sessions/suggest` POST patterns also match a POST to any address that
  mentions the word, such as `/__enhance/run?x=__worklist`.
- **Options after the address.** The final `*` allows any, so `-X POST` turns
  an approved read into a POST, `-o` saves the answer to a file, `-d` or `-T`
  sends data, and a second address can follow. The POST patterns with a `*`
  before the address allow options there too.
- **Another host.** The `*` after `127.0.0.1` also matches a longer host name
  that begins with it, so a command can leave this machine.

The patterns can't name the full address: the port differs per project and
between launches, and no wildcard stands for a port alone. So the POST-only
rule stops a crafted address, not a crafted command. Only Claude gets these
patterns from Setup.

**Host-command isolation covers Bram's commands, not plugin commands.** The `invoke_handler` Origin check (`app-pane-cannot-call-host-commands`) sees only Bram's own commands. Plugin commands do not pass through it, so through `core:default` the target pane can still use the event plugin and listen to Bram's app-wide events (turn, settings and Worklist changes). Terminal output is not one of them: it goes over `pty_spawn`'s own channel, and `pty_spawn` is refused to the pane. A call with no `Origin` is allowed, since on WebView2 only the top frame's postMessage reaches the host, and on macOS iframes get no invoke key. Closing the gap means moving the target pane into its own webview, a separate decision.

**The enforcement pause has no human-only path (v1).** The setting lives in
`.bram.json`, which the guard does not protect, so an agent could write
`worklist.enforcement: "paused"` as easily as the Settings switch does. #466's
first design question, whether the guard may stand down at all and who may
make it, is open; v1 is an experiment with the setting deliberately exposed.
A protected path (a host-owned flag, the agent's writes denied) is the
recorded alternative if the pause survives the experiment.

**Coverage is weaker than approval.** File-aware tools can pass because a
proposed/applied item declares the path. `trace_would_deny_unaddressed`
records stronger approval findings; `would_deny_reason` distinguishes
`proposed-only-coverage` from `general-turn-item-edit`. These are
observations, not denials. The Bash branches are coarser still: any active
coverage can satisfy the general write check. #387 added observation to
previously unseen surfaces; logging did not turn the observation into a
blocking rule. The policy to wait for approval still binds.

**A shell write skips the Worklist's own checks.** A command naming the
drafts folder is allowed outright (the drafts are the agent's to write), and
a redirect into `worklist.json` passes on any active coverage, so neither
gets the version, status and prose checks a file tool's write does. A
subagent's write into either is refused when the guard can read the file it
writes from the command (`subagent_write_targets`). The seeded rule to use the
file tools is therefore an instruction, not a refusal.

**A shell command is read twice.** `write_patterns_token` (`guard_policy.rs`)
scans the raw line, then `parsed_write_token` asks the same of each command the
shell reader (`read_shell`) finds on it, on all four providers. Either one can
call the line a write. Where the reader can't read a whole line, it judges the
parts it could.

**Claude's `PowerShell` tool is judged as `Bash` is** (#538). Setup registers the
guard for it on every platform, and `powershell_as_bash` (`guard_policy.rs`)
respells the command for the same checks. PowerShell's write commands
(`PS_WRITES`: `Set-Content`, `Out-File`, `Remove-Item` and the like) count as
writes in every agent's shell calls, since Codex on Windows sends PowerShell as
`Bash`; short names such as `del` count only in the PowerShell tool. Still
unseen: a write by a .NET call (`[IO.File]::WriteAllText`), by a script file, or
inside the quoted text of `powershell -Command "…"`. Until Setup runs again in a
project set up by 0.9.4 or earlier, its PowerShell calls stay unchecked.

**Git's own options don't hide the verb.** `git -C <path> commit`,
`git -c k=v push` and the like are judged as the plain verb is
(`git_verb_start`), on all four providers. The check doesn't ask which
repository `-C` names, as it doesn't for `cd <path> && git commit`: a git
write in another repository also needs an active item here or a direct edit.

**A patch is checked at every path it writes.** For Codex and OpenCode,
`patch_targets` returns a move's destination as well as its source, so a
rename needs both paths covered. Every patch or edit of `worklist.json` is
checked on the file it would leave: a delete or a replacement counts as
removing the items, and a move onto or away from that file is refused.

**The project is found, not assumed.** Every provider's guard walks up from the
file (an edit or a patch target) or from the hook's cwd (shell and MCP) to the
nearest `.bram/`. So an agent started in a subfolder is judged by its project,
and an edit or patch to another Bram project by that project's board
(`codex_target_root` for patches, `write_edit_branch` for the rest). A direct
edit authorized in the session's own project carries over.

**The subagent lifecycle check reads only inline command text.**
`subagent_lifecycle_denied` (`guard_policy.rs`) denies a subagent's Bash
call when the payload carries an `agent_id` and the command string contains
a route in `WORKLIST_LIFECYCLE_ROUTES`: the lifecycle calls, and the ones that
end a claim, post a plan or wait, flag, drop, clear, reorder or suggest a
session. Searching and will-commit stay open to it. It is a substring test, so
a read of the plan or misaddressed route is refused too. A route called from a
script file, a shell function or an alias is not seen; a command whose text
merely mentions a route (writing a message template that names it, grepping
the docs for it) is denied. The host routes do not know the caller's
`agent_id`, so a hidden call is caught only if another rule covers it, and
the accepted residual is the same as for local processes above. Seen on
2026-11-02 during #469 wave 1: a subagent's inline edit script carried
`/__worklist/mutate` inside a deny-message template, was denied, and was
then run from a file. The diff held no lifecycle call, but the detour is the
routing-around the conventions forbid, whatever the content: a subagent that
meets the denial reports it and stops. Trace: `[hook] … decision=deny
reason=subagent-lifecycle-call`.

**Assignment identity.** The [parent commands](../app/__shell/reference/worklist-mechanics.md#returning-codex-and-antigravity-assignments)
use `worklist-assignments`. A literal shell command lets the guard send the
exact nonce and operation under the terminal token. Its confirmation
expires after 120 seconds or session teardown. The hold itself has no
timer. A child cannot attest a request. A bare file receives 403, a
stale or foreign ID receives 409. The manual Release route remains a
separate user control subject to the same-user limits above.

**Who counts as a subagent.** The lifecycle rule and the Worklist-edit rule
(`subagent_worklist_write_denied`) both key on `agent_id`. Each
provider says who the child is differently: Claude's hooks carry `agent_id`;
for OpenCode the plugin looks up the session's `parentID`
(`api.session.get`, cached per session, one second at most) and sends the
session id as `agent_id` only for a child; for Antigravity (seen on agy
1.6.1) `antigravity_policy_payload` sends the conversation id as `agent_id`
when `rootConversationId` is present and differs from `conversationId`. An
older agy without that field, and an OpenCode lookup that fails or times out,
are judged as a main session, so for them the rule does not apply; the
OpenCode failure is breadcrumbed (`identity=unknown` in `hook-events.log`).
Codex (seen on codex-cli 0.179.0) sends `agent_id` on a child's `apply_patch`
(`docs/agent-specimens/codex/hooks/PreToolUse.child-edit.json`); the main
session's call has none. `codex_decision` reads it ahead of its branches
(`codex_subagent_verdict`), for `apply_patch` (every target, including a move's
destination and a delete), `Bash` and `mcp__*`. OpenCode's `patch` is judged by
that same branch. A child's shell call carries it too (same version); its MCP
calls haven't been captured.

**A subagent's write to `.worklist-intent.json` is a lifecycle call.** Codex and
Antigravity make lifecycle calls through that file, so every provider's
`write` / `edit` / shell write / `apply_patch` / MCP write of it by a child is
refused with `reason=subagent-lifecycle-call`, before the lifecycle-channel
allow. The file also carries read-only routes, so the write is allowed when its
text names only `search`, `search-doc` or `worklist-will-commit`
(`intent_text_is_read_only`); an Edit fragment or a command that doesn't show
the route is refused. Same inline-text limit as above: a script file hides it.

**The grant does not encode every policy distinction.** Both Start and
Commit use kind `approved`; only apply-and-commit adds `commitToo`.
`ensure_worklist_commit_authorized` checks kind, ids and freshness, not a
separate commit-only capability. The post-commit prune check accepts
approved ids with applied status, or with `commitToo`, or any status when
the commit route prunes what it has just committed; for other callers it
does not itself prove a commit occurred. Agents must use the prescribed gate sequence and
let the commit route prune, despite these coarser checks.

**Consumption is not comprehensive revocation.** Resolve and interruption
have the limitations described above. Authority files and the audit ledger
are same-user writable artifacts, not cryptographically protected records.
The ledger is best-effort, metadata-only and not tamper-evident (#229).
The host watcher and hooks provide defense in depth, not OS isolation.

**Installed instructions can lag.** Setup copies operational instructions
into managed projects; running sessions can retain older text. Content-hash
verification was removed. Old text naming Python guards, requiring hash-verified approval, or
requiring resolve on every apply does not describe the same implementation
generation. Follow the active higher-priority provider instructions during
a session and repair the source/Setup drift explicitly, rather than quietly
treating inconsistent text as a new policy.

## Decisions and pending work

| Decision / evidence | What it means now |
| --- | --- |
| [#108](https://github.com/judell/bram/issues/108), [#119](https://github.com/judell/bram/issues/119), [#113](https://github.com/judell/bram/issues/113) | Host-owned authorization and origin isolation are the intended defenses; same-user loopback access remains an accepted residual. |
| [Interrupt recovery, 2da168f](https://github.com/judell/bram/commit/2da168f9a254ab0d3fbbc85ef1d46140e95015c2) | Reconciliation after an interrupt is deliberately different from publication. |
| [Separate claims, debcbbf](https://github.com/judell/bram/commit/debcbbf25f9ea32310c4840288b6a9ef201fe7f0), [#352](https://github.com/judell/bram/issues/352) | Claims end with turns; authorization may endure. Direct-edit grants have their own slot. |
| [#389 correction](https://github.com/judell/bram/issues/389#issuecomment-5788067353), [revised direction](https://github.com/judell/bram/issues/389#issuecomment-5805456919) | External terminal ownership/read integration is compatible with the gate. Broad HTTP arming behind an agent-readable token was challenged and withdrawn as the immediate direction. |
| [#400](https://github.com/judell/bram/issues/400), [#402](https://github.com/judell/bram/issues/402) | Lighter ceremony and phone/chat control are proposals, not blanket shipped authority. |
| [#406](https://github.com/judell/bram/issues/406), [never-begun cleanup, cd80a16](https://github.com/judell/bram/commit/cd80a16c357b73efd95d9fb7fc2f37e14d4b6ec7) | Host-verifiable cleanup is already allowed independently of Drop approval. |
| [#413 shipping report](https://github.com/judell/bram/issues/413#issuecomment-5899296567) | A version-bound recommendation plus a human click uses existing authority paths. A plan alone does not authorize itself. |
| [#325 correction](https://github.com/judell/bram/issues/325#issuecomment-6154153257) | A later gate click replaces earlier authorization; keyed storage remains proposed. |
| [Hash removal, e2df782](https://github.com/judell/bram/commit/e2df782fabd1ea8ac485b2cfa733e52eb6223921), [Rust-only hooks, 1378e3e](https://github.com/judell/bram/commit/1378e3e7006ffb1c2902cf866049bc3aa9813cb5) | Do not describe the old hash-verification or Python-hook architecture as current. |
| [#446](https://github.com/judell/bram/issues/446) | Still proposed: host-check the user's opt-out phrase against an already-posted, current Drop plan and refuse items with uncommitted work. It grants no commit permission. |

#389 and #446 can coexist: one changes the surrounding client/terminal,
the other proposes a bounded additional source of Drop consent. The open
decisions are how to establish that consent's provenance and how to protect
the existing direct-Drop path. This document does not settle them or expand
the agent's authority.

## Looking Forward

The direction is decided:
[Authorization becomes one pipeline](decisions/2026-10-21-authorization-one-pipeline.md),
which carries Codex's and Claude's reviews. It governs where it differs from
this document's current-state account. Codex's original principles are in
`c240f5b`.

## Target grant semantics (migration step 0)

This is the contract the decision's migration steps 1 to 5 implement. It is
**not shipped behavior**: nothing calls it yet. The pure state machine in
[grant_lifecycle.rs](../src-tauri/src/grant_lifecycle.rs) encodes it, with
tests for each transition in the table below. The tests pin the code's
transition behavior; keeping this prose table aligned with them remains a
review responsibility.

**Out of scope here:** how each route calls the grant book, and the final
storage decision (#325). **Intended store:** the state mirror's database
(`worklist_state.rs`). The grant book is shadowed there first, under
migration discipline rule 1, and becomes authoritative at the switch. This
would be the mirror's first phase-B use for authorization. **Open
question:** the guard is a separate process. It reads
`.bram/.worklist-authorization.json` directly for grant age
(`guard_policy.rs`, `AUTH_REL`) and uses that file's existence as the
project-root marker. It will need to read the database itself, or ask the
host over the loopback port, and the root marker must stay a file.

### The grant

A grant is keyed by **(item, verb)**, where the verb is `apply`, `commit` or
`drop`. It records:

- `confirmedBy`: `click` or `phrase`;
- the plan version it confirmed, when it confirmed a plan;
- `issuedAtMs`;
- its state.

Grants under different keys never affect each other. A new authorization
for a key whose grant is `live` ends the old grant as `replaced`, and the
ended grant goes back to the caller with its receipt, so the record of the
replacement is kept. A grant that is `uncertain` can't be replaced until it
has been reconciled.

### Evidence-based row retirement

`clear-landed` is not a third way to authorize a grant. The host verifies
that an item's declared paths are clean and that a qualifying commit landed;
for a never-begun item, the checks also require a commit after the row first
appeared whose message names the item. The verified evidence records the item,
commit SHA, verification time, and whether the item had begun. It makes that
row eligible for retirement only. A separate evidence-retirement receipt
records the evidence and retirement time. This evidence does not authorize
apply, commit, or a Drop of work that has not already landed, and it is never
recorded as user consent.

### States

| State | Meaning | May execute? |
| --- | --- | --- |
| `live` | Authorized, not yet completed. | yes |
| `uncertain` | An attempt's outcome wasn't observed. | no: reconcile first |
| `completed` | The operation happened. Terminal. | no |
| `ended(reason)` | `cancelled`, `expired`, `stale` or `replaced`. Terminal. | no |

### Transitions

Each event either moves the grant and appends one receipt entry, or is
refused, leaving the state and receipt unchanged. **Read** is a no-op in
every state, and appends nothing.

| Event | from `live` | from `uncertain` | from `completed` / `ended` |
| --- | --- | --- | --- |
| execute → ok | `completed` | refused | refused |
| execute → known failure | `live` (retry allowed) | refused | refused |
| execute → unobserved | `uncertain` | refused | refused |
| reconcile → happened | refused | `completed` | refused |
| reconcile → did not happen | refused | `live` | refused |
| cancel | `ended(cancelled)` | refused | refused |
| TTL elapsed (30 min after the click; after `untilMs` for an id under a declared wait, after the hand-back for an id a subagent was bound to, and never while one is bound: `worklist_auth_freshness_ok`) | `ended(expired)` | refused | refused |
| plan stale | `ended(stale)` | refused | refused |
| replaced by new authorization | `ended(replaced)` | refused | refused |
| read | unchanged | unchanged | unchanged |

**Why `uncertain` refuses cancel, TTL and stale.** Whether the operation
happened is unknown, and ending the grant would discard that question. A
commit that did land changes the board, which makes its own plan stale, so
checking staleness first would misread success as staleness. Reconciliation
comes first. A grant that reconciles to `live` then faces the usual TTL and
staleness checks.

A **retry** is just another execute on a `live` grant. It isn't a new
authorization and adds no `authorized` entry.

### The receipt

The receipt is append-only, one per grant. Its entries:

- `confirmed(by)`, once, when the grant is created;
- `attempt(ok | knownFailure | unobserved)`;
- `reconciled(happened | didNotHappen)`;
- `ended(reason)`.

The grant receipt is how a phrase stays distinguishable from a click after
the fact. Evidence-based retirement has its separate receipt described above.

### What this structure simplifies and enables

Keying grants by item and verb removes unrelated permissions overwriting one
another. Reads no longer consume authority, and explicit terminal states
replace today's consumed-but-still-usable cases. The same transitions make
known-failure retry and uncertain-outcome reconciliation explicit, with a
receipt for each attempt.

Once a caller uses this contract, the Worklist can give apply, commit and
Drop one host executor each while preserving whether permission came from a
click or a phrase. That supports the migration's first steps:
`/__worklist/drop` stops recording its own grant, so the pane's Drop
confirms through its own channel and every Drop runs on one host executor;
then apply and commit grants separate; and later a current recommended plan
can be confirmed by a phrase for #446.
Evidence-based `clear-landed` can share the row-retirement executor while
remaining visibly distinct from consent. The contract is independent of its
storage backend, so the mirror can first shadow it and later become
authoritative after the guard's direct-file dependency is resolved.

## Migration discipline

Every migration step from the decision follows these rules. They come from
the last large migration, replay → membership (#425,
[decision](decisions/2026-09-22-membership-over-replay.md)). Its shadow
comparison and its one-consumer-at-a-time switch worked. Five things didn't:

- The soak was three days, on one machine's board shapes.
- The no-answer refusal shipped with no unit test and had never fired live.
- That refusal failed closed for every commit.
- The fallback was deleted six days after the gate switched.
- The regression check (`membership-starter-check.py`) arrived after the
  field incident, #437 on 2026-10-13.

The rules:

1. **Shadow before switching.** After step 0, the grant book runs beside
   the current record. It receives the same events and decides nothing.
   Whenever the two would answer a route call differently, it logs
   `op=grant-diverges`. The divergence tripwire in `worklist_state.rs` is
   the precedent. Users see no change during the shadow phase.
2. **Exit criteria are written before each step starts.** At minimum:
   - a stated number of gate operations across at least two machines,
     including one non-macOS board;
   - every divergence ruled on, with none unexplained.

   The step's item records the criteria and the evidence that met them.
3. **Switch in one release and delete in a later one.** The old path stays
   available while a switch is in the field.
4. **Fall back; don't refuse everything.** While both paths exist, an
   internal error in the new path falls through to the old one and is
   traced. A final step removes the fallback once the trace shows it has
   stopped firing.
5. **Every refusal and failure path ships tested and fired.** That means a
   unit test, plus one live firing on a demo board before the release.
   This includes the uncertain outcome.
6. **Authorization starters come first.** Before step 1, add starters to
   `scripts/demo_instance.py` for the shapes that have caused trouble,
   each with an expectation table like the membership check's:
   - a Drop while an approval is live (#325);
   - an expired approval;
   - an interrupt mid-apply;
   - a commit that times out after landing.
7. **Smallest blast radius first.** Step 1 changes one route and one pane
   call. Step 2 changes every Start and Commit, so it gets the longest
   soak.
8. **Read both records during the transition.** A pane and host from
   different builds (during an upgrade), or a grant in flight across the
   code change, must still resolve.

There is no deadline between steps. A soak that turns up divergences holds
the next step until they're explained.

## Verification and maintenance

Existing source tests give useful anchors:

- `approval_record_embeds_resolved_item_and_feedback` and
  `apply_and_commit_gate_sets_commit_too` describe recorded input.
- `mutate_authorization_rejects_wrong_kind_and_missing_ids` and
  `worklist_commit_authorization_requires_approved_ids` cover route checks.
- `plural_authorization_retires_committed_ids_incrementally`,
  `h4_interrupted_authorization_cannot_publish_but_can_reconcile`,
  `h4_stale_authorization_past_ttl_is_rejected`, and
  `h4_consumed_but_uninterrupted_drop_still_prunes` pin lifecycle distinctions.
- `would_deny_reason_separates_unstarted_proposals_from_begun_items` in
  `guard_policy.rs` tests classification, not blocking enforcement.
- `worklist_plan_withheld_tests::names_each_reason_and_serves_a_current_plan`
  covers stale-version and missing-id recommendations.

For incident verification, join `gate-click`, `auth-record`,
`inflight-sentinel`, `worklist-intent`, `worklist-drop`, and commit/history
records with `.bram/bram-traces/hook-events.log`. See the
[trace vocabulary](trace-vocabulary.md). A source-level check or a past
test receipt must not be presented as a new live probe.

This account was assembled with Bram fulltext searches over issues,
commits, worklist history and sessions, then checked against current code.
Useful `mode=raw` queries are `"self-authorization" OR "arming"`,
`"clear-landed"`, and `"would-deny" OR "authorization" "TTL"`.
Search results are ranked and bounded; copied instructions in a session are
not independent evidence of a guarantee.

An authorization-changing PR must update this matrix, the corresponding
seeded instructions, and the affected API entry together. It must name the
enforcement point and evidence, and distinguish a policy decision from an
implementation change. Keep the responsibilities clear:

- This document owns the architectural account and its known gaps.
- Seeded conventions/mechanics own executable agent instructions and must
  remain useful without this repo's `docs/` directory.
- [security.md](security.md) owns the wider threat model and historical audit.
- [apis.md](apis.md) owns wire shapes; [conventions-rationale.md](conventions-rationale.md)
  retains the historical reasons behind operational rules.

Documentation validation should walk the normal two-stage and one-click
flows, iterate, interrupt/expiry, both Drop paths, verified cleanup,
stale recommendations, direct edit followed by a gate click, proposed-only
coverage, and proposed #446. Runtime changes require their own tests and
live evidence; a prose correction does not repair a runtime gap.
