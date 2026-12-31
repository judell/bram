# Setup Validation

Bram setup watches the installed coordination artifacts for staleness,
including:

- `~/.codex/config.toml` Bram hook and `developer_instructions` blocks
- `{project}/.claude/bram-conventions.md`

Changing any installed artifact's contents should produce one Agent
Coordination setup or refresh banner. Codex has one extra step after setup:
the Codex terminal may ask you to review and approve the hook.

**Bram ships no skills.** Earlier versions installed
`{project}/.claude/skills/loose-ends/`; Setup removes that copy and its line
in `.claude/.gitignore` when its `SKILL.md` has Bram's `bram-managed` marker,
the folder holds nothing else, neither is a link, and git tracks nothing in
it. Any other copy stays. A leftover copy never raises the banner.

Use harmless content edits for this test. A save that does not change bytes is
not enough.

## Claude First

1. Make a harmless content edit to one Codex artifact, for example the Bram hook block in `~/.codex/config.toml`.
2. Make a harmless content edit to one Claude artifact, for example `{project}/.claude/bram-conventions.md`.
3. Start Claude in the project.
4. Expect one Agent Coordination banner.
5. Click **Run Setup**.
6. Expect the completion message to tell you to restart Bram, then start
   Claude or Codex again in the terminal.
7. Repeat the harmless edits to the same trigger files.
8. Start Codex in the project.
9. Expect one Agent Coordination banner.
10. Click **Run Setup**.
11. Expect Codex to ask for hook review or approval in the terminal on a
    following turn.

## Codex First

1. Make a harmless content edit to one Codex artifact, for example the Bram hook block in `~/.codex/config.toml`.
2. Make a harmless content edit to one Claude artifact, for example `{project}/.claude/bram-conventions.md`.
3. Start Codex in the project.
4. Expect one Agent Coordination banner.
5. Click **Run Setup**.
6. Expect Codex to ask for hook review or approval in the terminal on a
   following turn.
7. Expect the completion message to tell you to restart Bram, then start
   Claude or Codex again in the terminal.
8. Start Claude in the project without editing the trigger files again.
9. Expect no Agent Coordination banner, because Codex setup refreshed the
   Claude-side artifacts too.
