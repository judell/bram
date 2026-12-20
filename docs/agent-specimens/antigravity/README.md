# Antigravity CLI specimens

Captured from `agy` 1.4.12 on macOS at 120×40 on 2026-10-30, using a
throwaway git workspace and the signed-in Antigravity account. The simple
turn used Gemini 3.8 Flash (High). The same version can update itself, so
these observations apply to 1.4.12 only, except the *Subagents* section
below, captured from 1.5.20 on 2026-12-15. One difference between the two
versions matters to Bram: 1.5.20 writes `model` on every `PLANNER_RESPONSE`
record (`gemini-4-neon-high`, `gemini-4-hydrogen-tiered-high`), and 1.4.12
wrote none, so the footer's model for Antigravity is empty on 1.4.12
transcripts and named on 1.5.20's.

The terminal driver and renderer are copied from the Codex-aligned Cursor
capture tools. The `.raw` files are redacted terminal streams, not byte-exact
originals; path and email replacements can shift cursor positions. The `.txt`
files are rendered from those redacted streams.

## Files

| File | Capture / contents |
|---|---|
| `version.txt`, `help.txt` | `agy --version` and `agy --help` (captured 2026-10-30) |
| `first-run-trust.raw`, `first-run-trust.txt` | First launch in a new scratch workspace; workspace trust prompt |
| `idle-composer.raw`, `idle-composer.txt` | Idle composer after accepting workspace trust |
| `working.raw`, `working.txt` | A short plain-text turn while generating |
| `completed.raw`, `completed.txt` | Hook experiment; first file tool followed by hook failure reported in the UI |
| `resume-by-id.raw`, `resume-by-id.txt` | Resumed the captured conversation with `--conversation <id>` |
| `exit-first-ctrl-c.raw`, `exit-first-ctrl-c.txt` | First idle Ctrl-C shows `press ctrl+c again to exit` |
| `exit-ctrl-c.raw`, `exit-ctrl-c.txt` | Second Ctrl-C did not exit in the captured attempt; screen returned to the composer |
| `logged-out.raw`, `logged-out.txt` | Login-method chooser from a throwaway `HOME` with no account state |
| `hooks-view.raw`, `hooks-view.txt` | `/hooks` lists five hook types and one handler for each |
| `startup.raw`, `startup.txt`, `first-tool.raw`, `first-tool.txt`, `second-tool.raw`, `second-tool.txt`, `approval.raw`, `approval.txt` | Intermediate snapshots from the hook experiment; the requested tool sequence did not complete |
| `permission-prompt.raw`, `permission-prompt.txt` | Snapshot of an ordinary working screen (`⢿ Working...`); the approval dialog had not appeared before capture ended |
| `approval.raw`, `approval.txt`, `tool-write-approval.raw`, `tool-write-approval.txt`, `tool-edit-approval.raw`, `tool-edit-approval.txt`, `tool-shell-approval.raw`, `tool-shell-approval.txt` | File creation/edit approval dialogs with numbered choices |
| `command-approval.raw`, `command-approval.txt` | `force_ask` shell-command approval with four numbered choices (captured 2026-10-31) |
| `mcp-approval.raw`, `mcp-approval.txt`, `mcp-approval-reason.raw`, `mcp-approval-reason.txt` | MCP tool-call approvals (`Allow calling this tool?`, `<server>/<tool>`, six numbered choices) without and with a `PreToolUse` `Reason:` line, captured with `AGY_CLI_OSC7501=on` (2026-11-01) |
| `mcp-approval-arrow-down.raw`, `mcp-approval-arrow-down.txt`, `mcp-approval-arrow-down-delta.raw` | Pressing `↓` (`\x1b[B`) on an MCP approval dialog; `mcp-approval-arrow-down-delta.raw` is the 110-byte partial highlight redraw `agy` emits with no title, footer, or OSC 7501 state transition (2026-11-01) |
| `permission-digit.raw`, `permission-digit.txt` | Digit-only answer to a forced command approval; the command ran without Enter (captured 2026-10-31) |
| `permission-full-screen-44x67.raw`, `permission-full-screen-44x67.txt` | Filled 44×67 screen followed by two command-approval dialogs (`echo alpha`, `echo bravo`) with `AGY_CLI_OSC7501=on`; once the screen is full, the `"esc to cancel"` bottom row is omitted while `"↑/↓ Navigate · tab Amend"` stays (captured 2026-10-31) |
| `permission-short-46x26.raw`, `permission-short-46x26.txt` | Wrapped `curl` command approval at 46×26 with `AGY_CLI_OSC7501=on`; `"esc to cancel"` row omitted (captured 2026-10-31) |
| `permission-scrolled-title-46x12.raw`, `permission-scrolled-title-46x12.txt` | Wrapped `curl` command approval at 46×12 with `AGY_CLI_OSC7501=on`; `"Run this command?"` title and option 1 clipped off the top, leaving options 2–4 and `"↑/↓ Navigate · tab Amend"` (captured 2026-10-31) |
| `capture/schedules/permission-full-screen-44x67.json`, `capture/schedules/permission-short-46x26.json`, `capture/schedules/permission-scrolled-title-46x12.json` | Schedules for the 44×67 full-screen and 46×26 / 46×12 narrow/short permission captures (2026-10-31) |
| `capture/schedules/command-approval.json` | Schedule that requests a command and captures its forced approval dialog (2026-10-31) |
| `capture/schedules/permission-digit.json` | Schedule that selects a forced command approval with the digit alone (2026-10-31) |
| `question.raw`, `question.txt` | `ask_question` with one single-choice question: `blocked:kind=question` with the question in `msg=`, `Question 1/1`, the options, and agy's own `Write-in...` last (1.5.20, 2026-12-19, as are the rows below; `AGY_CLI_OSC7501=on`) |
| `question-digit.raw`, `question-digit.txt` | A digit alone answers it: `working`, then `done` |
| `question-skip.raw`, `question-skip.txt` | Esc skips the question; the turn goes on (`working`, `done`), unlike Esc at an approval |
| `question-two.raw`, `question-two.txt`, `question-two-second.raw`, `question-two-second.txt` | Two questions in one call, the second multi-select. Answering the first redraws only the changed characters, with no new state marker. A digit toggles a multi-select row; Enter submits all |
| `question-write-in.raw`, `question-write-in.txt` | Choosing `Write-in...` by its digit opens a text input (`enter Submit · esc Back`); typed text and Enter answer |
| `question-narrow-26x60.raw`, `question-narrow-26x60.txt` | The same at 26×60: agy cuts the footer at the terminal's width (`enter Sel`) |
| `question-arrow-44x67.raw`, `question-arrow-44x67.txt` | Long options wrapped at 44×67, then `↓`, which redraws two rows with no title or footer |
| `permission-declined.raw`, `permission-declined.txt` | Choosing option 4 reports `User declined the tool call` |
| `hook-deny.raw`, `hook-deny.txt` | `PreToolUse` deny reason displayed to the model |
| `hook-deny-result.raw`, `hook-deny-result.txt` | Replay of the denied-write response |
| `tool-write-approval.txt`, `tool-edit-approval.txt`, `tool-shell-approval.txt`, `tool-complete.txt`, `shell-command-result.txt` | File creation and edit approval prompts, then the harmless shell command |
| `transcript-record.jsonl`, `transcript-full-record.jsonl` | The plain-text prompt and response from the completed simple turn; ids are throwaway |
| `transcript-record-denied.jsonl` | Transcript record for the denied file write and the model's response |
| `transcript-record-lifecycle.jsonl` | Transcript record for the completed no-tool lifecycle turn |
| `transcript-record-tools.jsonl` | Transcript with file write, file edit, and shell tool calls |
| `subagent-summaries-rows.json` | The parent's and child's `conversation_summaries` rows after the child reported: `parent_conversation_id`, `nesting_depth`, `agent_name`, `status`, `not_fully_idle` (1.5.20, 2026-12-15) |
| `subagent-parent-spawn-records.jsonl` | The parent's `transcript_full.jsonl` steps 63–65: the `invoke_subagent` call and its arguments, the result naming the child's `conversationId` and `logAbsoluteUri`, and the parent's "Subagent started" response |
| `subagent-parent-sidecar.json` | The parent's `.system_generated/subagents/<child>.json`: `subagentDescriptor` (`typeName`, `role`), `state`, `spawnStepIndex`, `workspaceUris` |
| `subagent-child-records.jsonl` | The child's step 0 (the parent's brief as a `SYSTEM_MESSAGE`), its first planner step with `model`, and its last two steps (`send_message` to the parent, the final empty response) |
| `subagent-completion-records.jsonl` | The parent's inbox file from the child (`sender`, `recipient`, "Message from <role> (self)") and the parent's `SYSTEM_MESSAGE` step 83 that carries it |
| `rules-and-transport.md` | Which instruction files agy loads, the 24,000-byte rule truncation, the shared always-on budget and its largest-first demotion, `@` mentions in rules, the three convention questions, and loopback curl with and without a command grant (2026-10-31, `antigravity-signature-and-conventions`) |
| `capture/rule-probes.py` | Lays out the instruction-file probes of `rules-and-transport.md` in a scratch repo |
| `hooks/hooks.json` | Workspace logger configuration from the relative-path failure probe |
| `hooks/lifecycle-hooks.json` | Same event logger with absolute pack paths; replace `<pack>` before replay |
| `hooks/permission-hooks.json` | Hook configuration that forced the captured approval prompt |
| `hooks/deny-hooks.json`, `hooks/deny-hook.py` | Hook configuration and recorder that produced the captured deny payload |
| `hooks/log-hook.sh` | Logger used by the probe; it records input JSON and returns `allow` for `PreToolUse` |
| `hooks/failure-posture/posture.md` | What agy does when its `PreToolUse` guard breaks: 1.4.12 blocked every failure but empty output; 1.6.1 runs the call on every failure (2026-12-19) |
| `hooks/failure-posture/run.sh`, `hook.sh` | Rerun the failure-posture table: one agy run per case, in a fresh workspace |
| `hooks/payloads/SessionStart.jsonl` | Session id, workspace, transcript and model fields from the first prompted session |
| `hooks/payloads/PreToolUse.jsonl` | Observed `write_file` call and its `Content`, `Overwrite`, and `Path` arguments |
| `hooks/payloads/PreToolUse-subagent.jsonl` | A subagent's `write_file` call: `rootConversationId` names the parent and differs from `conversationId`; `lastUserInput` is empty |
| `hooks/payloads/PreToolUse-denied.jsonl` | Denied `write_file` input, including the same argument fields |
| `hooks/payloads/PreInvocation.jsonl` | Invocation number and trajectory step count |
| `hooks/payloads/PostInvocation.jsonl` | Completed model invocation |
| `hooks/payloads/Stop.jsonl` | `NO_TOOL_CALL`, `fullyIdle: true` on a completed no-tool turn |
| `hooks/payloads/PostToolUse.jsonl` | Successful and failed file tool results |
| `osc7501-turns.md` | How a turn ends: hook sequences vs OSC 7501 states for a completed turn, two interrupts and a background command, with `AGY_CLI_OSC7501=on` (2026-10-31, `antigravity-turn-lifecycle`) |
| `hooks/payloads/Stop-background.jsonl` | The two `Stop` payloads of a background command: `fullyIdle: false` while it ran, then `true` after agy's own follow-up |
| `capture/drive.py`, `capture/render.py` | PTY driver and minimal terminal renderer, copied from the Cursor pack |
| `capture/redact.py` | Redacts the home directory, workspace, and email, renders `.txt`, and removes `_all.raw` |
| `capture/schedules/idle-composer.json` | Idle screen schedule |
| `capture/schedules/trust-idle-exit.json` | Trust prompt, idle and first Ctrl-C schedule |
| `capture/schedules/simple-turn.json` | Prompt, generation, completion and first Ctrl-C schedule |
| `capture/schedules/hooks-tools.json`, `capture/schedules/hooks-tools-fresh.json` | Attempted file creation, edit and shell-tool probe |
| `capture/schedules/hooks-view.json` | `/hooks` screen schedule |
| `capture/schedules/resume-then-exit.json`, `capture/schedules/exit-idle.json`, `capture/schedules/exit-idle-settled.json`, `capture/schedules/exit-double-ctrl-c.json` | Resume and Ctrl-C timing attempts |
| `capture/schedules/logged-out.json` | Login screen in the throwaway `HOME` |
| `capture/schedules/permission-prompt.json`, `capture/schedules/permission-decline.json`, `capture/schedules/permission-decline-number.json` | Approval, Escape interruption, and explicit cancel option |
| `capture/schedules/hook-deny.json` | Denied file-write request |
| `capture/schedules/lifecycle-turn.json` | No-tool turn with lifecycle hooks |
| `capture/schedules/tool-payloads.json`, `capture/schedules/tool-payloads-approved.json`, `capture/schedules/tool-payloads-full.json` | File write/edit and shell tool payload probe at different approval timings |
| `capture/schedules/resume-shell-permission.json` | Resume the pending harmless shell approval and run it |
| `capture/schedules/permission-prompt.json` | Force a shell approval prompt; Escape interrupts the turn |
| `capture/schedules/command-approval.json` | Force a shell-command approval prompt with a `PreToolUse` `force_ask` hook (2026-10-31) |
| `capture/schedules/permission-decline-number.json` | Select option 4 to explicitly decline |
| `capture/schedules/exit-double-ctrl-c.json`, `capture/schedules/exit-idle-settled.json` | Attempts to exit with a second Ctrl-C |
| `capture/schedules/resume-then-exit.json` | Resume by conversation id, then interrupt the replayed turn |
| `capture/schedules/logged-out.json` | Start under an isolated, empty `HOME` |
| `capture/schedules/turn-completed.json`, `capture/schedules/turn-interrupt.json`, `capture/schedules/turn-background.json` | The three turn-ending runs in `osc7501-turns.md`; run with `AGY_CLI_OSC7501=on` and a session-only `command(sleep)` allow rule |

