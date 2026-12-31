# Git tab commits run the project's hooks and signing

Status: decided 2026-12-31

**Question:** the Git tab commits with `git commit-tree`, which skips hooks and signing, while its dialog shows `git commit`. Should it run them?

**Decision:** yes. A hook that fails stops the commit, and Bram shows why.

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-31, session `a88d1448`: "3 ok yes".
- Audit finding B14-5; `git_tab_commit` in `src-tauri/src/lib.rs`.
- **Commit** on the Worklist already runs both (`docs/git-as-infrastructure.md`).
</details>

<details>
<summary><b>Alternatives</b></summary>

- **Keep skipping them, and say so in the dialog.** Rejected: a project whose hooks format, lint or scan for secrets would still get unchecked commits.
</details>
