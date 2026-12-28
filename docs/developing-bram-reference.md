# Developing Bram: reference

The situational half of [`developing-bram.md`](developing-bram.md), which
`CLAUDE.md` loads into every session. This file isn't loaded: each section
below is pointed to from there by the situation that calls for it. Same
audience (editing Bram's own source), same rules; moved here verbatim
(`developing-bram-core-and-reference-split`, 2026-11-12).

## Receipts: bounded Pages and pinned tab headers

`pinned-header-standard-everywhere` (2026-11-24) moved tab headers outside
shared scrolling bodies. Switching App to `scrollWholePage="false"` and
sizing tab columns with `height="*"` was insufficient: Page itself still
had `flex:0 0 auto; min-height:100%` and grew with its contents. Adding
`height="*" minHeight="0"` to each Page completed the bounded height chain.

A reproduction using Bram’s vendored XMLUI bundle showed a 4373px Page
inside a 704px content container before the fix, with body scrollTop stuck
at zero. Chromium and WebKit verified scrolling after the fix with no
movement of the header. The shared PinnedHeader inside a splitter also
passed at 1000×800 and 420×620, including caller-state updates from its
header slot. The live Cost tab then reported a 455px scrolling body over
1123px of content inside a bounded 633px Page. The documentation gap is
tracked in [xmlui-org/xmlui#3975](https://github.com/xmlui-org/xmlui/issues/3975).

Transcript retains its measured List height and Search its sticky header
inside a bounded route scroller. The failed sticky approaches and original
app-wide switch rejection are recorded in `410d069f` and `e60fd6cf`.

**The Footer's Worklist pane (`worklist-footer-pane-gate-overlap`,
2026-11-24).** The sweep's star root on the Worklist, mounted under the
Footer's `maxHeight="40vh"` pane, floated the gate bar over the board (Jon's
screenshot, 21:14). Rebuilt with the vendored bundle in Playwright, a 40-row
board in a 320px pane, WebKit and Chromium agreeing:

| shape | Worklist root | gate bar | rows behind it |
|---|---|---|---|
| before the sweep | `0 0 auto`, 1387px | after the last row; the pane scrolls as a whole | 0 |
| after, as shipped | `1 1 0%`, 256px, overflow visible | pinned at the pane's bottom edge | 2 |
| after, root `auto` in the pane | `0 0 auto`, 1387px | after the last row; the pane scrolls as a whole | 0 |
| after, pane `height="40vh"` | `1 1 0%`, 256px | docked, body capped at 198px and scrolling | 0 visible |

Under a maximum the star is a fraction of the box, not of a size, and the
uncapped body spills past the siblings. The Footer mount now passes
`embedded="{true}"` and the Worklist's roots take `auto` for it; the fixed
40vh docked layout was left as a separate UX decision
(`worklist-pane-fits-its-content` rejected a fixed pane for a short board).

## The orientation site's engine lives in the template

Bram's own orientation site (`orientation/`) is a copy of the template in
`app/__shell/reference/orientation-template/`, like every other repo's site.
The template is the source; nothing flows from a site back to it
(settled 2026-11-03, `orientation-scaffolding-managed-by-setup`).

- **Engine files:** `arch.js` and `Main.xmlui` carry a
  `bram-managed: orientation engine` marker. Setup finds every directory in a
  project whose `arch.js` carries it, wherever it lives (code-exam's is
  `docs/orientation/`), and refreshes both files from the template, keeping
  the site's `SITE` / `ARCHITECTURE` block and its `PageMetaTitle`. Unmarked
  files are never touched. Setup traces one
  `op=orientation-scaffolding path=… outcome=…` line per file it finds.
- **Here too:** the refresh runs on the source-repo path as well, which
  otherwise skips seeded docs and skills, so `orientation/` here is refreshed
  like any site.
- **The loop for an engine change:** edit the template, run Setup
  (`GET /__enhance/run?force=true` on the loopback port, or the Setup
  button), reload `orientation/` on the preview server, and commit the
  template and the refreshed `orientation/` files in one item. Editing
  `orientation/arch.js` or `Main.xmlui` directly is lost on the next Setup.
- **Content** (`OVERVIEW.md`, `architecture/*`, `screenshots/`, the `SITE`
  block, every `index.html`) is the site's own, here and everywhere.

## Codex synchronized terminal redraws

Codex brackets full-screen paints with DEC synchronized-output mode 2026
(`CSI ? 2026 h` / `CSI ? 2026 l`). Bram's vendored xterm.js 5.x predates
support for that mode, so `app/main.js` coalesces PTY frames and delivers a
complete synchronized paint to xterm in one write. The hold is bounded at
100 ms: a missing closing marker fails open instead of wedging the terminal.

When changing the PTY write path, replay these three shapes against the
coalescer before hand-testing a real Codex resume: begin/content/end in one
frame, markers split across frames, and a begin with no end. The first two
must flush atomically; the last must flush on the deadline. Then check
`resources/bram-traces/bram-trace.log` for `terminal-write-batch` slow lines
and `xterm-liveness` stalls. Do not replace this with xterm.js 6.0 solely for
mode-2026 support: upstream's current implementation still has an open
ED2-inside-sync viewport-yank bug affecting Codex and Claude.

### Standing health check: `scripts/ui-health.py`

Run it periodically, and whenever the window feels slow. It's read-only and
needs no instance:

```sh
python3 -I scripts/ui-health.py                          # the live trace
python3 -I scripts/ui-health.py --trend 2026-10-27 2026-10-28   # one row per day
```

It reports the trace's responsiveness gauges for a window:

- the pane: heartbeat drift by focus state, long tasks, input latency by route
- the parent: `xterm-liveness` stalls and slow `terminal-write-batch` writes
- transcript projection times
- the slowest host routes

It also splits spikes by whether an agent turn was running. For each idle
spike, it lists the host emits and routes in the 2.5 seconds before it. That
correlation is the cheap first step: it names *what else was happening*.
When it names nothing obvious, record a Timeline (above) to find out *where*
the main thread's time went.

The baseline on Jon's machine:

- **After the 2026-07-22 fix** (`250503cf`): heartbeat avg 6–14 ms, max
  81–141 ms, no spikes.
- **July to October daily trend:** 0.3–3 focused spikes over 1 s per active
  hour, input-latency p50 104–185 ms.

A run well above that is a finding. Record the before and after with this
script, so a fix's claim has numbers.

The first standing run (2026-10-29) found 89 spikes in 23 minutes, against
4 and 0 on either side. The idle-spike column named `subagents-changed` →
`/__agents` for all 31 idle spikes. The writes came from another project's
subagents: the watcher took any `subagents/` path under
`~/.claude/projects/` as this project's (`foreign-subagent-writes-refetch-roster`).
A real subagent run in this project still costs up to a second per roster
refetch (the 2026-10-28 04:00 hour had 141 spikes). That's open, and it
starts with a Timeline.

### The story of a stretch: the Log

The **Log** tab (`app/tools/components/Log.xmlui`) narrates what Bram did
around the work. Rust selects lines from the trace and `hook-events.log`
through `/__story/lines`; JavaScript (`__bramStoryTell` in
`app/__shell/helpers.js`) turns them into episodes; XMLUI displays them.
Every sentence comes from a fixed template over trace fields, with no model
call. When a signal is missing, the narrator says so rather than guessing.
A wording change needs a pane reload.

The original Python narrator and its standalone replay CLI were retired on
2026-11-07 (`retire-python-narrator`). Its `--follow`, `--since`, `--until`,
`--cite`, and `--root` commands are no longer available. The Log is the
narration surface, and JavaScript is the sole maintained narrator; it has no
Python runtime dependency.