## How to replay

From this folder, create an empty scratch git repo and run:

```sh
mkdir -p scratch
git -C scratch init
cd scratch
python3 -I ../capture/drive.py .. ../capture/schedules/simple-turn.json -- agy
```

The schedule pastes the prompt and sends Return in separate writes. After
capturing, run `capture/redact.py` from the pack directory. It reads the
current home directory and accepts `ANTIGRAVITY_SPECIMEN_WORKSPACE` for the
scratch workspace to redact. The email is replaced by a general email-address
pattern. The driver itself does not redact and writes `_all.raw`; do not keep
that file.

For hooks, copy the appropriate `hooks/*.json` to the scratch repo's
`.agents/hooks.json`. The simple logger config uses a relative path to document
the observed working-directory failure. For lifecycle and tool payload
captures, the command path was absolute; replace `<pack>` in
`hooks/lifecycle-hooks.json` with the pack's absolute path before replaying.

Replay check: `capture/schedules/logged-out.json` was rerun with an empty,
throwaway `HOME` on 2026-10-30. Rendering its terminal stream reproduced
`logged-out.txt` exactly.

## Findings and limits

- `agy --help` lists `--conversation`, `--project`, `--new-project`, `--settings`,
  `--mode`, `--sandbox` and one-shot print/stream-json flags. It lists no ACP
  subcommand. The only structured mode advertised is print mode; ACP was not
  independently probed.
