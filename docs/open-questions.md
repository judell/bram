# Open questions

Questions that came up during work and that nobody can answer yet. Each one
names what would settle it. When one gets answered, move it to a decision note
in [`decisions/`](decisions/README.md) (or into the code), and delete it here.

## Should an unmarked `.bram/` that holds a file Bram didn't write still count as foreign?

Raised 2026-11-30, while working on #522 (item `issue-522-unmarked-bram-dir`).

**Background.** Since #522, Bram treats an unmarked `.bram/` as its own when
everything in it is one of Bram's files and some of it is real state
(`worklist.json`, `worklist-drafts/`, `.worklist-authorization.json`). Files
the operating system writes (`.DS_Store`, `._*`, `Thumbs.db`, `desktop.ini`)
are ignored. Bram then holds the start with a "missing its marker" banner and
a **Mark it as Bram's** button. Any other file keeps the folder foreign, and
the user gets the old banner telling them to rename the folder.

**The case.** A long-lived `.bram/` can collect files Bram didn't write. In
this repo, a copy of `.bram/` with the marker removed still read as foreign
because of `release-bodies-refolded/`, `release-bodies-backup/` and a probe
file. A user who saved their own notes there, then upgraded from 0.8.5, would
be told to rename their own board's folder.

**The options.**

- **Keep it strict (current).** Any unknown file makes the folder foreign.
  This protects against marking another tool's folder as Bram's. The cost is
  the false "isn't Bram's" banner above.
- **List the unknown files and let the user decide.** When the folder has real
  Bram state plus unknown files, show the "missing its marker" banner with the
  unknown files named ("It also holds files Bram didn't write: …") and keep the
  button. The click is already the consent. The risk is a user marking a
  folder that was really another tool's, with Bram's files written into it
  (the `foreign_dot_bram_damaged` harness case: a CodeExam `.bram/` holding
  `index-*.json`).

**What would settle it.** A report from someone who hits either case: a
"rename it" banner on a folder that really is theirs, or a folder marked by
mistake. Until then the strict rule stands.
