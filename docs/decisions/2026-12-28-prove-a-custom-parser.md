# Before writing a custom parser, research prior art and prove it is necessary

Status: decided 2026-12-28

**Question:** when may Bram's code parse a language or format someone else defines?

**Decision:** only after existing options have been tested on real input and something rules each one out. The result goes in the item's draft before the parser is written, and subagents are told the same.

The rule itself is in `docs/developing-bram.md`, under "Before writing a custom parser, prove it's necessary" (`6a67dab8`).

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-28: "there is a lot of custom parsing here. justify not using a library", then "before writing a custom parser, research prior art and prove it is necessary."
- The case: `guard-signature-body-arguments` (`b94f72a0`), which had grown a hand-written shell splitter. The comparison, on 1,698 past commands and 13 awkward lines:
  - `tree-sitter-bash` read all 1,698, and split the 9 valid awkward lines correctly. It took about 0.1 ms a command.
  - `brush-parser` read the same lines, but gives up on a line it can't parse and pulls in about 50 crates.
  - `shlex` splits words, not commands.
- The library version gave the same verdicts as the hand-written one on 1,702 past commands. It was only a little shorter: the gain is that the shell grammar is no longer Bram's to maintain.
</details>

<details>
<summary><b>Alternatives</b></summary>

- **"No helper in this repo does it" as enough reason.** That is how the hand-written splitter got written and passed review.
- **Avoiding a dependency as a reason by itself.**
</details>