- A successful first prompted turn produced a `SessionStart` payload with the
  conversation id, workspace path, transcript path and `modelName`. Under
  `~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/` the observed
  transcript files were `transcript.jsonl` and `transcript_full.jsonl`. The
  transcript record is a `USER_INPUT` and a `PLANNER_RESPONSE`.
- The idle screen shows the account, version, model, workspace and `>` prompt.
  The `/hooks` view showed `PreToolUse`, `PostToolUse`, `PreInvocation`,
  `PostInvocation` and `Stop`, with one handler each.
- The hook probe observed `write_file` with arguments `Content`, `Overwrite`
  and `Path`. A relative logger command failed from the hook runner's working
  directory and blocked later calls; the model saw that failure. A separate
  deterministic `deny` hook showed its `reason` to the model and recorded the
  incoming tool call. Hook crash, timeout and invalid JSON were run later
  (2026-10-31) and all blocked the call on 1.4.12; only exit 0 with empty
  output let it run. On 1.6.1 (2026-12-19) every one of them runs the call; only
  a printed deny blocks ([`hooks/failure-posture/posture.md`](hooks/failure-posture/posture.md)).
  Shell-command `PostToolUse` remains uncaptured.
- A `PreToolUse` hook returning `force_ask` produced a four-choice command
  approval menu. Pressing Escape interrupted the turn; selecting option 4
  produced `User declined the tool call`. These are separate captures.
