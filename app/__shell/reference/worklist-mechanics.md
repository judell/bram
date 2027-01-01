# Bram reference: worklist mechanics

Seeded by Bram Setup as `.claude/bram-reference/worklist-mechanics.md`.
The always-loaded conventions (`.claude/bram-conventions.md`) point
here when one of these situations arises. Everything here binds when
it applies; the core conventions stay authoritative for ordinary turns.

`<state>/` below is Bram's state folder: `.bram/`. Before 0.8.4 it was
`resources/`; that path in older transcripts and issues means `.bram/`.

## Opt-out plumbing

How the two direct-edit opt-outs ("just do it" and `skip-worklist:`)
are honored. The user-facing contract is identical for every agent.

**The iteration opt-outs in full.** *Correcting code you just wrote*: a
typo or off-by-one from your last turn is iteration, not a fresh request.
*Iterating on an uncommitted draft*: while you and the user bounce edits
on a file not yet committed, direct edits keep the loop tight; once the
draft is committed, fresh edits are change requests again. *Issue-only
forge work*: creating, editing, commenting on, closing or reopening an
issue with the forge CLI (`gh` on GitHub, `glab` on GitLab); if paired
with repo changes, those still go through the worklist.

`skip-worklist:` is in the same family as `approved:` / `drop:` /
`iterate:`, but it authorizes a direct edit rather than a lifecycle
transition; the PreToolUse hook allows the edits.

**A direct commit changes what an item has left.** When a direct commit
takes some of a file a begun item has also changed, the item's whole-file
diff against the new HEAD is simply what remains of its work. Nothing is
re-anchored; the item commits what is left, or Drop it if nothing is.

- **Claude, prose opt-out.** Claude's guard matches `_OPT_OUT_PATTERNS`
  against `transcript_path` on every `PreToolUse` and allows inline.
  Claude prose opt-outs have no host chokepoint on their allow path, so
  the guard POSTs a best-effort breadcrumb to `POST /__audit/direct-edit`
  right before allowing — one `direct-edit` audit-ledger record per
  opted-out turn, deduped host-side so the guard's per-tool-call firing
  doesn't produce duplicates.
- **Codex, prose opt-out.** Bram's host-side `toTurn` path matches the
  same phrase and writes a `direct-edit` record
  (`kind:"direct-edit"`, `paths:["*"]`, 1h TTL) to
  `<state>/.worklist-direct-edit.json` — the grant's own sidecar,
  separate from the single-slot `.worklist-authorization.json` that any
  gate click replaces. The single Codex `PreToolUse` hook reads it via
  `fresh_bypass()`. The same `toTurn` path records a `direct-edit` line
  in the audit ledger.
- **OpenCode, prose opt-out.** Same host-side record as Codex: OpenCode
  writes no transcript a guard could read the phrase from. Its guard
  (the `.opencode/plugins/bram.js` plugin, deciding through
  `bram-guard guard opencode-worklist`) reads the record through the
  same `fresh_bypass()` path. As with Codex, only a message sent through
  Bram is seen; words typed straight into OpenCode's own prompt are not.
- **Antigravity, prose opt-out.** Same host-side record again: agy's hook
  payload carries no transcript a guard could read. Its guard (Bram's
  `bram-worklist-guard` group in `.agents/hooks.json`, deciding through
  `bram-guard guard antigravity-worklist`) reads the record through
  `fresh_bypass()`. Only a message sent through Bram is seen.
- **`skip-worklist:` prefix (every agent).** When the host's `toTurn`
  write path sees the prefix it writes the same `direct-edit`
  record to `<state>/.worklist-direct-edit.json`, then forwards the
  entire turn text including the prefix. The PreToolUse hook allows the
  edits via the existing `fresh_bypass()` path.
- Both opt-out matchers (guard-side and host-side) read the item-
  feedback drafts as well as inline text. Claude's guard also reads the
  outbound-turn file a "Read and follow this Bram turn: @<state>/
  outbound-turns/<id>-turn.json" frame names, where a multi-line, long
  or image-carrying message's words live (#431); the host-side matcher
  sees the raw text before framing.

The **policy** is same-turn permission for the requested work, not
standing permission. The sidecar's **mechanical lifetime** is one hour;
the guard checks age and paths, not turn identity. It can therefore
remain usable after that turn. Do not interpret this as permission to
carry the user's opt-out into unrelated work. Neither an opt-out nor
a tool allow supplies an approved/drop lifecycle grant.

