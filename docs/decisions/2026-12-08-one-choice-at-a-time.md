# The pane offers one choice at a time; Setup's new session comes first

Status: decided 2026-12-08 (first stated 2026-11-22) · revisit if a first run needs two choices side by side

**Question:** When the pane has several things for the user to decide (the mode, the agent, Setup's new session, Orient me, the app, the first commit), does it show them together or one after another, and in what order?

**Decision:** One at a time. The next choice waits until the current one is answered. On a first run the order is: workflow or freestyle; which agent; Setup's **Start a new session**; the app (**Show my app** or **Set up my app**); **Orient me**; **First commit**. The Transcript's offers go through one sequencer (`__bramOfferNow` in `app/__shell/helpers.js`), and the greeting names the button that is on screen. The standing rule is in `docs/developing-bram.md` §One choice at a time.

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-11-22, on the First commit offer: "one ask at a time". It lived only in a code comment (`__bramFirstCommitOfferAllowed`), and each offer row re-implemented the wait.
- Jon, 2026-12-08, with **Show my app** beside "Setup complete. Start a new session to load the instructions." (screenshots `~/.cache/bram/paste/1796760266252-c1305155.png`, `1796760294918-b32f09c1.png`): "should not offer two choices at once and this should be a standing rule if it isn't. in this case i think new session must come first?" The new row had skipped the wait the others carried; Orient me and Set up my app could already show together.
- Then: "the message should tell you to click start a new session": the greeting said "click Orient me" while Orient me waited behind the banner.
- Then, a Codex run in `~/declarelang` (2026-12-08 20:22Z): an Orient me left unanswered held **Show my app** back for good ("was never offered the app setup"). The app offer moved ahead of Orient me ("ok with a)").
- Commits: `bb9bbbb6` (the sequencer, the greeting variant), `daac5f18` (app before Orient me). Seen on `~/declarelang` with Claude and Codex.
</details>

<details>
<summary><b>Alternatives</b></summary>

- **Per-row waits** (the old way). Rejected: a new row forgot its wait, and nothing ordered the rows against each other.
- **Show every offer and let the user pick.** Rejected: several decision points at once, the thing the rule exists to prevent.
- **Orient me before the app.** Tried first; an unanswered Orient me blocked the app offer. Quick choices go first.
- **Let an unanswered offer step aside after the agent's first reply** (option b). Not taken: reordering was enough, and simpler.
</details>

**Revisit when:** a first run needs two choices visible together, or an unanswered choice is found blocking one the user needed.