- Session identity (2026-11-02, agy 1.4.12): `SessionStart` fired only for a
  new conversation, not on `--conversation` or `/resume`. `PreInvocation`
  carries the running `conversationId`, and it changed at the next invocation
  after `/resume` inside the TUI. A subagent fires its own `SessionStart` and
  `PreInvocation` under its own id, interleaved with its parent's, with an
  empty `lastUserInput`.
- `--conversation <id>` resumed the recorded conversation. `/resume` listed
  conversations and the renamed title appeared in that list. `/rename`
  reported success and writes the title to `annotations/<id>.pbtxt` (see
  *Title store* below). The
  `SessionStart.workspacePaths` field links a conversation to its workspace
  at launch, but a persisted project mapping was not found under `brain/<id>`.
  The first idle
  Ctrl-C displayed “press ctrl+c again to exit”; a second press did not exit
  in these captures. Mid-turn interrupt behavior remains uncaptured.
- A completed no-tool turn emitted `PreInvocation`, `PostInvocation` and
  `Stop` (`terminationReason: NO_TOOL_CALL`, `fullyIdle: true`). Interrupt and
  background-task lifecycle behavior remain unknown.
- The logged-out profile showed Google OAuth and Google Cloud project choices.
  Image delivery and background task state remain uncaptured. Subagents'
  `write_file` calls reach `PreToolUse` (2026-10-31; see
  `hooks/failure-posture/posture.md`), but no subagent transcript or lifecycle
  specimen is pinned here.
  Instructions-file loading and loopback were captured on 2026-10-31; see
  `rules-and-transport.md`. `agy --help` lists no ACP subcommand, but ACP
  behavior was not independently probed.

