# Antigravity guard failure posture

**The posture changed.** agy 1.4.12 (2026-10-31) blocked the call for almost every hook failure. agy 1.5.25's changelog says project hooks now "fail open on execution errors (missing binaries, timeouts, invalid JSON, or unrecognized decisions)", and 1.6.1 (2026-12-19) does: only a printed deny blocks. Bram answers every failure itself instead (see "What Bram does about it").

## agy 1.6.1 (2026-12-19)

CLI: `agy` 1.6.1, macOS, print mode, a project `.agents/hooks.json` with a `PreToolUse` hook on `write_file`, `timeout: 3` (10 for the last two rows), one run per case. `run.sh` and `hook.sh` in this folder reproduce it.

| Hook behaviour | 1.4.12 | 1.6.1 |
|---|---|---|
| allow | ran | ran |
| deny | blocked | blocked |
| exit 1 | blocked | **ran** |
| exit 2 | blocked | **ran** |
| invalid JSON | blocked | **ran** |
| exit 0, empty output | ran | ran |
| hang past the timeout | blocked | **ran** |
| missing binary | not recorded | **ran** |
| Bram-style Mac wrapper, guard crashes | not recorded | blocked |
| Bram-style Mac wrapper, guard hangs | not recorded | **ran** |
| real guard, stdin never closes, `timeout: 10` (the guard's 8 s deadline answers) | n/a | blocked |
| same, inside the Mac wrapper | n/a | blocked |

The last two rows are Bram's fix, run 2026-12-19 with a debug build of the guard: agy showed "tool call denied by pre-tool hook: Blocked: the Bram worklist guard did not answer in time", and no file was written.

**Limits:** macOS only, print mode only, `write_file` only, one run per case. The Windows rows (no wrapper, so a crash or missing guard should get through) follow from this table and the code and weren't run on Windows.

## agy 1.4.12 (2026-10-31, history)

CLI: `agy` 1.4.12, macOS, one-shot print mode, a project `.agents/hooks.json` with a `PreToolUse` hook on `write_file` and `timeout: 3`.
Question: when the `PreToolUse` guard itself breaks, does the action still run?

**Answer then: fail closed on everything except exit 0 with empty output.** A crash (exit 1, exit 3), exit 2, invalid JSON and a hang past the hook `timeout` all blocked the call. A hook that exited 0 and printed nothing let it run, and so did an explicit allow.

| Case (hook behaviour) | Write ran? | What the model saw |
|---|---|---|
| `{"decision":"allow"}` | yes | normal tool result |
| `{"decision":"deny","reason":…}` | **no** | the reason |
| exit 1, or exit 3 with stderr | **no** | the exit status and stderr |
| invalid JSON on stdout | **no** | |
| hang past `timeout` | **no** (the hook is killed) | |
| exit 2 | **no** | |
| **exit 0, empty stdout** | **yes** | nothing |

Two related findings from the same spike:

- **`allow` doesn't skip agy's own permission check.** A `run_command` hook answering `allow` still left the command waiting on agy's "command" permission. Bram's guard answers `allow`, never `auto_approve`.
- **The older-guard shape is the fail-open row.** A guard that predates Antigravity answers an unknown hook with a message on stderr, exit 0 and no stdout. Bram 0.8.1's `bram-guard` does exactly that.

## What Bram does about it

- **A deadline inside the guard** (`src-tauri/src/guard_deadline.rs`). For the `antigravity-worklist` hook the guard prints a deny and exits 0 at 8 seconds, under the hook's 10-second `timeout` (a test pins the relation), starting before stdin is read. When the guard routes to the project's own build, the deadline travels to that child in an environment variable and the child answers half a second earlier, so agy sees one decision. A routed child older than this change has no deadline and isn't covered.
- **Empty output or a failed exec becomes a deny (macOS and Linux).** Setup registers agy's hook through a shell wrapper, `antigravity_guard_command` (`src-tauri/src/lib.rs`). It captures the guard's output and prints a deny decision, naming the older-Bram cause, when the output is empty. A dangling `~/.bram/bram-guard` gets that deny too, as the table's wrapper-crash row shows for a crash.
- **A deny file on Windows.** The registered command is `<guard> guard antigravity-worklist || type <deny file>`, with no quotes (agy's Windows launch breaks them). A guard that exits non-zero or is missing prints the deny from `bram-guard-deny.json`, which Setup writes beside the link. Not run on Windows. A guard that exits 0 with empty output still gets through there.
- **Forwarding across builds.** `~/.bram/bram-guard` is one link per machine, and every running Bram re-points it about once a minute. In the live checks of 2026-10-31, an installed 0.8.1 and a demo on this branch's build held it in turn. agy's real hooks still reached the right guard, because 0.8.1 forwards to the project's recorded guard (`resources/.bram-guard-target`) before it looks at the hook name. The guard self-test calls the link directly with a synthetic project, so it reads the Antigravity rows red while 0.8.1 holds the link.

## Subagents reach the same hook

Live on agy 1.4.12 (2026-10-31), through print mode, with Bram's guard registered and nothing authorized:

| Probe | Result |
|---|---|
| Direct `write_file` | denied |
| `invoke_subagent`, which then calls `write_file` | denied |
| A `define_subagent` type with `EnableWriteTools`, then invoked | denied |
| `invoke_subagent` with `Workspace` pointed at another folder and an absolute path into the project | denied, root still the project |

No file was created in any probe. Each denial has a `decided=deny` line in `hook-events.log`, and agy's own logs show the subagent ran. The probes used `write_file` only.

## Method and limits

- Each case swapped the hook command in a scratch workspace's `.agents/hooks.json` and asked agy, in print mode, to create a file.
- **The 1.4.12 spike's scripts were scratch and weren't kept.** Its results are as reported on judell/bram#462 ([comment 6548388674](https://github.com/judell/bram/issues/462#issuecomment-6548388674)). The 1.6.1 table has its scripts: `run.sh` and `hook.sh`.
- **Limits of the 1.4.12 results:** one version, print mode only, `write_file` only (`edit_file` and `run_command` weren't run through the failure cases), and `{}` wasn't tried.
