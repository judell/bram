import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const source = path => readFileSync(new URL("../app/" + path, import.meta.url), "utf8");
const helpers = source("__shell/helpers.js");

// The real helpers, with the send and the composer stubbed.
const sent = [];
const window = {
  __bramPlanTrace() {},
  __bramIframeTrace() {},
  __bramDelegatedBindings: claim => (claim && claim.delegated) || [],
  __bramDelegatedBlocker: (claim, sel) =>
    ((claim && claim.delegated) || []).some(b => b.ids.some(id => sel.includes(id))) ? "held" : "",
  __bramItemInflightKind: () => "",
  __bramBoxWords: () => "",
  __bramWithBoxWords: text => text,
  __bramWorklist2BatchIterate: (ids, text) => sent.push({ ids, text }),
  __bramSelectionTakeLine: () => "",
  __bramStartConsequence: () => "",
};
const context = { window, __bramPlanSteps: board => (board && board.plan && board.plan.steps) || [] };
const body = name => {
  const start = helpers.indexOf(name);
  assert.ok(start >= 0, name);
  return helpers.slice(start, helpers.indexOf("\n}", start) + 3);
};
for (const name of [
  "DeclaredFiles", "DeclaredCovers", "ItemStarted", "SharedFilesBlock", "SharedFilesBlocker", "Worklist2Begun",
  "PlanVisible", "ShowSequenceButton", "NextMoveSlot", "ReshapeShares", "ReshapeOffer", "ReshapeShown",
  "GateBlockLineShown", "ReshapeWhy", "ReshapeFeedback", "ReshapeSend", "ReshapeDismiss",
]) {
  vm.runInNewContext(body("window.__bram" + name + " = function"), context);
}
vm.runInNewContext(body("function __bramReshapeShareList") + "; this.__bramReshapeShareList = __bramReshapeShareList;", context);

const item = (id, files, extra = {}) => ({ id, status: "proposed", files, ...extra });
const limits = item("limits", ["src/limits.rs", "app/helpers.js"]);
const context2 = item("context", ["app/Context.xmlui", "app/helpers.js"]);
const docs = item("docs", ["docs/a.md"]);
const board = (items, plan) => ({ items, plan });
// Through JSON: the helpers run in another context, whose arrays are not this one's.
const offer = (b, sel, claim, dismissed = "") =>
  JSON.parse(JSON.stringify(window.__bramReshapeOffer(b, sel, claim || {}, dismissed)));

test("two unstarted proposals sharing a file get the offer, naming the file and both items", () => {
  const o = offer(board([limits, context2]), ["limits", "context"]);
  assert.deepEqual(o.shares, [{ path: "app/helpers.js", ids: ["limits", "context"] }]);
  const why = window.__bramReshapeWhy(board([limits, context2]), ["limits", "context"], {});
  assert.match(why.body, /`app\/helpers\.js`: limits, context/);
  // The offer replaces the shared-files line and the next-move button.
  const b = board([limits, context2]);
  assert.equal(window.__bramGateBlockLineShown(b, ["limits", "context"], {}, ""), false);
  assert.equal(window.__bramNextMoveSlot(b, ["limits", "context"], {}, null, ""), "");
});

test("a disjoint selection, or one item, gets no offer", () => {
  assert.equal(offer(board([limits, docs]), ["limits", "docs"]), null);
  assert.equal(offer(board([limits, context2]), ["limits"]), null);
  assert.equal(window.__bramNextMoveSlot(board([limits, docs]), ["limits", "docs"], {}, null, ""), "own");
});

test("an independent item beside a sharing pair is sent too, and named in no share", () => {
  const o = offer(board([limits, context2, docs]), ["limits", "context", "docs"]);
  assert.deepEqual(o.ids, ["limits", "context", "docs"]);
  assert.deepEqual(o.shares.map(s => s.ids), [["limits", "context"]]);
});

test("a directory covers the files under it", () => {
  const dir = item("dir", ["app/"]);
  assert.deepEqual(offer(board([dir, limits]), ["dir", "limits"]).shares[0].path, "app/helpers.js");
});

test("the offer follows the selection", () => {
  const b = board([limits, context2, docs]);
  assert.ok(offer(b, ["limits", "context"]));
  assert.equal(offer(b, ["limits", "docs"]), null);
  assert.ok(offer(b, ["limits", "context"]));
});

test("a plan that answers the selection wins; a plan for other items does not", () => {
  const current = { steps: [{ verb: "start", ids: ["limits"] }, { verb: "start", ids: ["context"], after: ["limits"] }] };
  assert.equal(offer(board([limits, context2], current), ["limits", "context"]), null);
  const stale = { steps: [{ verb: "start", ids: ["docs", "limits"] }] };
  assert.ok(offer(board([limits, context2, docs], stale), ["limits", "context"]));
});

test("started, applied or held items keep the gate's own line", () => {
  const sel = ["limits", "context"];
  const begun = board([{ ...limits, begunAtMs: 5 }, context2]);
  assert.equal(offer(begun, sel), null);
  assert.equal(window.__bramGateBlockLineShown(begun, sel, {}, ""), true);
  assert.equal(offer(board([{ ...limits, status: "applied" }, context2]), sel), null);
  // An unticked started item holds the shared file.
  const other = item("other", ["app/helpers.js"], { begunAtMs: 5 });
  assert.equal(offer(board([limits, context2, other]), sel), null);
  // A subagent is bound to a ticked item.
  assert.equal(offer(board([limits, context2]), sel, { delegated: [{ ids: ["limits"] }] }), null);
});

test("the click sends one feedback message to the ticked items and starts nothing", () => {
  sent.length = 0;
  const b = board([limits, context2]);
  const sel = ["limits", "context"];
  const key = window.__bramReshapeSend(b, sel, {});
  assert.equal(sent.length, 1);
  assert.deepEqual(sent[0].ids, sel);
  assert.match(sent[0].text, /`app\/helpers\.js`: limits, context/);
  assert.match(sent[0].text, /Don't start anything/);
  // Sent or dismissed, the offer steps aside and the shared-files line returns.
  assert.equal(offer(b, sel, {}, key), null);
  assert.equal(window.__bramReshapeDismiss(b, sel, {}), key);
  assert.equal(window.__bramGateBlockLineShown(b, sel, {}, key), true);
});

test("the next recommendation reflects the revised files", () => {
  const b = board([limits, context2]);
  const key = offer(b, ["limits", "context"]).key;
  // Reshaped apart: no offer, and Start is no longer blocked.
  const apart = board([limits, item("context", ["app/Context.xmlui", "app/context-detail.js"])]);
  assert.equal(offer(apart, ["limits", "context"], {}, key), null);
  assert.equal(window.__bramSharedFilesBlocker({}, ["limits", "context"], apart.items), "");
  // A different overlap is a new offer, whatever was dismissed.
  const moved = board([item("limits", ["src/limits.rs", "app/shared.js"]), item("context", ["app/shared.js"])]);
  assert.equal(offer(moved, ["limits", "context"], {}, key).shares[0].path, "app/shared.js");
});

test("the gate bar binds the offer row to these helpers", () => {
  const bar = source("tools/components/WorklistGateBar.xmlui");
  for (const call of ["__bramReshapeShown(", "__bramReshapeSend(", "__bramReshapeWhy(", "__bramReshapeDismiss(", "__bramGateBlockLineShown("]) {
    assert.ok(bar.includes("window." + call), call);
  }
});
