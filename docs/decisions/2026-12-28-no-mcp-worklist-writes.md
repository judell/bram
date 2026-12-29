# No agent writes the Worklist file through an MCP tool

Status: decided 2026-12-28 · revisit if an agent has no file-editing tool of its own

**Question:** Codex could write `worklist.json` through an MCP file tool, while the other three agents were refused. One rule, or an exception?

**Decision:** one rule for all four. Each agent writes the Worklist file with its own file-editing tool (`apply_patch` for Codex). Item drafts can still be written through MCP.

<details>
<summary><b>Evidence</b></summary>

- Commit `82ce4205`, and its test `no_mcp_tool_writes_the_board` in `src-tauri/src/guard_policy.rs`.
- The guard was asked about the same calls in all four agents' formats. Before: Claude, OpenCode and Antigravity refused, Codex allowed. After: all four refused.
- A real Codex session on the demo: refused through MCP, allowed through `apply_patch`.
- Nothing about Codex requires the exception.
- Jon started the item with "also record this decision".
</details>

<details>
<summary><b>Alternatives</b></summary>

- **Keep checking Codex's MCP writes.** The guard has to guess the resulting file from the tool's input. It took an append's text for the whole board, so a call that broke the file would pass.
</details>

**Revisit when:** an agent has no file-editing tool of its own.
