# Bram ships no skills: `loose-ends` is removed, not extended to every agent

Status: decided 2026-12-31

**Question:** Setup installs Bram's one skill, `loose-ends`, where Claude and OpenCode read it. Should it install it for Codex and Antigravity as well?

**Decision:** remove it instead, with the code that installs skills. All four agents then match. Asking "any loose ends?" still works as an ordinary question.

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-31, session `a88d1448`: "10 let's remove loose-ends".
- judell/bram#537, "Decisions for Jon".
- Worklist item `remove-loose-ends-skill`.
</details>

<details>
<summary><b>Alternatives</b></summary>

- **Install it for all four agents,** for parity. The agent recommended this; Jon chose removal.
- **Leave it for Claude and OpenCode only.** Rejected: it keeps the difference between agents.
</details>
