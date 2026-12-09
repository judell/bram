# Tooltips wrap, in Markdown: a standing rule, seeded to every project

Status: decided 2026-12-07 · revisit if XMLUI's `tooltip=` learns to wrap

**Question:** How should a tooltip longer than a short label render?

**Decision:** In XMLUI, `<Tooltip maxWidth="44ch" markdown="…">` wrapped around the trigger; in other frameworks, capped near 44 characters and formatted. A child its parent reads directly (`NavLink` in `NavPanel`, `MenuItem` in a menu) keeps a short plain tooltip instead. The rule lives in the seeded `app/__shell/conventions.md`, so every managed project gets it.

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-07: "i keep having to tell agents to wrap tooltips. that needs to be a standing rule and we should use markdown for it." Then: "it's not just Bram, this happened in Bram Studio also."
- Screenshot `~/.cache/bram/paste/1796668630353-60c6e4a1.png`: Studio's **Hear with Parakeet** tooltip running off the screen.
- `f5f40783` (2026-11-07) had already solved it for the Worklist with a width-bound Markdown template, but never wrote the rule down.
- How-to: https://www.xmlui.org/docs/howto/make-a-long-tooltip-wrap
- Rule: `431b9b16`. Sweep of 57 pane tooltips: `24d36734`. The exception: `NavPanelReact.tsx:71` builds the nav from its direct children, so a `Tooltip` wrapper there would hide the `NavLink`.
</details>

<details>
<summary><b>Alternatives</b></summary>

- `tooltip=` / `tooltipMarkdown=` with hand-placed line breaks (`8e5cdf3d`, 2026-09-24). Rejected: a computed sentence still runs off.
- A Bram-only rule in `docs/developing-bram.md`. Rejected: Studio hit the same problem.
</details>

**Revisit when:** XMLUI's `tooltip=` / `tooltipMarkdown=` wrap at a sensible width by default.
