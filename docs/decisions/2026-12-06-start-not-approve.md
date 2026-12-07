# The user's act is named by its button: Start and Commit, not Approve

Status: decided 2026-12-06 · revisit if the gate buttons are renamed

**Question:** What do the pane and the agents call the user's go-ahead on an item?

**Decision:** The button's own name: **Start**, **Start & commit**, **Commit**, **Drop**. A grant waiting to run is **green-lit**; the recorded grant is an **authorization**. The wire names (`approved:`, `kind: "approved"`, config keys) stay as they are: they are protocol, not prose.

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-06: "Approving is legacy terminology... start is the button and start is the word."
- Screenshot `~/.cache/bram/paste/1796540143362-984b2363.png`: the Transcript said "Approving forced-align-words-step" above "Starting…".
- `14980aa3` (2026-08-23) renamed the pane's in-flight strings only; the host's verb from `4679fce6` (2026-08-20) survived, which is what the screenshot caught.
- Fixed everywhere a person reads it in `9b9e8dc5` (2026-12-07): Transcript ("Starting <id>"), Status rows, row badges (GREEN-LIT), Log and Setup text, seeded instructions, README.
</details>

<details>
<summary><b>Alternatives</b></summary>

- Rename the protocol too. Rejected: `approved:` and its kin are wire names other code and older sessions depend on; `14980aa3` drew the prose/protocol line there.
- Change other CLIs' approval screens (Claude Code permission menus, Codex hook approval). Rejected: their word, not Bram's.
</details>

**Revisit when:** the gate buttons are renamed; the words follow the buttons.
