# Session groups move out of the system cache folder, with a simple move and light checking

Status: decided 2026-12-31

**Question:** session groups are stored only in a folder macOS may clear. Should they move, and how carefully?

**Decision:** move them, simply. Few users are affected, so the move gets light checking.

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-31, session `a88d1448`: "4 yes and not worried about move fallout, low priority for checking, will affect few users".
- Audit finding A15-3; `worklist_state_db_path` in `src-tauri/src/lib.rs`. No actual loss has been recorded.
- The search index left the same folder earlier, for the same reason (the comment at `search_index_db_path`).
</details>

<details>
<summary><b>Alternatives</b></summary>

- **Leave them in the cache folder.** Rejected: clearing it dissolves every group.
- **A carefully tested migration.** Rejected: more work than the few affected users justify.
</details>