It shows the last five hours, across relaunches: each launch rotates the
trace, so the host reads the rotated archives as well as the live file. It
keeps what it selected in memory, reads each archive once, and reads the
live file only from where it stopped, so a refetch costs what the trace
gained since the last one. The pane names the kinds it shows (`kinds=`) and
gets only the lines those are told from. It refreshes when a turn starts or
ends, and when the host sees a shown kind happen (`story-changed`, debounced:
a commit, push, search, queue change, selection restore, gate click, or a
session change or failed agent launch).
`[story] op=lines` records each request's cost. Before this
(log-reads-across-trace-rotation, 2026-11-07), a relaunch blanked the Log,
and every refetch re-read 32 MB and sent 2.6 MB to show 13 entries. Every
entry expands, on a click anywhere on its sentence, to the agent and session
it happened in and the board as it stood then (`/__worklist-history/at`).
An entry's time links into the Transcript at that moment
(`/transcript?at=<ms>`, landing on the first turn that began at or after it,
from each turn's `ts`) when it happened in the session the Transcript shows. A pushed commit's sha links to the
forge, and a push's range to its compare view; a commit no remote has yet
links to the Commits tab's local view (`/commits?sha=`), since the forge would
404 on it.
What reaches it is opt-in (`STORY_SHOW` in `helpers.js`, Jon's 2026-11-05 rule:
show nothing until asked): queue messages, selection changes, gate clicks,
pushes, your searches, and demo instances starting and stopping
(`scripts/demo_instance.py` appends `[demo-instance]` lines to this checkout's
trace), as of 2026-11-07. Session switches joined them the same day
(log-tells-session-switches). A switch is told when the session actually
changes (an `[agent-switch] op=live-session-set` naming a different session),
and the ops just before it say why: `op=start` (another agent, with its
`resume_reason`), `op=fresh-partner`, `op=autostart` (the resume at launch),
or `[session-new] op=create`. A set with none of those is the Sessions tab or
the agent itself, and is told as that. A switch expands to from → to instead
of the single context line. Session names aren't linked: the Sessions tab has
no per-session deep link. Every other kind (turns, stalls,
refusals, the launch) is told but held back until someone asks for it; adding
one is a one-word change there, plus its lines in `story_kind_wants`
(`lib.rs`); a kind the host doesn't know yet gets every line, so it still
tells correctly, only less cheaply. Item names in a line are links to the
item's History entry (`/history?entry=<id>`), so the sentence is rendered as
Markdown. A gate line names the click and what landed; it doesn't recite the
approval, the claim and the hand-off, which every click does and the row's
spinner shows live. A Start & commit waits ten minutes for its commit, a
Commit one; a line told before its deadline says the commit hasn't landed
yet rather than that it never did. The Log also includes
quoted openings of what you sent, and what each turn did ("ran 1 search, made
3 edits"), counted from the Transcript projection by order, and left out
when the order doesn't line up. Change the voice in `helpers.js`.

### Does the pane slow with age, or with session size?

`scripts/pane-age-health.py` answers that from the trace and the agent's
session files. It reports projection p50/p90 and focused spikes over 1 s per
active hour, by session size, by pane age, by active minutes since load
(minutes with a focused drift line or a working turn, so a pane left idle
overnight stops looking old), and as a size × age cross-tab. A pane load is
the first `GET __app-info` after a 10 s gap. The session file's size at each
tick is rebuilt from its own line timestamps. Every agent's sessions count:
Claude's and Codex's own files, and Bram's exports for OpenCode and
Antigravity.

```sh
python3 -I scripts/pane-age-health.py                                  # archives since 2026-10-15
python3 -I scripts/pane-age-health.py --since 2026-11-01
python3 -I scripts/pane-age-health.py --build-since 2026-11-04T04:06:00Z   # every table, before and after
```

The baseline, from this script on 2026-11-04 (archives since 2026-10-15: 21
sessions, 373 pane loads), runs 19, 63, 112 and 121 spikes per active hour
at wall-clock pane ages of 0–0.5 h, 0.5–1 h, 1–2 h and 2–4 h. By active
hours since load it runs 19, 94 and 127 over the first two hours, then
falls to 33 for 2–4 h, so the climb comes from use, not elapsed time.
Session size barely moves it: 19–82 per hour across the size bins, with no
trend, and projection p50 stays within 93–139 ms. (The scratch run of
2026-11-03 that prompted the script read 20, 74, 121 and 123.) So a
sluggish pane is fixed by a reload, not a new session. Start a new
session for the agent's reasons. Use `--build-since` to score a pane change
against the age curve.

### Where the pane's memory goes

`scripts/pane-memory-bisect.sh` measures the renderer one layer at a time.
It copies `app/` into a scratch folder in four variants, each beside its own
`bram` symlink. Bram serves `app/` from next to the path it was launched by
(`bram_app_root_candidates`), so a demo instance launched through that
symlink serves the variant, and your pane and the repo's `app/` stay as they
are. For each variant the script:

- launches the demo instance;
- checks, through a marker file, that the variant is what's being served;
- samples the new renderer's `footprint` every 30 s while it settles;
- stops the demo and prints the median of the last three samples.

```sh
scripts/pane-memory-bisect.sh                 # shell, hello, no-pages, full
scripts/pane-memory-bisect.sh hello full
SETTLE=300 scripts/pane-memory-bisect.sh      # default 180 s per variant
```

| variant | the pane loads |
|---|---|
| `shell` | a blank tools pane: the parent shell and xterm only |
| `hello` | `<App><Text>hello</Text></App>` with `helpers.js`, `Globals.xs` and the theme |
| `no-pages` | every always-visible part, the Worklist pane and the composer, but no tab content |
| `full` | the pane as it is |

The differences between rows say which layer costs what. The script won't
run while a demo instance is up, so it never stops one you're using.

**Read `footprint`, not RSS.** `ps -o rss` counts memory WebKit has already
freed but not yet returned to macOS ("reclaimable" in `footprint`). On
2026-11-18 a demo pane reloaded ten times read 2,713 MB RSS against a
924 MB footprint. Footprint is what Activity Monitor shows and what memory
pressure responds to. Keep the Web Inspector closed while measuring: its own
renderer reached 3.9 GB that day, and attaching it makes the page keep extra
data.

**Floors, from Safari on 2026-11-18,** which uses the same WebKit renderer:
a blank page, 13 MB; an XMLUI app with one `<Text>`, 94–193 MB, including
the 1.34 MB of CSS bundled in `xmlui-standalone.umd.js`; xterm with WebGL,
67 MB empty and 213 MB with 10,000 lines of scrollback.

**Baseline** (2026-11-18, `e7df16d3` with verbose tracing off, 180 s
settle; MB):

| variant | footprint | dirty heap | step |
|---|---|---|---|
| `shell` | 59 | 28 | |
| `hello` | 188 | 153 | +129: XMLUI, `helpers.js`, `Globals.xs`, theme |
| `no-pages` | 482 | 408 | +294: the always-visible parts of `Main.xmlui`, the Worklist pane, the composer |
| `full` | 627 | 533 | +145: the tabs, including the one shown (the Worklist) |

The largest layer is the always-visible markup, not the tabs and not
XMLUI. The live pane holds only about 360 DOM elements and 60 MB of live JS
objects, so this cost is in what that markup does at startup, not in what
it shows. The next cut is inside that layer. Settle time matters: a 60 s
smoke test of `hello` read 270 MB, against 188 MB after 180 s.

**Inside the always-visible layer** (2026-11-19, `RUNS=3`, interleaved,
tracing forced off, #3969 candidate bundle; MB):

| variant | median | range | vs `full` |
|---|---|---|---|
| `full` | 709 | 683–718 | |
| `no-footer` (the whole bottom dock: Worklist pane, gate bar, composer, banners, sparkline) | 587 | 568–609 | −122 |
| `no-data` (the 56 top-level `DataSource` / `PushSource` / `ChangeListener`) | 592 | 571–594 | −117 |
| `no-dialogs` (single run) | 679 | | about −21 |
| `no-header` (single run) | 689 | | about −11 |

The dock and data steps are outside the noise; the dialogs and header are
within it. Read `no-data` with care: a binding to a removed source evaluates
to `undefined`, so every `when=` that depends on it hides its part of the
header or footer too. The step measures the sources *plus the UI they gate*.
The payloads themselves are small (the largest route response in a session
was about 270 KB). What the pane mounts is what it shows (`when="{false}"`
mounts nothing), so memory tracks how much markup is on screen. The cost per
component is XMLUI's to measure, and XMLUI is measuring it
([xmlui-org/xmlui#3969](https://github.com/xmlui-org/xmlui/issues/3969)).
That issue also confirmed that XMLUI fetches every component named in a
`<Page>` at startup, mounted or not, so the 16 tabs not being viewed are
loaded too. Whether that holds memory is still to be measured.

A broken variant reads as a near-empty pane, because XMLUI's markup-error
page writes nothing to the trace. So the script checks each copy's markup
(quote-aware tag balance) before launching it, and `DRY=1` builds and checks
copies without launching.

**`compileScripts` costs about 200 MB in Bram's pane** (2026-11-19).
`COMPILE=0` or `COMPILE=1` sets `xmluiConfig.compileScripts` in every copy;
unset, a copy keeps the working tree's value. The full pane, 3 interleaved
pairs, 180 s settle, tracing off, in MB:

| run | compilation on | compilation off |
|---|---|---|
| 1 | 858 | 676 |
| 2 | 714 | 655 |
| 3 | 908 | 641 |
| median | **858** | **655** |

The ranges don't overlap: 24% less with compilation off, and steadier
between runs. That matches XMLUI's per-binding finding in WebKit (about
0.11 MB more for a compiled binding than an interpreted one,
[xmlui-org/xmlui#3969](https://github.com/xmlui-org/xmlui/issues/3969)).
Compilation was turned on in `f209feca` (2026-08-08) when XMLUI fixed the
bugs that had made it unsafe, with no speed measurement recorded.

**It's off since 2026-11-19, on these speed numbers.** A demo pane was run
with `BRAM_TEST_DRIVE=1` and driven by two tool-free agent turns through
`__test/turn` (streaming transcript, status events), then read with
`ui-health.py`. Two interleaved pairs:

| | run 1 on | run 1 off | run 2 on | run 2 off |
|---|---|---|---|---|
| startup to first data request | 0.307 s | 0.184 s | 0.313 s | 0.332 s |
| projection p50 / p95 (ms) | 105 / 267 | 89 / 170 | 82 / 831 | 110 / 292 |
| heartbeat drift max | 1,065 ms | 969 ms | 775 ms | 1,075 ms |
| long tasks | 0 | 0 | 0 | 0 |

Every gauge overlaps. Typing and clicking felt normal to Jon with it off,
and the pane logs "App started in interpreted script mode". The cost is
per binding: XMLUI compiles each binding expression in the markup to its
own function, and WebKit keeps about 0.11 MB per function, which over
Bram's ~2,000 bindings is the 200 MB above (xmlui-org/xmlui#3969).
Turning compilation on again would need an app-level speed gain to
justify it.

**XMLUI's startup-churn bundle** (`2802afdd…`, vendored 2026-11-19: the
layout resolver touches only the properties a component sets,
`useCombinedState`'s memo works, and theme classes are shared per component
type) took the full pane, compilation off, from a median of 655 MB
(641–676) to **630 MB** (594–644), 3 runs each, about 4%. Their 50-row
probe app gained 15%; Bram's pane has fewer repeats of any one component,
so sharing the theme class buys less. XMLUI plans interpreted-by-default, then tiered compilation
for bindings that run hot. Run 2's "off" copy may have included unrelated,
inactive pane code that was being written at the time; the other five
didn't.

**Main's build replaced it the same day** (`57bc5f271`, sha256
`14b0021d…`): XMLUI squash-merged both branches, and every line they added
is on main. Measured back to back, 3 runs each: main's build 538 MB
(534–539), the branch bundle 534 and 510 (its third run read nothing). So
the two are the same. Both sit about 90 MB under the 630 above, measured the
day before with the same script. Compare bundles within one sitting, not
against a number from another day.

A refused demo launch (for example, a binary older than
`src-tauri/src/lib.rs`) is reported in the row, not swallowed.

**Windows isn't covered.** The script is macOS-only (`footprint`, the
WebContent match, the demo launcher's Unix path). What it finds lives in the
pane's JavaScript and markup, so the fixes carry over, but WebView2 runs
Chromium (V8, Blink), so the sizes will differ. The memory is also spread
over a family of `msedgewebview2.exe` processes, which a measurement has to
add up: #296's hang showed 5.2, 4.8 and 3 GB across three of them. Before
porting the script, the cheap check is two Task Manager readings from a
Windows user's machine: each WebView2 process under Bram, and their total,
after a fresh launch and after a few hours of use. Held for when it's needed
(2026-11-19): the main Windows user, on a 16 GB laptop, hasn't reported
trouble.

### What the agents keep running: the Tasks report

judell/bram#483 asks for a Tasks feature: a repeatable command, once it
appears in a session, saved to a file the project owns (a Makefile, a
`dodo.py`) so it runs the same way every time and CI can run it without
Bram. Before building any of that we shipped the measurement
(`issue-483-task-candidates-report`, 2026-11-09): **More › Tasks** in the
pane, `GET /__tasks/candidates`, and `bram --task-candidates <root>` for a
headless run. It reads every provider's sessions for the project, takes
each shell tool call, sets aside Bram's own protocol traffic (loopback
curls, state-folder paths), git, forge CLI calls and shell plumbing, and
clusters what's left by recipe. The route documents the shape in
`apis.md`; the exclusion counts are shown, not hidden, so the filter can
be judged from any project's numbers.

The pane's words are for a reader new to repos (Jon: "joyce will not
have any idea what a runner is"): it says *commands the agents keep
running*, *ways typed*, and *a file of saved commands*, never "runner",
"target" or "recipe". Each repeated spelling (the unit a saved command
would name: `ffmpeg … -af ebur128 …` is a task, `ffmpeg` isn't) shows
its text and runs, with no suggested name. The name is the agent's to
propose when a task is saved, from the context the command ran in, the
way it names Worklist items (Jon, 2026-11-09), and is editable then. The
report names single commands: a compound line is split into steps before
clustering, so a repeated *sequence* of commands (build, stop, launch) is
not seen as one thing. That gap is the part of #483 Make's dependencies
address, and it is open.

**Bram's own baseline (2026-11-09, 424 sessions, 43,585 shell commands,
96,281 steps):** 15,592 steps talked to Bram, 10,654 were git, 2,255
forge, 62,533 shell plumbing. 159 commands recur three times or more;
the top of the list:

| runs | sessions | ways typed | command |
|---|---|---|---|
| 826 | 89 | 8+ | `cargo test` |
| 687 | 35 | 8+ | `scripts/demo-instance.sh` |
| 562 | 84 | 8+ | `cargo fmt` |
| 473 | 57 | 8+ | `node --check` |
| 350 | 49 | 8+ | `cargo build` |
| 309 | 57 | 4 | `cargo check` |
| 93 | 17 | 8+ | `scripts/build.sh` |

Two readings. `cargo build` outruns `scripts/build.sh` almost four to
one, though this file has said "build through `scripts/build.sh`" since
#452: the documented recipe loses to the one the agent already knows, and
every one of those plain builds left no record in `build-log.jsonl`. And
the test command has at least eight spellings (bare, `--manifest-path`,
`--lib`, shell-variable paths, an absolute worktree path). Zero runs of
`cargo build --release`: a simple rule holds, a recipe doesn't. This repo
has 46 scripts and no file of saved commands; the recipes in this document
are the task list, in prose. Bram is the first case for #483.

The same CLI on `~/bram-studio` (13 sessions, 4,138 commands, 57
candidates) put `ffmpeg` first (349 runs, 5 sessions, 8+ spellings), then
`ffprobe` (84), `serve_media.py` (77) and `whisper-cli` (26): a project's
own compositions, with Bram protocol filtered out. Bare words such as
`post` and `band` there are shell functions the agent defined in-session;
the report can't see their bodies and leaves them as they are. That is what the report is for in a project
that isn't Bram.

**The page prioritizes; the JSON keeps everything** (Jon, 2026-11-09,
after reading the xmlui and bram-studio pages: "the output is pretty
overwhelming. how can we help people prioritize?"). Three kinds of row
crowded out the ones that matter: commands run many times in a single
session (half or more of every list: one afternoon's loop, which a saved
command doesn't fix), one-word shell functions the agent defined
in-session (27 of bram-studio's 57 rows), and helpers left in scratch or
temp directories (7 of xmlui's 40). So the host ranks candidates by
sessions, then ways typed, then runs, and files scratch and temp paths,
including the script an interpreter runs, under `shell`. The page opens
with one sentence naming the five commands that hold most of the repeated
runs (59–65% in all three projects), then the rows seen in three or more
sessions (falling back to two, then all, when a small project has fewer
than five such rows), at most ten, with the rest behind "N more recur in
fewer sessions" and a **Show all** button. That took xmlui from 33 rows to
8 and bram-studio from 54 to 8 (40 and 57 before the scratch rule); Bram's 62 widely recurring rows hit the
cap. The ranking and fold are in
`helpers.js` (`__bramTaskRows`, `__bramTaskHeadline`), repeated client-side
so a pane served by an older host reads the same.

**A row is a command only if its first word is something you can run**
(issue-483-tasks-runnable-first-word, 2026-11-12). The first Windows page
was mostly not commands: Codex's multi-line PowerShell split into lines
(`body = @{…}`, `route = 'worklist-mutate'`, `try {`, `foreach (…) {`,
`Write-Error`) and prose split out of messages (`Windows`, `So`, `the`).
Word lists can't keep up with that (Jon: "rather than whack-a-mole what is
the rule"), so the host asks one question of every step the lists let
through: does its first word name a file in the project, or a program on
PATH spelled in the case it was typed (PATHEXT on Windows, the on-disk name
from the folder listing, so `OpenCode` doesn't match `opencode.cmd`)? And
is it not data (`name = …`, even when `route` is a Windows program)? A step
that fails is counted as `notACommand`. That also drops the one-word shell
functions an agent defines in a session (bram-studio's `post` and `band`),
which used to sit below the widely recurring rows. On this repo's Windows
sessions it took the list from 49 rows to 28 and removed every non-command.
The answer depends on the machine running the report, which is the machine
whose sessions it reads.

**Calls to Bram's own routes are candidates too**
(task-protocol-filter-sees-url-variables, 2026-11-12). They had been set
aside whole as `bramProtocol`, so the commands agents repeat most never
appeared, and the filter only saw a literal `127.0.0.1:` or `localhost:`,
missing `curl "$U/__worklist/plan"`. Now a `curl` whose URL is loopback or a
shell variable before `/__<route>` is clustered by route (and `op`, inline or
from a body file the same session wrote earlier) into `bramRoutes`, shown on
the Tasks page under "Bram's own routes". State-folder reads and request-body
building stay `bramProtocol`. On this repo's Claude and Codex sessions
(2026-11-12, 431 sessions, 95,629 steps) 56 routes recur: `/__search` 481
runs in 60 sessions, `/__worklist/mutate op=advance` 309 in 52,
`/__worklist` 323 in 43, `/__worklist/commit` 411 in 42, `/__app-info` 165 in
41, and `bramProtocol` fell to 12,855 steps. Saving one as a Makefile target
raises the permission, Codex-transport and port questions in the item's draft.

The run costs about 13 s here (`[tasks] op=candidates … ms=`), all in
parsing session files, so the pane fetches on open and Refresh only.
What the feature itself should be (which runner, a save flow, whether
the agent or the host runs a saved command) is to be decided from these
numbers and Greg's; the notes are in the item's draft.

### What the agents spend: token accounting

judell/bram#486 asks what the agents' model calls cost, and #477 and #487
wait on the answer. `issue-486-token-accounting-instrument` shipped the
instrument in its own module (`src-tauri/src/token_accounting.rs`), so that
measuring `lib.rs` does not grow it. It reads the usage every provider already
records per call (Claude's `message.usage`, Codex's `token_count` events,
OpenCode's `message.data.tokens`), joins each call to the claim ledger (which
item's work it was, or chat), and answers three questions: what each session
and item spent, how much context Bram's real work needs, and which files the
agents read into context.

```sh
src-tauri/target/debug/bram --token-accounting ~/bram > /tmp/ta.json
src-tauri/target/debug/bram --token-accounting ~/bram --since 2026-11-08T00:00:00Z --calls
curl -4 -sS "http://127.0.0.1:<port>/__token-accounting?session=claude:<id>"
```

The first is the whole history for Claude, Codex and OpenCode; the second is
one window with a row per call; the third is one live session and its
subagents.

**What the pane shows of this** (`cost-page-is-a-bill`, 2026-11-23): the Cost
tab is a bill for a period, not the instrument. It takes `since` from a period
select (7 days, 30 days, all) and shows one headline (sessions, calls, tokens
re-read, dollars at list prices), By session costliest first (subagents folded
into their parent, a note when the peak passed `sessions.suggestAtContextTokens`,
Open mounting `SessionDetail`), By item with chat as the last row, and two
fixed-cost sentences (the instruction floor's share of what main threads
re-sent; the subagents' share). The constrained-environment readings
(`constrained.byModel`) and the per-file reads are **CLI and JSON only** now;
the baselines that follow were taken from the JSON and remain the way to repeat
the comparison. They also quote which lines of `lib.rs` were read (`coverage`,
`libRsNow`), which the report no longer measures; the last commit that does is
`8e61fc41`. The this-session story is
the footer's context figure and its modal. Each turn end also traces `[session-context] op=sample … tokens=`
(the last call's context), so the log carries the curve as it happens. The
shapes and definitions are in `apis.md`. Two matter most: context is
`input + cacheRead + cacheCreation` for Claude and OpenCode, but plain
`input_tokens` for Codex (whose `input_tokens` already includes the cached
part); and attribution only reaches back as far as the state-mirror db, which
on this machine begins 2026-11-07.

**The constrained-environment reading** (Jon's goal of knowing whether Bram
could run on a self-hosted model): `constrained.byModel` reports, per
provider and model, how much context main-thread calls needed (nearest-rank
p50, p90, p99 and the peak), the share of calls and of sessions that never
exceeded 32k, 64k, 128k, 200k and 256k, the floor (context at each session's
first call, which is Bram's own fixed cost before any work), the uncached
tokens a cache-less server would process per call, and the pace. It does not
say whether a smaller model could do the work, and it does not run one.

**The ledger** (`issue-486`, `token-accounting-ledger-in-sqlite`) keeps every
call and read once seen, so a call stays counted after its session file is
gone. It lives at `<app_local_data_dir>/token-ledger/<project key>.db` (on
macOS `~/Library/Application Support/org.xmlui.bram/token-ledger/`). Deleting
it is safe: the next request backfills from whatever session files still
exist, and calls whose files are gone are lost. A call's item is stamped once
it is 10 minutes old (`ATTRIBUTION_SETTLE_MS`), with one exception: a call at
or after the start of the oldest claim still open is left unstamped until that
claim clears, because an open claim reads as 1 ms wide and the call would be
stamped `chat` for good. A Codex call is keyed `<ordinal>:<time>`, so a rollout
rewritten in place can't overwrite an old row. If the ledger can't be opened
or was written by a newer Bram, the report is built from the files and the
trace says `[token-accounting] op=ledger-fallback reason=open-failed|newer-schema`.
`op=ledger` is traced only when a pass stored something.

**Handoff recovery** (`handoff-recovery-instrument`, 2026-11-24). Schema 5
adds three tables the same parsers fill from records they already walk:
`writes` (a Claude Edit, Write, MultiEdit or NotebookEdit whose result was not
an error; a shell command that writes a named file; each file line of a Codex
`apply_patch`, its own tool or quoted in an `exec` script), `searches`
(`history` for the `/__search?` route, `grep` for a pathless Grep, `tree` for
`rg` or `grep -r` with no file) and `turns` (what the user sent: Codex
`task_started`; a Claude user record with text, less compaction summaries,
`isMeta` records, interruptions, task notifications and bare system
reminders). The migration re-reads every Claude and Codex transcript once.
Schema 6 fills the same tables, and `reads`, for OpenCode (each message's
`tool` blocks, `user` rows) and Antigravity (each response's tool calls paired
in order with the `GENERIC` records after it, `USER_INPUT` records), whose
tool names go through the translators the Transcript uses; it reads their
sessions again once.
From them, each `sessions[].items[]` row on a main thread carries a
`handoff` block: how the session stood when the item's work began *in that
session* (`fresh`, `resumed` from an earlier session, or `continued` after
another item; `compactedBefore`), what the draft declared (from the
worklist-history snapshot at the start), and, up to the first edit on any
thread of the session, the calls, the turns handed back, reads sorted into
declared, carrier (`.bram/`) and other, and the searches. Shapes are in
`apis.md`.

What it measures is **handoff fidelity, not result quality.** The result it
follows from (2026-11-24, 216 items since 2026-11-07): rounds of feedback per
item do not move with how concentrated the session was at Start (rank
correlation −0.02 / +0.03 / −0.05 within item-size terciles); they move with
item size (+0.77). So the block asks a narrower question: when a draft is the
carrier between sessions, what did the next session have to recover anyway?
`otherReads.paths` says what the draft failed to carry. It is **an instrument,
not a target**: nothing in the conventions or the guards reads it, and no
agent is told to read less before editing, because an agent that minimized
reads would edit unread files and the measure would improve as the work got
worse. Read it from the CLI:

```sh
bram --token-accounting ~/bram --calls \
  | jq '[.sessions[] | select(.thread=="main") | .items[] | select(.handoff)] | length'
```

**The start is the approved window** (`handoff-start-is-begun`, 2026-11-24).
An item's start in a session is its first main-thread call *inside* an
`approved` claim window naming it. The first build took the start to be the
first call credited to the item, and credits come from every window kind, so
an `iterate:` turn on a proposed item read as the item starting there: one
feedback turn in `b83a76bd` gave `handoff-recovery-instrument` a phantom row
there whose window ran 2.5 hours to the next edit anyone made, and the
session that then built it from the draft read `resumed`. `a42ff20c`'s
reading ("an item resumed from an earlier session recovers four times as
much") used that rule and is superseded by the table below. A session whose
only windows for the item are feedback, a drop, or an approved window no
call fell in (a Start that ran nothing, as in `b83a76bd` at 18:31Z) has no
row; `resumed` means an earlier session has an approved-window call for the
item. The ledger records a window's kind, not its gate, so a **Commit** on an
item the agent pre-marked `applied` is that item's start; and with no
readable claim ledger there are no handoff rows at all, since the kind lives
only there. The worklist-history snapshots were considered as the anchor
(`begunAtMs`) and rejected: the host snapshots only on a new item, a status
change or a removal, so a bare Start stamp is never snapshotted and 72 of 225
credited items had none.

Re-read after the change (2026-11-24, 231 blocks on 219 items, 223 Claude and
8 Codex; the credit rule gave 251 on 225, with 17 `resumed` rows against 8
now). Edited blocks, counted from Start:

| start | blocks | other reads, median (mean) | turns handed back, median (mean) | handed back none |
|---|---|---|---|---|
| fresh (a draft, a new session) | 28 | 2.0 (4.3) | 0 (0.5) | 23 of 28 |
| continued (another item first) | 187 | 1.0 (6.7) | 0 (1.7) | 132 of 187 |
| resumed (approved work in an earlier session) | 7 | 10.0 (17.9) | 2 (4.4) | 2 of 7 |

The first reading's shape holds with the phantoms gone: a fresh session
started from a draft reaches its first edit like a continued one, and the
items begun in one session and worked in another are the lossy handoff, now
five times the undeclared reads on seven blocks (`worklist-plain-words-pane`,
`last-active-only-from-bram-evidence` and Codex's
`pinned-header-standard-everywhere` read 23 to 64 files first; two of the
seven read nothing undeclared). Compaction before the start still makes no
difference (39 blocks, 2.0 other reads median, the same as live windows).
Script: `read_handoff.py` from the `handoff-recovery-instrument` session, run
on `bram --token-accounting ~/bram --calls`.

**Per session, not per item** (`session-orientation-instrument`, 2026-11-24).
The per-item block answers the resumed-item question and cannot answer the
one Jon asked (to what extent a fresh session has less recovery to do in
workflow mode than in freestyle), because freestyle work credits no item. The
`orientation` block on every main-thread session row answers that one from
the same three tables: first call to first project edit on any thread, with
`mode` inferred as `workflow`, `freestyle` or `item-then-chat`. Three things
about it are deliberate. **Mode comes from the claim windows, not from the
attribution of the calls.** An open claim reads 1 ms wide at report time
(`claims_overlapping`), so a report taken while a session's claim is open
shows that session's calls as chat; the first hand pass did exactly that and
classed the session that built the instrument as item-then-chat. The block
tests windows against the span (including windows opened before the
session's first call, the handoff start) and flags `claimOpenAtReport` so a
reading can skip the live row. **Turns are split at Start**
(`turnsBeforeStart` / `turnsAfterStart`), because in workflow mode the
propose and triage exchange is inside the count and would otherwise read as
the agent asking more; the Start turn itself is delivered after the host
writes the claim, so it is the first turn after Start and a workflow
session's `turnsAfterStart` floors at 1. **`folderMode` carries its basis.** On this
machine no folder has a `~/.bram/folders.json` record; this repo is workflow
by its marker, so the inferred mode is the one that varies and the recorded
one is a present-tense fact about the folder. The reading is in the item's
draft; the freestyle sample in this ledger is small (4 to 8 sessions by the
rule used), and the other project ledgers under `token-ledger/` are where it
grows.

**First baseline (2026-11-12, this repo: 247 Claude sessions with 27,545
calls, 286 Codex rollouts with 24,530):**

- Claude's floor is 74-104k (median 81k on `claude-opus-5-5`, 94k on
  `claude-fable-5-1`), so a 32k or 64k window is out before any work starts.
  Of `claude-opus-5-5` calls, 8% fit 128k, 23% fit 200k and 34% fit 256k;
  its peak is 975k.
- Codex's floor is 13-25k (median 18k on `gpt-5.5`), and 56% of its `gpt-5.5` calls fit 128k, 85% fit
  200k and all fit 256k. Its fixed cost is a fifth of Claude's here.
- Cache reads are 94-99% of context. The median uncached tokens per call are
  892 for `claude-opus-5-5` and 1,739 for `gpt-5.5`; a server with no prompt
  cache would instead process the whole context each call (median 363k and
  117k).
- `src-tauri/src/lib.rs`: 29,125 of 114,658 lines are inside test modules
  (25%), counted by an independent script at 29,085. Agents read it mostly
  through the shell: 15.6 MB via shell against 1.8 MB through `Read`, which
  is why `viaShellBytes` is kept apart.

The 2026-10-31 session `ebf9386c`, which the earlier scratch survey put at 786
main-thread calls, reads 793 calls and 382.8M cache-read tokens now: the
transcript kept growing after that survey, and an independent count of its
unique non-synthetic message ids gives the same 793. Its 550 subagent calls
and 73.2M cache-read tokens match exactly.

**Second baseline (2026-11-19, before the instruction trim; window 2026-11-13 to 11-20, 64 sessions, `bram --token-accounting ~/bram --since 2026-11-13T00:00:00Z`):**

- The instruction load the `CLAUDE.md` chain imports, as `constrained.instructionBytes` reports it: `conventions.md` 44,272 bytes (about 11,100 tokens by the report's own estimate), `developing-bram.md` 38,879 bytes before the trim in `developing-bram-rules-only` and 20,060 after, `CLAUDE.md` 10,867, `AGENTS.md` 6,722.
- Floor (context at a session's first call), p50: `claude-opus-5-5` 79,657 over 10 sessions (min 76,847); `claude-fable-5-1` 84,158; `claude-fable-5` 78,173; `gpt-6-astra` 19,757; Antigravity's `Gemini 4 Neon (High)` 23,217; OpenCode's `tidepool-alpha-free` 41,757. For Opus the report splits the floor into about 35,900 native (same provider, other models), 32,700 project and 11,100 conventions.
- Uncached tokens per call, p50: 787 on `claude-opus-5-5`, 1,426 on `claude-fable-5-1`.
- `src-tauri/src/lib.rs` now: 119,544 lines, 31,476 inside test modules (26%, 221 spans). In the window, agents read it in 7 sessions: 70 `Read` calls for 339 KB (26 main-thread, 44 subagent) against 1.6 MB through the shell; 1,644 of the lines read were test lines; `Read` and shell together touched 17.8% of the file's lines.

The comparison this baseline exists for: after the trim has been live for a week of new sessions, the Claude floor should fall by roughly the trimmed bytes' token count (18,819 bytes, about 4,700 tokens at the report's 4 bytes per token), visible in `floorParts.project`; after tests leave `lib.rs`, its test lines go to near zero and the per-session bytes read from it should fall. Compare the same window length, by model.

### Measuring build time, not guessing at it

`scripts/build-timings.sh` prints the four numbers a build-time claim
needs, as a markdown table:

| measurement | what it isolates |
|---|---|
| no-op | cargo's freshness scan. If this already costs seconds, the complaint is not compilation |
| incremental (one line appended to `lib.rs`) | the cheapest edit there is: nothing below it moves |
| incremental, lines shifted (one line inserted at the top) | a mid-file edit, which moves every line below it. Full debuginfo records line numbers, so this may cost much more than the appended row; the gap between the two is the measurement (2026-10-27's mid-file edits built in 34 s to 2m55s) |
| relink only | link time in isolation, which matters because the debug binary is ~70 MB |
| check only (same one-line probe) | type-checking and metadata, with no codegen and no link |
| clean (`--clean`) | everything, dependencies included — the only number comparable across machines and toolchains |

**The rows do not add up, and the script does not pretend they do.** The
obvious derived figure — `incremental − check − relink` as "codegen" — was
tried and came out **negative**, twice: cold (`260.59s` of check against a
`25.48s` build) and warm (`19.66s` check plus `9.91s` relink against a
`23.95s` build). The legs share work: relink recompiles the bin's trivial
`main.rs`, and check runs its own analysis pass. So read `check` and `relink`
as independent scales for type-checking and for linking, and don't subtract
one from another.

The `check` leg needs warming to be a scale at all: `cargo check` keeps
separate fingerprints, so a check issued right after a build type-checks the
whole crate from nothing. The script warms that cache first, which is why the
cold `260.59s` above is not the number it reports.

**What these rows settle, and what they don't.** `check` is the row that
decides whether crate size is worth attacking, because it is the cost that
does **not** shrink when files are split *within* one crate: `lib.rs` →
`lib/*.rs` stays a single compilation unit, and rustc type-checks and
codegens the whole of it either way. A module split buys readability and
nothing in build time. Only separate crates — a workspace — shrink the unit,
which is a much larger change and should be taken on a number, not a hunch.
The debug profile (`codegen-units`, `debug = "line-tables-only"`) is the other
lever, and it wants the same treatment: measured, not guessed.

Restoring a probe is itself an edit, so after each restore the script runs one
untimed build before the next timed row. Before 2026-10-27 the relink row ran
straight after the incremental probe's restore, so its number may include a
recompile; compare it with earlier runs with that in mind.

The incremental leg restores `lib.rs`'s exact bytes from a saved copy via
a trap, so an interrupted run still leaves the tree as it found it, and a
dirty tree's edits survive rather than being discarded. `--clean` builds
into a scratch `CARGO_TARGET_DIR` and removes it afterward
(`--keep-scratch` keeps it), so it cannot disturb the target dir you
actually build into.

**A before/after claim about build time is made with this script, not
from memory.** That is the same rule §Perf diagnosis ordering states for
the pane — the baseline is a commit, recorded with the instrument that
will verify the "after" — applied to the one performance question that
has no trace to read, because builds happen on the host before the app
exists. Before this script, every slow-build report (#451) was a feeling.

Run it on demand, not in CI: like `scripts/setup-harness.sh` and the
membership starter check, it needs a machine that can build, which is
not what the workflows have.

### When builds get slow, check `target/debug/deps` first

Cargo never deletes old build artifacts, and `rustc`, the linker and
`cargo check` list `target/debug/deps` on every invocation. On
2026-10-27 that directory held 982,330 files (119 GB), and it, not the
code, was why builds had crept from seconds to half a minute (#452). The
library rebuild used 4.3 s of CPU in 10.8 s of wall time. Neither
`-Z time-passes` nor `-Z self-profile` sees that gap, because both time
work, not waiting. macOS `sample` on the running `rustc` found it in
`__getdirentries64` under `rustc_session::search_paths`.

`cargo clean --manifest-path src-tauri/Cargo.toml --profile dev` fixed it.
The full rebuild afterwards took 40 s, and then:

| | before | after |
|---|---|---|
| library rebuild | 10.6–10.9 s | 2.4 s |
| incremental (appended) | 24–34 s | 3–8 s |
| relink only | 7–8.5 s | 0.5 s |
| check only | 16–20 s | 1.5 s |

The directory grows back by about 360 files per build. `scripts/build.sh`
logs the count as `deps_files` and prints a warning past 100,000 files
(set `BRAM_DEPS_WARN` to change that). It never cleans on its own,
because a clean forces a full rebuild. Earlier build-time numbers in this
section, and any profile or crate-split argument resting on them, were
measured on the polluted directory: re-measure on a clean one before
relying on them.

That warning missed the next incident. On 2026-11-03 a Windows rebuild
failed with `There is not enough space on the disk. (os error 112)`, at
0.2 GB free of 476 GB, while `deps` held 1,713 files. The space was in
bytes, not files: lib-test PDBs of 92 to 167 MB from earlier tips, seven
renamed exes, and 10.5 GB in a stale `target/debug` tree. And the check
was bash-only, so the Windows build never ran it, and it looked only at
`deps`. Both `scripts/build.sh` and `scripts/build.ps1` now log
`target_bytes`, `free_bytes` and `stale_debug_tree_days`, and warn before
building when free space is under 5 GB (`BRAM_DISK_WARN_GB`) or the
target dir is over 20 GB (`BRAM_TARGET_WARN_GB`).

On Windows the stale tree is `src-tauri\target\debug`. The Windows launch
builds and runs `target\x86_64-pc-windows-msvc\debug`, so nothing uses
the plain `debug` tree and it is safe to delete outright.

`build.ps1` also moves a running Bram's exe aside, and it has to move
both names. Cargo links `deps\bram.exe` and uplifts it to
`debug\bram.exe`. On 2026-11-03, with only the `debug` name moved, the
`deps` name still mapped the running image and the link failed twice
with `LNK1104: cannot open file '…\deps\bram.exe'`. Moving both let it
link in 10 s. The moved copies are `bram.exe.old-<timestamp>`; each run
deletes the ones no process holds. It refuses to move anything when free
space is under 2 GB, or under the largest `free_bytes_used` a logged
build recorded, because a build that then fails for space would leave no
exe to relaunch. If a build fails anyway with the exe gone, it moves the
copies back.

## Hand-testing the Worklist gate

The gate's selection matrix — which buttons light for which combination of
items, shared files, and lifecycle state — is exercised by the walkthrough
in `docs/worklist-gate-walkthrough.md`: a demo-instance board built from
starters, phase-by-phase expectations, deliberate wedge attempts, and
teardown trace greps. Born as the 0.5.3 release gate (three findings, all
fixed in-run).

**Run it on demand, not before every release** — when a field report or a
change to the gate surfaces calls for it, and only the phases that report
points at. Field reports have been finding the gate's bugs (#432, #433,
#434); the reasoning is in
[`decisions/2026-10-13-gate-walkthrough-on-demand.md`](decisions/2026-10-13-gate-walkthrough-on-demand.md).
Its graduation target is still an automated test on transient instances,
per the harness pattern below; the host-observable half could graduate
first.

## Developing and testing the startup dance

Startup — Setup seeding a project, hook registration, currency and
staleness checks, the needs-setup and first-run banners — was for a
long time the least testable part of Bram, and it shows in the issue
record: #99, #102, #173, #211, #247 and #249 were all found by a
person noticing, several of them after shipping. #249's gate 1 is the
representative artifact, a hand-run expectation table scored "3 of 4
pass, 1 real finding".

The reason it stayed manual is that verifying startup appeared to
require restarting *your own* Bram — which kills the agent session
doing the verifying. It does not.

### Run a second instance against a throwaway project

`bram <path>` takes a project root (`determine_project_root`,
`src-tauri/src/lib.rs`), and there is no single-instance guard. Each
instance binds its own loopback port and writes its own
`resources/.bram-port`. So a full Bram can run against a scratch
directory while your working session keeps going, untouched:

```sh
mkdir /tmp/scratch-project      # a plain folder works; Bram asks Workflow or Freestyle
BRAM_TRACE=1 BRAM_USER_STATE_DIR=/tmp/scratch-user-state ./bram /tmp/scratch-project
```

`BRAM_USER_STATE_DIR` keeps the folder's mode record (decision
2026-11-22) out of your own `~/.bram/folders.json`; the harness sets it
for every launch.

Two details that are easy to get wrong:

- **`BRAM_TRACE=1` is belt-and-braces, no longer load-bearing.** Traces
  default ON (they were opt-in until 2026-08-26), so a scratch project
  with no `.bram.json` traces without it. Keeping the variable pins the
  intent against the project setting and costs nothing — and nearly
  every startup assertion worth making reads the trace.
- **Kill by PID, never `pkill bram`.** Your own session is a `bram`
  process too.

### The stale-binary trap

`cargo build` replaces the binary file, but a running process keeps
executing the inode it started with. A Bram launched before your build
will happily keep running the old code, and its behavior looks like a
real result. Before trusting any startup finding, check the binary's
mtime against the process start time. This is the concrete form of the
rebuild-and-relaunch rule above; the rule says to relaunch, this says
why a stale run is so easy to mistake for a genuine one.

### Startup is observable without the UI

Setup's effects are entirely inspectable over the loopback port, which
is what makes them assertable:

| what | how |
|---|---|
| installed / needs-setup / currency flags | `GET /__enhance/status` |
| run Setup headlessly | `GET /__enhance/run?force=true` |
| what Setup seeded | the file tree (`.claude/`, `AGENTS.md`, `CLAUDE.md`, `resources/.worklist-authorization.json`) |
| what startup did | `resources/bram-traces/bram-trace.log` |

The status says *which* check failed, not only that one did (#465):

| field | meaning |
|---|---|
| `claudeDocsCurrent`, `menuHookRegistered` | the two halves of `claudeNeedsSetup` that were once invisible (`hookRegistered` and `coreInstalled` are the others) |
| `setupReasons` | stable codes, computed beside the verdict for the providers `providerNeedsSetup` consults: `not-installed`, `claude-hook-missing`, `claude-menu-hook-missing`, `claude-instructions-stale`, `codex-hook-missing`, `codex-developer-instructions-missing`, `codex-instructions-stale`, `opencode-plugin-missing`, `opencode-instructions-missing`, `antigravity-hook-missing`, `antigravity-rules-stale`. The banner and an agent read this one list |
| `runningVersion`, `checkoutVersion`, `processOlderThanCheckout` | the process's `CARGO_PKG_VERSION` against `src-tauri/Cargo.toml` beside the on-disk `app/` root; `checkoutVersion` is null when serving the embedded tree. Compared numerically |
| `providerSetupKind` | `repo-setup` or `restart-older-process` (the banner offers no Run Setup button there) |

A process older than its checkout can't be produced by the harness's
pristine scenarios; raise the worktree's `src-tauri/Cargo.toml` version
under a running `./bram` launch and read the status.

`/__enhance/status` fields answer *different questions* and can
legitimately disagree — a fact that was itself a bug for a while.
`claudeNeedsSetup` / `codexNeedsSetup` are about installation currency
and key on `core_installed` (the worklist authorization file plus
per-provider hook registration). `firstRun` asks whether this project
has ever been managed at all. Before 2026-08-20 `firstRun` keyed only
on `.bram.json` / `.xmlui-desktop.json` — the *settings* files, written
when a setting is first saved and never by Setup — so a successful
Setup left the "Bram is starting for the first time in this repo"
banner up, with the banner's own text claiming Setup writes
`.bram.json`. Same shape as #211.

### The harness

`scripts/setup-harness.sh` automates the above: per scenario it creates
a pristine temp project, launches the locally built binary against it,
drives Setup over the port, asserts, checks that a second Setup is
byte-idempotent, and tears down (keeping the directory on failure).

```sh
scripts/setup-harness.sh                 # all scenarios
scripts/setup-harness.sh pristine_git    # one
BRAM_BIN=/path/to/bram scripts/setup-harness.sh
```

Exit status is the number of failed assertions. Scenarios vary the
*starting state* rather than the steps, because that is where the
historical failures were: `nogit_undecided` (a plain folder: Bram
wakes, asks, seeds nothing; decision 2026-11-22, #513), `nogit_freestyle`
(Freestyle chosen: the record written, still nothing seeded, a second
launch reads the record), `nogit_workflow` (Workflow chosen: `git init`,
Setup, the record says it created the repo, `repoUnborn` for the First
commit offer), `subfolder` (inside a repo but not its root, refused and
named as such, #448), `pristine_git` (an unseen repo: Setup waits for
the choice, then lands), `already_setup` (the cross-machine re-run from
#249; a marker with no record is workflow without asking),
and `nested` (a managed parent). The refused scenarios find the port
from Bram's stderr
(`[bram] loopback port=`), since a refused launch writes no port file.
A refused or held launch opens no trace file either; with `BRAM_TRACE=1`
set explicitly the trace lines go to stderr instead, so a scenario's
`<work>/<scenario>.log` carries the pane's side of a refusal (what it
fetched, what it saw).
Every launch sets `BRAM_USER_STATE_DIR` under the work directory, so no
scenario's mode choice reaches your own `~/.bram/folders.json`; the
spawn refuses to run without it.

The assertions are headless, but the pane is where a person checks the
banners. `HARNESS_SHOTS=<dir> scripts/setup-harness.sh` (macOS) writes
`<dir>/index.html`, a narrative of the run: every scenario with its
assertions folded under it, and at each scenario's `snap` points a
capture of the launched window (found by the spawned PID) under one
line saying what the pane should show. A snap is taken only where the
pane shows something not seen earlier in the sequence; every scenario
asserts whether or not it is pictured. Captures are scaled to
`HARNESS_SHOT_WIDTH` pixels wide (default 1200) and need Screen
Recording permission for the terminal running the harness.

The checked-in copy is `site/harness/`, written by
`HARNESS_SHOTS=site/harness scripts/setup-harness.sh` and committed when
the startup surface changes; the Pages workflow (`.github/workflows/pages.yml`,
triggered by `site/**`) publishes it at
<https://judell.github.io/bram/harness/>. The window titles carry the
run's temp paths, so a re-run always differs byte-wise.

Every assertion traces to a bug the record actually caught, which is
the standard for adding another one. Notably `already_setup` asserts
that re-running Setup leaves **tracked** files unmodified — #249's real
failure — while untracked seeded files are expected on a fresh project.

Two boundaries worth keeping:

- **The source repo is deliberately not a scenario.** `is_source_repo`
  takes a different path (#102) and pointing the harness at it would
  dirty your working tree.
- **It is not wired into CI**, because launching the app needs a
  windowing session. It is a command you or an agent runs on demand.

When a startup assertion fails, prefer fixing the *fixture* over the
product until you have shown the failure reproduces outside the
harness — the first `already_setup` failure was the harness committing
its own live trace log, not Setup churn.

## The synthetic-testbed method: drive a real instance, read its trace

**This is the default way to develop a pane or interaction change — not
an occasional technique.** For anything a user sees or clicks, stand up
a throwaway Bram showing the *whole range* of the feature's states at
once, drive it by hand, and refine against its trace. The startup-dance
section above is one *scripted* application of the second-instance
pattern; this is the general, *exploratory* loop it belongs to. Jon,
after a first sitting that reshaped a surface in minutes: "just
absolutely the way to develop."

### The loop

- **Stand up a second full Bram** with the standard synthetic fixture:

  ```sh
  scripts/demo-instance.sh new full-board --from all
  scripts/demo-instance.sh launch
  ```

  This is the startup-dance second-instance pattern generalized past
  startup. The generated fixture's `resources/worklist.json`,
  `resources/.claim-intervals.json`, and `refs/bram/claims/*` display
  disjoint entanglement, a true dependency, supersession, unattributed
  work, many simultaneous claimants, and an expired authorization **on
  one board** — the range a scripted test would cover one case per
  assertion, laid out for the eye simultaneously.
- **The human drives it as a clueless user** — clicking around,
  misclicking, hitting real states. This is the fuzzer. It finds what
  scripted expectations miss because it moves the way hands actually
  move, not the way a test author predicted they would.
- **The agent reads the trace, not the screen.** The orchestrator
  watches the demo instance's
  `resources/bram-traces/bram-trace.log` and diagnoses from
  host-observable evidence — the log-first drill, run live instead of
  post-mortem.
- **Edits land in seconds.** Under the `./bram` symlink launch the demo
  serves `app/**` from the *source* repo's disk (`helpers.js`,
  `*.xmlui`, `vendor/**`) per request, so an edit shows on a pane reload
  with no rebuild and no relaunch — the reload boundary this doc already
  establishes, turned into a development cadence. Edit → reload → look →
  refine, tightened to the length of a reload. (Rust still
  rebuilds+relaunches; the pane does not.)
- **Save or reset on one word.** `scripts/demo-instance.sh capture
  <name>` parks a stumbled-into state as `scenario/<name>`;
  `scripts/demo-instance.sh reset` rehydrates the active scenario byte
  for byte, including its claim refs and ignored scenario-owned
  `resources/` sidecars, while preserving the running instance's port
  and trace files. Each probe can start clean without throwing away a
  finding.

### Why it's the way, not a technique

- It makes the *render-what-the-reader-sees* rule (in
  `app/__shell/conventions.md`) continuous. A green test verifies
  behavior; this verifies communication, live — the half a passing spec
  cannot reach.
- It puts the human on realistic input and the agent on tireless
  observation — each doing what it is best at.
- It turns the trace from a forensic artifact into a live conversation.

### Receipts (proof, not decoration)

In its first sittings the method surfaced, in minutes each:

- the terse-strip + `tooltipMarkdown` redesign — five iterations
  against live renders, each visible on reload;
- an accidental **Drop that could not be canceled** — destructive, a
  ~90s agent turn, and Escape never routed to the agent's PTY (#340);
- an **env-inheritance bug** that silently disabled the demo agent's
  transcript.

None were reachable by reading code; all were obvious the moment a
human drove an instrumented instance.

### Two launch-hygiene requirements the method itself surfaced

- **Scrub `CLAUDE_CODE_*` on launch.** An agent-launched instance
  inherits the parent's `CLAUDE_CODE_CHILD_SESSION` and its siblings;
  the demo's own agent then reads the marker, concludes it is a child
  session, and disables transcript saving. Launch with
  `CLAUDE_CODE_CHILD_SESSION`, `CLAUDE_CODE_SESSION_ID`,
  `CLAUDE_CODE_BRIDGE_SESSION_ID`, `CLAUDE_CODE_MESSAGING_SOCKET`,
  `CLAUDE_CODE_MESSAGING_TOKEN`, `CLAUDE_CODE_ENTRYPOINT`, and
  `CLAUDE_CODE_EXECPATH` unset (`env -u …`). (#339) `demo_instance.py`
  does this, and drops the session ids the other agents' shells carry
  (`CODEX_THREAD_ID`, `OPENCODE_SESSION_ID`,
  `ANTIGRAVITY_CONVERSATION_ID`, `ANTIGRAVITY_ROOT_CONVERSATION_ID`).
- **Kill by PID, never `pkill bram`** — your working session is a
  `bram` process too (the same trap the startup-dance section names).

### Institutionalization (#339)

`scripts/demo_instance.py` is the platform-neutral fixture engine;
`scripts/demo-instance.sh` and `scripts/demo-instance.ps1` are the thin
platform launchers. The default fixture lives beside this checkout at
`../bram-demo-instance`; put `--repo <path>` before the verb to use a
different location. The useful verbs are:

| verb | effect |
|---|---|
| `new <name> --from <starter>` | create and hydrate a scenario; repeat `--from`, or use `--from all` |
| `use <name>` | discard the live probe and hydrate `scenario/<name>` exactly |
| `add <starter>` | add another synthetic state to the live board; it is temporary until captured |
| `capture <name>` | park the current worktree, worklist sidecars, and claim boundaries as a scenario |
| `reset` | rehydrate the active scenario |
| `status [--json]` | report scenarios, active state, item/ref counts, PID, and log path |
| `launch` / `stop` | start the real binary or stop only its recorded PID |
| `prune [--match GLOB] [--keep N] [--dry-run] [--gc]` | remove scenario branches matching the glob (default `check-*`, the starter check's boards), keeping the newest N by name and never the active scenario; captured scenarios are untouched unless named. `--gc` then reclaims the space |

The starter names are `disjoint-entanglement`, `dependency`,
`supersession`, `unattributed`, `many-claimants`,
`expired-authorization`, `ambiguous-duplicate` (identical-context
duplicate placements — the one membership shape no wild board reliably
produces; see `docs/attribution-model.md` §4), `reedit-own-lines`
(one item's file created then re-edited across two claim windows —
judell/bram#367's double-count shape, kept as its regression fixture), `multi-file`
(one begun item over five files: two modified, one new, one large diff,
one listed but untouched, so its files table shows every row state),
`new-file-left-out` (judell/bram#419: one started item with a new file and
a tracked file, a second started item that edited that tracked file without
declaring it; those lines are unowned, so the first commits alone, and its new
file must be in the commit),
`chat-edit-in-item-file` (judell/bram#273 — one item edits a file in two
claim windows with a chat-turn edit to the same file in between, so the
item's lines and the unowned chat lines sit side by side), and
`committed-outside` (judell/bram#406: one row whose work landed through a
plain `git commit`, and one begun-then-reverted row that must not read as
landed), and `joint-owner-committed` (judell/bram#432: two items approved in
one click whose owner of the shared file has since committed and left the
board, a partner with no changes, and a later, separately approved item on
the shared file whose commit must not be refused), and `entangled-with-unowned`
(two begun owners of one file plus a third hunk written with no claim open:
each row alone is refused, naming the other owner, while committing both
together takes the whole file, the unowned hunk included; Codex's acceptance case for issue-425-retire-replay),
and `membership-unanswerable` (judell/bram#437: one begun item declaring a
file it hasn't created yet, another declaring a new file an ignore rule
hides; both once failed every membership compute, so the gate refused all
commits as "no membership answer"), and `foreign-dot-bram` (judell/bram#469:
a `.bram/` holding another tool's files, with no Bram marker, beside a live
board in `resources/`; Bram must hold the start and write nothing into either
folder. It's left out of `--from all`, since it forces the old layout).
For example, a focused board is:

```sh
scripts/demo-instance.sh new ordering \
  --from disjoint-entanglement \
  --from dependency
scripts/demo-instance.sh launch
tail -f ../bram-demo-instance/resources/bram-traces/bram-trace.log
# Human explores; agent reads the trace.
scripts/demo-instance.sh capture ordering-found-cancel-gap
scripts/demo-instance.sh reset
scripts/demo-instance.sh stop
```

On Windows, use the same verbs through
`scripts\demo-instance.ps1`. Build first with `scripts\build.ps1`, which
sets up the VS developer environment itself. The launcher refuses a
half-build where `bram-guard.exe` is newer than a locked `bram.exe`,
naming existing Bram PIDs rather than killing them; the shared engine
refuses a stale binary (see below). On
every launch it verifies a directory junction named `app` beside the
target-triple debug executable, pointing at this checkout's `app/`.
That is the Windows disk-serving equivalent of Unix's repo-root
`./bram` symlink: no privileged symlink, and no hardlink left stale when
Cargo replaces the executable. If this workflow changes on macOS/Linux,
its automated launcher smoke runs here; if it changes on Windows, run
the corresponding PowerShell launch smoke on Windows before calling it
done.

Both launchers delegate process creation to the shared engine, which
also refuses a stale binary: one older than the newest git-tracked file
under `src-tauri/`, committed or not, since under the symlink (or
junction) launch `app/**` is served from disk and only the Rust can make
the binary stale. The refusal names that file. Until 2026-10-13 the test
was "older than HEAD's commit time", which refused after scripts- and
docs-only commits and missed uncommitted Rust edits. It
captures stdout/stderr under the demo repo's git directory, records the
exact child PID, enables tracing, and removes
`CLAUDE_CODE_CHILD_SESSION`, `CLAUDE_CODE_SESSION_ID`,
`CLAUDE_CODE_BRIDGE_SESSION_ID`, `CLAUDE_CODE_MESSAGING_SOCKET`,
`CLAUDE_CODE_MESSAGING_TOKEN`, `CLAUDE_CODE_ENTRYPOINT`, and
`CLAUDE_CODE_EXECPATH`. A nested demo agent therefore saves its own
transcript instead of mistaking itself for the parent session.

The durable scenario library is **git branches** (`scenario/<name>`),
strictly more powerful than regenerate-from-script because a branch
captures real *stumbled-into* states, not only synthesized ones — the
externalized-context principle applied to fixtures. A scenario branch
retains the clean boundary, every claim tree, and the pending-work tree
in one commit ancestry. `use` checks out its tip detached, performs
`git reset --mixed <boundary>` so Bram sees pending work, and recreates
only that scenario's `refs/bram/claims/*`. The generated repository has
a conspicuous marker and no remote; every destructive verb verifies
both facts and the exact git toplevel before acting. Transfer a scenario
branch with ordinary Git plumbing (for example, a bundle), but never add
an upstream to the disposable instance.

**Layout.** A scenario branch stores the board under `resources/`, the
0.8.3 layout, so every capture stays valid for both binaries. Hydration
(`new`, `use`, `reset`, `capture`) moves it into `.bram/` the way the
mover does: `.gitignore` = `*` first, then the entries, then
`.migrated-from`, so the demo's binary never runs the mover on it. The
live port and traces survive in either folder. `capture` reads the board
from whichever folder is live and writes it back at the `resources/`
paths, so a board captured in either layout gives the same tree. Pass
`--legacy-layout` to hydrate the 0.8.3 way and exercise the real mover.
`reset` and `capture` repeat the active layout; `new` and `use` default
to `.bram/` (judell/bram#469).

### Switch matrix

`scripts/switch-matrix.py` drives the session-switching matrix from
[`decisions/2026-10-27-bram-chooses-the-session.md`](decisions/2026-10-27-bram-chooses-the-session.md)
against a demo instance with the real agent CLIs, and checks the trace after
each step. It launches the demo with `BRAM_TEST_DRIVE=1`, which turns on
`POST /__test/{switch,reload,new-session,turn}`. These call the same functions
the pane's clicks do, and are off otherwise (see `authorization.md`).

```sh
python3 -I scripts/switch-matrix.py --no-turns --agents claude,opencode   # no model turns
python3 -I scripts/switch-matrix.py --agents claude,opencode              # adds New session, fresh partners, delete
```

Every agent runs unless `--agents` names fewer, so a plain run needs all four
CLIs signed in.

The cases: a plain switch; New session for each agent (named on its id, brief
delivered to that session; Claude's also released when the composer is drawn);
fresh partners (started, grouped with and
named after the Claude session); resuming a group member by id, including
Codex → OpenCode in a group of three or four; OpenCode and Antigravity marked
current at launch;
no-group fallback by id, with the offer up; a reload clearing the offer;
deleting the running session refused; deleting a grouped one taking it out of
its group; the offer's Add and the Sessions row's Leave. Across the whole run, no `launch-timeout`, `launch-exited`,
`boot-held-restore` or `rebound` may appear.

Exit status is the number of failed checks; on failure the demo stays up. Cases
that deliver a brief or catch-up start a real model turn; `--no-turns` skips
them. The script waits for each launch to settle before the next step, as a
person would: driving faster produced failures that weren't Bram's. It needs a
windowing session, so it runs on demand, not in CI. Record new failures in the
decision note, not as new items, unless one blocks a release.

### Membership starter checks

`scripts/membership-starter-check.py` turns the starters into a regression
check for line ownership. It hydrates one board with every starter that
doesn't hold the start (or the ones named with `--starter`), launches the locally built Bram on it, waits for
a fresh membership compute, and checks `/__worklist` against
`EXPECTATIONS` in `scripts/demo_instance.py`: each path's owners and its
single, joint and unowned line counts, paths that must have no entry, and
selected items' `willCommit`. Any give-up (`op=membership … reason=`),
unexplained line or conservation breach in the run's trace fails it too.

```sh
python3 -I scripts/membership-starter-check.py
python3 -I scripts/membership-starter-check.py --starter new-file-left-out
```

The exit status is the number of failed checks. On failure the demo is left
running on the failing board. After a passing run it prunes its own boards to
the newest three (`prune --match 'check-*' --keep 3`); a failing run prunes
nothing.

**When to run it:** after a change to the membership engine, claim capture or
the board serve, and before a release that touches them. The Rust tests cover
the line rule's pure functions; this covers the integration they can't reach,
which is where judell/bram#437 lived (the engine's scratch-index seed failed
on two ordinary board shapes, and the field found it first).

**One board is a canary.** All starters share one compute, so one broken
starter can fail them all, as `membership-unanswerable` would have before
#437. Rerun with `--starter` to narrow it down.

**Adding a starter means adding its expectation** in the same change, written
from what the starter is meant to show. When the engine and the table
disagree, read the starter first: the table is a claim about intended
behaviour, not a recording of current output. It can't check anything the pane
computes (the board header, strip wording); those stay rendered checks.

It needs a windowing session, so it runs on demand, not in CI, like
`setup-harness.sh`.

### Forcing the suspicious-silence banner

The footer's "terminal is suspiciously silent" banner normally needs a real
silence with the terminal hidden. To raise it on demand, **Shift-click the
button that hides the terminal**, while the terminal is showing. A plain click
hides it with no banner, and a Shift-click that shows it does nothing extra.

This is a deliberate self-test (`app/main.js`, `postSuspiciousSilenceSelfTest`).
It posts the banner's message from the parent shell to the pane, and doesn't
touch the live turn or the host's detector. It logs `op=self-test-dispatched`
and an `op=warn` with `provider=self-test`. **Open terminal** clears it, the
same way it clears a real one.

For a footer layout check, start a slow turn first (`sleep 120` in the agent's
shell), so the banner sits beside "working…", then resize the window. The
trace's pass condition is no `flip:true` and no `wide` on
`transcript-split-height`. An overlap inside the footer doesn't overflow the
page, so the trace can't see it: a person has to look. On 2026-10-31 this test
showed the jitter fixed while **Open terminal** still sat on top of the status
label (footer-silence-banner-overflow-jitter).

### A bare folder for freestyle

The git scenarios above cannot stand up a plain directory with data in it
and no `.git`, the folder the freestyle mode is for. The `freestyle-survey`
starter does. Its seed is `scripts/fixtures/freestyle-survey/folder/`, Elle
O'Brien's CC0 course-survey demo (a README, `data/survey.csv` with 219 rows,
an empty `scripts/`), vendored verbatim.

```sh
python3 scripts/demo_instance.py --repo ../bram-freestyle-survey new survey --from freestyle-survey --bare
```

- **`--bare`** materializes `folder/` into the fixture directory (default
  `../bram-freestyle-survey`; `--repo` overrides) with no `.git`, and writes
  `.bram-demo.json` with `"bare": true`, the starter and the name. The
  starter is bare-only: without `--bare` it fails, and `--from all` never
  includes it.
- **Verbs that apply:** `status`, `launch`, `stop`, `reset`. `launch` is the
  same `launch_demo` (env scrub, PID record, `trace_in_source` line); the
  runtime files (`process.json`, `bram.log`) live in the fixture's `.bram/bram-demo/`.
  `reset` deletes everything except `.bram/` and the marker and re-copies
  `folder/` byte for byte, so the agent's scripts, figures and `CLAUDE.md`
  go.
- **Verbs that refuse** on a bare fixture: `use`, `add`, `capture`, `prune`
  ("bare fixture: nothing to park").
- **The python check.** `launch` first runs `python3 -c "import pandas,
  matplotlib"` in the fixture and refuses with `python3 -m pip install
  pandas matplotlib` if it fails; it installs nothing. Otherwise the agent
  spends the demo installing packages.
- **The runbook** is `scripts/fixtures/freestyle-survey/RUNBOOK.md`, beside
  `folder/`, never inside it: it holds the answer key (CC BY 4.0, see
  `ATTRIBUTION.md` there).
- **`--git`** materializes the same folder with a `git init` and one commit
  of its contents, so the chooser's Workflow card can be seen both ways: in
  a bare folder it says it will create a repo; in a `--git` fixture it does
  not. Make two fixtures (`--repo` names each) to compare them side by side.
  `reset` re-runs the init.
- **The fixture's `.bram/` carries Bram's marker** (`.gitignore` = `*`),
  written by the runtime-root resolver. Without it the host reads the demo's
  runtime folder as another tool's `.bram/` and holds the start
  (`state-held obstacle=foreign-dot-bram`, judell/bram#469).
- **What a launch looks like since freestyle-mode-host** (2026-11-22): the
  window opens, `/__enhance/status` reports `mode: "undecided"` and
  `projectFolder.kind: "not-git"` (or `"ok"` with `--git`), the trace carries
  `[auto-setup] op=skip reason=mode-undecided`, the port lands in
  `.bram/.bram-port` (the owner lock in `.bram/bram-port.lock`, since there
  is no git directory to hold it), and the agent starts. Before that date the
  launch was refused (`[bram] op=autostart-held reason=not-git` in
  `bram.log`), which was the baseline the host work was measured against.
- **The mode record.** Launch with `BRAM_USER_STATE_DIR=<scratch>` to keep a
  demo's choice out of your real `~/.bram/folders.json`; the launcher
  inherits it. Without it, the choice you click is recorded for the fixture's
  path on this machine, and the chooser won't show again until that row is
  removed.

### Relationship to the scripted sections

The Worklist-gate walkthrough and the startup-dance harness are
*scripted* checks with fixed expectation tables — good for regression,
weak at discovery. This is their *exploratory* complement: unscripted
human driving against the full state range, for finding what you didn't
know to script. The two feed each other — graduating a finding here
into a `scenario/` branch or a harness assertion is how an exploratory
discovery becomes a durable regression guard.

## Capturing terminal specimens

Bram reads agents' screens: terminal attention (`terminal_attention_prompt_shape`
in `lib.rs`), the launch gate, the boot-prompt holds. Its markers must come
from **captured specimens, never guesses** (the rule the trace vocabulary's
`terminal-attention` row states). A specimen is what a CLI actually draws, at
a known version, ANSI-stripped.

There are two sources:

- **The candidate inventory.** Unmatched idle screens are logged as
  `[terminal-attention] op=candidate preview=…`. Grep every project's trace
  archives for the screen you're after. Claude's "⚠ Your login expires in 3
  days · run /login to renew" turned up this way (2.1.296).
- **A deliberate capture.** `scripts/capture-terminal-specimen.py` runs a
  command under a pseudo-terminal of fixed size (120×40 by default) and
  writes the raw bytes and an ANSI-stripped `.txt`:

  ```sh
  python3 -I scripts/capture-terminal-specimen.py /tmp/spec/claude 15 -- claude
  python3 -I scripts/capture-terminal-specimen.py --keys $'\r' --after 4 \
      /tmp/spec/codex 12 -- codex
  ```

**Reach a state without touching a real account.** Point the CLI at a
throwaway config directory and unset the API keys. Most states are a few
fields of config away:

| State | Setup |
|---|---|
| Claude logged out | `CLAUDE_CONFIG_DIR=$(mktemp -d)`, unset `ANTHROPIC_API_KEY`, and pre-set onboarding and folder trust in its `.claude.json` (`hasCompletedOnboarding`, `projects."<dir>".hasTrustDialogAccepted`). Otherwise the first-run theme picker and the folder-trust prompt come first. |
| Codex logged out | `CODEX_HOME=$(mktemp -d)`, unset `OPENAI_API_KEY`, and pre-trust the folder in its `config.toml` (`[projects."<dir>"] trust_level = "trusted"`). |
| Antigravity logged out | Use the whole-screen specimen in `docs/agent-specimens/antigravity/logged-out.txt` (Antigravity CLI 1.4.12); it offers Google OAuth or a Google Cloud project. |
| Antigravity folder trust | Use a fresh workspace with no trusted-workspace entry; see `docs/agent-specimens/antigravity/first-run-trust.txt` (CLI 1.4.12). |
| Antigravity resume picker | Open the conversation picker at an idle composer; see `docs/agent-specimens/antigravity/resume-picker.txt` (CLI 1.4.12). |
| Antigravity approval prompts | The `permission-prompt.txt` snapshot is an ordinary working screen, not an approval dialog. Use the captured file approvals (`approval.txt`, `tool-write-approval.txt`, `tool-edit-approval.txt`, `tool-shell-approval.txt`) or command approval (`command-approval.txt`), all Antigravity CLI 1.4.12. |
| A first-run prompt | the same throwaway directory with nothing pre-set |
| An OpenCode dialog | At an idle composer, Ctrl+P opens the command palette, and Ctrl+X then `m`, `l` or `a` opens the model, session or agent list. Bram drains its tail on every keystroke, so capture what is drawn after the last key, not the whole stream. |
| OpenCode logged out | No such screen in 2.1.4. With empty `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` and `XDG_CACHE_HOME`, it prints a stack trace (`cli.server-connection.resolve`) and exits before drawing its composer. With a real config, it runs its free models without signing in. |

Capture from an empty working directory, so the Bram repo's own trust state
doesn't interfere. The same environment works for a demo instance:
`env -u ANTHROPIC_API_KEY CLAUDE_CONFIG_DIR=<dir> scripts/demo-instance.sh launch`.
Set `shell.startupPolicy` to `newSession` in its `.bram.json`, because Bram
resumes from the real session history, which the throwaway config doesn't
have ("No conversation found to continue").

**What the specimens taught the first time** (terminal-attention-login-screen,
#448): a logged-out Claude 2.1.310 draws **no** login screen. It opens its
normal composer, and only the footer says "Not logged in · Run /login", which
is why the launch check reported success. Codex 0.163.0 draws a full sign-in
screen whose Enter starts the sign-in. Guessing would have got Claude wrong.

**Then pin it.** Write the markers against the stripped text, anchored to the
end of the screen where a live prompt puts its footer. Pin the specimen
whole in a test, along with a near-miss: a reply that merely quotes the text,
followed by the composer's chrome, must not match. Record the CLI version in
the comment beside the markers.

## Receipts behind the rules

One section per rule in `developing-bram.md`, holding the stories, numbers, dates and shas that explain why it exists. Read when a rule is questioned.

### Receipts: Code organization

Backs the rules in *Code organization*: the surfaces, delegators, failure modes, post-edit ritual and displayed state.

**The surfaces (xs hoisting).** Top-level `function foo(...)` declarations in `Globals.xs` auto-hoist onto `window.foo`, but that binding is engine-scoped: it makes `foo` bare-callable from XMLUI attribute expressions and lets an xs name shadow a helpers.js export, yet the function is NOT reliably reachable as `window.foo(...)` from real-JS contexts in helpers.js. Live receipt (2026-08-20): a helpers.js click path calling `window.initCloseIssueState(...)` failed with "is not a function" though the xs declaration existed; the fix was a self-contained helpers.js replica. Code that must be callable from both sides lives in helpers.js, never in Globals.xs.

**Delegators.** The `Globals.xs` of today has zero delegators — the fossil set from a prior model was pared away during the host-route migrations. The rule governs whether any new one earns its place.

**Failure modes: attribute expressions.** Multi-statement / multi-arrow-body / object-literal blobs in handler attributes are the anti-pattern that produced the hour-long "parser quirk" hunts. When an XMLUI surface throws a weird error and the markup has an inline ternary / `&&` chain / multi-statement arrow, the bug is the inline expression, not the parser.

**Failure modes: bare names.** In an arrow body passed to `subscribeTauriEvent` / `onDidChange` / `onLoaded`, a bare `foo` with no xs declaration silently kills the registration AND every statement after it in the same handler; the symptom surfaces as an unrelated component failing to mount. Top-level attribute positions tolerate bare names; arrow bodies are the trap.

**Failure modes: hoisting.** helpers.js loads first; a same-named xs declaration then clobbers the helper with the xs-bound version. If the xs function was a delegator calling `window.foo(...)`, it now calls itself: infinite recursion, swallowed silently by trace try/catch, presenting as hung handlers. Fix: name the helper `window.__bramFoo` (when an xs delegator exists) or remove the xs declaration entirely.

**Failure modes: load order.** The file runs top-to-bottom; a load-time throw (`window.X is not a function`) aborts everything after it, breaking features unrelated to the edit (menu, voice, talk-session). Function *definitions* referencing later names are fine; top-level *invocations* are not.

**Failure modes: `ExpandableItem`.**

- **`ExpandableItem` expansion state is uncontrolled and positional.**
  Inside an `Items` loop, when the list shrinks (a Worklist prune),
  the component instances are reused by position, so an expansion
  opened on row 3 silently transfers to whatever item now occupies
  row 3. Fix: controlled expansion keyed by item id — a `when`-gated
  body plus an explicit chevron/header toggle writing an id-keyed
  map (the Worklist rows are the live pattern). Filed upstream as an
  ask; until then, never rely on `ExpandableItem`'s own state in
  loops whose membership changes.

**Post-edit ritual: why the ResizeObserver message is exempt.**

It is a known XMLUI-side warning that Bram can't fix. It comes from
[virtua](https://github.com/inokawa/virtua), the virtualizer under XMLUI's
`List`: its per-row item resizers measure in the same frame they observe.
Virtualized scrolling alone produces it, with no Bram markup involved.
The record:

- #275 §A2 measured it at about 204 a day, all from virtualized `List`s,
  and traced it to Bram's initial scaffold (`b4abf0f`).
- [xmlui-org/xmlui#3830](https://github.com/xmlui-org/xmlui/issues/3830)
  was closed as wontfix: a bare React + virtua fixture with no XMLUI code
  reproduces it, on virtua 0.48.8 and 0.52.7 alike.
- We have not filed it on virtua. Jon doesn't know their policy on
  AI-assisted contributions and won't present this work as his own.

This keeps coming back. It reappeared during the `issue-425-retire-replay`
demo check on 2026-10-12: 20 lines in the demo's trace, and 142 in the
working instance's trace that day, starting before any pane edit.

**Removing this exemption.** XMLUI's
`xmlui/tests/isolation/virtua-ro/` specs
([`f6369d9`](https://github.com/xmlui-org/xmlui/commit/f6369d98cc1917edc6acd13c2f970f300a1c9184))
are marked `test.fail()`, so they turn red when a virtua release fixes the
loop. When that lands and Bram's vendored XMLUI picks it up, delete this
subsection and the pointer to it in `worklist-gate-walkthrough.md`.

**Displayed state: why it matters.**

Why it matters: the pane runs with XMLUI's `readScopedRendering` on
(`f5c8d84a`). A container re-renders only when values its bindings read
from XMLUI state change, so a binding whose helper reads `window` state
goes stale, and it looks like an unrelated bug ("the warning didn't clear").
Before the switch, such bindings were refreshed incidentally whenever
anything else in their container rendered.

**Displayed state: the check's allowlist and known debt.**

Each allowlist entry gives its reason: caches filled from the same payload, trace de-dup, memos keyed by input, initializers, ticks already passed. debt is the gate's close map (`window.__bramW2CloseMap`, patched with
`gateCloseTick`), whose declarative fix is a `Globals.xs` global.

### Receipts: Warning color

Backs *Warning color is earned* and its Status-tab rule.

The receipt: the Log once colored a commit line orange for "lines no
item owned … that's disclosed, not hidden, but worth a look". Nobody
could tell what it meant or do anything about it. The clause is gone,
and the Log's eight warning sites were checked against this rule: two
kept the color (a failed push, a switch that didn't start), and the
rest went plain.

- Compare like with like: the `.claude/bram-reference` check in the source
  repo compares against the unstamped source bytes, because `build.rs` writes
  them unstamped; comparing against Setup's stamped seed made it warn forever
  about a condition that wasn't real.

### Receipts: Rust typed data

Backs *Rust: typed data, not hand-read JSON*.

in sweeps. The receipt: `queue_pty_intent_inner` spends about 40 lines
extracting five fields that one derived struct and an enum replace. On
2026-11-11, `lib.rs` had about 960 such field reads and 101 files parsed to
an untyped `Value`, against 16 parsed to a struct. The audit is on
[#487](https://github.com/judell/bram/issues/487).

### Receipts: Provider parity

Backs *Provider parity*.

- `67302bcb` showed the Context tab's threshold line for Codex only. The next
  commit, `eb2804ce`, had to make it show for every provider.
- The Codex conventions pointer (item
  `codex-instructions-name-source-repo-conventions`, 2026-11-25). Claude,
  OpenCode and Antigravity read `app/__shell/conventions.md` in the source
  repo. Codex's global `developer_instructions` named
  `.claude/bram-conventions.md`, which the source repo doesn't have, and
  Codex failed a handoff on it. A failure found it, not a check of the peers.
- Older cases: [#119](https://github.com/judell/bram/issues/119) (a guard
  matcher Codex covered and Claude didn't) and
  [#387](https://github.com/judell/bram/issues/387) (parity gaps between the
  guards).
- A justified exception: `4784a002` treats a not-found group rename as
  pending only for Claude, because only Claude takes a session id and name at
  launch. The reason is in a comment at the branch.

### Receipts: Paths

Backs *Paths: write for Windows too*.

The receipts are the v0.8.8 Windows burndown
([#491](https://github.com/judell/bram/issues/491), fixed in `30a6ef39`).
Each passed on the Mac and failed only on Windows:

- `token_accounting::resolve_read_path` gave up on any backslash and matched
  only a `<root>/` prefix, so no Windows read was made relative: 20 files
  appeared twice in the Files table, and the `lib.rs` line count of the time
  counted 1 read of about 130.
- `search_index::mark_missing_sources` selected only `path LIKE '/%'`, so on
  Windows a session whose transcript was gone was never marked gone.
- The Antigravity summaries test built `file://{root}`, a shape agy never
  writes on Windows.

### Receipts: Client storage

Backs *Client storage: decision vs. focus* and *Scope persisted keys by project*.

**Default to focus when unsure.** The failure modes are asymmetric. A
wrongly-session-scoped decision costs the user one re-click next launch —
annoying, self-correcting, over in a second. A wrongly-persisted focus key
resurrects stale state long after its context is gone, and it does not
present as a storage mistake — it presents as a bug in whatever surface it
resurfaces in (a pane that opens pre-expanded to rows nobody asked about, a
banner that can never be seen again, an operation that appears to silently
replay). The reader debugging that surface has no reason to suspect
`localStorage` first.

**Worked example, and why this is written down rather than left to
intuition:** commit `30033d8` moved `bram.updateBannerDismissedVersion`
from `localStorage` to `sessionStorage` — the reasoning comment sits at
`app/__shell/helpers.js` around lines 12047–12061. The X on the update
banner reads like a dismissal, which is the decision shape, and issue
#271's own audit table had guessed exactly that. The considered answer was
the opposite: the X means "not now, this session," and persisting it made
a single click a permanent, cross-instance forfeiture of the update
prompt with no undo short of editing storage by hand. A key that looks
like a decision at a glance can still be focus once you ask what the user
meant by the click — that's the whole reason to run the test explicitly
instead of pattern-matching the key's name.

When moving a key between stores, check whether the old value needs
clearing: `localStorage` and `sessionStorage` are separate stores under
the same origin, so a stale value left in the old store is never read
again once every read/write site points at the new one — it is inert
clutter, not a shadowing hazard. Commits `6fa9fd8` and `30033d8` both
relied on exactly this and did no migration; do the same unless a
specific read site still reaches into the old store (grep for it — don't
assume).

The receipts:

- #279: the saved tab. Two windows fought over one slot.
- `message-draft-bleeds-across-bram-windows`, 2026-09-29: a draft dictated
  and sent in `~/bram-studio` reappeared unsent in `~/bram`'s box after a
  relaunch, and went to the wrong agent.
- The draft is also the case #271's audit singled out as "must survive"
  (unsent prose the user can't redo). That's why it stays in `localStorage`,
  scoped, rather than moving to `sessionStorage`. That move was tried first,
  and it would have dropped drafts on every relaunch.

The unscoped keys were audited against this rule on 2026-10-31. Two project
keys turned up, `bram.worklistSubmittedMessage` and `…Kind`, but nothing read
them, so they were deleted, not scoped. When a key looks misfiled, check first
that something reads it. `bram.dismissedAgentIds` stays unscoped: agent ids are
unique per dispatch, so windows only share its cap of 500.

### Receipts: Perf diagnosis ordering

Backs *Perf diagnosis ordering*.

Receipt: the 2026-07-31 search-typing-lag hunt fixed three script-side
layers (describe pacing, projection tail-scoping, eval confinement)
before a Timeline recording named Layout as the felt cost —
virtualization (69be17a) was the fix a day-one recording would have
named immediately. The probe still earned its keep by falsifying the
eval theory decisively, and it remains irreplaceable where Timelines
can't go (hard freezes, remote machines, semantic attribution) — but
the ordering lesson stands: category attribution before semantic
attribution.

### Receipts: Build vs. reload boundary

Backs *Build vs. reload boundary*.

**Settled 2026-08-26 (the helpers.js-needs-rebuild mantra was wrong,
and launch mode is the variable.)** Bram registers its own `tauri`
scheme handler, which serves every `app/**` asset through
`serve_app_file` (`lib.rs`) — and that function prefers an **on-disk
`app/` root**, falling back to the `include_dir!` embedded tree only
when no candidate directory exists. The candidate that fires under the
documented launch is `exe_dir/app`: launching via the **`./bram`
symlink at the repo root** keeps the executable's parent at the repo
root, where the live source `app/` sits. The symlink is load-bearing.

Proof for the `app/__shell/**` row: Proven three ways on 2026-08-26: source chain, a live pane-reload observation, and a loopback probe showing a pre-edit process serving post-edit bytes.

**When launched any other way** — the raw `target/debug/bram` binary,
or an installed bundle with no adjacent `app/` directory — no disk
candidate exists and everything serves from the **embedded** tree
baked at the last `cargo build` of the binary actually running. There
the old mantra is true: rebuild + relaunch for any `app/**` change,
and a running process keeps its launch-time embedded tree regardless
of later builds. This is also why `cargo build` still matters even
for pure-JS changes you validated via reload: it refreshes the
embedded fallback that installed binaries will serve.

**And one sharper fact inside that mode (#332):** `include_dir!`
embeds all of `app/` while `build.rs` declares `rerun-if-changed` only
for `app/skills` and `app/__shell/reference`. So a markup-only
edit followed by `cargo build` recompiles nothing, and a raw-binary
launch silently serves markup from an older vintage. This is
deliberate — watching `app/` wholesale would recompile a ~55k-line
crate on every `.xmlui` edit, for a path the documented `./bram`
launch serves from disk anyway, and release builds run from clean
checkouts so shipped binaries always embed fresh. The staleness is
made legible instead: `bram --embedded-app-hash` prints the baked
tree's content hash, `bram --hash-app-dir <path>` hashes a checkout
with the same algorithm, `/__app-info` reports `embeddedAppHash` and
`servingEmbedded`, and `tb.ps1` compares the two hashes in its
preflight and warns `STALE EMBEDDED app/` on mismatch. When testing
`app/**` behavior through a raw-binary launch, trust that preflight,
not the build's exit status.

Residual caution, kept on purpose: a pane reload re-executes
`helpers.js` in the iframe, but long-lived listeners, pre-XMLUI
globals, and parent-window state can carry stale behavior across a
reload. For subtle shell-runtime changes, a full relaunch remains the
clean-room validation even though the bytes were already fresh.

**Build through `scripts/build.sh`**, the same debug build with a
record: output and exit status pass through, and each build appends a
line to `.bram/build-log.jsonl` (gitignored) once Bram has made that
folder. The line has its duration, HEAD and whether it moved, `src-tauri/` lines changed since
the last logged build, other `cargo`/`rustc` processes running, load,
and the caller. `scripts/build-timings.sh` times synthetic edits on a
quiet tree; this log catches the slow real builds it can't (#452:
2m55s and 1m38s builds the same day the synthetic rows read 25–34 s).
Read it by sorting on `seconds` and looking at the slow rows' context.
On Windows, build through `scripts/build.ps1`
(`powershell -NoProfile -File scripts\build.ps1`): it runs VsDevCmd
itself, builds the `x86_64-pc-windows-msvc` target the Windows launch
uses, and logs the same line with `platform: "windows"`.

### Receipts: Formatting

Backs *Formatting is enforced, so run `cargo fmt`*.

`src-tauri/` was normalized in `d94a3b9`, and `.github/workflows/fmt.yml`
runs `cargo fmt --check` on every push and pull request. Formatting is
no longer something to remember: run `cargo fmt` before you commit and
the check passes. `src-tauri/rustfmt.toml` pins
`style_edition = "2021"`, so your rustfmt and CI's agree even across
toolchain updates.

And now it is enforced at the gate, not just in CI
(worklist-commit-refuses-unformatted-rust). When a `worklist-commit`
in the source repo stages any `.rs`, the route runs `cargo fmt --check`
on the worktree first and refuses (409 `op=refuse-unformatted-rust`,
claim released) if it is dirty — so an unformatted Rust commit cannot
land through the gate whether or not anyone ran `cargo fmt`. The gate
commits whole files from the worktree, so the worktree check is the only
path and covers it completely. The recurrence that motivated this
(`c2ff3e6a` committed without `cargo fmt`; CI failed on that tip; the
earlier one-shot fix `811ceaa` cleaned the drift but did not stop the
next one) is why the discipline moved from "remember" to "cannot".

That check is deliberately its own workflow. `build.yml` is
`workflow_dispatch`-only because the Tauri matrix builds are expensive;
a fmt check needs no system dependencies and no compilation, so it can
afford to run per push — which is the only place it prevents drift
rather than discovering it during a release.

The sweep is listed in `.git-blame-ignore-revs`, and you can register
it locally:

```sh
git config blame.ignoreRevsFile .git-blame-ignore-revs
```

GitHub's blame view honours the file already, with no configuration.

Do not expect it to do much for `d94a3b9` specifically. Measured after
the fact: of 53,930 lines in `lib.rs`, only **8** blame to the sweep at
all — git's own diff pairing already carries reformatted lines back to
the commit that wrote the code — and those 8 do not move even under an
explicit `--ignore-rev`, because the sweep left them with no predecessor
line to reassign to. The blame-churn objection to reformatting a large
file turned out to be much smaller than it is usually assumed to be.
The file is here as standing hygiene for the next sweep, not because
this one needed rescuing.

Before the sweep this section said the opposite — *never* run the
formatter, because on an unnormalized tree it rewrote 247 regions of
code nobody had touched, and the commit gate stages whole declared
files, so a 12-line fix would ship as a 900-line diff under your item's
id. That is what normalizing bought: the rule stopped depending on
anyone remembering it. The cross-machine coordination that landing it
required is on judell/bram#322.

### What the model was sent: the context stack

`context-stack-viewer` (2026-11-24) answers the question Elle's students
asked, "how can I see what the agent has in its context?", with the blocks
the model is sent, each sized, on the Context tab. The route is
`GET /__context-stack` (shape in `apis.md`), the module
`src-tauri/src/context_stack.rs`, the pane `Context.xmlui` and
`ContextStack.xmlui`. The per-row weights tried on the Transcript the day
before were dropped as "non-actionable noise" (`transcript-shows-context-weight`,
in `stash@{0}` for a while); the stack is a surface built for the question
instead.

**The file holds the requests.** A Claude Code session file records every
API request it makes: `api-request` (a `base` request, how many of its
messages to `keep`, and the `tail` of message hashes appended),
`api-request-blob` (the harness-made messages those hashes name: the
reminders, the environment block, tools added mid-session) and
`api-request-shape` (the system prompt and tool list, by `shapeHash`). A
hash is the SHA-256 of the message as canonical JSON (sorted keys, no
spaces), so the ordinary user and assistant records resolve too, in four
forms: as stored, wrapped in a text block, one turn's parallel tool results
merged into one user message, and an assistant message with or without its
thinking signatures. On session `4f3501d7` (105 requests, 1,246 tail
references, 302 distinct hashes) every hash resolved: 123 to blobs, the
rest to records. The last request's list, with its shape in front, is
exactly what the model was sent; the earlier idea that the harness's own
prompt was "knowable only by subtraction" was wrong. Files without request
records (older Claude Code) fall back to the record walk, which takes the
latest `prompt_snapshot` attachment as the harness block.

**Sizing.** The wire bytes are exact; the tokenizer is the one guess. A
least-squares fit of each request's context growth on the text and opaque
(thinking-signature) bytes its tail appended, over the 99 usable request
pairs of `4f3501d7`, gave 2.51 bytes a token for text and 3.73 for
signatures, with residuals of median -93 tokens and quartiles -296 to 132;
the 15 pairs with no signature at all read 2.20 (quartiles 2.10 to 2.60).
One rate would have put thinking at 35% of the context; two put it at 27%.
`fit_rates` fits the pair per session and refuses fewer than six rows, under
1,000 signature bytes, or a rate outside 1 to 12; then one factor scales both
so the live blocks total the measured figure less the images' estimate. An
image is costed at a fixed 1,600 tokens (the API's cap for a full-size
image); the one image in the fitting data priced at about 660, so that is a
ceiling, not a measurement.

**Baseline, session `4f3501d7` at its last request** (`cargo test
context_stack::tests::probe_a_real_session_file -- --ignored --nocapture`
with `BRAM_STACK_FILE` and `BRAM_STACK_ROOT` set): 744 blocks, 397,240
tokens measured, floor 75,434, text 2.63 bytes a token after scaling,
accounted within 9 tokens. By kind: tool results 27.2% (187 blocks, 281
KB), thinking 27.1% (100 blocks, 420 KB of signatures), tool calls 16.3%
(187, 171 KB), the harness 9.5% (the tool definitions 30k tokens, the
system prompt 6.6k), attachments 7.4% (192 notes, 78 KB), instruction files
6.8% (`conventions.md` 13k, `developing-bram.md` 6.9k, `CLAUDE.md` 4.1k),
the agent's words 3.5%, the user's 1.9%, memory 0.3%. Three blocks (1.9 KB)
had been dropped by a request that kept 35 of its base's 38 messages, with
no compaction: the harness clears, too. The single largest tool result was
`xmlui_component_docs` at 10.6k tokens.

**Adding a provider.** `reader_for` maps the session's provider label to a
`Reader`; a provider without one answers `supported: false` and the pane
says so in the provider's name. The pane's words for a provider live in
`__bramStackAboutLines` and `__bramStackKindExplain` (`helpers.js`); a
provider without a branch there gets neutral lines.

**OpenCode and Antigravity** (`context-stack-opencode-antigravity`,
2026-11-25). Both read the provider's own record, not Bram's Claude-shaped
export, which drops the per-call token counts: `context_stack_response`
opens OpenCode's SQLite store (`opencode_records`: the
`instruction_state` → `instruction_blob` values first, then
`session_message` rows in `seq` order) and Antigravity's
`brain/<id>/.system_generated/logs/transcript_full.jsonl`
(`antigravity_transcript`: the full file, else its chunks, else the compact
`transcript.jsonl`). The measured total is the latest call's context as
token accounting reads it (`opencode_call`, `agy_call`). Block weights come
from `growth_rates`, which regresses each call's growth on the bytes of the
blocks it first carried, thinking apart (`fit_rates`), falling back to four
bytes a token; the remainder stays unaccounted, as with Codex. Neither
record holds the CLI's own system prompt or tool schemas, so those tokens
are always unaccounted (on Antigravity about the first call's floor,
22–23k). OpenCode stores no reasoning text for Anthropic models, so their
hidden reasoning is unaccounted too. An Antigravity `CHECKPOINT` is a
compaction summary: the one on this machine (2026-12-15) opens "# Resuming
from a compaction", with 509,710 tokens of context before it and 25,374
after. Probes:
`probe_a_real_opencode_session` (`BRAM_OPENCODE_SESSION`) and
`probe_a_real_antigravity_session` (`BRAM_AGY_SESSION`), both ignored.

**Codex rollouts.** The Context tab identifies the rollout by session ID.
It shows the text of `session_meta.payload.base_instructions`, message
content parts from `response_item`, tool arguments or custom tool input,
and text from tool outputs. Event messages can duplicate this content and
are skipped. Compaction replaces earlier conversation blocks with the
recorded replacement history, or the summary text when available.
Detail requests carry the session ID and the block’s rollout line and part.
The AGENTS.md and environment texts, which Codex sends as the user, are
Instructions. A tool result is named by the call it answers, and each block
by the call that first carried it, counted from the usage records.

Codex usage records supply the last reported context size. Individual
block weights use four text bytes per estimated token. Rollouts can omit
request instructions and tool definitions, and can include messages written
after the last measured call. An image counts at 1,600 tokens, an estimate.
Image data, encrypted reasoning and incomplete JSON lines do not contribute
to the displayed text. A rate fitted on the session's growth isn't used: on 9
rollouts, 5 fits were outside what `fit_rates` accepts, since a rollout can't
say whether earlier reasoning is sent again.
