# Answering No to an agent's prompt withdraws the turn's Worklist approval, however many options it had

Status: decided 2026-12-31 · revisit when Antigravity's prompts are confirmed

**Question:** No on a three-option Claude prompt ended the turn's approval, but No on a two-option one didn't. Which is right?

**Decision:** any No ends it, and the user clicks **Start** again to go on. Choosing an option in a question or a list doesn't end it.

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-31, session `a88d1448`, confirming this with four other behaviors: "11-15 yes to all".
- Commit `f9dd6b66`; audit finding A07-2.
- Antigravity is unchanged, and hasn't been checked.
</details>

<details>
<summary><b>Alternatives</b></summary>

- **Go by the key pressed.** Rejected: it also ended the approval when an ordinary list's third choice was picked.
</details>

**Revisit when:** someone checks what No does on Antigravity's prompts.