**Enforcement paused for Claude (experimental, #466).** The user can turn
on `worklist.enforcement: "paused"` in Settings. While it's on, Claude's
`SessionStart` and `UserPromptSubmit` hooks add a note saying so. The
user is managing the work directly: edit without proposing items, and
commit only when asked, with plain `git`. The guard turns coverage
denials into `enforcement-paused:` allows; its other checks still deny.
Codex, OpenCode and Antigravity stay enforced. Never turn the setting on
yourself: the switch is the user's, even though `.bram.json` is writable.

## Feedback payload details

Item feedback is a message sent with Worklist items selected; it arrives
as an `iterate:` turn.

- A feedback item is `{id, feedbackRef}`; `feedbackRef` names
  `<state>/feedback-drafts/<feedbackRef>.md`, the user's full-fidelity
  feedback text. Read that file directly: `toTurn`'s `\s+ → " "`
  collapse and the receiving TUI's bracketed-paste limits don't apply,
  because the text never rode the PTY paste channel.
- A ref is `<ms>-<itemId>` for one item. One message sent to several
  ticked items is **one** draft with a shared ref `<ms>-<a>+<b>+<c>`,
  carried by each item's entry; the host records it against every item
  it names (its feedback section, its history, its issue mirror). Read it
  once; answer it once.
- A selection too long for one file name arrives under two or three
  refs in the same turn, each naming some of the items and holding the
  **same text**. It is still one message: read one draft, answer once.
  A flag (§Flagging feedback that drifts from its item) covers only the
  items its ref names, so flag the first ref and say in your line that
  the message went to all of them.
- Inline `{id, feedback}` on a feedback item is the **degradation
  fallback only**, taken per item when its draft write failed so the
  iterate still lands rather than blocking the send. Its text rode the
  paste channel and is subject to the collapse above.
- Successful `/__worklist/mutate` advance/prune promotes matching drafts
  from `feedback-drafts/` to `feedback-history/`, so drafts don't
  accumulate. Each draft write emits a `[feedback-draft] op=write` trace
  line with `feedback_id` and byte count.
- `approved:` and `drop:` still use the inline `{id, feedback}` shape (their
  feedback is usually short).
- The host detects the `iterate:` prefix on the `toTurn` write path and
  sets the inflight sentinel; the same turn-finished detectors that
  clear `approved`/`drop` sentinels clear iterate's. There are no
  `/__iterate/begin` / `/__iterate/end` routes.

## The claim and the authorization

Authorization and execution are separate records:

- **Authorization is durable.** The record `mutate op:"advance"` and
  `worklist-commit` consume is unchanged, survives across turns, and
  retires incrementally by resolved ids. Forgetting a lifecycle call no
  longer strands anything: the item stays where it is, visible and
  actionable.
- **The claim is execution state.** The host writes it while a turn
  runs and retires it when the turn ends (`op=clear-at-turn-end`),
  re-establishing it at the next turn's start whenever an authorization
  is still live (`op=rearm-at-turn-start`) — so a multi-turn apply keeps
  every turn's work attributed, and the gate is locked exactly while
  something is running.

A click on other items no longer retires a grant whose work is declared:
the host parks that grant for the ids with declared work, and `mutate`,
`worklist-commit` and a `resolve` filtered to those ids honour it as
before. Declare the wait (or keep the subagent bound) and the grant
survives the user's next click; a grant with nothing declared is still
replaced by it.

**One started item per file.** Start, Start & commit and a plan's
`start` step are refused for an item whose `files` overlap (equal path,
or a directory covering a file) those of any started item still on the
board (`applied`, or `begunAtMs` set), and a single click starting items
that overlap each other starts none. Nothing is written when refused.
Commit or Drop the item in the way, or send the change to it as feedback.

On the ordinary apply path, `resolve` is unnecessary because the host
sets the claim at authorization time. If the installed provider instructions
require resolve, use that flow and capture its response. An approved
resolve consumes the whole record for future resolver reads; mutate
still validates the stored grant. Consumption and per-id retirement
are different operations (see below).

`worklist-commit` retires claims by the ids it resolves, whichever
authorization carried the click.

`POST /__worklist/end` is an **explicit early release** — use it to
unlock the board mid-turn when you know you're done holding it. It is
not an obligation. Both the method and the body are required: a `GET`
returns `POST only`, and an empty body returns
`{"error":"ids[] required"}`. It returns
`{"ok":true,"cleared":<bool>,"remaining":[...]}`; `cleared:false` with a
non-empty `remaining` means the call resolved only part of a multi-id
claim, not that it failed. A call that did fail answers `"ok":false` with
an `error`, and `remaining` names the ids still claimed.

## Declaring a wait on background work

The claim ends with your turn. If the item's work is still running in the
background when you end it, for example a long measurement, a build, or a
watch whose result the item still needs, the board would otherwise show
the item as stopped or ready to commit. The user may then commit half the
work. Before ending the turn, declare the wait:

```
{"ids":["<item id>"],"note":"what is running","untilMs":<expected end, epoch ms>}
```

POST it to `/__worklist/wait`, with the same transport as the other
worklist routes (Codex and Antigravity: `worklist-wait` intent,
§Codex and Antigravity transport).

- **What the user sees:** the gate reads "The agent is waiting on `x`
  (note), expected by …; Commit opens when the wait ends.", and Commit
  holds. The line doesn't assume a running task, so the note should say
  what the wait is for: "the compile on/off comparison", "a release build",
  or "your normal use with compilation off". Past `untilMs` the line says it's overdue
  and offers Drop or a message to you. The pane stops honoring a wait 30
  minutes past `untilMs`.
- **The wait keeps the grant alive.** An authorization normally lapses 30
  minutes after the click; a wait on the id holds it to `untilMs` plus
  those 30 minutes, so advance and commit still pass when the work lands.
  Give `untilMs`: it is capped at 24 hours after the declaration (the
  response says `capped: true` when it was clamped), and no run of
  redeclarations extends one click past 24 hours; after that the user
  clicks again.
- **The last bound child's return releases it.** While a child is bound to the
  item its grant stays alive, and when it hands back the host clears the
  wait for that item and starts the 30-minute window there, so Commit
  reopens without your call. Your own clear stays the ordinary path.
- **Name only the items the work is for.** A wait is tied to the ids you
  list and spreads nowhere else.
- **Clear it yourself when the work lands:** post `{"ids":[]}`. It also
  clears when the user Starts/Resumes (`approved:`) or Drops the item,
  when the item leaves the board, and at Bram's startup. Feedback
  (`iterate:`) doesn't clear it: a question about a waiting item is
  conversation, and the work is still running.
- **Delegated work.** A binding keeps the item locked. Codex and
  Antigravity parents must complete each assignment (§Returning Codex
  and Antigravity assignments). A wait cannot do that for you.

## Commit together

The gate commits whole files only. When a commit would take a file that
another started item also changes (membership credits that item with
lines in a requested path, whether or not it merely declares the path),
`worklist-commit` refuses with a 409 and names it:

> `<owner>` is also changing `<file>`. Commit them together, or Drop
> `<owner>` first.

Trace: `op=refuse-commit-together ids=… owners=… paths=… source=membership`.
The refusal releases the claim and commits nothing. There are two ways out:

- **Commit both together**, in one `worklist-commit` with both ids. Every
  changed line is accounted for by an id in that commit, so nothing is
  taken under the wrong name. The pane offers Commit on such an item only
  with its partner ticked, and says "Commits only together with X".
- **Drop the other item** (park its changes first if you want them back),
  then commit this one. A dropped item no longer owns lines.

Committing **one of N** is what can absorb a neighbour's work; the gate
refuses it rather than guess. Don't split a shared file by hand to get
around the refusal unless the user asks for separate commits.

**Commit-gate requirements.** On the apply-and-commit paths do **not**
`mutate op:"advance"`: make any remaining edits, then one
`worklist-commit { ids, message }` (one request when items land
together). The host verifies approved auth, requires
every requested id to be `applied` (relaxed to also accept `proposed`
only when the click's `commitToo` auth is set — the apply-and-commit
path, `allow_proposed`), stages only those items' files, refuses
unrelated staged files, commits, and prunes the requested items. Both
apply-and-commit triggers (the one-click **Start & commit** and the plain
**Commit** on a begun `proposed` item) are always available; the widening
is only in when the pane *offers* the button, not in what the host
accepts.

## Commit timeouts: never re-POST

`worklist-commit` is single-shot per authorization. A large commit takes as
long as `git` takes, and can run past a caller's tool timeout; a
blocked HTTP request looks identical to a wedged one. It is not wedged,
and the retry is the dangerous move: a timeout tells you nothing about
the route — it may still be staging, or it may have committed and
returned into a socket nobody was reading.

So when the call times out, **check `git log` first** and treat what you
find there as the answer. The route serializes against itself, so a
re-POST queues behind the in-flight commit rather than racing its `git`
invocations, and the authorization is consumed exactly once, so a second
request can't produce a second commit. It returns instead an error
naming the completed commit ("this commit ALREADY RAN … verify with git
log"); read that as success, not failure. Watch the phases in
`<state>/bram-traces/bram-trace.log` — `[worklist-commit] op=staging`,
`op=committing`, `op=committed` — to tell a long commit from a stuck one
without touching git state.

The Codex intent channel carries the same rule: **do not rewrite
`<state>/.worklist-intent.json` with a fresh nonce after a slow
commit.** That is the re-POST in another spelling. Read
`<state>/.worklist-result.json` and the git state first; a result
whose nonce matches your original request is still coming, and the
commit it describes may already exist.

## Claude transport: flag rationale and stale ports

The exact shapes (put the literal port from `<state>/.bram-port`, plain
decimal, where `61455` appears; read it once):

```
curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 \
  "http://127.0.0.1:61455/__worklist/resolve"
```

POST routes (`/__worklist/mutate`, `/__worklist/commit`) must keep this
exact shape or they prompt (literal `-X POST`; build the JSON body in a
separate Bash call, `jq … > /tmp/body.json`; apostrophes and quotes in
commit messages belong in that body-building step):

```
curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 -X POST \
  -H "Content-Type: application/json" --data @/tmp/body.json \
  "http://127.0.0.1:61455/__worklist/commit"
```

The literal port matches the `.claude/settings.json` allowlist and runs
without a prompt. `$BRAM_PORT` won't work — Claude Code's permission
matcher doesn't expand variables, so `$` breaks the match (see
https://code.claude.com/docs/en/permissions.md). The POST routes
(`worklist-mutate`, `worklist-commit`) have their own, narrow allowlist
entries. Why `-X POST` must be literal: the POST entries require it;
relying on `--data` to imply POST matches neither the POST entries nor
the GET entry (whose URL must follow `--retry-delay 1` with no flags
between). Why the curl must stand alone: a compound `cat <<EOF … && jq
… && curl …` makes the command string start with `cat`, so no `curl …`
prefix can match.

Flag rationale:

- `-4` + `127.0.0.1` (not `localhost`): Bram binds IPv4 only;
  `localhost` may try `::1` first and fail with `curl: (7)`.
- `-sS` (not `-s`): `-s` swallows `Failed to connect`, so a stale-port
  race surfaces as `(no output)` instead of `curl: (7)`.
- `--retry 3 --retry-delay 1` **retries 5xx responses, not just
  connection failures** — and can't be narrowed, because
  `--retry-connrefused` (which covers the stale-port race) is inert
  without `--retry N`, and curl has no flag for "retry connection errors
  but not server errors". So on any 5xx the transport re-POSTs three
  more times, beneath the agent, silently. Read *single-shot per
  authorization, never re-POST* as a rule for the AGENT, not a guarantee the
  transport upholds. Refusal-shaped failures return 4xx, which curl
  doesn't retry, so a 5xx from a Bram route is genuinely a server fault,
  and seeing one repeat four times is expected rather than a second bug.
  The one 5xx the retry is expected to clear is an `index.lock` collision
  (another git process, such as an editor, holding the index); the route now
  waits that out itself for about 2 s first, so you see the 500 only when the
  lock outlasts that. **Never delete `.git/index.lock` while a git process is
  running** (`pgrep -x git`): removing a live lock can corrupt the index. If
  none is running the lock is stale; tell the user before removing it.

**If the port keeps refusing** after fresh re-reads, treat it as a
stale-port / restarting-server diagnostic — don't continue without the
lifecycle call. Check the Status tab's **Port file** row, which
cross-checks the running process, `.bram-port`, and the
`.bram-port.json` sidecar (port + pid + project root + startup
timestamp + version). If `.bram-port` is missing entirely (agent launched outside
Bram's PTY shell), fall back to `lsof -nP -iTCP -sTCP:LISTEN | grep bram`.

**OpenCode** uses the same curl shapes; the flag rationale above holds
unchanged. It has no Bram allowlist: whether it asks before running a
shell command is OpenCode's own permission setting, and its shell runs
without a sandbox, so it needs no filesystem channel like Codex's. Its
instructions reach it through `.opencode/opencode.json`'s
`instructions` list, which Setup keeps pointing at this file's core,
`.claude/bram-conventions.md`.

**Antigravity** (`agy`) runs its terminal in a sandbox that blocks
loopback (`127.0.0.1`) by default, so it uses the filesystem
intent/result channel below just like Codex (writing
`<state>/.worklist-intent.json` directly with `write_file` also avoids
command-permission prompts). Its instructions arrive as always-on rules:
Setup cuts the core into `.agents/rules/bram-conventions-1.md` and
`-2.md`, each under agy's 24,000-byte rule limit, and rewrites them when
the core changes. Bram's `AGENTS.md` block, which agy also loads, points
to the same filesystem channel.

## Codex and Antigravity transport: filesystem intent/result files

Codex's `workspace-write` sandbox and Antigravity's terminal sandbox both
refuse loopback connections (Codex's `network_access = true` would grant
all outbound network; Antigravity blocks `127.0.0.1` by default). So
both drive Bram through two coordination dot-files. Both transports
dispatch through the same host-side handlers, so response kinds,
consume-on-read, the inflight sentinel, and the auth checks are
identical.

Antigravity's sandbox also refuses writes under `.git`, so a plain `git add`
or `git commit` fails with `Unable to create '.git/index.lock': Operation
not permitted`. That is the sandbox, not a fault in the repo. When the user
has asked you to commit directly, request to run that git command outside
the sandbox the first time, rather than failing once and retrying. Read the
message before acting: `Operation not permitted` is the sandbox, `File
exists` is another git process. Never delete the lock for either (see
§Claude transport: flag rationale and stale ports). A Worklist item's
commit still goes through the `worklist-commit` intent, never plain git.

1. **Write** `<state>/.worklist-intent.json`:

   ```json
   { "nonce": "<unique-per-request>", "route": "<route>", "body": { ... } }
   ```

   `route` is one of `worklist-resolve`, `worklist-mutate`,
   `worklist-commit`, `worklist-end`, `worklist-misaddressed`,
   `sessions-suggest`, `search`, `search-doc`, `worklist-will-commit`,
   `worklist-plan`, `worklist-wait` or `worklist-assignments`.
   - `worklist-assignments` — parent only, filesystem only. Use the literal
     commands in §Returning Codex and Antigravity assignments.
   - `worklist-resolve` — omit, or `{ "ids": [...] }` to filter.
   - `worklist-mutate` — `{ "op": "advance", "ids": [...], "status": "applied" }`
     or `{ "op": "prune", "ids": [...] }`.
   - `worklist-commit` — `{ "ids": [...], "message": "..." }`.
   - `worklist-end` — `{ "ids": [...] }`, explicit early claim release.
   - `worklist-misaddressed` — the flag bodies of `/__worklist/misaddressed`
     only: `{ "op": "flag", ... }`, `{ "op": "flag-chat", ... }` or
     `{ "op": "flag-item", ... }`, as in §Flagging feedback that drifts
     from its item and §Chat that should have been feedback. The resends
     and `dismiss` are the user's clicks and are refused here.
   - `sessions-suggest` — the body of `POST /__sessions/suggest`
     (`environment.md` §Suggest a fresh session, step 3).
   - `search` — `{ "q": "...", "limit"?: 50, "types"?: "...", "mode"?: "..." }`,
     equivalent to `GET /__search` (`diagnostics.md` §Search-first:
     parameters and reading results).
   - `search-doc` — `{ "key": "..." }`, equivalent to `GET /__search/doc`.
   - `worklist-will-commit` — `{ "ids": [...] }` (works for 1 or N ids),
     equivalent to `GET /__worklist/will-commit`.
   - `worklist-plan` — `{ "summary": "...", "steps": [...] }`,
     equivalent to `POST /__worklist/plan`.
   - `worklist-wait` — `{ "ids": [...], "note"?: "...", "untilMs"?: 0 }`,
     equivalent to `POST /__worklist/wait`.

   **From Codex or Antigravity, a refused loopback connection is the
   sandbox, not Bram.** `curl: (7) … Couldn't connect` in 0 ms (or a
   sandbox network error) means the sandbox blocked it; Bram is not down.
   Use the intent file for these routes, and don't tell the user Bram is
   unavailable.

   There is no `issue-close` route: closing is fully automatic on the
   user's next Push. The agent never writes a close intent.
   Direct Drop, clear-landed, and the retired iterate brackets
   also have no route in this dispatcher. Unknown routes fail.

2. **Read** `<state>/.worklist-result.json` for the record whose
   `nonce` matches (ignore stale results from prior requests):

   ```json
   { "nonce": "<echoed>", "ok": true,  "status": 200, "result": { ... }, "completedAtMs": 0 }
   { "nonce": "<echoed>", "ok": false, "status": 400, "error":  { ... }, "completedAtMs": 0 }
   ```

   `result` is byte-for-byte what the HTTP route would have returned.
   The host writes within watcher latency (a few ms) and then deletes
   the intent file; a brief read-retry covers the race. **Do not
   continue silently** on a missing result or `ok: false`. After a slow
   commit, never rewrite the intent with a fresh nonce (see *Commit
   timeouts*).

The PreToolUse guard exempts `.worklist-intent.json` from
worklist coverage — it's a coordination file, like the loopback curl is
for Claude. Trace each drain by grepping `[worklist-intent]` in
`<state>/bram-traces/bram-trace.log`.

## Incremental claim and authorization retirement

A claim can cover more than one id — starting several items that share no file
in one click writes one claim listing all of them. Resolving just
one of those ids is normal, not refused: `mutate op:"advance"`,
`op:"prune"`, and `worklist-commit` (which delegates a prune to the same
path) each retire exactly the ids they resolved and rewrite the claim
with whatever is left, tracing
`[inflight-sentinel] op=clear-shrink resolved=[...] remaining=[...]`.
The claim file disappears only once the last id resolves. Two disjoint
items started in one click can therefore be completed — applied,
committed, or dropped — in separate turns, each clearing its own slice
of the spinner. (Where the core conventions say a call "clears the
sentinel", that is the one-id case.)

An unconsumed authorization record retires by the same named subset. Until the
last id resolves it keeps `consumedAtMs` empty, removes the completed
ids and their embedded bodies, and traces
`[auth-record] op=consume-shrink resolved=[...] remaining=[...]`. Named-subset
retirement still serves sequential commits of one plural authorization. The original `issuedAtMs` and
interrupt flag remain unchanged: TTL still bounds the whole sequence,
and an interruption blocks publication while allowing reconciliation.
If an approved resolve has already consumed the whole record, the
retirement helper returns `AlreadyConsumed` rather than shrinking it.
Do not assume consumption is a universal replay barrier: route checks
and the current board state still matter.

This is distinct from `op=clear-partial`, which is still a refusal: the
blunt clears — turn-end detectors, cancel paths, startup cleanup, the
drop policy validator — can't name which ids they resolve, so they
require full coverage of the live claim and log `op=clear-partial` when
a request covers only part of it. That signals something colliding (a
second claimant overwrote or partly overlapped the live claim), not
ordinary progress — don't read `clear-partial` as "working as
intended" the way `clear-shrink` is. Only routes that resolve specific,
named ids may shrink.

## Delegating worklist items to subagents

Parallelize the *work*; serialize the *gates*.

- Subagents receive file paths and instructions only. They do **not**
  call `/__worklist/resolve`, `/__worklist/mutate`, or
  `worklist-commit`, nor any other route that changes the Worklist or
  posts to the user (end, plan, wait, misaddressed, drop, clear-landed,
  reorder, a session suggestion). Every such call stays in the
  orchestrator's own turn, after the subagents return. A subagent may
  search and ask what would commit.
- The reason is structural: the inflight sentinel holds one claim
  (writing a second overwrites the first), and authorization is one
  shared record. Per-id retirement supports serial completion of a
  batch, not independent concurrent claimants. An approved resolve
  consumes the whole record for later resolver reads. Keep lifecycle
  calls in the orchestrator so those effects stay coordinated.
- **Name the exact item ID in each brief.** Claude can narrow a binding
  using the description or brief. An ambiguous brief keeps the full set.
  OpenCode, Codex and Antigravity hold the full inherited batch.
- Before delegating in parallel, intersect the `files` lists of the
  candidate items. **Non-empty intersection → do not parallelize those
  two**; run them in sequence.
- Worktrees under `.claude/worktrees/<name>/` inherit the corresponding
  real-tree coverage: an item covering `app/x.js` also covers
  `.claude/worktrees/agent-a/app/x.js`. Don't add worktree-prefixed
  twins to an item's `files`; the guards strip that one prefix for
  coverage matching, including declared-directory coverage, while
  keeping the original path in traces and diagnostics.
- A worktree denial is still a denial. Report it to the orchestrator;
  never route around it through another tool or scripted write. A
  blocked worktree with zero changes is eligible for harness cleanup,
  so report promptly rather than waiting in place.
- **Delegate well-specified edits by default when available.** Well-specified
  means the draft names the files, the change at each site, and how to
  verify. Pick the cheaper model that fits: the smallest for mechanical
  edits, the middle tier for ordinary code. Say in one line that you're
  delegating; the user can say not to. Reading large files to make an
  edit stays in the main session's context for every later call; a
  subagent pays it in its own context and returns only a report.
- **Keep in the main thread:** design, debugging from evidence, draft
  and plan authorship, review of the subagent's diff, and every
  lifecycle call (advance, commit, prune). Don't delegate when the brief
  costs more than the edit (a single small change in a file already in
  context).
- **The brief carries the house rules.** The subagent sees only what you
  send: name the files it may touch, the verification commands, and the
  forbidden actions (lifecycle calls, git writes, killing processes).
- Attribution: `worklist.json` has no agent field, so a committable
  item's diff produced by several subagents carries no record of which
  one made which edit. If that matters, commit the items separately.
- **Hook-enforced on all four providers.** A lifecycle call from a delegated
  subagent is denied at `PreToolUse`
  (`decision=deny reason=subagent-lifecycle-call`) and never reaches the
  host, as is its write to `worklist.json` or a draft. The check keys on
  the payload's `agent_id`, populated only for subagent-originated tool
  calls. On Codex and Antigravity a write to `.worklist-intent.json` is a
  lifecycle call too, except one naming only `search`, `search-doc` or
  `worklist-will-commit`. Limit: a Codex child's MCP calls haven't been
  seen to carry `agent_id`, so they may pass unchecked. Enforcement
  claims need a *fire* behind them (a deliberate violation), not an
  inspection.
- **Wait for the work to finish.** Have each child confirm that all
  commands capable of editing the files have exited. Check the diff before
  advancing or committing. An interim report or a completed turn can leave
  background work running. Codex and Antigravity parents must also
  complete assignments as described below.
- **Automatic holds.** Claude and OpenCode with the current plugin can
  retain claimed items after the parent turn ends. Claude checks the
  child's background tasks on stop. OpenCode checks for running jobs
  owned by the child on each execution end and retains the hold on a read
  failure. Run Setup and restart OpenCode to refresh an older plugin.
  Commit, Drop and prune refuse bound IDs until the last holder releases
  them. Session teardown and Bram restart clear holds. The row's
  **Release** removes a hold without stopping the writer.
- **Start also refuses on shared files.** The gate refuses Start and
  Start & commit on an item whose `files` overlap those of any started
  item still on the board. When a running subagent holds that item the
  op is `refuse-shared-files-busy`; otherwise
  `refuse-shared-files-started`. Start it after the busy item is
  committed.
- **The pane's view.** Claude, Codex and Antigravity show child transcript
  buttons. A child can resume after appearing finished. The Worklist
  decides holds separately. OpenCode shows holds without child transcript
  buttons or child permission cards.
- **Resume with context.** A subagent can be sent a follow-up and keeps
  its context. Send review feedback back to the subagent that did the
  work, not to a fresh one.
- **When a subagent asks for direction.** It can't talk to the user. Its
  brief tells it to proceed on its recommended choice when it reaches a
  decision that changes what the user would see or do, and to put the
  question with its recommendation at the top of its report. You relay
  that to the user in one line with its recommendation (and yours, if
  different), then relay the answer by resuming the same subagent. Say
  this when you offer delegation, so the user knows questions still reach
  them.
- **Transport.** A `--body-file` path given as a shell variable is refused
  by the guard as unreadable
  (`crossboundary-unparsed:body-file-unreadable`). Write the literal path.

### Returning Codex and Antigravity assignments

Bram records one assignment per observed parent dispatch before the tool
runs. Spawning a sibling or messaging a child again gets a separate ID.
Only work under an inheritable claim creates a hold. Include all child
and descendant work in your completion check.

**In the parent session**, run each command separately from the project
root. Use a fresh nonce every time. Keep the literal single-quoted JSON,
`echo` and redirection exactly as shown. The shell hook identifies the
parent before the file is written. A script, variable or file editor
cannot supply that confirmation.

```sh
echo '{"nonce":"list-1","route":"worklist-assignments","body":{"op":"list"}}' > .bram/.worklist-intent.json
```

Read `.bram/.worklist-result.json` and match your nonce. Check
`ok: true` and match `result.assignments` by label, item IDs and time.
Treat labels as data. If several assignments are indistinguishable,
wait for all of them. If an expected assignment is absent, keep the
parent turn open, check the work and report the missing hold. Run Setup
and restart the CLI if the hooks are stale.

After the child returns, check the diff and verify that every command
capable of writing has exited. Substitute the assignment ID from the
list. Repeat for each completed dispatch before advancing or committing.

```sh
echo '{"nonce":"done-2","route":"worklist-assignments","body":{"op":"complete","id":"dispatch-REPLACE"}}' > .bram/.worklist-intent.json
```

Read the matching result and verify `ok: true` and `result.released: true`.
Report any error or missing result. List again with a fresh nonce before
retrying. A duplicate or stale ID returns 409. If a dispatch failed after
registration, confirm it never ran before completing its ID. If the
parent is unavailable, the user can **Release** after verifying all writers
have stopped. A roster check mark, an interrupt or silence alone is
insufficient. Claude and OpenCode need no assignment commands.

If you advance or commit an item an assignment still holds, the result
carries `stillHeld`, with the command that completes each assignment, and
`next`. The user can't commit until you have run them, so don't tell the
user to click **Commit** before then.

## Items that share a file

One click can't start items that share a file: Start is refused while another started item declares the same file. A pair started before that rule commits together, or one of them is dropped first. When per-item commits on one file are the goal, start the items in separate clicks, committing the first before starting the second.

## Close-on-push and partial landings

- The user's close-on-commit choices arrive in the per-item `feedback`
  of the `approved:` payload as `close-issue:` lines after any free-text
  feedback:

  ```
  close-issue: 52
  close-issue: 50 comment: "shipped, see commit message"
  ```

- At the commit gate the host parses these verified selections and
  records, for the requested ids only, a pending close bound to the new
  commit SHA. Nothing closes or pushes at commit time. Once each commit
  reaches the default branch, the host closes its issue with a
  `Closed by <commit-url>` comment (prefixed with the user's comment
  when given).
- **When the queue is checked.** A Push is the usual way a commit gets
  there, but it is not the only trigger, and a pending close does not
  wait for one. The queue is re-checked on the **Push** button
  (`trigger=button`), on any local ref change such as a fetch
  (`refs-watch`, debounced), on the background issue refresh about
  every 45 s (`issues-poll`, added for #329 because a merge made on the
  forge moves no local ref), and at startup. Until a commit qualifies,
  each check traces why: `op=awaiting-push` (not on origin yet),
  `op=deferred-not-on-default` (on origin, not yet merged to the
  default branch), or `op=deferred-unknown-default`.
- A record whose issue is already closed by other means retires quietly
  (`op=retired-already-closed`). On GitHub, a **merged PR** containing
  the bound commit completes the close (`op=closed-via-pr`,
  `Closed by <pr-url>`) even though a squashed SHA never lands on the
  default branch itself.
- There is no agent-reachable close route (`/__issue/close` was
  removed) and no `issue-close` intent. Don't resolve the SHA; don't
  tell the user to run a close step. After `worklist-commit` returns its
  `sha` you are done; no `close-issue:` lines means commit only. Closing never pushes, so closing one
  issue can never push others stacked behind it.
- The close-on-commit dialog shows one row per issue plus an optional
  close-comment textbox; "commit only" queues nothing. A residual
  `push-before-close:` toggle in the dialog is inert (the backend ignores
  it).
- `worklist-commit`'s success body carries `queuedCloses`
  (`{"ok":true,"sha":"…","queuedCloses":[16]}`; the Codex result file
  carries the same bytes). `closesIssues` is the *offer* that makes the
  gate render the tick and stays set even when the user unticks, so
  narrating from it reports intent as outcome.
- **`closesNotQueued`** (`[{issue, error}]`, usually absent) names an issue
  the user ticked that Bram couldn't queue: its queue file,
  `.worklist-issue-close.json`, is damaged. Say so, name the file so the
  user can repair or delete it, and say the issue stays open until someone
  closes it.
- **Partial landings.** The commit takes whole files, so the only thing it
  can leave out is a declared path git has never tracked (see *Untracked
  residue* below). The success body then carries `residualPaths: [{path,
  owner: "unowned", untracked: true}]` and `retained: [ids]` for the
  requested items, which the host does **not** prune: the row stays on
  the board, and the pane's Commit offer (a fresh gate click) is the
  resume channel. If `retained` is non-empty, say in one sentence which
  item still has changes and that it stays on the board, instead of
  announcing completion. Don't mention `residualPaths` owned by another
  item. Don't re-POST: the authorization is consumed and the claim released.
- **Skipped files.** A declared path that matches nothing on disk or in
  the index is skipped, not refused, so a commit that includes a
  deletion still goes through. A deletion already staged is still
  committed and isn't reported. The success body carries `skipped:
  [paths]` for the paths the commit left out. Say in one plain sentence
  which listed files weren't in the commit, and check whether that was
  intended. A vanished file is the case this exists for: in bram-studio
  (2026-11-15) a `.bram.json` that Bram had moved away was silently
  missing from a commit the agent reported as complete.
- **Lines taken that no item wrote.** A whole-file commit takes every
  line on its paths. When some of those lines belong to no item (chat-turn
  edits, edits between claim windows, a neighbour's lines on a file it
  doesn't declare), the success body carries `unownedTaken: [{path, added,
  removed}]`. The commit went through: this is a disclosure, not a refusal.
  Record it in the commit message (next bullet), so the history doesn't
  silently credit those lines to the item. In chat, say at most one
  clause ("it also included edits made outside any item in `f`"), or
  nothing.
- **Write the commit message from the prediction, not from memory.**
  Before posting `worklist-commit`, read the item's `willCommit` from
  `GET /__worklist`: it is the whole-file take on every declared path.
  If another begun item owns lines on one of them, the gate refuses the
  commit (see *Commit together*) and the row carries `commitDependsOn`. `willCommitUnowned`
  (`[{path, added, removed}]`) lists the lines no item wrote that a
  whole-file commit would take; say so in the message. An agent that
  wrote "the new file and the top hunk only" before a whole-file commit
  that also took a neighbour's unowned line (demo, 2026-10-06) is the
  case this prevents.
- **Committing several items at once: read the selection's prediction,
  not the rows.** Each item's `willCommit` assumes it commits alone. The
  gate looks at the whole request at once: two owners of one file,
  committed together, leave no outside owner, and the gate takes the file
  whole, including lines neither row counted. For a commit of more than one id, read
  `GET /__worklist/will-commit?ids=<id1>,<id2>` (Codex and Antigravity:
  `worklist-will-commit` intent with `{"ids": [...]}` — works for 1 or N ids,
  §Codex and Antigravity transport):
  - `mode: "whole-file"`: `added` / `removed` for the files taken whole,
    plus `unowned: [{path, added, removed}]`, the lines no item wrote that
    ride along (the success body's `unownedTaken` will name the same).
  - `entangledWith` present, with `ready: false`: another started item
    outside the selection also changes these files, and the gate will
    refuse; `entangledWith` names it. Tick it too, or Drop it.
  - `ready: false` with no `entangledWith`, or `stale: true`: membership
    isn't current yet; read again in a moment.

  Write the message from that answer. Summing the rows' `willCommit` is
  the mistake this prevents (Codex's review of issue-425-retire-replay:
  two rows of +1 −1 committed together as +3 −3).
- **Refusals that mean "try again".** `commit refused: Bram couldn't work
  out which lines belong to which item right now…` (membership had no
  answer) and `commit refused: <path> changed while the commit was being
  prepared…` (an edit landed between classification and staging; nothing
  was committed or left staged) are both safe to retry with a fresh
  **Commit** click. Say so; don't re-POST the consumed authorization.
- **Untracked residue (#419).** A `residualPaths` entry with
  `"untracked": true` means a new file the item declared did not land in
  the commit (it is still untracked). It always comes with
  `"owner":"unowned"` and the item in `retained`. Tell the user which
  files were left out and that the row is still on the board. This check
  runs after every commit. **Here the Commit offer is not yet a working
  resume channel:** while another begun item is still credited with lines
  in one of the item's files, a second Commit is refused (see *Commit
  together*). Say so rather than sending the user to click Commit, and ask
  how they want the left-out files landed (a direct commit of exactly those
  files, at the user's direction, is what has worked). Tracked on
  judell/bram#419.
- **`[bram: …]` notes** are host-written, not the user's, e.g. `[bram: the queued close
  of #21 (commit 94f7666) was withdrawn … it will NOT fire on Push, and
  #21 stays open]`. They report a state change you couldn't observe and
  correct what you said earlier: take it as fact, drop the old claim, say
  so briefly if it changes something you told the user; don't treat it as
  a request. They ride only plain message turns, never
  `approved:` / `drop:` / `iterate:` / `skip-worklist:` turns, so they may
  lag a turn or two.

## Pushing: grace window and auto-rebase

- **Post-commit push grace.** For 10 minutes after a gate commit both
  guards allow `git push` (only), so "commit this, then push" works on an
  emptied board. Push within it only when the user asked for a push
  along with their click; outside it, the Push path is the user's (the **Push** button
  in the Commits tab).
- **Push auto-rebases.** The Push button fetches and rebases on
  `origin/<branch>` on non-fast-forward. Don't `git pull --rebase`
  yourself; intervene only when it reports rebase conflicts (then a
  manual rebase, resolve, push).
- **Notice sibling commits that should be squashed**, and flag it before
  push. Two consecutive unpushed commits that are one feature: ask
  "`<sha1>` and `<sha2>` are two halves of the same feature — want to squash
  them?" If yes and both are unpushed: `git reset --soft HEAD~2` then
  `git commit -F <new-msg>`; verify with `git log --oneline -3` and
  `git log --oneline @{u}..HEAD`. Never squash pushed commits without
  explicit force-push consent, and never squash a commit the Worklist
  recorded: rewriting it orphans its history link (see "Don't rewrite a
  commit the worklist history has recorded" in the core conventions).

## Recommending next steps

When you recommend Drop, Commit or Start steps on named items ("Drop `a` and
`b`, then Commit `c`"), also post them as a plan, so the user can run all of
them with one click instead of ticking rows button by button (#413):

```
{"summary": "why, in a sentence", "steps": [
  {"verb": "drop", "ids": ["a", "b"]},
  {"verb": "commit", "ids": ["c"]}
]}
```

POST it to `/__worklist/plan`, with the same transport as the other worklist
routes (Codex and Antigravity: `worklist-plan` intent, §Codex and Antigravity
transport).

- **The host checks it and refuses, naming the id,** if an id isn't on the
  board, a commit id hasn't started (nothing to commit), or an id is named
  in more than one step.
- **The host checks that you posted one.** When a turn answering "What's my
  next move? (a, b, ...)" for two or more items ends with no plan posted
  for those items, the host sends one follow-up turn asking for a plan, or
  one line on why none applies. It is sent once per question.
- **The pane shows it above the gate row** as "Recommended: Drop a, b ·
  Commit c", with **Do recommended** and a dismiss ×. It's shown only while
  two or more items are ticked, every item the plan names is among them, and
  the board is unchanged since you posted it: any board change (a prune, an
  advance, a reorder) makes it stale, and it disappears. Post again if it
  still applies.
- **Post a plan only for the selection the user asked about** (the ids in a
  "What's my next move? (...)" turn). For a single item, or an item the user
  hasn't ticked, post no plan; name the button in chat ("tick `x` and click
  **Start**"). A plan the pane hides leaves "Do recommended" pointing at
  nothing: in `~/xmlui` on 2026-11-15, an agent posted a one-step plan for a
  freshly added, unticked item and told the user to click **Do recommended**,
  which never appeared.
- **The plan grants nothing.** **Do recommended** runs the gate buttons' own
  paths for exactly those ids. Drops happen at once, host-direct, like a
  feedback-less **Drop**. Commits arrive as an ordinary `approved:` commit
  turn, like **Commit**, which you handle as usual.
- **Say it in chat too.** The plan is the button's data; your message is the
  reasoning. Don't post a plan the user hasn't seen described.
- An empty `steps` list clears the plan. Push, PRs and other non-board steps
  don't belong in it.

**When the next move names an item blocked by edits made outside any item**
(the Commit tooltip reads "Edits made outside any item in `f` are in the way",
#478), recommend in this order, in plain words:

1. If the begun item sharing the file already has its work committed (its
   commits show in `git log`, or its row reads "Looks already committed"),
   recommend **Drop** on that item first. The lines it is credited with may
   really be this item's work (#495). Then this item's Commit takes its
   files whole.
2. If another begun item shares any file with this item, commit that item
   first, then this one. The commit then takes this item's files whole,
   including those outside edits, disclosed in the "Also includes other
   edits" ⓘ.
3. Otherwise, offer to put the outside edits under this item or a new one, or to
   revert or stash them.

Don't say "unowned" or "entangled" to the user.

**Recommending Start.** A `{"verb": "start", "ids": [...]}` step starts
items that haven't begun, so "Commit `a`, then Start `b`" is one click:

```
{"summary": "why, in a sentence", "why": "the reasoning, Markdown", "steps": [
  {"verb": "commit", "ids": ["a"]},
  {"verb": "start", "ids": ["b"]}
]}
```

- **One authorization, one turn.** **Do recommended** sends the commits and starts
  as a single `approved:` turn, each item with its own gate (`to commit`,
  `to apply`). Handle it in order: `worklist-commit` the commit items first,
  then make the started items' edits and `mutate op:"advance"` them. The
  commit retires only its own ids (§Incremental claim and authorization
  retirement), so the started items' authorization survives it.
- **The host refuses**, naming the id:
  - a start on an item that has already begun (post a `resume` step instead);
  - a start beside a commit of an item that isn't `applied`. That commit
    needs apply-and-commit consent, which is per authorization, so the started
    item would share it. Post that commit alone, then the start.
  - a start beside a `feedback` step: each starts an agent turn.

**A start step may wait: `{"verb": "start", "ids": ["b"], "after": ["a"]}`.**
The one click approves it too: the host starts `b` when `a` has been
committed, as an `approved:` turn you handle like any Start, and a Drop of
`a` cancels it. Each `after` id must be begun already or started by an
earlier step of the same plan, and two starts that share a file need an
`after` between them. **Post a phased plan only when the user asks for a
parallel or phased run**, or when you are offering a parallel start whose
items have one forced share (below); otherwise recommend one phase and let
the user click the next. Don't ask the user to click each phase of a plan
they approved.

**Recommending a parallel start.** A parallel run is a plan of items under
one click (`docs/decisions/2026-12-10-plans-are-items-under-one-grant.md`). The agent offers it; the user shouldn't have to
ask twice for it (Jon, 2026-12-14, after `~/bram-studio` proposed three
items with two sharing a file, was told "Start one, Commit it, then Start
the other", had to send "give me optimal parallelization", and then got
"tick all three and click Start" with no plan behind it).

- **Shape items for a parallel start.** When one stretch of work becomes
  two or more items, make their `files` disjoint where the work allows: a
  part gets its own file or page; a shared artifact learns to tolerate the
  other parts (bram-studio's precompiled bundle checks its source's hash
  and compiles the source when they differ, so the other items could change
  their programs without touching `dist/`); a helper every part needs
  becomes its own item that goes first. Say in chat what kept them apart.
  When a share is forced, name the file and why, and put the two in one
  batch. This holds whichever agent you are: the files rule is the host's.
- **Offer the start as a plan.** After proposing two or more items that
  share no files, post one `start` step naming all of them, with `why`
  carrying the batches and the delegation as "Look for delegation" (below)
  prescribes. Say in chat: tick them all; the gate bar then reads
  "Recommended: Start a, b, c", and **Do recommended** starts them in one
  click, one subagent each. One step with no `after` is not a phased plan.
  A forced share becomes one `after` between that pair in the same plan,
  and the chat says which pair waits and why: the one case where a phased
  plan is posted unasked, because the user is shown the shape of the run
  before clicking.
- **Reshape on request, as a feedback step.** When items already on the
  board overlap and the user asks "What's my next move?", offer the
  reshaping as a `feedback` step on those items, in its own plan since a
  feedback step can't sit beside a start:

  ```
  {"summary": "a, b share app/x.js; reshaped, they start together", "steps": [
    {"verb": "feedback", "ids": ["a", "b"], "text": "Reshape these so they share no files and can start together."}
  ]}
  ```

  **Do recommended** sends it as the user's feedback. Reshape, say what
  changed, then post the start plan.
- **The gate bar makes the same offer itself.** When two or more ticked,
  unstarted proposals declare the same file, it shows "Recommended:
  Restructure for parallel execution". **Ask to restructure** there sends one
  `iterate:` message to exactly those items, naming each shared file and
  the items that declare it. When it arrives:
  - Work out, per shared file, whether the items really depend on each
    other there. Remove the overlap where that is worthwhile; keep each
    item's intent and its own commit.
  - **Never drop a file from `files` that the item will edit.** That hides
    the conflict instead of removing it.
  - Edit drafts and `files` only: the message starts nothing.
  - Say what changed, then post the start plan for those items: one `start`
    step for the independent ones, and an `after` only where a share is
    necessary, with the reason in `why`. If nothing is worth reshaping, say
    so and post the phased plan as it stands.
- **An item added by the restructure is ticked by the user.** If the plan
  names one, the plan stays hidden and the bar shows "The plan also needs
  `id`" with **Tick it** (**Tick them** for several) in place of the offer.
  Nothing is ticked without the click; unticking an item the request had
  hides both. A sent or dismissed offer stays away after a pane reload.
- **Every provider makes the offer.** Claude, Codex, Antigravity and
  OpenCode can all delegate. If this session lacks subagent tools, post
  the plan anyway and say the parts will run in order. Describe only the
  controls the provider supports (§Delegating worklist items to subagents).
- **The line shows only once the items are ticked** (§"The plan line shows
  only while two or more items are ticked"), so fresh proposals need a tick
  first; the chat says so. A plan whose items the user never ticks is simply
  never shown; don't repost it.

**Recommending Resume.** A `{"verb": "resume", "ids": [...]}` step resumes
items that have begun but aren't `applied`, which is what the row's **Resume**
button does. The line reads "Resume a, b". **Do recommended** sends them in the
same `approved:` turn as any starts, each with `gate: "to apply"`, and you
handle them as resumed work: make the remaining edits, then
`mutate op:"advance"`. A resume follows a start's rules: it can sit beside
commits of `applied` items and beside starts, but not beside a commit of
unapplied work or a `feedback` step. The host refuses a resume on an item
that hasn't begun (use `start`) or is `applied` (use `commit`), and a start
on begun work (use `resume`).

**The plan line shows only while two or more items are ticked.** A sequence
only matters for a multi-item selection, so a plan posted while one item (or
none) is ticked waits, unseen, until two are. Don't post a plan for a single
item; say the one click in chat.

**Explain the plan in `why`: why this order and not another.** Markdown,
briefly. For each ordering choice, say what would go wrong the other way:
which commits would get mixed together, which commit would be refused, which
work would be wasted. **Where the order doesn't matter, say so, and say which you'll
do** ("the start can go first or last. We'll do it last."). Don't recite the steps, what each item is, or that work
is done: the line already shows the steps, and "A comes first because A is
done" explains nothing (Jon, 2026-11-08: "You tautologically recite the
sequence, but you don't say why things are in that order. If it doesn't
matter, then we say that it doesn't matter."). The gate bar's **Why?**
button opens it in a modal, so the reasoning stays on the board after the
chat scrolls away. Without it, **Why?** shows `summary`.

**"What's my next move? (a, b, …)"** is what the gate bar's **What's my next
move?** button sends, as chat, when two or more items are ticked (or one
stuck item; see below); the
parentheses name them. Answer with the order for those items, then post it
as a plan with a `why`. Order by what the board shows:

- commit a committable item before starting one whose `files` overlap it
  (they share a file, so the second can't start until the first is committed);
- finish begun work before starting proposed work;
- recommend Drop for an item that turned out to need nothing.

**One item ticked.** The **What's my next move?** button shows only when
two or more items are ticked. A single item that shares a file with
another started item reads "Commits only together with X" on its row
(`commitDependsOn`): the move is to commit them together, or Drop the
other. Keep engine words out of the answer: not "interval" or
"membership". Say what the user will see change.

**Look for delegation.** When two or more ticked items can be worked at once,
say so in the answer and in the plan's `why`. Both lead with the batches as
a numbered list, one line each, and say plainly that you'll hand each batch
to its own subagent. The `why` is what **Why?** shows after the chat has
scrolled away, so it carries the list too, not only the reasons:

```
I'll hand each batch to its own subagent:
1. price-shows-two-decimals, then date-uses-iso-format (both app/format.js)
2. header-adds-cart-link
```

Then:

- when there is more than one batch, why they're grouped this way: items
  that share a file go in the same batch, done one after another by that
  batch's subagent, and different batches share no file, so they run at once;
- which independent items start together and which wait for an earlier
  commit because they share a file;
- how to follow each child in the pane on Claude, Codex and Antigravity,
  or how to see the Worklist hold on OpenCode;
- that delegating leaves the main thread free for continued work and
  conversation;
- that when a subagent asks for direction, you relay the question to the user
  with a recommendation (§Delegating worklist items to subagents).

When the session cannot delegate, give the same batches and explain
which steps will run in sequence.

A step a plan can't hold (Start & commit, Push) goes in the chat
answer as a click to make.

**Recommending feedback.** When you'd tell the user to tick an item and send
it some text as feedback ("tick `x` and send: name your prerequisites"),
post a `feedback` step instead of asking them to copy your words into the
message box:

```
{"summary": "why, in a sentence", "steps": [
  {"verb": "feedback", "ids": ["x"], "text": "the feedback, as the user would send it"}
]}
```

- The pane shows "Recommended: Send feedback to x", with the full text in the
  tooltip. **Do recommended** sends it exactly as the message box would with
  those rows ticked: it arrives as an ordinary `iterate:` turn with a
  feedback draft, which you handle as usual.
- `text` is required. A plan can include drops and feedback, but not
  feedback and commit, since both start agent turns; the host refuses that
  mix, so post them as separate plans.
- Say in chat what the feedback will send. It goes into the item's history as
  the user's feedback, so write it as something they'd put their name to.

## Rows committed outside the Worklist

When work lands through a plain `git commit` (typed in chat, or from a
terminal), its row reads "Committed outside the Worklist in `<sha>`" with
plan coverage ("N of M planned files"), and the pane offers **Clear it** /
**Clear them**. Bram can check files, not whether the item's intent is done,
so the row says it can't tell whether the work is finished.

If the user asks you to clear such rows, POST `/__worklist/clear-landed`
with `{"ids": [...], "via": "agent"}`. The host clears only rows it verifies
as landed: files clean against `HEAD`, and a commit **not made by the
Worklist itself** touched them since the item began. A row that was **never
started** (its work was done in a "just do it" turn) counts from when the row
first appeared on the board instead, and only if the landing commit's message
**names the item id**. Never-started rows such as proposals and reminders
often list busy files, so without the id an unrelated commit could look like
their landing. A merge commit counts as landing a started row when its message names
the item id and it changed at least one of the item's files compared with
either parent. It lists any others as refused. Rows it refuses still need the user's Drop. Cleared rows are
recorded in history under *Items cleared*, linked to the landing commit.

**When you commit an item's work yourself outside the gate** (a "just do
it" or `skip-worklist:` turn, or a recovery commit after a refusal or a
partial landing), **put the item id in the commit message**, then clear the
rows you landed with `clear-landed` in the **same turn**, without being
asked. A row you never started clears only if the commit names it. The user's go-ahead for the commit
covers it, and the host verifies each row, so nothing on disk can be lost.
Report any refused ids and leave them for the user's Drop. **Never use
`mutate op:"prune"` for this:** it needs the authorization only a Drop click
creates, so it fails (`authorization expired`, `id not in auth`), and the
rows sit on the board (#413).

## Routing edits to the right item

Lines written in a turn addressed to items (`iterate:` or `approved:`) are
credited to those items. A change that belongs in another item's files is
then committed under the wrong id, or left behind as a residual path when the
right item commits.

- **Before editing**, check that the target is in the addressed items'
  `files`. If it isn't, say so and route it: add the file to this item's
  `files` if it truly belongs there, or move the work to the item that owns
  the file (ask the user to send the feedback on that row, or propose one).
- **The guard tells you after the fact.** After an Edit / Write (Claude) or
  `apply_patch` (Codex) to a file the addressed items don't declare, you
  receive "Bram: `<path>` isn't in the files of the item(s) this turn is
  addressed to (…)". Treat it as a stop-and-route signal, not noise.
- **Use the file tools for tracked files.** The guards can see an Edit /
  Write target and check it; a `python3` or `sed` write is invisible to
  them. Shell writes are fine for scratch files and generated output.

## Edits made in chat turns

An unrelated chat turn with no execution claim credits its edits to no
item, even when a begun item declares the file. A still-live authorization can
rearm a claim on a later turn of the same authorized work; that is a
continuation, not new authority inferred from chat. Addressed feedback
also establishes the item's claim.

**Marking an item applied ends its claim, too.** Finish every edit and
check that might require a correction before advancing. Further edits
need an authorized continuation with a claim, normally feedback on the
item. Apply-and-commit turns have no intermediate advance.

Unowned lines can ride with a later whole-file commit, disclosed as
`unownedTaken`; a commit never takes another started item's lines (the gate
refuses; see Commit together). Neither outcome makes unrelated chat edits
belong to the item. Inspect what the gate will commit, and say in plain
words if an item stays on the board.

With the user's explicit go-ahead for an outside-gate recovery commit,
clear the landed rows using the verified cleanup path described above.
A refusal alone does not authorize a plain-git workaround. Do not reset
and reconstruct another item's edits to force a commit through.

Historical receipts: judell/bram#273 (comments 5885260506 and 5897031890)
and `landed-detector-needs-item-work` (2026-09-29): a correction written
after advance was left behind by `45c5239` and recovered as `332bd7f`.
Those cases explain the claim discipline; their old replay-era refusal
messages and batch-Clear UI are not the current implementation.

## Enforcement and security contract

The structured `approved:` / `drop:` line is not authority by itself.
The pane asks the host to record clicked ids in
`<state>/.worklist-authorization.json` with kind `approved` / `drop`.
Resolve delivers the recorded item bodies. The ordinary agent
advance/prune channel is mutate:

- `advance` requires an `approved` auth record covering every id.
- `prune` requires `drop`, except the post-commit prune path accepts
  `approved` for applied ids, or with `commitToo` for apply-and-commit.
  This status check does not itself prove a commit occurred. Let the
  commit route handle its own pruning; do not prune ahead of it.
- `worklist-commit` independently checks `approved`, ids and publish
  freshness. A separate Commit click is policy unless Start & commit
  was authorized. The stored kind does not distinguish apply-only
  from commit-only authorization; that limitation does not expand consent.

Same-turn `resolve → edit files → mutate` is valid. Approved resolve
sets `consumedAtMs`; Drop resolve does not. Mutate and commit do not
use that stamp as a blanket denial: they check the stored kind, ids,
and freshness. Expiry is 30 minutes from issuance. An interrupt marked
on the record blocks commit/publication but allows advance/prune
reconciliation within that TTL. Already-consumed records are skipped
by the interrupt invalidator, so consumption is not comprehensive
revocation. A failed lifecycle request must be surfaced, not worked
around.

There is **no authorization content-hash verification**. The `version`
integer on `worklist.json` guards file-write races; it does not verify
human consent. Authorization is single-slot (a new click replaces it),
while direct-edit grants have their own sidecar. Neither file is an
OS-isolated or tamper-proof capability.

**Exceptions and limits:**

- `clear-landed` is deliberate host-verified cleanup without a Drop
  grant; see Rows committed outside the Worklist. It is not a general
  way to abandon an item or uncommitted work.
- Feedback-less pane Drop uses a host-direct HTTP route that records
  its own grant. The handler assumes the caller is the pane; it does
  not independently establish a human click. Agents must not use this
  exposure to bypass the Drop decision.
- A posted recommendation is not authorization. Do recommended is the
  user's click using existing action paths. Phrase-based dropping of
  recommended items (#446) is not implemented at this baseline.
- Both providers use Rust PreToolUse guards. File coverage can exist
  for an unapproved proposal; some stronger checks emit `would-deny`
  observations without blocking. Bash coverage is coarser than
  file-aware coverage. A tool allow never overrides the authorization rule.
- The watcher checks unauthorized prunes, and guards reject direct
  lifecycle changes and inline draft prose. These are defense in
  depth, not isolation from arbitrary same-user code. Browser CORS
  restrictions do not prevent a local process reaching loopback.

Hook denials and reverts are the convention enforcing itself, not bugs to
work around. Don't ask before editing the worklist or calling mutate for
started work: adding items, refining prose and already-authorized
transitions need no confirmation; save back-and-forth for design decisions.
Continue to use the prescribed Start/Commit flow despite these limits.

## Signature deny reasons

Every agent's guard checks the forge-artifact signature on `PreToolUse`
and **denies** rather than warns. Each fails open only when no inspectable
prose body exists (`--body-file -` or a metadata-only command with no
body flag). Coverage includes issue/PR/MR prose writes, GitHub gists,
GitLab snippets, and inspectable `gh api` comment/gist writes.
Recognized file-backed writes whose named file can't be read are
denied. The guards require a signature on every new inspectable
artifact, in the expander form (a `<details>` block whose `<summary>` is
`<owner>'s <Agent> speaking from <locator>`, with `Bram`, `Model`,
`Subagent`, `OS` and `Machine` bullets, plus optional `Commit`, `Item`
and `Agent CLI`) or the older one-line form. It
sits first in the body or under an opener of at most 600 characters.
The version is parsed when present and otherwise optional for now.

Writing the body file in the same command as the post defeats the
check (the file doesn't exist yet when the guard looks), and a heredoc
redirect in the same command is another write pattern, which also
disqualifies the issue-only worklist exemption. Deny reasons:

- `crossboundary-unparsed:body-file-unreadable` — the named body file
  couldn't be read; the write is denied (never silently bypassed) and
  the message names the path that failed to open. Quoted paths and, on
  Windows, MSYS `/c/...` spellings are accepted.
- `crossboundary-unsigned` — the body was read and lacks a signature, or
  its locator isn't this checkout's origin. The deny shows the expander
  template.
- `crossboundary-stale-version:<signed>` — the body IS signed, but its
  version (the `Bram:` bullet, `v` prefix optional) names a build other than the running instance's (the
  `version` recorded in `.bram-port.json`, falling back to the guard's
  own build when none is recorded). The deny names both versions. The value
  usually came from context (the `@`-imported conventions marker or
  memory) rather than the live instance, so it can be older or newer
  than the instance; sign with the version the deny states, which
  `.bram/.bram-port.json` holds. A signature with **no** version is still
  allowed.
- `long-forge-body-unfolded` — a long body (over 30 non-blank lines or
  2,500 characters, measured with the signature block removed) with no
  other `<details>` fold. The signature's own expander doesn't count as
  the fold.
- `forge-line-too-complex` — the forge write sits on a line with too many
  nested or chained commands to check: about 65 `$(…)` inside each other,
  or about 200 commands joined by `&&`. A signed post is refused there
  too. Run the forge write as a command of its own.
- `forge-sha-unresolved:<sha>` — a full 40-hex SHA in the body, or the
  signature's optional `Commit:` bullet (`+dirty` stripped), doesn't
  resolve in this repository. Fails open if git can't run.
- `no-session-url` — a direct `git commit` or forge write whose command
  text or readable message/body file carries a session URL or
  `Claude-Session:` trailer. Greps and trace reads that mention the URL
  are untouched; only publishing-shaped commands are screened.
- A forge write whose body contains a full 40-hex SHA that doesn't
  resolve locally is denied (catches fabricated hashes and
  rebase-orphaned citations alike).

Signature field meanings, for readers: the version answers "which
build?"; subagent and model give evidential standing (an orchestrator
held the design discussion, a subagent saw only its brief) and
attribution; `OS` and `Machine` distinguish sessions of the same owner's
same agent across machines. The hostname also makes the signature
machine-readable provenance: Alerts classifies a same-account
comment by it — unsigned means the human typed it, this host's name
means this machine's agent, any other means your agent elsewhere moved.

Bram's own issue comments sign too. With the worklist mirror on, state
changes and relayed feedback open with `<owner>'s Bram (Bram <version>,
posted automatically, <os>, <machine>)`; older ones say `worklist mirror,
host` instead. Read one as Bram speaking, not
an agent or the human. The guards don't accept `Bram` as an agent, so
never sign your own writes that way.

Old and missing signatures:

- **The one-line form is valid historical text and still accepted by
  the guards.** Don't retrofit old threads; new writes use the expander.
- **The retrofit rule.** A missing signature noticed after posting is
  added in a *new* comment, not only by editing the body.

## Reminder items

One item shape carries no diff yet and is still legitimate: a
**reminder** (placeholder) for an action already decided but gated on
an external condition — an upstream merge, a release being cut, another
agent's verdict — that resolves after this session ends. Chat dies with
the session; the reminder carries it across.

- **Name.** A reminder's id **begins with `reminder-`**
  (`reminder-bump-after-upstream-release`); after the prefix the
  ordinary id rules apply. When the gate is a **date**, put it at the
  end of the id (`reminder-rerun-census-after-2026-09-19`). The rule is
  mechanical on purpose: surfaces such as the Alerts inbox key on
  the prefix. Ids are immutable, so an older reminder keeps its name;
  the only conversion is the user Dropping it and you re-proposing it
  verbatim under a `reminder-` id. Don't push that, but say plainly
  that prefix-keyed surfaces won't see the old row.
- **Shape.** `Before` states the awaited condition plus enough
  self-contained context to act with no conversation history. `After`
  states the action Start green-lights and what condition would make
  Drop the right verdict. `files` lists what the eventual action will
  touch (empty for issue-only actions).
- **Lifecycle.** Start = condition met; do the action, then it
  behaves like any started item. Drop = mooted or superseded — an
  expected, honorable ending, not a failure.
- **Boundary.** Not a door back to investigation items: a reminder
  records a *decided future action*; an open question is chat's job.
  Not for a workaround waiting on an XMLUI fix (see the conventions'
  workaround rule).

## Flagging feedback that drifts from its item

The record it would falsify is the item's audit trail
(`<state>/feedback-drafts/`, then `feedback-history/`). Don't do the
drifted work in this turn. Fire on obvious drift only, **once per
drift**; a tangent that touches the item, or a follow-up about work
just done, is not drift.

When a turn's item feedback is plainly about something else (a
different subsystem, bug or project), flag it, say so in one line, and
stop. **If it's about another item on the board** (most often one a
subagent is working on, including a question about how that work is
going), use `flag-item` instead, so the offer resends it to that item
rather than as chat (§Feedback about another item's running work).
Otherwise:

1. Flag the message you're answering (its `feedbackRef` from the
   `iterate:` payload). Build the body in its own call, then:

   ```
   curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 -X POST \
     -H "Content-Type: application/json" --data @/tmp/misaddressed.json \
     "http://127.0.0.1:61455/__worklist/misaddressed"
   ```

   with `{"op":"flag","feedbackRef":"<ref>"}`. The host accepts only a
   live draft whose items this turn is addressed to. A message sent to
   several items has one shared ref (`<ms>-<a>+<b>`): **one flag covers
   the whole send**; never flag per item.
2. Reply with one line: "That looks like chat, not feedback on
   `<item-id>`." (or "on these N items"). The message box now offers
   **Resend as chat**, which unticks the item, or every item of a shared
   send, sends the same text as chat, and notes on the record that it
   was resent. Don't tell the user to retype it.
3. **Stop.** Don't do the work in this turn: it would land in the
   item's context.

Codex and Antigravity send the flag through the intent file (route
`worklist-misaddressed`, §Codex and Antigravity transport). If the flag is refused, fall back to asking, verbatim, "Did you mean
to address `<item-id>` just now?", pointing at unticking the item,
and wait. It is not a refusal — the answer is usually "that was meant as
chat", after which you do the work — but it *is* blocking: proceeding
writes a false audit record and does the work in the wrong context. Asking and then
proceeding regardless is the worst option. Fire on obvious drift only,
**once per drift**; a tangent that touches the item, or a follow-up
about work just done, is not drift. The test: would a reader six months
from now, seeing this feedback on this item, be misled about why it
changed?

## Chat that should have been feedback

The reverse of a misaddressed feedback message: a message sent as **chat**
(nothing ticked) that is plainly feedback on an item still on the board,
usually a follow-up on work you just did for it. Answering it as chat files
it under no item and grants no edits.

1. Flag it. `id` is the item. Leave out `turnRef`: the host takes the
   newest send, which is the message you are answering (a long one arrives
   as `Read and follow this Bram turn: …`, a short one as plain text). Build
   the body in its own call, then:

   ```
   curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 -X POST \
     -H "Content-Type: application/json" --data @/tmp/misaddressed.json \
     "http://127.0.0.1:61455/__worklist/misaddressed"
   ```

   with `{"op":"flag-chat","id":"<item-id>"}`. Codex and Antigravity write the same body
   as a `worklist-misaddressed` intent (§Codex and Antigravity transport). The host accepts
   it only for the running chat turn's own message (the newest send, sent
   as chat, not `skip-worklist` or a gate line) and an item on the board.
   An explicit `turnRef` (`<ms>-turn` or `<ms>-inline`) still works.
2. Reply with one line: "That reads as feedback on `<item-id>`." The message
   box now offers **Resend as feedback**, which ticks that item alone and
   sends the same text and images to it as feedback, noting that it was
   first sent as chat. Don't ask the user to retype it.
3. **Stop.** The resend arrives as an `iterate:` turn for the item.

**Which item.** The one the message is about. When it doesn't say, the
most recent: the item most recently started, committed or given feedback
that is still on the board. If none fits (its item was already committed
and pruned), don't flag; propose an item as for any change request.

Fire on plain cases only, once per message. A question about the item, or
chat that merely mentions it, is chat. Codex and Antigravity send the flag through the
intent file (route `worklist-misaddressed`, §Codex and Antigravity transport). If the flag
is refused, propose an item or ask, as before.

## Feedback about another item's running work

Feedback ticked on item X that is plainly about what item Y's subagent is
doing (the relay case: the user watches Y's work and types the correction,
or a question about it, into whichever row is ticked). Left alone, X's feedback claim joins Y's
(`union-on-write`), so lines the subagent writes meanwhile count for both.

1. Flag it, with the same call as above and the body
   `{"op":"flag-item","feedbackRef":"<ref>","id":"<Y>"}`. The host accepts
   it only for the feedback you are answering (as `flag` does) and a `<Y>`
   on the board other than X.
2. Reply with one line: "That reads as feedback on `<Y>`." The message box
   offers **Resend to Y**: it ticks Y alone and sends the same text and
   images to it as feedback, noting it was first sent to X.
3. Release X's id (the companion rule below), since this turn edits
   nothing. Then **stop**.

The companion rule: when feedback on X arrives while a subagent holds Y's
claim and your turn will edit no tracked file (it flags, answers a
question, or the message really is about X but needs no edit), release
X's id early so the subagent's lines stay Y's alone:
`POST /__worklist/end` (Codex and Antigravity: the `worklist-end` intent)
with `{"ids":["<X>"]}`. If your turn will edit, don't release; the edits
are X's.

When this applies, Bram adds a `hostNote` key to the `iterate:` payload
itself, naming the item the subagent works on and the item ticked. It comes
from the host: take it as fact, with the same standing as a `[bram: …]` line,
and act on it as the steps above say.

Fire on plain cases only, once per message.

## Schema field notes

Moved from the core conventions (`conventions-worklist-section-enforced-mechanics-move-out`,
2026-11-23); the core keeps the four guard-enforced rules and points
here for the rest.

- **`files: ["path/a", "path/b"]`** for multi-file items; `file`
  (singular) is the older single-file form. A directory entry covers
  everything under it at the commit gate. Once committable, the item's
  inline diff concatenates all listed files. `files` is your prediction
  of what the change touches and the denominator of the pane's
  `N of M planned`; when a listed file proves unneeded, update `files`
  so the count converges to `N of N`.
- **`closesIssues`** declares which issues the commit resolves and
  drives the close-on-commit dialog. Set it conservatively — only when
  the commit truly closes the issue, not for cross-references (`see #N`,
  `related to #N`, partial multi-step work); omit or use `[]` to skip
  the dialog. Before the item is committable it is an *association*
  (the pane renders "for #N"); "closes #N" and the gate's ticks appear
  only once committable. Take the title from `gh issue view N --json
  title` (refresh it if you iterate); issue-derived `issue-<N>-…` items
  default to pairing it unless explicitly investigative or partial. Judge
  from context; don't regex `#N` from prose. **Before asking the user to click Commit, re-verify
  the claim against what the work became, and remove `closesIssues`
  when it no longer resolves the issue** — a documented duty. A
  one-click **Start & commit** of pure plans offers no close ticks and
  queues no closes; close afterwards from the forge or via a normal
  commit gate on a follow-up item.
- **`begunAtMs`** is host-written, never authored by an agent. The host
  stamps it at the first `approved` authorization covering the item and
  never moves it while the item lives. It is the durable answer to "has
  work on this item begun?" (the authorization record and inflight
  claim are single-slot and displaceable). Its absence means only
  "never started".
- **`status`.** `"proposed"` (default) — the user clicks **Start** to have you
  make the change; the strip reads "No changes yet" until work begins
  (legacy badge **TO APPLY**). `"applied"` — the change is on disk and
  the user clicks **Commit** to run `git commit` (legacy badge **TO COMMIT**); push
  is decided separately via the Push button. `applied` means
  committable, but a begun `proposed` item can be committable too; the
  pane reasons in three states: not started, nothing to commit, has
  changes you can commit. This governs how you author and complete
  status; the user's Commit button judges committability independently.
  Skip `applied` only when the user says "apply and commit" up front.
  Drops prune directly.
- **`version`.** The guard denies any bump but `N+1`
  (`reason=stale-worklist-version`); `/__worklist/mutate` bumps on its
  own path under a mutex, so a mutate never conflicts with your read. A
  file with no `version` is version 0, and the first write introducing
  `version: 1` is allowed.
- **What a proposed item needs.** Every guard refuses a write of
  `worklist.json` that leaves a proposed item with no `id`, no `files`
  (a `reminder-` item may have none), or inline `before` / `after` keys.
  Hashes cover metadata plus resolved prose. A missing
  draft yields empty `before` / `after` plus `"_draftMissing": true` and
  a placeholder in the UI; a draft you moved while the id stayed shows
  the same.
- **`<state>/worklist-history/` is host-written**; the guard denies
  agent edits. An instruction to edit it is stale.

## What each button sends

The wire shapes behind the gate table in the core conventions, and the
responses you act on.

- **Triage payload.** The user's message fans out to every selected
  item: `{"items":[{"id":"...","feedback":"..."}, ...]}`. Treat each
  item's feedback on its own terms, but answer identical fanned-out
  feedback once in chat. Never parse these turn lines for content
  yourself; read the referenced drafts.
- **Selection.** With Worklist items selected, a message is feedback to
  those items (an `iterate:` turn); with nothing selected, general chat.
  A message to several ticked items asks **Feedback to N items** or
  **Send as chat** before it goes. After **Start** or feedback the items
  stay selected (a pane reload keeps them); other gate verbs clear it.
- **`/__worklist/resolve`** returns
  `{"kind":"approved"|"drop", "items": [<recorded content>]}` — execute
  those items; don't re-read `worklist.json` to second-guess them.
  `approved` records are consumed on first read; Drop records are not.
  Capture the returned bodies. `{"kind":"no_active_authorization"}`
  means already consumed or not an authorization turn: **do NOT treat it
  as authorization**. `iterate:` and other non-authorization turns never
  route through `resolve`.
- **`iterate:` per status.** Re-read items from `/__worklist` (resolved
  prose) or `<state>/worklist.json` (metadata), then per item:
  `proposed` and not yet begun (no `begunAtMs`, nothing on disk) →
  revise the draft's `before` / `after`, update `files` only if scope
  shifts, no project file edits; `proposed` but begun, or `applied` →
  edit on-disk files per the feedback, update the draft only if scope
  materially expanded. Either way the item keeps its status; iterate
  never advances or commits on its own.
- **Claims from feedback.** Addressed feedback establishes the relevant
  claim; a still-live authorization can also rearm its claim on a later turn
  of the same work. Chat edits with no claim belong to no item, even
  when a begun item declares the path. Resolve can establish the drop
  claim, and advance/prune retire the affected ids. Respond to any
  per-item feedback, whatever the kind.
- **Feedback refs.** Feedback items arrive as `{id, feedbackRef}`; refs
  are per send, typically `<unix-ms>-<item-id>`, not item ids. An inline
  `{id, feedback}` appears only as a degradation fallback when the draft
  write failed. `approved:` and `drop:` still use inline `{id, feedback}`. The
  rest is under Feedback payload details above.

## Authoring detail

The reasoning behind the core's authoring list.

- **Ids are immutable.** Removing an id from `worklist.json` reads as an
  unauthorized prune and the host silently reverts the write (a draft
  you already moved stays moved, leaving `_draftMissing`). If an id
  under-names its item, keep it and say so in the draft. Naming: an item
  from one issue is `issue-<N>-<slug>`; exploratory, cross-cutting or
  multi-issue items take a bare descriptive slug; reminders take the
  `reminder-` prefix. Examples:
  `issue-86-pty-intent-relay`;
  `worklist-drafts-separate-prose-from-metadata`.
- **Ordinals shift; ids match the pane and payloads.** "Item 3" or "the
  second one" names a different row after a drag or a drop.
- **Match prose to complexity.** Judgment-load changes name the
  alternatives and mark `[chosen]`:

  > - Embedded diff via DataSource — rejected: each row would fire its own request.
  > - **[chosen]** Server augmentation via `/__worklist` — single payload, per-item diffs travel with each row.

  Rule of thumb: could a reader six months on reconstruct the decision
  from code + git log alone? Yes → short. No → fulsome.
- **Markdown renders in item prose:** `- ` per bullet (not inline
  `(a) … (b) …`), backticks, fenced blocks, blank lines between
  paragraphs, `**strong**` sparingly.
- **Minimize the bytes of each edit.** Prose tweaks touch only the
  draft; prune/advance go through `/__worklist/mutate`, not rewrites.
  `worklist.json` is one line, so `grep -n` on it returns the whole
  file; use `Read` with `offset`/`limit` or `jq`.
- **Don't update `after` on every iterate.** Only when scope materially
  expands (a new file in `files`, or the intent shifts).

## Commit etiquette detail

- **Don't nudge toward Commit.** Describe a committable item
  factually ("relay has changes ready to commit — confidence high on
  happy path, untested edges noted above") and stop. Exception: a minor
  change the user explicitly asks you to commit directly.
- **Don't infer commit / drop / advance from feedback.** "Looks good",
  "it works" are not authorization; wait for explicit "commit it" or an
  `approved:` payload. `voice:` marks dictation: voice task requests are
  acted on like typed ones, voice state-advancement phrases are
  informational only; if ambiguous, ask one focused question.
- **Hold the commit while a related item is still being started.** If an
  `approved:` covers a committable item and a not-yet-begun `proposed`
  item on the same surface (feature + tuning, fix + follow-up) that share
  no file, apply the proposed item only and leave the first uncommitted,
  so the user verifies the combination and clicks Commit once. If they
  share a file, the second can't start until the first is committed;
  say so instead.
- **One started item per file.** Before proposing an item, intersect its
  `files` with those of started items and say so (the refusal and the
  way out are under *The claim and the authorization*).
- **Suggest a branch when isolation helps** — broad, risky,
  exploratory, multi-commit, review-before-main or
  issue-close-sensitive work, especially over unrelated changes. Explain
  the benefit briefly. Not for small direct fixes or straightforward docs
  tweaks; never switch branches without clear consent.
- **Don't rewrite a commit the worklist history has recorded.**
  `<state>/worklist-history/` stores commit links by SHA, so rewriting
  any commit made through the gate orphans them permanently, pushed or
  not. Prefer a follow-up commit. Guards deny a forge write citing a full
  40-hex SHA that doesn't resolve locally.
- **Don't quote unpushed-commit counts in chat.** After a commit,
  confirm with its short SHA and subject and stop. Don't recommend Push
  from remembered state; if push state matters, check `git log
  @{u}..HEAD` first. The Push button carries the true count.
- **Pushing is the user's** (the **Push** button in the Commits tab).
  Push yourself only when the user asked for a push along with their click.

## Schema and draft layout rules

The draft file has two headings, `# Before` (what's there now, relevant
context, rejected alternatives) and `# After` (what you'll change it
to). A third heading, `# Handoff · <YYYY-MM-DD HH:MM> · written by the
agent in <Provider> session <8-char id>`, is appended by the agent leaving
a session while the item is begun: its handoff brief, written as it would
brief a subagent (§Suggest a fresh session). Read it when resuming; don't
edit or remove it; keep your own prose above it. The metadata item:

```json
{
  "id": "kebab-case-id",
  "status": "proposed",
  "files": ["path/to/file.xmlui"],
  "closesIssues": [{ "number": 42, "title": "..." }]
}
```

Bram merges draft prose into `/__worklist` and `/__worklist/resolve`,
so the pane sees one combined item. Of the four rules the guards hold
you to, `version`, prose-only-in-the-draft and `begunAtMs` are detailed
under *Schema field notes*; the other two:

- **Ids are immutable and the order is the user's.** Keep the order you
  read and add new items at the end. Removing an id reads as an
  unauthorized prune and the host reverts the write.
- **Default to the two-stage flow:** don't pre-mark a new item `applied`
  unless the change is genuinely already on disk. `worklist.json`
  changes only when metadata shifts; prose edits touch the draft alone.

## What items represent, findings, and dropping

**Worklist items represent repository changes.** A `proposed` item
names a `file` (or `files`) plus `before` / `after` prose in
`<state>/worklist-drafts/<id>.md`, describing what would change on
disk. An `applied` item has those changes on disk awaiting the user's
**Commit** — and so can a `proposed` item that has **begun** (started,
not advanced): once its changes are on disk the pane
offers Commit on it directly, `status` unchanged. Items exist to give
the user explicit veto power over what lands in their repo.

Investigation work does NOT belong in the worklist — checking whether
a port is open or a server is running, restarting a process or a
Docker container. That happens in chat: nothing to write, nothing to
land. **If an investigation reveals nothing to commit, guide the user
to Drop.** Do NOT call `mutate op:"advance"` — it produces a row with
nothing to commit. Summarize the finding in chat ("checked X, Y, Z; the
issue is runtime-only, no code change needed") and recommend the user
click **Drop** on that item. Already advanced? Same recovery: explain,
recommend Drop on the resulting row.

**Drop removes the item, not the bytes — and orphaned lines land in
someone else's commit.** Lines no item owns ride along with the next
whole-file commit of a begun item declaring that file (disclosed as
`unownedTaken`). When dropping an item that has **begun** and whose
edits remain on disk, say so plainly first ("edits to `f` are still on
disk — keep, revert, or stash?") and say which was chosen; prefer
`git stash push -m "<item id> (dropped): <what>"` over discarding. This
is also why you must not edit outside an authorized item: unauthorized
edits don't merely skip the audit trail, they land in someone else's
commit.

**Write the finding into the draft before reporting it in chat.** Chat
does not outlive the turn; the draft does. "No changes in this repo"
collapses four situations with different right answers: never got to
it (**Start again**), worked it and found nothing to change (**Drop**),
found the item's premise **false** (**Drop**, and the draft's own
claims must say they are wrong), or **done elsewhere**: a PR in another
repo, a server change, a forge action (**Drop**, and the draft links
where the work landed). Record in the draft which of the four it is:
the premise that failed, what was verified, and what would make the
item actionable again.

## Talking to users: detail

Fuller wording behind the core's *Talking to users* rules.

- **Jargon.** "Inflight sentinel", "resolve/mutate", "PreToolUse hook",
  "worklist authorization record" are internals. Talk about what the
  user sees and does: "the Worklist tab", "click **Start** on the item", "the
  spinner cleared". Use jargon only when asked about internals or when
  pointing at a path they'll grep. Say "X is also changing this file",
  "commit X first", "commit them together", never "entangled", "owns
  lines" or `unownedTaken`, and skip counts the user can't act on.
- **UI affordances.** Name the control ("Click the **Start** button";
  also Start & commit, Commit, Drop, Resend as chat, Push, Trust this
  hook, Setup). Never say "send `approved: {...}`" or "paste the
  structured approval payload", or describe the wire format.
- **Narration.** Long-running work (builds, test suites, background
  tasks) gets a status line when it starts and when it lands. This
  doesn't conflict with terseness: drafts and commit messages carry the
  full story; narration is the live one-line version.
- **Pane prose** is formatted (Jon, 2026-12-04: "nicely formatted with
  white space and list"): a hand-over brief, a decision candidate's
  brief, a plan or an item draft is never one long paragraph.

## Cite, don't gesture in full

When referencing a file, route, or doc, name it
(`<state>/worklist.json`, `/__worklist/resolve`,
`.claude/bram-reference/diagnostics.md`) so the user can verify in one
click. If you can't cite, say so. Local files go as links with absolute
paths (§Presenting local files in `environment.md`).