The official [Antigravity hooks reference](https://antigravity.google/docs/hooks)
describes workspace `.agents/hooks.json`, hook event schemas and the
`PreToolUse` decisions. Those docs informed the probe configuration; the
findings above are limited to the artifacts actually captured.


## Deleting a conversation

Tested on agy 1.4.12 on 2026-11-02, on throwaway conversations. `agy --help`
has no delete command; **F4** in `/resume` deletes after `Delete? (y/n)`.

- F4 removed `conversations/<id>.db`, `annotations/<id>.pbtxt`, `brain/<id>/`
  and the `conversation_summaries.db` row.
- It left `presence/<id>.lock`, and the id's mentions in `history.jsonl` and
  `cache/conversation_metadata.json`.
- Removing those three paths from outside left the database row, even after a
  launch, but a `/resume` search no longer found the conversation.
- `presence/<id>.lock` is empty, and agy holds an OS lock on it while the
  conversation is open: `flock` and `lockf` both reported it held, and free
  before and after. The file's existence means nothing on its own.

## Title store

Tested on agy 1.4.12 on 2026-11-02, on throwaway conversations:

- `/rename X` rewrites `~/.gemini/antigravity-cli/annotations/<id>.pbtxt`. The
  file is one text-format field, `title:"X"`. agy escapes `"` and `\` and
  leaves UTF-8 raw.
- agy's auto-title lands in the same file. Across 43 conversations it was the
  only field.
- `conversation_summaries.db` holds a copy that lags. A write from outside
  didn't reach it within 24 s of an idle agy, or by agy's exit, and it did by
  the next load of that conversation. So read the file first.
- Writing the file from outside works with agy closed, with agy running
  followed by another turn, and during the first turn, where the auto-title
  didn't overwrite it. Quotes, a backslash and non-ASCII all came back intact
  through `/resume`.

This is agy's private format, not an interface, so re-check it on upgrades.
Bram refuses to overwrite a file holding anything but one `title` field.

## Subagents

Watched live in `~/bram-studio` on 2026-12-15 (agy 1.5.20), parent
`25f3af97…` and child `56c15607…`, 18:35–18:54Z. Raw copies were taken
before trimming; the specimens are path-neutralised and cut to the fields
Bram reads.

- **A subagent is a conversation of its own** under `brain/<child id>/`, with
  the parent's layout (`logs/`, `steps/`, `tasks/`, `messages/` under
  `.system_generated/`). The summaries row links them: `parent_conversation_id`
  = parent, `nesting_depth` 1, `agent_name` "self", the parent's
  `workspace_uris`, and a `conversations/<child id>.db` exists.
- **The parent records the spawn three ways:** the `invoke_subagent` call
  (`Model`, `Prompt`, `Role`, `TypeName`, `Workspace`), its result ("Created
  the following subagent" with the child's `conversationId`), and
  `subagents/<child>.json`. The sidecar's `state` stayed
  `SUBAGENT_STATE_ALIVE` after the child finished; it is a spawn record.
- **The task is plain text.** The child's step 0 is a `SYSTEM_MESSAGE`:
  `[Message] timestamp=… sender=<parent id> priority=… content=<brief>`. The
  same brief is the first file in the child's inbox ("Message from Parent
  Agent"). Inbox files are consumed into the transcript; `read.json` lists
  the delivered ids.
- **Completion is explicit, in the parent.** The child's last act is
  `send_message`; the parent's inbox gets a file with `sender` = child id and
  title "Message from <role> (self)", and the parent's transcript gets a
  `SYSTEM_MESSAGE` with `sender=<child id>`. The parent woke to running on
  it with no user turn.
- **`status` is run state.** The child's row read `CASCADE_RUN_STATUS_IDLE`
  at 18:43 while it waited on a background task, `…RUNNING` at 18:44, and
  idle with `not_fully_idle` 0 after its report (the working parent kept 1).
- **Background tasks** post `sender=<conversation>/task-N` notices into the
  conversation's own inbox and transcript; those are not children.

## Seams

| Seam | Antigravity CLI | Evidence |
|---|---|---|
| Launch and resume | `agy --conversation <id>` resumed the recorded session; `/resume` lists conversations | `help.txt`, `resume-by-id.txt`, `renamed-session-list.txt` |
| Session id | Present in `SessionStart` on the first prompted turn | `hooks/payloads/SessionStart.jsonl` |
| Session store | Transcript JSONL under `brain/<id>/.system_generated/logs/`; `SessionStart` carries `workspacePaths`, durable project mapping not identified | `transcript-record.jsonl`, `hooks/payloads/SessionStart.jsonl` |
| Session metadata and naming | `/rename` changes the title shown by `/resume`; the title lives in `annotations/<id>.pbtxt` (see *Title store*) | `rename-result.txt`, `renamed-session-list.txt` |
| Guard hook | Workspace `.agents/hooks.json`; failed command stopped later calls, and `deny.reason` reached the model | `hooks/hooks.json`, `hooks/deny-hooks.json`, `hook-deny.txt` |
| Guard failure posture | 1.4.12: closed except exit 0 with empty output. 1.6.1: open on every failure; only a printed deny blocks | `hooks/failure-posture/posture.md` |
| Tool payload | `write_file` (`Content`, `Overwrite`, `Path`), `edit_file` (`Path`, `Replacement`, `Target`), and `run_command` (`CommandLine`, `WaitMsBeforeAsync`, `toolSummary`) | `hooks/payloads/PreToolUse.jsonl`, `hooks/payloads/PreToolUse-denied.jsonl` |
| Turn hooks | `PreInvocation`, `PostInvocation` and `Stop` on a completed turn. An interrupted turn fires **no** `Stop` or `PostInvocation`. A background command gets `Stop` with `fullyIdle: false`, then `true` after agy's own follow-up | `hooks/payloads/Stop.jsonl`, `hooks/payloads/Stop-background.jsonl`, `osc7501-turns.md` |
| Turn state (OSC 7501) | With `AGY_CLI_OSC7501=on`: `state=working\|done\|idle:app=antigravity`. A completed turn ends at `done`, an interrupted one at `idle`. Launch reports `blocked:kind=auth` first, the folder-trust dialog `blocked:kind=permission`, and `ask_question` `blocked:kind=question`. Without the variable, only the `7501;?` query | `osc7501-turns.md` |
| Menus | `/hooks`, `/resume` conversation list, file approvals, four-choice command approval | `hooks-view.txt`, `renamed-session-list.txt`, `approval.txt`, `tool-write-approval.txt`, `tool-edit-approval.txt`, `tool-shell-approval.txt`, `command-approval.txt` (`permission-prompt.txt` is a working screen) |
| Screen states | Trust prompt, idle composer, generating, first Ctrl-C hint | corresponding `.txt` screens |
| Model and version | Gemini 3.8 Flash (High), agy 1.4.12; 1.5.20 names the model on each `PLANNER_RESPONSE` | `idle-composer.txt`, `version.txt`, `hooks/payloads/SessionStart.jsonl`, `subagent-child-records.jsonl` |
| Subagents | `invoke_subagent` starts a child conversation linked by `parent_conversation_id`; the brief is the child's step 0; the child's `send_message` lands in the parent as a `SYSTEM_MESSAGE` (see *Subagents*) | `subagent-*.json`, `subagent-*.jsonl` |
| ACP | No ACP subcommand in help; not independently probed | `help.txt` |
| Instructions | `AGENTS.md`, `GEMINI.md`, and `.agents/rules/*.md` with `trigger: always_on` frontmatter; a rule without it is rejected. Each rule is cut silently past 24,000 bytes after its frontmatter. Always-on text shares about 60,000 bytes, and past it the largest rule goes first. No `@` mention in a rule was expanded | `rules-and-transport.md` |
| Agent → Bram channel | Loopback curl works (no network sandbox as Bram launches agy), behind agy's own "command" permission; a prefix grant doesn't cover a chained command | `rules-and-transport.md` |

Signed: Codex, 2026-10-30. The captures were made in a throwaway workspace;
the scratch tree was removed after the specimens and transcripts were
redacted.

## Complete inventory

All terminal screens, transcripts, hook payloads, and schedules below are from `agy` 1.4.12 (2026-10-30). The copied PTY driver and renderer are from the Cursor pack; `redact.py` is this pack’s redaction utility.

| File | Version / role |
|---|---|
| `approval.raw` | agy 1.4.12 |
| `approval.txt` | agy 1.4.12 |
| `command-approval.raw` | agy 1.4.12 (2026-10-31) |
| `command-approval.txt` | agy 1.4.12 (2026-10-31) |
| `permission-digit.raw` | agy 1.4.12 (2026-10-31) |
| `permission-digit.txt` | agy 1.4.12 (2026-10-31) |
| `capture/README.md` | capture instructions and schedules |
| `capture/drive.py` | copied capture utility |
| `capture/redact.py` | pack redaction utility |
| `capture/render.py` | copied capture utility |
| `capture/rule-probes.py` | probe layout utility (2026-10-31) |
| `capture/schedules/command-approval.json` | agy 1.4.12 (2026-10-31) |
| `capture/schedules/permission-digit.json` | agy 1.4.12 (2026-10-31) |
| `capture/schedules/exit-double-ctrl-c.json` | agy 1.4.12 |
| `capture/schedules/exit-idle-settled.json` | agy 1.4.12 |
| `capture/schedules/exit-idle.json` | agy 1.4.12 |
| `capture/schedules/hook-deny.json` | agy 1.4.12 |
| `capture/schedules/hooks-tools-fresh.json` | agy 1.4.12 |
| `capture/schedules/hooks-tools.json` | agy 1.4.12 |
| `capture/schedules/hooks-view.json` | agy 1.4.12 |
| `capture/schedules/idle-composer.json` | agy 1.4.12 |
| `capture/schedules/lifecycle-turn.json` | agy 1.4.12 |
| `capture/schedules/logged-out.json` | agy 1.4.12 |
| `capture/schedules/permission-decline-number.json` | agy 1.4.12 |
| `capture/schedules/permission-decline.json` | agy 1.4.12 |
| `capture/schedules/permission-escape.json` | agy 1.4.12 (2026-11-01) |
| `capture/schedules/permission-prompt.json` | agy 1.4.12 |
| `capture/schedules/rename-and-resume.json` | agy 1.4.12 |
| `capture/schedules/rename-by-id.json` | agy 1.4.12 |
| `capture/schedules/rename-then-resume.json` | agy 1.4.12 |
| `capture/schedules/resume-shell-permission.json` | agy 1.4.12 |
| `capture/schedules/resume-then-exit.json` | agy 1.4.12 |
| `capture/schedules/simple-turn.json` | agy 1.4.12 |
| `capture/schedules/tool-payloads-approved.json` | agy 1.4.12 |
| `capture/schedules/tool-payloads-full.json` | agy 1.4.12 |
| `capture/schedules/tool-payloads.json` | agy 1.4.12 |
| `capture/schedules/trust-idle-exit.json` | agy 1.4.12 |
| `capture/schedules/turn-background.json` | agy 1.4.12 (2026-10-31) |
| `capture/schedules/turn-completed.json` | agy 1.4.12 (2026-10-31) |
| `capture/schedules/turn-interrupt.json` | agy 1.4.12 (2026-10-31) |
| `completed.raw` | agy 1.4.12 |
| `completed.txt` | agy 1.4.12 |
| `exit-ctrl-c.raw` | agy 1.4.12 |
| `exit-ctrl-c.txt` | agy 1.4.12 |
| `exit-first-ctrl-c.raw` | agy 1.4.12 |
| `exit-first-ctrl-c.txt` | agy 1.4.12 |
| `first-run-trust.raw` | agy 1.4.12 |
| `first-run-trust.txt` | agy 1.4.12 |
| `first-tool.raw` | agy 1.4.12 |
| `first-tool.txt` | agy 1.4.12 |
| `help.txt` | agy 1.4.12 |
| `hook-deny-result.raw` | agy 1.4.12 |
| `hook-deny-result.txt` | agy 1.4.12 |
| `hook-deny.raw` | agy 1.4.12 |
| `hook-deny.txt` | agy 1.4.12 |
| `hooks-view.raw` | agy 1.4.12 |
| `hooks-view.txt` | agy 1.4.12 |
| `hooks/deny-hook.py` | agy 1.4.12 |
| `hooks/deny-hooks.json` | agy 1.4.12 |
| `hooks/failure-posture/posture.md` | agy 1.4.12 (2026-10-31), 1.6.1 (2026-12-19) |
| `hooks/failure-posture/run.sh`, `hook.sh` | agy 1.6.1 (2026-12-19) |
| `hooks/hooks.json` | agy 1.4.12 |
| `hooks/lifecycle-hooks.json` | agy 1.4.12 |
| `hooks/log-hook.sh` | agy 1.4.12 |
| `hooks/payloads/PostInvocation.jsonl` | agy 1.4.12 |
| `hooks/payloads/PostToolUse.jsonl` | agy 1.4.12 |
| `hooks/payloads/PreInvocation.jsonl` | agy 1.4.12 |
| `hooks/payloads/PreToolUse-subagent.jsonl` | agy 1.6.1 (2026-12-19) |
| `hooks/payloads/PreToolUse-denied.jsonl` | agy 1.4.12 |
| `hooks/payloads/PreToolUse.jsonl` | agy 1.4.12 |
| `hooks/payloads/SessionStart.jsonl` | agy 1.4.12 |
| `hooks/payloads/Stop-background.jsonl` | agy 1.4.12 (2026-10-31) |
| `hooks/payloads/Stop.jsonl` | agy 1.4.12 |
| `hooks/permission-hooks.json` | agy 1.4.12 |
| `idle-composer.raw` | agy 1.4.12 |
| `idle-composer.txt` | agy 1.4.12 |
| `lifecycle-complete.raw` | agy 1.4.12 |
| `lifecycle-complete.txt` | agy 1.4.12 |
| `lifecycle-idle-exit.raw` | agy 1.4.12 |
| `lifecycle-idle-exit.txt` | agy 1.4.12 |
| `lifecycle-idle.raw` | agy 1.4.12 |
| `lifecycle-idle.txt` | agy 1.4.12 |
| `lifecycle-working.raw` | agy 1.4.12 |
| `lifecycle-working.txt` | agy 1.4.12 |
| `logged-out.raw` | agy 1.4.12 |
| `logged-out.txt` | agy 1.4.12 |
| `osc7501-turns.md` | agy 1.4.12 (2026-10-31) |
| `permission-declined.raw` | agy 1.4.12 |
| `permission-declined.txt` | agy 1.4.12 |
| `permission-escape.raw` | agy 1.4.12 (2026-11-01) |
| `permission-escape.txt` | agy 1.4.12 (2026-11-01) |
| `permission-prompt.raw` | agy 1.4.12 (working-screen snapshot; approval dialog not captured) |
| `permission-prompt.txt` | agy 1.4.12 (working-screen snapshot; approval dialog not captured) |
| `rename-idle.raw` | agy 1.4.12 |
| `rename-idle.txt` | agy 1.4.12 |
| `rename-result.raw` | agy 1.4.12 |
| `rename-result.txt` | agy 1.4.12 |
| `renamed-session-list.raw` | agy 1.4.12 |
| `renamed-session-list.txt` | agy 1.4.12 |
| `resume-by-id.raw` | agy 1.4.12 |
| `resume-by-id.txt` | agy 1.4.12 |
| `resume-picker.raw` | agy 1.4.12 |
| `resume-picker.txt` | agy 1.4.12 |
| `rules-and-transport.md` | agy 1.4.12 (2026-10-31) |
| `second-tool.raw` | agy 1.4.12 |
| `second-tool.txt` | agy 1.4.12 |
| `shell-approval-resume.raw` | agy 1.4.12 |
| `shell-approval-resume.txt` | agy 1.4.12 |
| `shell-command-result.raw` | agy 1.4.12 |
| `shell-command-result.txt` | agy 1.4.12 |
| `startup.raw` | agy 1.4.12 |
| `startup.txt` | agy 1.4.12 |
| `tool-approval.raw` | agy 1.4.12 |
| `tool-approval.txt` | agy 1.4.12 |
| `tool-complete.raw` | agy 1.4.12 |
| `tool-complete.txt` | agy 1.4.12 |
| `tool-edit-approval.raw` | agy 1.4.12 |
| `tool-edit-approval.txt` | agy 1.4.12 |
| `tool-edit-result.raw` | agy 1.4.12 |
| `tool-edit-result.txt` | agy 1.4.12 |
| `tool-first-result.raw` | agy 1.4.12 |
| `tool-first-result.txt` | agy 1.4.12 |
| `tool-idle.raw` | agy 1.4.12 |
| `tool-idle.txt` | agy 1.4.12 |
| `tool-shell-approval.raw` | agy 1.4.12 |
| `tool-shell-approval.txt` | agy 1.4.12 |
| `tool-write-approval.raw` | agy 1.4.12 |
| `tool-write-approval.txt` | agy 1.4.12 |
| `transcript-full-record.jsonl` | agy 1.4.12 |
| `transcript-record-denied.jsonl` | agy 1.4.12 |
| `transcript-record-lifecycle.jsonl` | agy 1.4.12 |
| `transcript-record-tools.jsonl` | agy 1.4.12 |
| `transcript-record.jsonl` | agy 1.4.12 |
| `version.txt` | agy 1.4.12 |
| `working.raw` | agy 1.4.12 |
| `working.txt` | agy 1.4.12 |
