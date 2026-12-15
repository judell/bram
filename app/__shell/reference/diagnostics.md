# Bram reference: diagnostics

Seeded by Bram Setup as `.claude/bram-reference/diagnostics.md`. Read
the relevant section when a spinner sticks, something misbehaves, you
are designing a mechanism, or you are citing evidence.

`<state>/` below is Bram's state folder: `.bram/`.

Bram internals, for diagnosing Bram itself (source-repo docs, not
seeded):

- Route and file-shape reference for the inflight sentinel:
  https://github.com/judell/bram/blob/main/docs/apis.md (§11)
- Registered trace categories, subkinds and fields:
  https://github.com/judell/bram/blob/main/docs/trace-vocabulary.md

## Inflight sentinel failure modes

The Worklist spinner is keyed to `<state>/.inflight-claim.json`,
which host-side HTTP handlers write and clear. A stuck spinner is the
convention enforcing itself; there is no arbitrary live-session
timeout. Bram does have host-side completion detectors that can clear a
lingering claim without a cooperative agent tail call: Claude session
JSONL `stop_reason:"end_turn"`, Codex session JSONL `task_complete`, PTY
silence, and explicit cancellation paths. Most commonly:

- **Approved/drop stuck:** `mutate` was never called, or errored before
  the clear — or the turn ended with nothing to apply, where no `mutate`
  was ever correct to call. Recovery, in order: `POST /__worklist/end`
  with `{"ids": [...]}` naming the claimed ids (the route is not
  iterate-specific); or call `mutate` manually if the work really is on
  disk; or restart Bram (`cleanup_stale_inflight_claim` runs at startup),
  which is the heaviest option and ends any agent session running inside
  it.
- **Item-feedback (`iterate:`) stuck:** rare now that the host auto-detects the `iterate:`
  prefix and the turn-finished clearer fires for all sentinel kinds. If
  it does stick, host-side completion detectors clear it on the next
  normal turn end; `/__worklist/end` remains available as an explicit
  manual unwind. It returns `{"ok":true,"cleared":<bool>,"remaining":[...]}`
  — `cleared:false` with a non-empty `remaining` means the call resolved
  only part of a multi-id claim, not that it failed (see
  `worklist-mechanics.md` §Incremental claim and authorization
  retirement).
- **Premature clear:** silence alone is not authoritative. PTY silence
  can request a sentinel clear, but the host first checks the latest
  provider JSONL completion detector. If JSONL says the assistant turn
  is still non-final, the host logs
  `[agent-status] op=skip-sentinel-clear ... reason=jsonl-non-final` and
  leaves the sentinel intact. If a premature clear is suspected, inspect
  `[agent-status] op=skip-sentinel-clear`, `[jsonl-turn-end]`, and
  `[inflight-sentinel]` in `bram-trace.log`. Missing/unreadable JSONL
  falls back to the legacy silence-clear behavior.

The Status tab's Inflight Sentinel section includes a `Turn completion`
row. Use it first when diagnosing a stuck spinner: it reports the last
detector source, provider, skip/detect reason, timestamp, and whether
the observed completion happened after the active claim.

