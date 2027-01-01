# Bram security assessment and action plan

For the current authorization policy and its implementation limits, see
[authorization.md](authorization.md). This is the broader historical
assessment; a DONE row records the named fix, not a guarantee that every
authorization path is protected. The 2026-10-21 source review documents
direct Drop's caller assumption, coverage checks weaker than approval,
and consumption/interrupt limitations. It adds no new live exploit probe.

Status: original assessment 2026-07-10; **verified re-review 2026-07-24**;
**long-tail cleanup + Rust-guard truth pass 2026-09-09** (M7/L2/L3 fixed;
M1 mooted and M5/L4 resolved by the Rust guard migration — see rows).
Source: a six-agent read-only audit, one agent per trust boundary, each citing
`file:line` evidence against the real `src-tauri/src/lib.rs`, the provider
guards, `app/__shell/helpers.js`, and the XMLUI surfaces. The 2026-07-24
re-review cross-referenced every finding against the commit record; findings
marked **DONE** cite the landing commit or the current code location and are
verifiable by `git show`. Tracks umbrella issue #108 and its children #109,
#110, #111/#114, #112, #113, #118, #119, #120, #121.

This document is the plan the child issues execute against. It is not itself a
code change; it closes no issue on commit.

## Threat model

Bram runs AI agents with access to the web, the local filesystem, git, GitHub,
and host-side IPC. The security goal (from #108) is a deliberate boundary:

> Untrusted content — web pages, agent-generated text, and the optional
> target-app iframe — may **inform** the agent, but only the host plus explicit
> user approval may **authorize** mutations or external effects.

The actors that matter:

- **The agent process** (Claude/Codex in the PTY). Trusted to read, untrusted
  to mutate without worklist coverage. Its file writes are gated by the
  provider PreToolUse guard. Worklist commit/mutate routes check the
  authorization record; plain git/forge commands use separate, coarser
  guard rules and are not all gated by that record. User consent remains
  required by policy even where the tool guard permits a call.
- **The target-app iframe** (optional, off by default). May host arbitrary web
  content. As of C1 it is served at a distinct `bramapp://localhost` origin,
  cut off from the dynamic host routes, and display-only. On Windows
  (WebView2) Tauri's IPC bootstrap is still injected into the pane, so the
  host refuses any Bram command whose `Origin` isn't the shell
  (`app-pane-cannot-call-host-commands`; see `authorization.md`).
- **Any other local process / browser tab.** The host serves a loopback HTTP
  API on `127.0.0.1`; co-resident software can reach it if it learns the port
  (written to `resources/.bram-port`). A cross-origin browser tab can no longer
  *read* the responses (H6 — CORS restricted to the shell origin); a same-user
  local process remains an accepted residual.

## Root causes

The original assessment traced most Critical/High findings to four shared
roots. All now fixed.

1. ~~**The target-app iframe is same-origin with the shell.**~~ **FIXED** (C1,
   `c8c320c` + CSP `99591ce`). The pane is served at a distinct
   `bramapp://localhost` origin; cross-origin `getTauriInvoke()` returns null,
   the PTY-driving helpers no-op, and `handle_target_scheme` refuses the dynamic
   host routes. Untrusted page content no longer inherits the IPC/route surface.
   **Reopened on Windows, then closed again (2026-12-12).** WebView2 runs every
   Tauri initialization script in every frame (wry drops main-frame-only), so
   the pane got Tauri's IPC and invoke key, and Tauri counts
   `http://bramapp.localhost` as a local origin. With no app ACL manifest,
   Bram's own commands were unchecked: a probe in the pane called
   `get_right_pane_url` successfully. Bram's commands now check the
   browser-set `Origin` header at `invoke_handler` (the H6 rule,
   `state_change_origin_allowed`). Plugin commands still aren't covered: see
   `authorization.md`, "Exceptions and enforcement gaps".
2. ~~**The loopback server is unauthenticated with wildcard CORS.**~~ **FIXED
   for the browser vector** (H6). The wildcard ACAO is replaced by a grant only
   to the shell origin, so no cross-origin browser page can read loopback
   responses. Residual: a same-user local process is not CORS-bound (accepted;
   a per-session token was designed and dropped as low-value — see H6).
3. ~~**Authorization is derived from PTY input bytes.**~~ **FIXED** (H2,
   `6d49edf`). Approve/drop authorization is host-owned; a forged `approved:`
   in relayed PTY input no longer writes an auth record.
4. ~~**The Claude PreToolUse guard does not gate the `Bash` write surface.**~~
   **FIXED** (H3), **regressed 2026-07-23, re-fixed** (#261). The guard carries
   `_BASH_WRITE_PATTERNS` covering `>`, `tee`, `sed -i`, etc., at parity with
   the Codex guard — but for three and a half weeks the `Bash` matcher was
   absent from the registration, so the branch never ran. The lesson is the
   general one from *Working across project boundaries*: **verify the artifact
   you run, not the source diff.** A guard branch is only as real as its
   matcher, which is why the coverage matrix below quotes the registration
   rather than the code that would run if it were reached.

## Redaction at the sink

Any surface that **persists agent-visible text redacts at its own sink**, not
at its callers.

This is written down because the absence of it is what produced judell/bram#379.
`bram-trace.log` has been redacted since #114. The unified search index arrived
later (#230) and did not inherit the redactor, so a credential that reached
agent-visible text was written into the FTS table unredacted — and the index is
worse than the transcript it draws from on two counts: `content` is *stored*,
not merely tokenized, so `/__search/doc` serves it back whole (a **second**
on-disk artifact), and retrieval is **incidental** — a later session searching
for a nearby error message pulls the credential into context, possibly on a
different provider. Search-first is seeded guidance, so agents are actively told
to query it.

The rule is therefore about the *sink*, not the caller. `search_index::index_doc`
redacts `content`, `intent`, `source` and `extra` at the single insert (the
last two keep commit SHAs, which links need), so every bucket — session,
commit, issue, worklist-history — inherits it and a new `IndexRow` construction
site cannot forget. Redacting at the four-and-growing call sites would fix
today's callers and none of tomorrow's, which is precisely how the trace path
and the index path came to disagree.

Two limits, stated so neither is quietly upgraded:

- **Defense in depth, not a guarantee.** The same caveat the trace redactor
  carries (`app/__shell/conventions.md`) applies unchanged. Applying it to a
  security-shaped surface does not make that surface safe to leak into.
- **Redaction is lossy for search.** A masked span stops being findable — the
  intent — but the index is therefore not a faithful transcript, and anything
  reasoning from it must not assume it is.

Purging what predates the fix is not optional: a redactor covering only new
rows leaves the credential in the DB. `SCHEMA_VERSION` is bumped for that, and
`ensure_schema` DROPs and rebuilds on a version mismatch, so the existing path
does the purge with no migration code. The scan trace carries `redacted=<n>`,
so a non-zero value is greppable evidence the boundary is live.

## Guard coverage

What each agent's PreToolUse guard actually gates. Registration is the
load-bearing column: a branch whose matcher is missing is dead code that
still reads as coverage.

| | Claude | Codex |
|---|---|---|
| canonical edit tool | `Write`, `Edit` | `apply_patch` |
| registration | `CLAUDE_GUARD_MATCHERS` (`lib.rs`) → project `settings.local.json` | `~/.codex/config.toml`, matcher `^(apply_patch\|Bash\|Write\|Edit\|mcp__.*)$` |
| matchers | `Write`, `Edit`, `NotebookEdit`, `Bash`, `PowerShell`, `mcp__.*` | as above |
| shell surface | `bash_writes()` → coverage | `bash_writes()` → coverage |
| MCP surface | `mcp_is_mutation()` + `mcp_candidate_paths()` → coverage | same |
| cross-boundary signature | `Bash` and `PowerShell`, forge writes to a non-origin repo | same |
| on guard crash | **fail closed** (exit 2) | fail closed |
| gate granularity | see below | see below |

**Gate granularity, stated plainly because it is easy to over-read.** The
`Write`/`Edit` and MCP paths intersect the *specific* target path with the
worklist's covered files. The `Bash` path does **not**: it passes when the
worklist has any covered files at all (`if covered or fresh_bypass(...)`),
because mapping arbitrary shell commands to paths is too fragile to be worth
the false denials. So the shell gate bites only against an effectively empty
worklist — measured over 2026-07-20..23, it logged 332 read-only allows, 104
`covered-by-worklist-item`, and zero denials. Both halves of M5's open
question now resolve as documentation: the 2026-09-09 read of the Rust
source (`codex_bash_branch`, `guard_policy.rs`) confirmed the Codex Bash
gate carries the identical any-coverage semantics. Whether to make either
per-file is a design change nobody has claimed.

**MCP path discovery is structural, not a key list (judell/bram#384).**
Through 0.6.7 the MCP branch paired a name-based mutation check
(`mcp_is_mutation()`, a substring denylist of write verbs against the tool
name) with `mcp_paths()` — thirteen hardcoded key names
(`path`, `file_path`, `source`, `destination`, …), matched only at the top
level of `tool_input`. Both were enumerations standing in for a property, and
both failed in opposite directions: a write-verb-named external connector
with no path key at all (`tabs_create_mcp`, Gmail `create_draft`, Calendar
`create_event`/`delete_event`, Drive `create_file`) was denied fail-closed
with `mcp-unrecognized-input` even though it cannot touch a repo file — every
occurrence of that deny reason in this project's entire trace history was one
of exactly these connector shapes, never a genuine filesystem write; and,
in the other direction, a real filesystem write tool whose path sat under an
unlisted key (`output_path`, `notebook_path`) or nested inside an object was
invisible to the key list and reached coverage with no path extracted at all.

`mcp_candidate_paths()` replaces the key list with a structural test: recurse
into every string value in `tool_input`, any key, any depth, including
array elements, and resolve each one as a whole path (never a substring — a
prose sentence containing a path-shaped fragment does not qualify, and
whitespace in the string rules it out, unless the whole string names a file
that is there or is an absolute path, as in a project folder called `My App`;
`may_be_spaced_path`). A string is a
candidate when the resolved path lands inside the project root and either
already exists or has an existing parent directory (admitting a legitimate
file *creation*, whose target does not exist yet) — with one added
narrowing: the not-yet-existing leg also requires the relative path to
contain a separator. Without that narrowing the parent-exists test is nearly
vacuous, since a bare single-segment token's filesystem parent is always the
call's own cwd, which trivially exists — so an email address, a calendar
summary, or an opaque connector id would otherwise qualify as "creatable"
purely by not yet being a file, reopening the same false-positive class
against realistic connector payloads.

**That narrowing costs one case, and it is a regression rather than a
limitation — recorded because a guard screening less than it did the day
before should never be a footnote.** A write-verb MCP tool CREATING a new file
at the repository ROOT, with the target given as a bare filename and no
directory part — `{"path": "NEWFILE.md"}` — is no longer coverage-checked.
Before judell/bram#384 it was, because `path` is one of the thirteen keys the
retired `MCP_PATH_KEYS` matched. Overwriting an *existing* root file is still
caught, by the `exists` leg; it is specifically creation that slips, and only
at the root (`app/NEWFILE.md` resolves normally, having a separator).

Accepted deliberately, on three grounds. The gap is narrower than the defect it
buys: filesystem MCP servers conventionally pass absolute paths or `dir/file`,
so a bare root-level target is the uncommon shape, while the false positives
removed were hitting real connector traffic (eight `Google_Drive__create_file`
denials in this project's recorded history alone). It is observable rather than
silent — every such call emits the `mcp-write-verb-no-candidate-paths`
breadcrumb below, so an occurrence leaves evidence where the old design left
none. And the obvious repairs are worse: an extension heuristic on bare tokens
re-accretes the guesswork this change removed, and reusing the old key list as
a hint for bare tokens fails immediately, since `to` and `from` were among its
thirteen keys and would make every Gmail recipient a candidate path.

If a real occurrence ever appears in the breadcrumbs, that is the receipt for
revisiting it — not before. `mcp_is_mutation()`'s write-verb
denylist is unchanged; it still separates reads from writes, which the
structural test does not attempt to replace.

Candidates found plus a write-verb name still requires per-candidate
coverage, exactly as before. Zero candidates now means the call is out of
scope regardless of name — the fix — rather than the old fail-closed deny
gated on a bypass/opt-out check first. **The one accepted loosening**: a
tool that writes a repo file whose path is not present anywhere in its own
input (an ambient or session-remembered target, indistinguishable at this
point from a harmless connector call) is now allowed where it was
previously denied. It is not silent: a write-verb-named call with zero
candidates emits a `mcp-write-verb-no-candidate-paths` breadcrumb to
`resources/bram-traces/hook-events.log`
(`trace_mcp_write_verb_no_candidates`), so if a server of that shape ever
appears the evidence exists before the damage does. Zero fires is the
expected, healthy reading of that line, not a sign the instrument is dead —
see "Distinguish soak observers from tripwires" in
`docs/developing-bram.md`.

**Known limit, left deliberately unfixed.** `mcp_is_mutation()`'s verb
denylist is still an enumeration, and its false negatives survive this
change: a genuine write tool whose name carries none of the listed verbs
(`store_document`, `persist_*`) bypasses coverage even when it structurally
names a repo path, because the branch never classifies it as a mutation in
the first place. Closing that gap means deciding whether naming a repo path
should require coverage regardless of verb — which over-denies ordinary
reads that happen to take a path argument — a larger policy question than
this fix, left for a future pass with a trace line at the point it would
show (the classification test in `mcp_branch` / `codex_mcp_branch`, before
`mcp_candidate_paths()` is ever called).

**Since retire-python-hooks-rust-only, the guards are compiled Rust** — the
policy in `src-tauri/src/guard_policy.rs`, dispatch and breadcrumbs in
`src-tauri/src/guard.rs`, invoked via the `~/.bram/bram-guard` link. The
Python script paths this section previously cited are historical; a
lingering script is surfaced by the Status tab and pruned by Setup once no
settings source references it (#173/#227).

Matcher shape is its own hazard. Single literal tool names are the only shape
that behaves identically under every semantics Claude Code has implemented
(#249); `mcp__.*` is a deliberate exception, since MCP tool names vary with the
user's configured servers and cannot be enumerated. It is verified by probe.

### Coverage is probed live, not presumed (#415)

The policy's unit tests (the `self_test()` ports in `guard_policy.rs`)
exercise the decider in isolation. They can't see the installed chain, where
both recorded failures were: a `Bash` matcher dropped from the registration
for three and a half weeks (#119), and a check that shipped inert
(xmlui-org/xmlui-mcp#33). `GET /__guard/selftest`, shown as **Guard** on the
Status tab, probes that chain:

- **Cases.** It spawns `~/.bram/bram-guard guard <hook>` exactly as a
  provider does, with each case's payload on stdin, against a throwaway
  fixture project in the temp dir. The fixture has one covered file, an
  empty authorization marker (present, granting nothing; without it the
  guard stands aside) and a GitHub-shaped `origin` for the signature cases.
  None of the cases consult the host, so the fixture needs no port.
  - Claude: `Write` covered is allowed; `Write`, `Edit` and an MCP write
    uncovered are denied; an unsigned `gh issue comment` is denied and a
    signed one allowed.
  - Codex: `apply_patch` and an MCP write, uncovered, are denied and,
    covered, allowed; the two `gh issue comment` cases as for Claude. Its
    matcher also names `Write` and `Edit`, which the policy doesn't check for
    Codex, so they have no case.

  Each case reports the guard's actual decision and reason. A guard that
  can't be run is an **error**, never an allow.
- **Registration,** by name. The project's Claude hook settings (the same
  file every status surface reads, `claude_hook_settings_path`) are compared
  with `CLAUDE_GUARD_MATCHERS`, and missing or unexpected matchers are
  listed ("not registered: Bash"). For Codex, `codex_hook_block_current`
  checks `~/.codex/config.toml`.
- **Trace:** `[guard-selftest] ok=… cases=… failed=… missing=… extra=…`.

**Adding a tool or provider** (#119's checklist): register its matcher or
hook, add its allow and deny cases to `guard_selftest`, and confirm the
Status tab reads green before and red after deliberately breaking the
registration. Verified that way for this change: removing `Bash` from a demo
instance's registration made the self-test report `missing: ["Bash"]`.
OpenCode's registration is the plugin Setup seeds, `.opencode/plugins/bram.js`,
and its cases run the `opencode-worklist` hook the plugin calls
(opencode-guard-selftest). Verified the same way on 2026-10-26: every case
passed, moving the plugin out of a demo instance made the self-test report
`failed: ["opencode-registration"]`, and a Setup run then reseeded it
byte-identical and the self-test went green again. A `bram.js` without Setup's
`bram-managed` marker is the user's own plugin, which Setup keeps. The
self-test doesn't fail it, since no Setup run could change it, and reports
`custom: true` instead; Bram's checks don't run there
(opencode-review-small-fixes). opencode-mcp-guard added two OpenCode MCP
cases, an uncovered and a covered `write_file`, for 17 cases in all. They're
shaped as the plugin sends them: OpenCode 2.1.4 runs MCP tools through code
mode, and each call reaches the plugin as `<server>_<tool>`. The plugin names
the server when the tool's namespace is one `api.mcp.list()` reports, because
built-ins have namespaces too. The guard then judges the call as
`mcp__<server>__<tool>`, in Claude's MCP branch. If that lookup throws, the
plugin sends the call under its OpenCode name, which the guard allows as a tool
it has no rule for, the same as before opencode-mcp-guard (#453 review). That
was chosen so a failing lookup can't block every tool call, and it leaves that
one call outside the MCP branch. The lookup is cheap:
timed from a plugin in 2.1.4 on 2026-10-27, about 0.01 ms a call (40 calls,
the slowest 0.03 ms), and 2.5–9 ms for the first call after a project loads.
Code mode's `execute` itself couldn't write a file through Node's `fs` when
tested, so the guard sees every write as a tool call.

Antigravity's registration (antigravity-worklist-guard) is a named group,
`bram-worklist-guard`, that Setup merges into the project's
`.agents/hooks.json` wherever `agy` is on PATH, keeping the user's own groups.
It runs the `antigravity-worklist` hook on agy's `write_file`, `edit_file`,
`run_command` and `call_mcp_tool`, translating the first three to Claude's
`Write`, `Edit` and `Bash` and `call_mcp_tool` (`ServerName`, `ToolName`,
`Arguments`) to `mcp__<ServerName>__<ToolName>` in Claude's MCP branch before
the shared policy decides (`agy-guard-mcp-coverage`, captured on 1.4.12 against
both a global `xmlui` server and a throwaway plugin `filesystem` server in
`PreToolUse.jsonl`; because agy spawns `.agents/hooks.json` hooks from
`<workspace>/.agents`, the guard switches to `workspacePaths[0]` first so
whitespace-free content strings aren't resolved as `.agents/<token>` candidate
paths). agy's failure posture changed between versions
(antigravity-guard-fails-closed-again). On 1.4.12 (2026-10-31) a hook that
crashed, exited nonzero, hung past its `timeout` or printed invalid JSON
blocked the call, and only exit 0 with empty output let it through. Since
1.5.25 agy fails open on all of those, and a rerun on 1.6.1 (2026-12-19, macOS,
print mode, `write_file`) ran the call for exit 1, exit 2, invalid JSON, a
hang and a missing binary; only a printed deny blocks. So Bram answers every
failure itself. The guard always prints a decision, and the self-test fails a
guard that doesn't. For a guard that hangs, the worklist hooks of Antigravity,
Claude and Codex, which all run the call after a hook timeout, have a deadline
inside the guard (`guard_deadline.rs`): at 8 seconds, under the 10-second
`timeout` Setup gives agy's and Codex's, it prints that CLI's deny, and a guard
routed to the project's own build passes the deadline on so only one answers.
(OpenCode's plugin denies on its own when the guard takes 15 seconds.) For a guard
that crashes, is missing, or predates this change (it answers
`antigravity-worklist` with exit 0 and no output, measured on 0.8.1;
`~/.bram/bram-guard` follows whichever running Bram re-pointed it last), the
Unix registered command wraps the guard in a shell test that turns empty
output into a deny naming the cause, the same role OpenCode's plugin plays by
denying any non-decision. On Windows, agy runs the hook through cmd.exe, which
can't take quotes there, so the command is `<guard> guard antigravity-worklist
|| type <deny file>`: a guard that exits non-zero, crashes or is missing
prints a deny from the file Setup writes next to the link. That half is
unrun on Windows, and a guard that exits 0 with no output still gets through
there, because the empty-output test needs quotes. The self-test runs the link directly, so with an older Bram running it can read
red for the Antigravity cases (and for the signed forge cases, whose version
the older guard rejects); that red is accurate about the link at that moment.
An explicit `allow` doesn't skip agy's
own permission check, and the guard never answers `auto_approve`, which would.
Eight cases run agy-shaped payloads, for 25 in all, including a forge write
signed as `Antigravity` (accepted as `<Agent>` since
antigravity-signature-and-conventions) and uncovered and covered
`call_mcp_tool` writes. Known
limits: agy has no untracked local hooks file, so in a project that tracks
`.agents/hooks.json`, Setup's group changes a tracked file. A file that isn't
JSON is left alone and fails the self-test without raising the Setup banner,
since no Setup run could fix it. Both global and plugin MCP servers on 1.4.12
registered their tools lazily through `call_mcp_tool`; agy's system prompt also
describes an eager `mcp_<server>_<tool>` form that neither server produced and
that `agy mcp add` offers no flag for, so that shape remains uncaptured and
outside the matcher.

Subagents' tool calls do reach the hook. Live on agy 1.4.12 (2026-10-31), with
nothing authorized, `write_file` was denied with a `decided=deny` line from a
direct call, from `invoke_subagent`, from a `define_subagent` type with
`EnableWriteTools`, and from a subagent whose `Workspace` pointed at another
folder and whose path pointed into the project (the root stayed the project).
agy's logs show the subagents ran. Only `write_file` was tried through a
subagent, not `edit_file`, `run_command` or `call_mcp_tool`.

## Ranked action plan

Severity is impact-weighted against the threat model. Effort: **S** = < half a
day, **M** = half to two days, **L** = more than two days.

### Critical — all resolved

| # | Finding | Status |
|---|---------|--------|
| C1 | Same-origin iframe inherits Tauri IPC / PTY injection. | **DONE** — distinct `bramapp://` origin + CSP, display-only pane (`c8c320c`, `99591ce`). Windows IPC-in-iframe gap closed by an `Origin` check at `invoke_handler` (`app-pane-cannot-call-host-commands`, 2026-12-12). |
| C2 | `/__file` read any absolute path. | **DONE** — contained to an allowlist of roots (`9ce3911`; `lib.rs:33262`). |
| C3 | `/__context/file` read any absolute path. | **DONE** — contained to the enumerated Context set (`f2a9862`). |

### High

| # | Finding | Status |
|---|---------|--------|
| H1 | Bracketed-paste `\x1b[201~` smuggling / auto-submit. | **DONE** — paste-end neutralized in outbound payloads (`6a13cde`). |
| H2 | Worklist authorization forged from PTY input. | **DONE** — host-owned approve/drop auth (`6d49edf`). Root cause #3. |
| H3 | Claude guard exits 0 for all `Bash`; write ops bypass the worklist. | **DONE (regressed 2026-07-23, re-fixed)** — `_BASH_WRITE_PATTERNS` landed in the guard, but the `Bash` matcher was dropped from the registration by unrelated collateral (`a8d2acb`), leaving the branch unreachable for three and a half weeks. The original DONE verified the script, not the artifact that runs. Re-fixed by registering the surface in `CLAUDE_GUARD_MATCHERS` and verifying by probe (#261). Root cause #4. |
| H4 | Auth did not fail closed on interrupt. | **Original fix landed** (`d044b34`, `e75fea2`); #255 subsequently permits reconciliation (advance/prune) after interruption while publication stays blocked by a recorded interrupt. TTL applies to both. Already-consumed records are skipped by the invalidator; see [current limits](authorization.md#resolve-consumption-expiry-and-interruption). Under OpenCode the interrupt is recorded when OpenCode reports one (`session.execution.interrupted`), not on the Esc keystroke: OpenCode stops a turn only on a second Esc within 5 s, so recording the first press blocked publication of work that kept running (opencode-esc-interrupt). Without Bram's OpenCode plugin no such report arrives, and the keystroke still records it. |
| H5 | Issue-close / push side effects ungated. | **DONE** — agent `/__issue/close` route removed; closing is a host consequence of the user's explicit Push (`8c64ef7`). |
| H6 | Loopback wildcard CORS let any cross-origin browser page that learned the port read responses. | **DONE — browser vector** (`issue-113-h6-loopback-cors-and-token`). The blanket `Access-Control-Allow-Origin: *` is gone; ACAO is echoed only for the shell (agent-pane) origin and omitted for every other Origin and for no-Origin callers (`cors_allowed_origin`). Confirmed by soak that real pane traffic sends no Origin, so the change is transparent to it; a cross-origin browser page — and the target pane's `bramapp://` origin — can no longer read loopback responses. **Residual (accepted):** a same-user *local process* is not browser-CORS-bound; a per-session token was designed and deliberately dropped as low-value, since such a process could equally read the token (env via `ps eww`, or a port-adjacent file). **Send half closed (`loopback-state-changes-check-origin`):** one gate at the top of `handle_http` now applies M7's Origin rule to every state-changing request (non-GET/HEAD/OPTIONS methods, plus the GET routes that act, listed in `STATE_CHANGING_GET_PATHS`) and refuses any `Host` that isn't `127.0.0.1` or `localhost` at this instance's port, with 403 and a traced `loopback-refusal` line. The local-process residual and the decision not to add a token are unchanged. |

### Medium

| # | Finding | Status |
|---|---------|--------|
| M1 | Guard fails **open** when Python is missing; Setup surfaces `python: missing` but does not hard-block. | **MOOT** (2026-09-09) — the guards are compiled Rust (`bram-guard`, retire-python-hooks-rust-only); no interpreter exists anywhere in the hook path, so the failure mode cannot occur. The principle (an inert guard makes the worklist advisory) lives on in #119's self-test ask. |
| M2 | Terminal I/O previews leak secrets. | **DONE** (`issue-114-secret-safe-observability`) — previews pass through the `loomweave-scanner`-backed host redactor before escaping/truncation. |
| M3 | PTY child inherits the full host env (`ANTHROPIC_API_KEY`/`GITHUB_TOKEN`); the agent can `echo` them. | **WON'T-DO (reframed).** An opt-in env-stripping feature was built, tested, and dropped: an agent whose job is running the shell re-sources profile-exported secrets (`~/.bashrc`) through its per-command tool shells, which Bram doesn't control, and the agent's own required auth must stay. The mitigation is **environment hygiene** — keep secrets out of the ambient env (keychain, per-project `.env`, native tool auth like `gh`/`codex`/`supabase login`) — which is guidance, not code. |
| M4 | No durable, always-on record of commit/approval; a successful commit emits no trace line and the auth record is consumed-on-read. | **LEAN VERSION SHIPPED** (#229). Always-on, append-only JSONL ledger (`resources/audit-ledger.jsonl`, untracked) written at the authorization and commit chokepoints — metadata only (decision, item ids, source, sha, branch, staged paths), credential-redacted, best-effort (ungated by traces, but not fail-closed and not tamper-evident). Full version — hash chaining / tamper evidence, push + issue-close events, `/__audit` route, Status surface — remains deferred under #229. |
| M5 | Codex Bash gate path-blindness. | **CONFIRMED — parity, resolved as documentation** (2026-09-09, from the Rust source). `codex_bash_branch` (`guard_policy.rs`) allows on any coverage (`!covered.is_empty() \|\| codex_fresh_bypass(cwd, "*")`) — the same documented semantics as the Claude Bash gate (see *Gate granularity* above) — while `apply_patch` and the MCP paths intersect the specific target with covered paths (`coverage_verdict`). Making either Bash gate per-file remains an unclaimed design change, not a defect. |
| M6 | `open_url` opened any `file://` in its default app. | **DONE** — `open_url` enforces a URL allowlist; `file://` is not permitted (`lib.rs:14205`). |
| M7 | `/__issue/comment` posts directly with only the frontend `enabled` binding as the gate. | **DONE** (2026-09-09, security-long-tail-cleanup) — the dispatch refuses the route when a foreign `Origin` header is present (now the common gate, `loopback_gate_refusal`, reusing H6's soaked platform-aware `SHELL_ORIGIN`), closing the browser vector; and every comment posted through the route writes an audit-ledger record (`kind=issue-comment`, number, byte count, forge outcome). No-Origin same-user local process remains H6's accepted residual; a per-session token was already rejected there as low-value. Synth-validated on a demo instance: foreign and `bramapp://` Origins 403 before any forge call; no-Origin passes the screen and ledgers. (The close path was resolved by H5.) **POST only (approved-reads-cannot-post):** this route, `/__enhance/run`, `/__restart-server` and `/__sessions/{delete,rename,pair,unpair}` refuse every other method (`post-only`). A plain GET from a page's image or link carries no `Origin`, so it passed the Origin screen; and Claude's pre-approved reads could be shaped to reach these addresses. Claude's patterns remain wider than their names: see `authorization.md`, "Claude's pre-approved calls". |
| M8 | Inspector-tap fields forwarded unsanitized. | **DONE** (`issue-114-secret-safe-observability`) — fields pass through `__bramTraceSafeValue` before IPC; host redacts again before persistence. |
| M9 | `drop` auth lingered with no TTL. | **DONE** — the auth record (drop included) is rejected once past `WORKLIST_AUTH_TTL_MS` (`lib.rs:137`, `34490`), via the H4 work. |

### Low

| # | Finding | Status |
|---|---------|--------|
| L1 | Unbounded trace retention. | **DONE** (`issue-114-secret-safe-observability`) — raw archives past a configurable window stream through the redactor into `.log.gz`, retained indefinitely; failures preserve the raw file. |
| L2 | `/__worklist-history/snapshot` joins a caller `ts` into a filename (constrained to `.json`). | **DONE** (2026-09-09) — `ts` must be ASCII digits (it is a unix-ms stamp); anything else 400s before the join. The pre-fix behavior was a real traversal: a decoded `../` walked out of the history dir and read any `.json` on disk (demonstrated on a demo instance). |
| L3 | `session_path_for_id` joins a caller id into a path (constrained by `.jsonl` + `.exists()`, feeds a reload not an HTTP body). | **DONE** (2026-09-09) — ids containing `/`, `\`, or `..` resolve to nothing, both providers. |
| L4 | No `mcp__*` matcher in `.claude/settings.json` PreToolUse. | **DONE** — verified in the Rust registration: `CLAUDE_GUARD_MATCHERS = ["Write", "Edit", "NotebookEdit", "Bash", "PowerShell", "mcp__.*"]` (`lib.rs`), seeded by Setup. |
| L5 | Guard doc/path drift to `app/__shell/*-guard.py`. | **DONE** — canonical paths moved to `app/provider-hooks/` and docs updated (`#217`, `96636b3`). |
| L6 | Tool Descriptions default-on with just an API key. | **DONE** (`issue-114-secret-safe-observability`) — explicit `ai.describeCommands` opt-in; material redacted before the request; trace records `redactions=N` only. |

## Live plan (what remains, ranked)

The Phase 0/1 quick wins, the root fix, H6 (CORS), and the #114 secrets-
hygiene work all landed (C1/C2/C3/H1/H2/H3/H6/M2/M6/M8/L1/L5/L6); M3 was
reframed as won't-do; M4 (auditability)'s lean version shipped under #229.
The 2026-09-09 long-tail cleanup finished the rest of the ranked plan:
M7/L2/L3 fixed (this pass), M1 mooted and M5/L4 resolved by the Rust guard
migration. What genuinely remains:

1. **The #119 self-test diagnostic** — a route or action exercising guard
   allow and deny cases without touching project files, so guard health is
   probed rather than presumed (the H3 regression's lesson).
2. **Auditability (full version)** — hash-chained/tamper-evident ledger,
   push + issue-close events, `/__audit` route, Status surface, when
   shared-use or demonstrability warrants it. (#229)
3. **Docs:** per-command trust-boundary notes in `docs/apis.md`. (#113)

## Per-issue map

- **#108 — umbrella.** Open until the children below resolve.
- **#109 — worklist / approval gates.** Core state machine sound; H2 and H4
  landed and mutate/commit each independently re-verify the auth record. Direct
  concerns resolved; residual coverage risk is delegated to #119. **Effectively
  satisfied.**
- **#110 — filesystem containment (closed).** Both arbitrary-read routes
  contained (C2, C3); the L2/L3 path-param residuals landed 2026-09-09.
  **Satisfied.**
- **#111 / #114 — secrets hygiene and auditability (both closed).**
  Secrets-hygiene tranche complete (M2, M8, L1, L6, + a Tool-Descriptions
  billing warning). M3 (env stripping) reframed as won't-do — the mitigation is
  environment hygiene (keep secrets out of the ambient env), guidance not code.
  Auditability (M4)'s lean version — the always-on `resources/audit-ledger.jsonl`
  — shipped under **#229**; the hash-chained/tamper-evident full version
  remains deferred there. Heuristic redaction cannot prove arbitrary content
  secret-free. **#114 CLOSED on the hygiene win.**
- **#112 — PTY / shell injection (closed).** H1 and H2 resolved.
- **#113 — host-side IPC scoping.** C1 (the structural fix), C2, and H6 (CORS
  restricted to the shell origin) all landed; a same-user local process is the
  accepted residual. Remaining: per-command trust-boundary documentation in
  `docs/apis.md`. **Low.**
- **#118 — commit/push/issue-close gating (closed).** H5 resolved.
- **#119 — host-enforced authorization (retitled; absorbed #121).** H3 and
  L5 landed; the 2026-09-09 pass resolved every enumerable residual — M1
  moot (Rust guards, no interpreter), M5 confirmed at parity from
  `guard_policy.rs`, L4 verified in `CLAUDE_GUARD_MATCHERS`, and M7 (the
  folded #121 half) fixed. Remaining: the self-test diagnostic only.
  **Low.**
- **#120 — inflight/interrupt fail-closed (closed).** H4 and M9 resolved.
- **#121 — UI affordances must not be policy authority (closed, folded into
  #119).** `/__issue/close` removed (H5); `open_url` allowlisted (M6); M7
  (`/__issue/comment`) fixed 2026-09-09 with the H6-pattern Origin screen
  plus an audit-ledger record per posted comment. **Satisfied.**
