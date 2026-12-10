# Wrapping rows are `HStack wrapContent`; FlowLayout is never written in Bram's markup

Status: decided 2026-12-09 · revisit when xmlui's `wrapContent` stops rendering a FlowLayout, or a row needs what only FlowLayout offers

**Question:** How does the pane wrap a row of things that don't fit, and does Bram still use the deprecated `FlowLayout`?

**Decision:** Every wrapping row is `<HStack wrapContent="true">` (43 uses in 13 components); no `<FlowLayout>` tag remains in `app/tools`. That XMLUI 0.14.28 still renders `wrapContent` as a FlowLayout under the hood (`Stack.tsx:405`, upstream main too) is xmlui's question, not a reason to change Bram's markup. The one exception is the composer's two ask rows, which are `width="fit-content"` with a comment saying why (`1cb65771`).

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-09, mid-turn: "If you're using flow layout, we really should not be. It's deprecated. We've worked on the layout primitives so that simple wrapping should occur in an ordinary HStack." Later: "The flow layout thing yes is an xmlui issue ... I do want to know that we have deprecated and are not using flow layout."
- Counts, `grep` on `app/tools`, 2026-12-09: 43 `wrapContent="true"` in 13 components; 0 `<FlowLayout` tags. The word appears only in comments explaining the rendering.
- Upstream: `FlowLayout.tsx:26`, "We plan to deprecate the FlowLayout component in the near future. Please use HStack with wrapContent set to true; it will overtake the role of FlowLayout." `Stack.tsx:405`, "Use FlowLayout when orientation is horizontal and wrapContent is true."
- The composer exception: `MessageAgentComposer.xmlui:138`, the wrapping HStack lost the vertical centering of its contiguous things, so the ask rows are `fit-content` (`1cb65771`).
- https://www.xmlui.org/docs/reference/components/HStack
</details>

<details>
<summary><b>Alternatives</b></summary>

- Writing `<FlowLayout>` directly. `6c38a613` (2026-11-25) did, after rejecting `wrapContent` for the top banner; `8d7b0c11` and `9b6ba572` (2026-12-01) went back to `wrapContent`, citing the deprecation notice. Rejected: the markup now says one thing, and the deprecated name doesn't appear.
- Changing Bram's markup because of how xmlui renders it. Rejected: the rendering is xmlui's to fix; Bram's job is to write the current primitive.
</details>

**Revisit when:** xmlui renders `wrapContent` without a FlowLayout (then the composer exception may be re-examined), or a row needs a FlowLayout-only feature.
