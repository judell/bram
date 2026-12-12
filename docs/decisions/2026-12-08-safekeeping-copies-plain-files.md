# Safekeeping copies untracked files and Bram's history, as plain files, to one folder you choose

Status: decided 2026-12-08 · revisit when Restore is built, or when someone needed ignored files kept

**Question:** What should Settings › Safekeeping copy, and how?

**Decision:**

- **What:** git's untracked, not-ignored files, plus `.bram/` without traces or runtime files (the dot files, `bram-port.lock` and `claude-statusline-settings.json`; the last two added 2026-12-12, judell/bram#530 item 4). Ignored files (build output, `node_modules`, `target`) stay out.
- **Where:** one folder for every repo, each in `<folder>/<repo folder name>/`. The folder can be a synced one (OneDrive, say); Bram doesn't know or care which service.
- **When:** on a click (**Copy now**), not on a schedule.
- **How:** unchanged files are skipped, and nothing in the copy is ever deleted. **Copy now** dims when nothing has changed since the last copy.
- **No database snapshot** for files in the repo: they are copied as plain files.

The uninstall dialog offers this copy as its hedge ([2026-12-08-uninstall-deletes-history.md](2026-12-08-uninstall-deletes-history.md)).

<details>
<summary><b>Evidence</b></summary>

- Modeled on Bram Studio's Safekeeping (`~/bram-studio/serve_media.py:637`: a named folder, the categories that can't be made again, one copy at a time).
- `bde1319c` (Settings: Safekeeping copies a repo's untracked files to a folder you choose, +856 lines in four files).
- `ce617eb5` (Safekeeping: cut the database snapshot, −76 lines). Jon, 2026-12-08: "ok cut it."
- Jon, 2026-12-08: "copy now should dim when no changes", quoted at `__bramSafekeepingCan` in `bde1319c` (worklist history `settings-safekeeping`).
- Demo run, 2026-12-08: `[safekeeping] op=copy files=10 copied=10 bytes=9030 failed=0 ms=16`.
</details>

<details>
<summary><b>Alternatives</b></summary>

- **Copy ignored build output too.** Rejected: it can be rebuilt, and it is most of a repo's bytes.
- **A `VACUUM INTO` snapshot of any SQLite database in the repo.** Built, then cut (`ce617eb5`): about 70 lines guarding a rare case. Ignored files, where local databases usually sit, aren't copied, and `.bram/` holds none.
- **Copy Bram's search index.** Proposed with Restore (`safekeeping-restore`) and set aside with it the same day. On this machine the index survives an uninstall, so the copy would help only on another computer.
</details>

**Revisit when:** Restore is built (it may add the search index to the copy, an update to this note), or someone needed an ignored file kept.
