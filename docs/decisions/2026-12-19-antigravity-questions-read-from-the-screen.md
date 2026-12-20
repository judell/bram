# Antigravity's questions are read from the screen, and only one single-choice question gets a card

Status: decided 2026-12-19 · revisit when agy's question dialog changes, or a multi-question form needs a card

**Question:** how should the pane show Antigravity's `ask_question`, and which forms should it answer?

**Decision:** read the dialog from the terminal's output while agy reports `blocked:kind=question`.

- Only a single-choice `Question 1/1` gets a card. A click sends the digit alone.
- Several questions, or a multi-select, get the notice "Antigravity is asking you a question in the terminal".
- `Write-in...` stays in the terminal, and the card says so.
- The footer is matched by its start alone.

<details>
<summary><b>Evidence</b></summary>

- Commit `cc925987`; screens from agy 1.5.20 in `docs/agent-specimens/antigravity/question*`.
- The first demo showed no card: at 26 columns agy cut `enter Select` to `enter Sel`. The second run worked (2026-12-19, 08:39 PST).
- The user approved the item's Start and Commit; the design was the agent's.
</details>

<details>
<summary><b>Alternatives</b></summary>

- **The transcript.** It has the same content, but means waiting on a file.
- **The hook.** `ask_question` does reach `PreToolUse`, but the screen was enough.
- **The shared screen grid** (the terminal pane's rendered rows, read in the webview). It already stands aside for Antigravity, because its answers default to the digit plus Enter. agy acts on the digit, so the Enter lands in its composer. That is a fault in the keys it sends, not in reading rendered rows, so it doesn't rule the grid out for good.
- **Cards for several questions.** agy redraws the next question by changed characters alone, which can't be read back from the output stream. Rendered rows might be readable there; untested.
</details>

**Revisit when:** agy's dialog changes, or a multi-question form needs a card. Then try the grid's rendered rows with digit-only answers first.
