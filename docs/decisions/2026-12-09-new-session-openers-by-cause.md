# A new session's opener is written for why the session is starting, from five causes

Status: decided 2026-12-09 · revisit when a hand-over of each cause has been read, or when a sixth cause keeps turning up

**Question:** Every new session opened the same way: the user's words, then a fixed request to build context, report what was found with citations, and settle the framing before acting. Should the opener differ by why the session is starting, and if so by what classification?

**Decision:** Yes. The cause is known when the session is created, so the hand-over carries it (`cause` on `POST /__sessions/suggest`, shown in the New session dialog as **Why this session**, the user's pick final), and both the outgoing agent's brief and the host-written trailer take the shape that cause's reader needs. The set is closed:

| cause | when | what the reader needs first |
|---|---|---|
| `limit` | context past the threshold; the same work continues | the begun items and the exact next step, nothing else |
| `done` | the line of work is committed; only follow-ups remain | one verdict per thread: **needs you** or **can ride** |
| `new` | a new line of work by choice | the goal in a paragraph, decisions to record, a first move |
| `shift` | the conversation wandered to another topic | as `new`, plus what was left behind and whether it is parked or dropped |
| `restart` | a relaunch, provider switch, rebuild, crash, Setup or Uninstall completing | one line of state, then silence |

For every cause, the verdicts or next steps fit on one screen before any detail. When a session is both over the limit and changing character, `limit` wins: resuming correctly matters more than framing well, and the new session raises the reframe once it is standing. `restart` is already the launch kickoff's shape (`__bramNewSessionKickoff`) and never comes through the dialog.

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-09, on the opener the `done` hand-over of that day produced: "I'm not really happy with these new session introductions. It's a lot of information that's not easy to process. Doesn't give me a clear sense of what to do or not do. ... It's very unclear to me if there is an important next action there or if I can just let things ride until new issues surface. ... Everybody has too much to read. We need to respect people's attention."
- Jon, same day, on the classification: "there are different reasons that we land in a new session. One of them might be that we were approaching a limit ... But we also have cases where we intentionally start a new session for a new line of work. Those are two different scenarios." On the five-way split and the `limit`-wins rule: "That sounds right ... Let's proceed on that frame."
- The triggers already existed as settings (`suggestOnNewItem`, `suggestOnNewIssue`, `suggestOnTopicShift`, `suggestAtContextTokens`) and the footer's **Start a new session** shows only past the context threshold, but nothing carried the cause into the brief (`__bramNewSessionBrief`, one trailer for all).
- Item `new-session-opener-by-cause`; the brief's shape per cause is `environment.md` §Suggest a fresh session, step 3.
</details>

<details>
<summary><b>Alternatives</b></summary>

- **One opener, shorter.** Rejected: a continuation needs the next step and a finished line needs verdicts; one text serves neither.
- **Let the new session infer the cause.** Rejected: it costs a research pass to learn what the dialog already knew, and that pass is the report the user did not want to read.
- **Two causes only (limit, new).** Rejected: a finished line of work with follow-ups is neither, and it was the case that prompted this.
</details>

**Revisit when:** a hand-over of each cause has been read and judged (the agent-written half depends on agents following the step), or a session keeps starting for a reason none of the five names.
