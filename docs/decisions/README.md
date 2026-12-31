# Decisions

One short file per decision: a choice between alternatives, with the evidence behind it, that someone would otherwise re-argue or re-derive. Decisions live here rather than in issues, so the tracker stays for work and reports, and a decision doesn't sit open waiting for someone to close it.

A decision note is not a design doc. Design docs (`docs/*.md`) describe how something works. A decision note records what was chosen, what was rejected, and the numbers that settled it.

## Writing one

Name it `YYYY-MM-DD-<slug>.md`, dated the day the decision was made, and add it to the index below, newest first. Keep it short. Five minutes is the target.

```markdown
# <the decision, as a statement>

Status: decided YYYY-MM-DD · revisit <when>

**Question:** what was being decided.

**Decision:** what we chose.

<details>
<summary><b>Evidence</b></summary>

- the numbers and where they came from (a report, a trace query, a commit)
</details>

<details>
<summary><b>Alternatives</b></summary>

- each option not taken, and why
</details>

**Revisit when:** the condition that should reopen it, if any.
```

Evidence and Alternatives are folded: the reader comes for the question, the decision and when to revisit it, and opens the folds when the decision is questioned (Jon, 2026-12-06).

**Superseding.** Don't rewrite an old note. Write a new one, and change the old one's status line to `Status: superseded by <file> (YYYY-MM-DD)`. The history of why is the point.

**Finding them.** Grep this directory, or `/__search` (the commit that adds a note is indexed with its diff).

## Index

- [2026-12-31 — The `xmlui-desktop` name is fully retired in 1.0](2026-12-31-xmlui-desktop-name-retired.md)
- [2026-12-31 — Session groups move out of the system cache folder, with a simple move and light checking](2026-12-31-session-groups-leave-the-cache-folder.md)
- [2026-12-31 — Bram ships no skills: `loose-ends` is removed, not extended to every agent](2026-12-31-no-bundled-skills.md)
- [2026-12-31 — Git tab commits run the project's hooks and signing](2026-12-31-git-tab-commits-run-hooks.md)
- [2026-12-31 — Answering No to an agent's prompt withdraws the turn's Worklist approval](2026-12-31-any-no-withdraws-the-approval.md)
- [2026-12-28 — Before writing a custom parser, research prior art and prove it is necessary](2026-12-28-prove-a-custom-parser.md)
- [2026-12-28 — No agent writes the Worklist file through an MCP tool](2026-12-28-no-mcp-worklist-writes.md)
- [2026-12-19 — Antigravity's questions are read from the screen, and only one single-choice question gets a card](2026-12-19-antigravity-questions-read-from-the-screen.md)
- [2026-12-10 — A parallel run is a plan of items under one grant that lasts as long as the work](2026-12-10-plans-are-items-under-one-grant.md)
- [2026-12-09 — Wrapping rows are `HStack wrapContent`; FlowLayout is never written in Bram's markup](2026-12-09-hstack-wrapcontent-not-flowlayout.md)
- [2026-12-09 — A new session's opener is written for why the session is starting, from five causes](2026-12-09-new-session-openers-by-cause.md)
- [2026-12-08 — The pane offers one choice at a time; Setup's new session comes first](2026-12-08-one-choice-at-a-time.md)
- [2026-12-08 — Uninstall always deletes Bram's history; a safekeeping copy is how to keep it](2026-12-08-uninstall-deletes-history.md)
- [2026-12-08 — Safekeeping copies untracked files and Bram's history, as plain files, to one folder you choose](2026-12-08-safekeeping-copies-plain-files.md)
- [2026-12-07 — Tooltips wrap, in Markdown: a standing rule, seeded to every project](2026-12-07-tooltips-wrap-in-markdown.md)
- [2026-12-06 — The user's act is named by its button: Start and Commit, not Approve](2026-12-06-start-not-approve.md)
- [2026-12-05 — Setting up a repo's app turns on "Show the app inside Bram" for this computer](2026-12-05-app-setup-defaults-inside-bram.md)
- [2026-12-04 — Text in a pane row wraps; the long text gets `width="*"`](2026-12-04-pane-rows-wrap.md)
- [2026-12-04 — Prose the pane shows is formatted Markdown, never one long paragraph](2026-12-04-pane-prose-is-formatted.md)
- [2026-12-04 — Decision candidates are offered at the hand-over, and only on request](2026-12-04-decision-candidates-on-request.md)
- [2026-12-04 — What counts as a decision candidate: a broad test, not a list of kinds](2026-12-04-decision-candidates-broad-test.md)
- [2026-12-04 — Agents keep a running list of settled decisions during the session](2026-12-04-decision-candidates-running-list.md)
- [2026-12-04 — A hand-over brief is written fresh each time, never patched from an earlier post](2026-12-04-handover-brief-written-fresh.md)
- [2026-12-04 — What the pane puts in front of the user explains itself; if it's unclear what to do, the pane has failed](2026-12-04-pane-explains-itself.md)
- [2026-11-24 — The pane-idle flush is retired whole; nothing replaces it](2026-11-24-retire-pane-idle-flush.md)
- [2026-11-23 — Session size on disk is information; live context is the cost, and the trigger for a fresh session](2026-11-23-session-size-is-data-context-is-the-trigger.md)
- [2026-11-22 — Bram asks how you want to work when it wakes up somewhere new: workflow or freestyle](2026-11-22-workflow-or-freestyle-at-launch.md)
- [2026-11-19 — One started item per file at a time; same-tree hunk separation is retired, not frozen](2026-11-19-one-started-item-per-file.md)
- [2026-11-15 — After Setup, the pane tells each agent's user what they need to do, in Bram's words](2026-11-15-agent-reload-after-setup.md)
- [2026-11-11 — Why commits take lines no item owned: a census, and what to fix first](2026-11-unowned-lines.md)
- [2026-11-06 — The Transcript session-menu experiment is dropped; switching stays on the Sessions tab for now](2026-11-06-sessions-menu-experiment-dropped.md)
- [2026-11-04 — Delegated work binds to the claim it was spawned under, and is released only on evidence](2026-11-04-delegated-work-binds-to-the-spawning-claim.md)
- [2026-11-02 — Bram's per-project state folder becomes `.bram/`, moved in three releases](2026-11-02-bram-state-folder-is-dot-bram.md)
- [2026-10-30 — Bram finds subagent transcripts from each provider's own parent link](2026-10-30-subagent-transcript-provider-discovery.md)
- [2026-10-27 — Bram chooses the session; nothing else names it](2026-10-27-bram-chooses-the-session.md)
- [2026-10-21 — Authorization becomes one pipeline, designed for a cooperative agent that makes mistakes](2026-10-21-authorization-one-pipeline.md)
- [2026-10-17 — Bram vendors xmlui#3941 candidate 4 before it is released, and keeps measuring](2026-10-17-xmlui-3941-candidates.md)
- [2026-10-13 — The gate walkthrough runs on demand; field reports are the release check](2026-10-13-gate-walkthrough-on-demand.md)
- [2026-10-12 — Membership's cost budget, set before the replay is deleted](2026-10-12-membership-cost-budget.md)
- [2026-10-07 — No wider automatic switching to the Transcript](2026-10-07-no-wider-transcript-autoswitch.md)
- [2026-09-24 — Finish crediting each item's own lines; freeze same-tree hunk separation](2026-09-24-freeze-same-tree-hunk-separation.md)
- [2026-09-22 — Line ownership comes from HEAD-diff membership, not the positional replay](2026-09-22-membership-over-replay.md)