Do not conflate this with XMLUI component-local busy states. APICall
spinners/buttons are driven by the APICall component's `inProgress`
state and lifecycle handlers; Worklist spinners are driven by Bram's
host-managed inflight sentinel. XMLUI fixes to delayed APICall
`onSuccess` cleanup (such as xmlui-org/xmlui#3540) don't replace the host
turn-completion detector needed for approved/drop/iterate worklist
cycles, which are sent through `toTurn` and cleared through
`/__inflight` plus host lifecycle events.

## Log-first development

Agents default to writing and reading code, but the higher-value habit
is writing and reading logs. Runtime questions ("was the right message
sent at the right time? did the transition fire? did it render? how long
do this user's pauses actually run?") are answered by evidence, not
inspection.

These norms apply to the **project's own app** as much as to Bram. The
examples below are Bram's, because Bram's behavior arises from the
interplay of Rust, the parent shell, XMLUI, two agent CLIs, and
Markdown/Python-governed workflow. But the method is the same for a
React app, a Python service or a CLI: when behavior is uncertain, offer
to instrument before you fix. Add log lines, let the user run the app
normally, read the log, and decide from it. Say when you're proposing
instrumentation instead of a fix; for a plain change, just make it.

**The shape of a good log line.**

- **One event per line,** so a grep returns whole events.
- **A stable, greppable tag** (`[checkout]`, `stage=voice-window`), the
  same wherever the event is written.
- **Named fields** (JSON or `key=value`), not prose.
- **The values that decide the question:** counts, durations,
  thresholds, ids, and the input that led to a branch. Log both the
  branch taken and why.
- **Written where the user's normal run will produce it,** so the
  evidence gathers without a special test.

Live dictation in Bram's own history is the model. A per-window
`voicedS` settled the phantom "Thank you" question. A `pausesMs` list
on each recording turned the pause threshold from a guess into a
distribution. And counting requests since the server started confirmed
a suspected cause: the server wedged at 175 requests, close to the 177
that a full 64 KB log pipe predicts.

The norms:

- **The drill.** When behavior goes wrong — or a new mechanism is being
  designed — the first question is: does the trace already capture what
  happened? If no, add the instrumentation (as its own worklist item
  when scope warrants) and keep dogfooding until the problem recurs; the
  next occurrence should be self-diagnosing. If yes, use it before
  theorizing. A fix proposed without trace evidence should say so
  explicitly.
- **Observe-only first for behavior changes.** Mechanisms that will act
  on inferred conditions (auto-clears, auto-reveals, suppressors) ship
  first as trace lines only, with graduation criteria written into the
  worklist draft as falsifiable checks against the soak ("every would-X
  corresponds to a corroborated moment; zero fire during Y"). The design
  review is a grep.
- **Distinguish soak observers from tripwires — they graduate
  differently, and applying the wrong shape retires a working
  instrument.** A *soak observer* fires during normal operation, so a
  soak accumulates positive instances and the criteria above apply as
  written. A *tripwire* fires only when a rule is violated, and the rule
  usually exists precisely to prevent the condition — so correct
  operation reads zero indefinitely, and zero is **success, not absent
  evidence**. Its graduation question is not "did it fire" but "is the
  condition reachable, and would a fire be actionable?", settled by
  reasoning about the mechanism rather than by waiting. The
  inflight-claim collision instruments are the type case (a concept
  name, not a grep target: they emit under `[inflight-sentinel]` and
  `[auth-record]`).

  The trap: **a tripwire's zero and a dead instrument's zero are
  identical in a grep.** So a tripwire needs a *provenance* check in
  place of a soak — a deliberate violation in a test, or a review
  confirming the emit is wired and the path reachable. A third zero is
  possible: an instrument documented under a name it never emits, whose
  grep matches nothing while it fires correctly. A name that can't be
  grepped is a provenance check that silently fails.
- **Baselines are commits.** Perf work starts with an instrumentation
  commit that records the before, and the same trace line verifies the
  after. Numbers in commit messages come from the trace, not from
  estimates.
- **Logs cannot prove absence.** Event-shaped logging proves presence
  only: a missing line means "nothing flushed", not "nothing happened"
  (the `[pty-in]` small-read accumulator is the canonical trap). Any
  claim of the form "X never happens" requires an instrument that
  affirmatively records zeros with a denominator — per-turn gap
  distributions are the pattern.
- **Exhaust on-disk evidence before declaring anything unverifiable.**
  Before writing "can't test from here" / "needs separate
  investigation", enumerate what already exists: rotated
  `bram-traces/bram-trace-*.log` archives (days of history, not just the
  live log), `git log`/`git blame`, Inspector exports, persisted tool
  results.
- **Local absence is not disproof.** For a bug reported from another
  machine or user, "not in my repo/history/disk" is expected for
  machine-specific artifacts and proves nothing about the remote case.
  Verify the mechanism locally; frame the specifics as "can't be checked
  from here", never as discrediting the report.
- **Register new subkinds.** Every new trace op or subkind lands in
  Bram's trace vocabulary (link above) in the same change that
  introduces it, so the reading half keeps pace with the writing half.

## Debugging Bram itself

Three forensics surfaces, used together. The first two are raw
streams; the third is a dashboard that derives signals from them.

**`<state>/bram-traces/bram-trace.log`** — host-side rolling log of
HTTP routes, iframe events, and inflight-sentinel writes / clears.
**On by default**; switch it off per project through **Settings →
Traces**, and `BRAM_TRACE` in the environment overrides the project
setting either way. Grep it directly when enabled. PTY previews and
serialized iframe payloads use Bram's `loomweave-scanner`-backed
credential redactor before persistence; Bram adds narrow structural
expansion for complete PEM blocks and Authorization/assignment values.
Redaction is defense in depth, not a guarantee for arbitrary content. At
startup the prior active log is archived. A background pass sanitizes
and gzips raw archives older than `traces.archiveAfterDays` (default 14
days, configurable from 1–3650), removing each raw source only after its
`.log.gz` replacement has been fully written, synced, and atomically
installed. Compressed history is retained indefinitely with no byte
cap, so trace storage is intentionally unbounded. The active log is
never an archive candidate during its session. Best for plumbing: stuck
spinner, sentinel anomalies, route errors, agent-turn-end detection,
heartbeat drift, close-cycle verification (`grep "[issue-close-queue]
op=closed" <state>/bram-traces/bram-trace.log` — one line per issue
the host auto-closed once its commit reached the default branch. The
queue is checked on Push, on local ref changes, on the ~45 s issue
refresh and at startup, so a close can land with no Push at all, for
example when a PR merges on the forge. Absence around a known close
timestamp means the commit hadn't reached the default branch yet
(`op=awaiting-push` / `op=deferred-not-on-default` say which), or no
close was queued at the commit gate; see also
`op=retired-already-closed` and `op=closed-via-pr`).

**Inspector Export** — XMLUI runtime trace (events, state changes,
handler invocations) for Bram's own XMLUI UI, captured on demand. Best
for in-pane misbehavior: a button doesn't fire, a DataSource shows wrong
data, a state change doesn't propagate, a component renders wrong. Ask
the user to open the Inspector (magnifying-glass icon), reproduce, then
click **Export** — writes `~/Downloads/xs-trace-<timestamp>.json`.
Analyze with the xmlui MCP tools:

- **`xmlui_find_trace`** — locate the export by timestamp or content.
- **`xmlui_distill_trace`** — reduce to interactions / state changes /
  handler boundaries relevant to a specific question.

Don't read the raw JSON initially, it's huge; only grep as necessary.

**Status tab** — curated dashboard in the agent pane that surfaces
signals derived from `bram-trace.log` (rotated history included) and
from Inspector exports, alongside live process state. Sections include
Startup Run, Worklist, Inflight Sentinel, Hooks, Authorization, Latest
Tail And Fanout, and Guards/Staleness/Interrupts/Traces. Check the
Status tab first for a quick read on whether something looks off — then
drop down to `bram-trace.log` or an Inspector Export for the underlying
detail.

## Coordinating MCP demand with search

When the question is "which how-to is missing, weak, or wrong?" for an
MCP-served project (XMLUI is the live one), treat MCP analytics as a
**nomination source**, never as proof. The analytics log is global
across projects and outcome-blind: a search always returns something,
`result_count` does not measure usefulness, and clock proximity cannot
establish that a project transcript caused or followed a query.

Validate a nominated topic with the project's `GET /__search` index
across sessions, commits, issues, and worklist history. Look for what
happened after the search: a how-to read that resolved it, repeated
reformulation followed by component or source fallback, a workaround
committed, an issue filed, or a later conclusion that reversed the
first one. Then check the **current** `xmlui_list_howto` /
`xmlui_search_howto` corpus before calling anything a gap.

Classify the result instead of forcing every weak search into "missing
how-to": it may be a missing recipe, a discoverability problem, an
inaccurate reference page, an engine bug that needs a reproducer, a
contradiction, or an already-fixed gap. Operator test phrases and
unrelated global MCP activity are noise unless indexed project memory
independently corroborates them. File an upstream issue only when that
evidence chain survives the current-corpus check, and include the
followable search, session, commit, and documentation receipts.

Use `scripts/xmlui-howto-gap-miner.py` (in the Bram source repo) for a
repeatable first pass. It groups nearby `xmlui_search_howto` calls only
when at least two meaningful terms overlap, consolidates high-similarity
recurrences across dates, attaches only locally-near
component/example/source fallbacks, and nominates a compact query using
recurrence plus corpus-wide term rarity. It asks `GET /__search` for
downstream project evidence and reconciles the result against the
current how-to directory. Its classification is a review hint, not a
verdict; read the returned snippets and current-doc matches before
filing anything. Typical use from the Bram repo:

```
python3 scripts/xmlui-howto-gap-miner.py --since 2026-06-01 --top 20
python3 scripts/xmlui-howto-gap-miner.py --since 2026-06-01 --json
```

The tool deliberately does not score `result_count`, parse
provider-specific transcripts, or correlate frustration by clock time.
`--analytics`, `--howto-dir`, `--search-url`, and `--port-file` make each
input explicit; defaults target the local XMLUI analytics/cache,
`~/xmlui` how-tos, and this project's `.bram-port` in its state folder (`.bram/`, or `resources/` before 0.8.4).

## Citing evidence and the search-wins ledger

When an issue comment, ledger entry, or postmortem cites evidence, make
the references followable:

- **Commits**: link the full-SHA forge URL
  (`https://<forge>/<owner>/<repo>/commit/<full-sha>`), displayed as the
  short SHA — bare short SHAs in backticks do **not** autolink on
  GitHub. Resolve with `git rev-parse <short>` and confirm it is pushed:
  `git branch -r --contains <sha>` must list a branch before you link it.
  If it is still local, push first or cite only the short SHA in backticks,
  without a commit link. The forge-write guard checks full SHAs against
  local remote-tracking refs; any remote counts, so check that the linked
  repository actually contains the commit too. This is not a live remote
  check: refs can be stale, so `git fetch` and retry if you expect the commit
  to be pushed already. No remote-tracking refs, or a failed remote-ref
  probe, skips the guard's push check (judell/bram#391).
- **Issues**: bare `#N` autolinks; use it.
- **Local-only sources** (session transcripts, worklist-history
  records) have no web URL. Name them by path or key, and where a
  runnable query helps the reader, include the `/__search` query (`q` /
  `mode` / `types`) that finds them — a distinctive phrase in `phrase`
  mode pinpoints; broad AND queries only retrieve.

**The search-wins ledger.** Keep a ledger issue in the project that
collects receipts for the claim that agent + indexed project memory
changes the work (Bram's own is judell/bram#233, which defines the entry
format). Capture rule: record an entry **at the moment** a live question
is answered by the index and something materially changes (a plan
killed or redirected, prior art recovered, duplicate work prevented).
Routine lookups don't qualify; entries are never reconstructed later.
Ledgers are **project-local by design** — receipts carry project
specifics, so they belong in the project's own tracker. Sharing
standout entries upstream (to judell/bram#233) is a per-entry choice by
the project's humans, never an automatic behavior.

Worklist drafts follow the same rule: **plans cite inline in their
prose** (typed, followable refs — `code:path:line`, commit SHAs, issue
numbers, doc URLs, pinpointing `/__search` queries). Do not author
`<state>/worklist-citations/<id>.json` files; that plumbing is
dormant. For handing a user a runnable query from the pane, use Search
deep-linking: `navigate('/search', { queryParams: { q, mode, types } })`.

## Guards, retired hooks, and bundled skills

Bram internals, for diagnosing Bram itself.

The guards are Rust, compiled into Bram itself: the policy lives in
`src-tauri/src/guard_policy.rs` and the hook plumbing (dispatch, menu
POSTs, fail-closed fault handling, breadcrumbs) in
`src-tauri/src/guard.rs`. Hook registrations invoke `~/.bram/bram-guard`
(`bram-guard.exe` on Windows), a link Bram installs at startup and
re-ensures on a ticker, pointing at the dedicated `bram-guard` binary
built beside the app (GUI subsystem on Windows in every profile, so hook
spawns never flash a conhost). There are no script files to edit or
keep in sync — editing a guard is editing the Rust source, and
validating it is `cargo build` + relaunch, which refreshes the link's
target. Registration strings carry a bare `guard <hook>` subcommand; a
`--authority` token from the transition era is still accepted and
ignored.

The retired Python hook scripts (`.claude/hooks/claude-*.py` in managed
projects, `~/.bram/codex-*.py` user-globally) are deleted by Setup once
**no settings source** references them — project `settings.json`,
project `settings.local.json`, or the user-global
`~/.claude/settings.json` for the Claude pair, `~/.codex/config.toml`
for the Codex pair (the same reference-gated prune that covers the
older generic names). Bram never rewrites the global files: a stale
reference there holds the deletion back and is named in the Setup
result instead. A lingering script is surfaced by the Status tab's
"Retired Python hooks" rows.

In the Bram source repo, `app/shell/` holds shell-launch support only
(`claude-code-shellrc`, `claude-code-profile.ps1` configure the shell
that launches the agent CLI; `codex-startup-instructions.md` is startup
text injected into Codex sessions) — no hook adapters.
`app/provider-hooks/` is gone with the Python guards it held.

**Bram-bundled skills** follow a canonical/installed split:
`app/skills/<name>/SKILL.md` in the Bram source is canonical; Setup
seeds it into each managed project's `.claude/skills/<name>/SKILL.md`,
and `build.rs` syncs the source repo's own installed copy (`loose-ends`
is the first member; new Bram-blessed skills drop into `app/skills/` and
ride the same path). Ownership is marker-based: Setup refreshes only
files carrying the `<!-- bram-managed -->` marker line — a same-named
skill without it is user-owned, never clobbered, and reported as
skipped in the Setup result. Skill staleness is deliberately NOT part
of the needs-setup banner; refresh is best-effort at Setup time. This
is a Claude-only surface (Codex has no skills concept). Do not make
functional edits in an installed `.claude/skills/` copy of a bundled
skill; edit `app/skills/<name>/SKILL.md` in the Bram source.

## When a stretch ends: what it obviated

- **When a hard stretch ends**, ask what documentation would have
  short-circuited it and what feature would have obviated the
  workaround, and file each where it belongs. A workaround you land
  carries the issue number it's waiting on. Its retirement is its own
  worklist item (a reminder), except for a fix to XMLUI itself: the
  XMLUI team moves xmlui main, so the issue number in the code is
  enough.
- **When a stretch of related commits ends**, or one item restructures a
  mechanism the earlier ones fed, ask what the later work obviated. List
  the stretch's commits and sort each earlier piece: removed by the later
  work, narrowed by it, made removable by it, or still load-bearing.
  Measure before answering (what the added lines are made of: mechanism,
  tests, comments, moved code); don't estimate. Then propose the cleanup
  as its own small item at once, with the measurement in its draft,
  rather than leaving it to be noticed. (Bram, 2026-11-20: three subagent
  commits in one evening; the third retired parts of the first two and of
  a year-old compatibility layer, and nothing prompted the question until
  the user asked it.)

## Search-first: parameters and reading results

Bram indexes the project's history (Claude and Codex session
transcripts, commits with diffs, issues, worklist-history) in SQLite
FTS5, served at `GET /__search`. **The drill:** before diagnosing a
reported bug, proposing a worklist item, filing an issue, or asserting
a fact about the project's past, query it and cite what it returns; the
highest-value triggers are "has this recurred / been fixed?" and "have
we done X / did we decide Y".

- `q` defaults to **AND** across terms; double-quote it for an exact
  phrase. `mode=` overrides: `and`, `phrase`, `prefix`, `raw` (raw FTS5
  `OR` / `NEAR` / `NOT`); invalid syntax falls back to a phrase match.
- `types=` filters buckets (`session` / `commit` / `issue` /
  `worklist-history`); omit for all. `limit` defaults 50, clamps 1–500.
- For a hit's full content, `GET /__search/doc`. Compact read: `… | jq
  -r '.[] | "\(.type)\t\(.key)\t\(.snippet[0:140])"'`.
- **Codex and Antigravity (intent channel):** write a `search` intent
  (`{"q": "...", "limit"?: 50, "types"?: "...", "mode"?: "..."}`) for
  `GET /__search`, or a `search-doc` intent (`{"key": "..."}`) for
  `GET /__search/doc` (`worklist-mechanics.md` §Codex and Antigravity
  transport).

## Search-first: proactive triggers and caveats

**Proactive triggers.** Also search *before* acting whenever:

- the user asks to "search the project" in any phrasing — `/__search`
  leads, grep follows for current-tree state (the index covers history,
  not the working tree);
- you are about to reconstruct environment or infrastructure state —
  remote pod/VM setup, which corpora/indexes/models exist and where
  artifacts live, connection or proxy patterns;
- you are about to re-derive an operational recipe the project has
  plausibly run before — setup scripts, launch/detach patterns,
  copy-back flows.

The test: if you're groveling through the tree or asking the user for a
fact a prior session likely established, the query was overdue.

**Caveats.** FTS5 is keyword, not semantic: a miss means "nothing
matched those terms", not proof of absence. A **503** (`{"error":"search index not ready","reason":"holding|initial-scan",…}`)
means no index yet — never read it as absence of
history. Scope is the current project; new issues take ~30s to appear.
Commit diffs are indexed but bounded (long lines elided, 256 KB cap);
`git log -S` / `git grep` remain the precision tools.

## Evidence habits: on-disk evidence, remote reports, perf baselines

- **A fix proposed without log evidence should say so.**
- **Before writing "can't test from here" or "unverifiable"**, exhaust
  on-disk evidence: rotated trace archives, `git log` / `git blame`,
  Inspector exports, persisted tool results.
- **A bug reported from another machine or user:** "not in my repo or
  history" proves nothing about the remote case. Verify the mechanism
  locally; say what can't be checked from here, never discredit the
  report.
- **Perf work:** baselines are commits — record the before with the
  same trace line that will verify the after.

## When the deliverable is something a person sees

- **When the deliverable is something a person reads or sees** (a docs
  page, a pane surface, a rendered table), the person looks and you
  show: serve it, hand over the URL, and wait for their verdict. A
  passing test verifies behavior, not communication — don't
  render-check on their behalf. Specs, measurements and a liveness
  check are fine; judging how it looks is theirs. **When you
  delegate**, tell the subagent to report where to look, not to
  render-check.

