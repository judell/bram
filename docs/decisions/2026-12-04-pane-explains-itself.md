# What the pane puts in front of the user explains itself; if it's unclear what to do, the pane has failed

Status: decided 2026-12-04 · a standing rule

**Question:** When the user can't tell what to do next in the pane (which rows to tick, which button to press, what a control will do), whose problem is it?

**Decision:** The pane's. Anything Bram puts in front of the user must explain itself: what it is, and what to do with it. If the user has to stop and work out what to do, the surface has failed, and that is a bug to fix in the pane, not something to explain in chat or leave to the user to learn.

**Evidence:**

- Jon, 2026-12-04 21:53Z: "it is not obvious what should be ticked in this case and if i have to think about it we have lost the ui game." On this note's first draft, 2026-12-05: "It's intended to be a standing rule, which is anything we put in front of the user needs to be self-explanatory. If it is unclear what to do, we have failed."
- The case that prompted it: the agent flagged a chat message as feedback on an item, so the message box offered **Resend as feedback** (`ece2adc3`). After a follow-up chat reply, the offer was gone and nothing was ticked, so Jon had to reconstruct which item to tick. The fix for that case is the Worklist item `resend-offer-survives-follow-up-chat`. Fixing it doesn't retire this rule.
- Related rules that apply the same idea: a warning names its action (`docs/developing-bram.md` §Warning color is earned), a term is defined where it first appears (§Define a term where it first appears), and what needs acting on opens by itself (§Open what needs acting on).

**Alternatives:**

- Treating each case as a one-off fix. The question would come back with every new surface, and this note would close when one fix shipped.
- Explaining the surface in chat, or in docs. The user is looking at the pane, not reading chat or docs.
