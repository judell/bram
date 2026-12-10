# Uninstall always deletes Bram's history; a safekeeping copy is how to keep it

Status: decided 2026-12-08 · revisit when Restore is built, or when a user loses history they expected uninstall to keep

**Question:** When Bram is uninstalled from a repo (Settings › Bram in this repo · uninstall), what happens to its history: the worklist history, feedback and traces in `.bram/`, and Bram's records of the repo under its app folders?

**Decision:** It is always deleted, at quit. The repo's files change on the click; `.bram/` and the per-repo records (worklist state, last session, startup greeting, token ledger) go in `shutdown_children`, once nothing Bram started can write there. The dialog offers **Copy to safekeeping first** as a hedge, and doesn't require it. There is no switch to keep history.

The search index (`<app data>/search-index/<repo>.db`) is not deleted: it is a cache on this machine, and a reinstall at the same path picks it up.

Restore was proposed and set aside the same day (`safekeeping-restore`, dropped: "we'll circle back maybe"). Until it exists, a safekeeping copy brings history back only by copying its files into `.bram/` by hand.

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-08, on the dialog with a keep-history switch (screenshot `~/.cache/bram/paste/1796757058889-42077637.png`, feedback `1796757081795-safekeeping-restore`): "this is too much cognitive overhead, just wipe history, the safekeeping / restore can bring it back".
- Earlier the same day (feedback `1796756730505-bram-uninstall`): "uninstall should offer safekeeping as a hedge before proceeding."
- Landed in `ac7044e8` (Settings: Uninstall takes Bram back out of a repo). Verified end to end on a demo repo: after Uninstall and Quit Bram, the relaunch traced `auto-setup op=skip reason=mode-undecided` and `startup-greeting op=armed reason=unseen-repo`, and the welcome offered Orient me and Set up my app. The demo first showed six per-repo records surviving outside the repo, which is why the records under the app folders go too.
- 2026-12-09, `~/cognitive-tours`: the quit-time deletion stopped at `Directory not empty`, because the watcher's config reload respawned the project server into `.bram/bram-traces/` during the walk (the deletion of `.bram/settings.json` read as a config change), and the next launch showed the #522 "missing its marker" banner over four orphan drafts. Item `uninstall-quit-and-hold-fixes`: quit sets a flag that stops reloads and spawns first; a deletion that still fails leaves `.bram/.uninstall-incomplete`, and the next launch's banner offers **Finish removing it** instead of **Mark it as Bram's**. The demo that verified the first landing had no server block, which is why it passed.
- Worklist history `bram-uninstall` (`/__search?q=bram-uninstall`) has the draft, the feedback and the run.
</details>

<details>
<summary><b>Alternatives</b></summary>

- **An "Also delete Bram's history for this repo" switch, off by default.** Built, then removed the same day: one more thing to weigh at a moment that should be simple.
- **Keep history by default.** #466 (Raymond, 2026-11-03) leaned that way, and #516 §4 says uninstall should "keep the history folder". This note supersedes that line; #516 stays open for turning workflow off and on, which deletes nothing.
- **Delete the search index too.** Not chosen: it is a rebuildable cache (about 50 minutes for a large repo, `e8f82350`), not the repo's record.
</details>

**Revisit when:** Restore is built (the hedge then becomes a real round trip), or a user reports losing history they expected to keep.
